use super::*;
use crate::project::asset::{AssetAvailability, AssetFingerprint};

fn target(previous_path: &str, content: &[u8], with_hash: bool) -> AssetEntry {
    AssetEntry {
        id: uuid::Uuid::new_v4(),
        name: Path::new(previous_path)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned(),
        source: AssetAvailability::Missing {
            previous_path: PathBuf::from(previous_path),
        },
        fingerprint: Some(AssetFingerprint {
            size: content.len() as u64,
            hash: with_hash.then(|| blake3::hash(content)),
        }),
        folder: "imported".to_string(),
        tree_path: None,
        position: None,
        derived_missing: false,
        size_mismatch: false,
    }
}

fn temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "esotereel-asset-search-{label}-{}",
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// size と hash が完全一致したファイルだけが Exact になり、
/// リネームされていても見つかること。同名でも内容が違うものは
/// Weak に落ち、無関係なファイルは候補にならないこと。
#[test]
fn search_finds_exact_match_by_hash_and_weak_by_name() {
    let dir = temp_dir("exact");
    let content = b"same content";
    std::fs::write(dir.join("renamed.mp4"), content).unwrap();
    std::fs::write(dir.join("clip.mp4"), b"different!").unwrap();
    std::fs::write(dir.join("unrelated.mp4"), b"other bytes here").unwrap();

    let target = target("/old/clip.mp4", content, true);
    let results = search_missing_assets(
        std::slice::from_ref(&target),
        std::slice::from_ref(&dir),
        SearchLimits::default(),
    );
    let matches = &results[0];
    assert_eq!(matches.exact(), vec![dir.join("renamed.mp4").as_path()]);
    assert_eq!(matches.weak(), vec![dir.join("clip.mp4").as_path()]);

    std::fs::remove_dir_all(&dir).unwrap();
}

/// hash が未計算の場合は size と名前が合っても Exact にならず、
/// 弱い候補として確認に回ること（自動 relink しない保証）。
#[test]
fn search_without_hash_never_produces_exact() {
    let dir = temp_dir("nohash");
    let content = b"same content";
    std::fs::write(dir.join("clip.mp4"), content).unwrap();

    let target = target("/old/clip.mp4", content, false);
    let results = search_missing_assets(
        std::slice::from_ref(&target),
        std::slice::from_ref(&dir),
        SearchLimits::default(),
    );
    assert!(results[0].exact().is_empty());
    assert_eq!(results[0].weak(), vec![dir.join("clip.mp4").as_path()]);

    std::fs::remove_dir_all(&dir).unwrap();
}

/// 接頭辞リマップがフォルダ移動を追えること。共通祖先が
/// ルートだけの場合は推測しないこと。
#[test]
fn prefix_remap_follows_moved_folder() {
    let candidate = prefix_remap_candidate(
        Path::new("/media/project/clips/a.mp4"),
        Path::new("/backup/project/clips/a.mp4"),
        Path::new("/media/project/audio/b.wav"),
    );
    assert_eq!(
        candidate,
        Some(PathBuf::from("/backup/project/audio/b.wav"))
    );

    let none = prefix_remap_candidate(
        Path::new("/a.mp4"),
        Path::new("/x/a.mp4"),
        Path::new("/b.wav"),
    );
    assert_eq!(none, None);
}

/// verify_candidate が接頭辞リマップ候補の検証に使えること。
/// 実在しないパスや内容違いは Exact にならない。
#[test]
fn verify_candidate_checks_existence_and_hash() {
    let dir = temp_dir("verify");
    let content = b"verify me";
    let path = dir.join("clip.mp4");
    std::fs::write(&path, content).unwrap();
    let target = target("/old/clip.mp4", content, true);

    assert_eq!(
        verify_candidate(&path, &target),
        Some(CandidateKind::Exact)
    );
    assert_eq!(
        verify_candidate(&dir.join("nope.mp4"), &target),
        None
    );

    std::fs::write(&path, b"tampered!").unwrap();
    assert_eq!(
        verify_candidate(&path, &target),
        Some(CandidateKind::Weak),
        "同名・同サイズでも hash が違えば弱い候補"
    );

    std::fs::remove_dir_all(&dir).unwrap();
}
