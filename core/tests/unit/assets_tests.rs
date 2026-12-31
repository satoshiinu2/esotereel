use super::*;

fn manager_in_temp_dir(tag: &str) -> (UploadManager, PathBuf) {
    let working_dir = std::env::temp_dir().join(format!(
        "esotereel-upload-test-{}-{tag}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&working_dir);
    let dirs = Directories::new(None, Some(working_dir.clone()));
    (UploadManager::new(&dirs), working_dir)
}

#[test]
fn begin_rejects_file_names_with_path_separators() {
    let (mut manager, working_dir) = manager_in_temp_dir("traversal");
    let asset_id = AssetRef::new_v4();

    assert!(manager.begin(asset_id, "../evil.mp4", 0, 0).is_err());
    assert!(manager.begin(asset_id, "sub/dir.mp4", 0, 0).is_err());
    assert!(manager.begin(asset_id, "clip.mp4", 0, 0).is_ok());

    let _ = fs::remove_dir_all(&working_dir);
}

/// offset 連鎖の契約: チャンクは受信済み接頭辞の続きだけ受け付ける。
/// 飛び・再送は規約違反（ディスパッチャが切断する）。
#[test]
fn write_chunk_requires_offset_chain() {
    let (mut manager, working_dir) = manager_in_temp_dir("chain");
    let asset_id = AssetRef::new_v4();

    manager.begin(asset_id, "clip.mp4", 5, 0).unwrap();
    let path = working_dir
        .join("data")
        .join("assets")
        .join(asset_id.to_string())
        .join("clip.mp4");
    let progress = manager
        .progress_for_path(&path)
        .expect("an in-progress upload should expose its progress");
    assert_eq!(progress.prefix_len(), 0);

    // 先頭を飛ばしたチャンクは違反
    let error = manager.write_chunk(asset_id, 0, 3, b"de").unwrap_err();
    assert!(matches!(
        error.downcast_ref::<EsotereelError>(),
        Some(EsotereelError::UploadViolation(_))
    ));
    assert_eq!(progress.prefix_len(), 0);

    manager.write_chunk(asset_id, 0, 0, b"abc").unwrap();
    assert_eq!(progress.prefix_len(), 3);
    // 再送（同じ offset）も違反
    assert!(manager.write_chunk(asset_id, 0, 0, b"abc").is_err());

    manager.write_chunk(asset_id, 0, 3, b"de").unwrap();
    assert_eq!(progress.prefix_len(), 5);
    assert!(!progress.is_finished());

    manager.complete(asset_id, 0).unwrap();
    assert!(progress.is_finished());
    assert!(manager.progress_for_path(&path).is_none());

    let _ = fs::remove_dir_all(&working_dir);
}

#[test]
fn complete_requires_the_full_declared_size() {
    let (mut manager, working_dir) = manager_in_temp_dir("size");
    let asset_id = AssetRef::new_v4();

    manager.begin(asset_id, "clip.mp4", 5, 0).unwrap();
    manager.write_chunk(asset_id, 0, 0, b"abc").unwrap();
    assert!(manager.complete(asset_id, 0).is_err());

    manager.write_chunk(asset_id, 0, 3, b"de").unwrap();
    let (name, path, hash, _folder) = manager.complete(asset_id, 0).unwrap();
    assert_eq!(name, "clip.mp4");
    assert_eq!(fs::metadata(&path).unwrap().len(), 5);
    assert_eq!(hash, *blake3::hash(b"abcde").as_bytes());

    let _ = fs::remove_dir_all(&working_dir);
}

/// 所有権の契約: 他人のアップロードへは書けないし完了もできない。
#[test]
fn upload_session_is_owned_by_its_client() {
    let (mut manager, working_dir) = manager_in_temp_dir("owner");
    let asset_id = AssetRef::new_v4();

    manager.begin(asset_id, "clip.mp4", 5, 1).unwrap();
    let error = manager.write_chunk(asset_id, 2, 0, b"abcde").unwrap_err();
    assert!(matches!(
        error.downcast_ref::<EsotereelError>(),
        Some(EsotereelError::UploadViolation(_))
    ));
    assert!(manager.complete(asset_id, 2).is_err());

    manager.write_chunk(asset_id, 1, 0, b"abcde").unwrap();
    manager.complete(asset_id, 1).unwrap();

    let _ = fs::remove_dir_all(&working_dir);
}

/// クォータの契約: 接続単位の累計宣言サイズが上限を超えたら開始できない。
#[test]
fn begin_enforces_per_client_quota() {
    let (mut manager, working_dir) = manager_in_temp_dir("quota");
    manager.set_quota_bytes(10);

    manager.begin(AssetRef::new_v4(), "a.mp4", 6, 1).unwrap();
    // 同じ接続の累計が上限を超える
    let error = manager
        .begin(AssetRef::new_v4(), "b.mp4", 5, 1)
        .unwrap_err();
    assert!(matches!(
        error.downcast_ref::<EsotereelError>(),
        Some(EsotereelError::UploadViolation(_))
    ));
    // 別の接続は別枠
    manager.begin(AssetRef::new_v4(), "b.mp4", 5, 2).unwrap();
    // 切断（abort）で枠は戻る
    manager.abort_client_sessions(1);
    manager.begin(AssetRef::new_v4(), "c.mp4", 10, 1).unwrap();

    let _ = fs::remove_dir_all(&working_dir);
}
