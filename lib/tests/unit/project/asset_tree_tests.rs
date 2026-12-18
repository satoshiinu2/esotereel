use super::*;
use crate::project::asset::{AssetAvailability, AssetLocation, AssetRegistry};

fn temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "esotereel-asset-tree-test-{label}-{}",
        Uuid::new_v4()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn reference_file_roundtrip_resolves_relative_target_first() {
    let project = temp_dir("ref-roundtrip");
    let media_dir = project.join("media");
    fs::create_dir_all(&media_dir).unwrap();
    let target = media_dir.join("clip.mp4");
    fs::write(&target, b"video").unwrap();

    let id = Uuid::new_v4();
    let fingerprint = AssetFingerprint {
        size: 5,
        hash: Some(blake3::hash(b"video")),
    };
    let tree_path =
        create_reference_file(&project, "imported", id, &target, Some(&fingerprint)).unwrap();
    assert_eq!(tree_path, "imported/clip.mp4.esoref");

    let reference =
        AssetReferenceFile::read_from(&assets_dir(&project).join(&tree_path)).unwrap();
    assert_eq!(reference.id, id);
    assert_eq!(reference.relative.as_deref(), Some("media/clip.mp4"));
    assert_eq!(reference.resolve_target(&project), target);
    assert_eq!(reference.fingerprint(), Some(fingerprint));
    let _ = fs::remove_dir_all(&project);
}

#[test]
fn scan_imports_unknown_files_empty_folders_and_skips_junk() {
    let project = temp_dir("scan-unknown");
    let root = ensure_asset_tree(&project).unwrap();
    fs::create_dir_all(root.join("撮影/1日目")).unwrap();
    fs::create_dir_all(root.join("empty")).unwrap();
    fs::write(root.join("撮影/1日目/a.mp4"), b"aaa").unwrap();
    fs::write(root.join(".DS_Store"), b"junk").unwrap();
    fs::write(root.join("Thumbs.db"), b"junk").unwrap();

    let mut registry = AssetRegistry::default();
    let report = scan_asset_tree(&project, &mut registry).unwrap();

    assert!(report.changed);
    assert_eq!(registry.iter().count(), 1);
    let entry = registry.iter().next().unwrap();
    assert_eq!(entry.folder, "撮影/1日目");
    assert_eq!(entry.tree_path.as_deref(), Some("撮影/1日目/a.mp4"));
    assert!(matches!(
        entry.source,
        AssetAvailability::Available(AssetLocation::Managed { .. })
    ));
    assert!(registry.folders().contains(&"empty".to_string()));
    assert!(registry.folders().contains(&"撮影".to_string()));
    let _ = fs::remove_dir_all(&project);
}

#[test]
fn scan_reassigns_duplicated_reference_id_with_notice() {
    let project = temp_dir("scan-duplicate");
    let target = project.join("outside.mp4");
    fs::write(&target, b"data").unwrap();
    let id = Uuid::new_v4();
    create_reference_file(&project, "imported", id, &target, None).unwrap();
    // ファイルマネージャーでのコピーを再現する。
    let root = assets_dir(&project);
    fs::copy(
        root.join("imported/outside.mp4.esoref"),
        root.join("imported/copy.mp4.esoref"),
    )
    .unwrap();

    let mut registry = AssetRegistry::default();
    let report = scan_asset_tree(&project, &mut registry).unwrap();

    assert_eq!(registry.iter().count(), 2, "コピーは別アセットになる");
    assert!(registry.get(id).is_some());
    assert!(
        report
            .notices
            .iter()
            .any(|notice| notice.contains("duplicated")),
        "重複は通知される: {:?}",
        report.notices
    );
    // 書き換え済みなので再スキャンでは重複しない。
    let report = scan_asset_tree(&project, &mut registry).unwrap();
    assert_eq!(registry.iter().count(), 2);
    assert!(
        !report
            .notices
            .iter()
            .any(|notice| notice.contains("duplicated"))
    );
    let _ = fs::remove_dir_all(&project);
}

#[test]
fn scan_relinks_renamed_managed_file_by_exact_fingerprint() {
    let project = temp_dir("scan-rename");
    let root = ensure_asset_tree(&project).unwrap();
    fs::write(root.join("imported/old.mp4"), b"same-content").unwrap();
    let mut registry = AssetRegistry::default();
    scan_asset_tree(&project, &mut registry).unwrap();
    let id = registry.iter().next().unwrap().id;
    registry.set_fingerprint_hash(id, blake3::hash(b"same-content")).unwrap();

    // ファイルマネージャーでリネーム＋移動された状態。
    fs::create_dir_all(root.join("sorted")).unwrap();
    fs::rename(
        root.join("imported/old.mp4"),
        root.join("sorted/new.mp4"),
    )
    .unwrap();
    let report = scan_asset_tree(&project, &mut registry).unwrap();

    assert_eq!(registry.iter().count(), 1, "再発見で付け替わる");
    let entry = registry.get(id).unwrap();
    assert_eq!(entry.folder, "sorted");
    assert_eq!(entry.tree_path.as_deref(), Some("sorted/new.mp4"));
    assert!(!entry.is_missing());
    assert!(
        report
            .notices
            .iter()
            .any(|notice| notice.contains("found again"))
    );
    let _ = fs::remove_dir_all(&project);
}

