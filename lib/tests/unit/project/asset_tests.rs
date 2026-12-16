use super::*;

#[test]
fn get_or_add_external_deduplicates_by_path() {
    let mut registry = AssetRegistry::default();
    let path = Path::new("/tmp/video.mp4");

    let id1 = registry.get_or_add_external(path).unwrap();
    let id2 = registry.get_or_add_external(path).unwrap();
    assert_eq!(id1, id2, "同一パスは同じ AssetRef を返すべき");
    assert_eq!(registry.iter().count(), 1, "重複登録されない");
}

#[test]
fn get_or_add_external_resolve_roundtrip() {
    let mut registry = AssetRegistry::default();
    let path = Path::new("/tmp/video.mp4");
    let id = registry.get_or_add_external(path).unwrap();

    let resolved = registry.resolve(id).unwrap();
    assert_eq!(resolved, path);
}

#[test]
fn resolve_by_path_returns_none_for_unknown_path() {
    let registry = AssetRegistry::default();
    assert!(
        registry
            .resolve_by_path(Path::new("/tmp/unknown.mp4"))
            .is_none()
    );
}

#[test]
fn resolve_by_path_returns_id_for_registered_path() {
    let mut registry = AssetRegistry::default();
    let path = Path::new("/tmp/video.mp4");
    let id = registry.get_or_add_external(path).unwrap();
    assert_eq!(registry.resolve_by_path(path), Some(id));
}

/// 登録時に実在ファイルのサイズが fingerprint に記録されること。
/// 存在しないパスの登録は成功し、fingerprint は None のままになること。
#[test]
fn registration_records_file_size_in_fingerprint() {
    let path = std::env::temp_dir().join(format!(
        "esotereel-fingerprint-test-{}.mp4",
        uuid::Uuid::new_v4()
    ));
    std::fs::write(&path, vec![0u8; 1234]).unwrap();

    let mut registry = AssetRegistry::default();
    let id = registry.get_or_add_external(&path).unwrap();
    let entry = registry.get(id).unwrap();
    assert_eq!(
        entry.fingerprint.as_ref().map(|f| f.size),
        Some(1234),
        "登録時に stat したサイズが残るべき"
    );
    assert_eq!(
        entry.fingerprint.as_ref().and_then(|f| f.hash),
        None,
        "hash は登録時には計算しない"
    );

    let missing = Path::new("/tmp/esotereel-no-such-file.mp4");
    let missing_id = registry.get_or_add_external(missing).unwrap();
    assert_eq!(
        registry.get(missing_id).unwrap().fingerprint,
        None,
        "存在しないパスは fingerprint なしで登録できるべき"
    );

    std::fs::remove_file(&path).unwrap();
}

/// hash が無いエントリはファイルをハッシュして埋められ、2回目は
/// 何もしないこと。External のバックグラウンド後埋めの土台。
#[test]
fn fill_fingerprint_hash_computes_blake3_once() {
    let path = std::env::temp_dir().join(format!(
        "esotereel-fill-hash-test-{}.mp4",
        uuid::Uuid::new_v4()
    ));
    let bytes = b"hello esotereel";
    std::fs::write(&path, bytes).unwrap();

    let mut registry = AssetRegistry::default();
    let id = registry.get_or_add_external(&path).unwrap();
    assert_eq!(
        registry.get(id).unwrap().fingerprint.as_ref().and_then(|f| f.hash),
        None
    );

    assert!(registry.fill_fingerprint_hash(id).unwrap());
    let entry = registry.get(id).unwrap();
    assert_eq!(
        entry.fingerprint.as_ref().and_then(|f| f.hash),
        Some(blake3::hash(bytes)),
        "BLAKE3 ハッシュが埋まるべき"
    );

    assert!(
        !registry.fill_fingerprint_hash(id).unwrap(),
        "2回目は再計算しない"
    );

    std::fs::remove_file(&path).unwrap();
}

#[test]
fn rename_rejects_empty_and_whitespace_only_names() {
    let mut registry = AssetRegistry::default();
    let id = registry
        .get_or_add_external(Path::new("/tmp/video.mp4"))
        .unwrap();
    let original_name = registry.get(id).unwrap().name.clone();

    assert!(
        registry.rename(id, String::new()).is_err(),
        "空名は拒否する"
    );
    assert!(
        registry.rename(id, "   ".to_string()).is_err(),
        "空白のみの名前は拒否する"
    );
    assert_eq!(
        registry.get(id).unwrap().name,
        original_name,
        "拒否された場合は名前が変わらない"
    );

    registry.rename(id, "renamed".to_string()).unwrap();
    assert_eq!(registry.get(id).unwrap().name, "renamed");
}

/// 導出 Missing は永続化されず、保存されるのは元のパスだけであること。
/// 導出 Missing のまま保存しても以前のパスが失われない保証。
#[test]
fn derived_missing_is_not_persisted() {
    let mut registry = AssetRegistry::default();
    let path = Path::new("/media/gone.mp4");
    let id = registry.get_or_add_external(path).unwrap();
    assert!(registry.set_derived_state(id, true, false));
    assert!(registry.get(id).unwrap().is_missing());
    assert!(registry.resolve(id).is_err(), "導出 Missing は解決できない");

    let json = serde_json::to_string(&registry).unwrap();
    assert!(
        !json.contains("derived_missing"),
        "導出状態は project.json に書かれない"
    );
    let restored: AssetRegistry = serde_json::from_str(&json).unwrap();
    let entry = restored.get(id).unwrap();
    assert!(!entry.derived_missing, "読み直しでは導出状態は初期化される");
    assert_eq!(entry.path(), path, "以前のパスは保持される");
}

/// 存在チェックが欠落・サイズ不一致・正常を区別すること。
#[test]
fn check_asset_existence_distinguishes_missing_and_size_mismatch() {
    let dir = std::env::temp_dir().join(format!(
        "esotereel-existence-test-{}",
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("clip.mp4");
    std::fs::write(&path, vec![0u8; 100]).unwrap();

    let mut registry = AssetRegistry::default();
    let id = registry.get_or_add_external(&path).unwrap();
    let entry = registry.get(id).unwrap().clone();
    assert_eq!(check_asset_existence(&entry), AssetExistence::Present);

    std::fs::write(&path, vec![0u8; 50]).unwrap();
    assert_eq!(
        check_asset_existence(&entry),
        AssetExistence::SizeMismatch { actual_size: 50 },
        "その場編集はサイズ不一致として拾う"
    );

    std::fs::remove_file(&path).unwrap();
    assert_eq!(check_asset_existence(&entry), AssetExistence::Missing);

    std::fs::remove_dir_all(&dir).unwrap();
}

/// 再発見の relink は fingerprint と表示名を保持し、導出状態を解くこと。
#[test]
fn relink_found_preserves_fingerprint_and_clears_derived_state() {
    let mut registry = AssetRegistry::default();
    let id = registry
        .get_or_add_external(Path::new("/old/clip.mp4"))
        .unwrap();
    registry
        .set_fingerprint_hash(id, blake3::hash(b"content"))
        .unwrap();
    let fingerprint = registry.get(id).unwrap().fingerprint.clone();
    registry.set_derived_state(id, true, false);

    registry
        .relink_found(id, Path::new("/new/clip.mp4"))
        .unwrap();
    let entry = registry.get(id).unwrap();
    assert_eq!(entry.path(), Path::new("/new/clip.mp4"));
    assert_eq!(entry.fingerprint, fingerprint, "証明済み fingerprint は保持");
    assert!(!entry.is_missing());
    assert_eq!(entry.name, "clip.mp4");
}