#[test]
fn scan_marks_vanished_tree_file_missing_and_restores_on_return() {
    let project = temp_dir("scan-vanish");
    let root = ensure_asset_tree(&project).unwrap();
    fs::write(root.join("imported/a.mp4"), b"aaa").unwrap();
    let mut registry = AssetRegistry::default();
    scan_asset_tree(&project, &mut registry).unwrap();
    let id = registry.iter().next().unwrap().id;

    fs::remove_file(root.join("imported/a.mp4")).unwrap();
    scan_asset_tree(&project, &mut registry).unwrap();
    assert!(registry.get(id).unwrap().is_missing());

    fs::write(root.join("imported/a.mp4"), b"aaa").unwrap();
    scan_asset_tree(&project, &mut registry).unwrap();
    assert!(!registry.get(id).unwrap().is_missing());
    let _ = fs::remove_dir_all(&project);
}

#[test]
fn materialize_copies_legacy_managed_and_writes_reference_for_external() {
    let project = temp_dir("materialize");
    let legacy_dir = temp_dir("materialize-legacy");
    let managed_source = legacy_dir.join("managed.mp4");
    fs::write(&managed_source, b"managed").unwrap();
    let external_source = legacy_dir.join("external.mp4");
    fs::write(&external_source, b"external").unwrap();

    let mut registry = AssetRegistry::default();
    let managed_id = Uuid::new_v4();
    registry
        .add_managed(managed_id, "managed.mp4".to_string(), managed_source.clone())
        .unwrap();
    let external_id = Uuid::new_v4();
    registry.add_external(external_id, &external_source).unwrap();

    let report = materialize_asset_tree(&project, &mut registry).unwrap();
    assert!(report.changed);

    let managed = registry.get(managed_id).unwrap();
    assert_eq!(managed.tree_path.as_deref(), Some("imported/managed.mp4"));
    assert!(assets_dir(&project).join("imported/managed.mp4").is_file());
    assert!(managed_source.is_file(), "移行元は消さない");

    let external = registry.get(external_id).unwrap();
    assert_eq!(
        external.tree_path.as_deref(),
        Some("imported/external.mp4.esoref")
    );
    assert!(matches!(
        external.source,
        AssetAvailability::Available(AssetLocation::External { .. })
    ));
    let _ = fs::remove_dir_all(&project);
    let _ = fs::remove_dir_all(&legacy_dir);
}

#[test]
fn move_asset_in_tree_moves_the_file_and_updates_placement() {
    let project = temp_dir("move");
    let root = ensure_asset_tree(&project).unwrap();
    fs::write(root.join("imported/a.mp4"), b"aaa").unwrap();
    let mut registry = AssetRegistry::default();
    scan_asset_tree(&project, &mut registry).unwrap();
    let id = registry.iter().next().unwrap().id;

    create_asset_folder(&project, &mut registry, "sorted/day1").unwrap();
    move_asset_in_tree(&project, &mut registry, id, "sorted/day1").unwrap();

    assert!(!root.join("imported/a.mp4").exists());
    assert!(root.join("sorted/day1/a.mp4").is_file());
    let entry = registry.get(id).unwrap();
    assert_eq!(entry.folder, "sorted/day1");
    assert_eq!(entry.tree_path.as_deref(), Some("sorted/day1/a.mp4"));
    assert_eq!(
        registry.resolve(id).unwrap(),
        root.join("sorted/day1/a.mp4").as_path()
    );
    let _ = fs::remove_dir_all(&project);
}

#[test]
fn same_external_file_in_two_folders_is_two_assets() {
    let project = temp_dir("two-folders");
    let target = project.join("shared.mp4");
    fs::write(&target, b"shared").unwrap();
    create_reference_file(&project, "by-date", Uuid::new_v4(), &target, None).unwrap();
    create_reference_file(&project, "by-member", Uuid::new_v4(), &target, None).unwrap();

    let mut registry = AssetRegistry::default();
    scan_asset_tree(&project, &mut registry).unwrap();
    assert_eq!(registry.iter().count(), 2);
    let folders: Vec<&str> = registry
        .iter()
        .map(|entry| entry.folder.as_str())
        .collect();
    assert!(folders.contains(&"by-date"));
    assert!(folders.contains(&"by-member"));
    let _ = fs::remove_dir_all(&project);
}
