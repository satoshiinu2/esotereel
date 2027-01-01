use super::*;
use crate::project::TimelineConfig;
use crate::project::Resolution;
use std::collections::HashMap;

use crate::plugin::NamespacedID;
use crate::plugin::property::PropertyKey;
use crate::plugin::property::value::FieldValue;
use crate::project::asset::{AssetAvailability, AssetEntry, AssetFingerprint};
use crate::project::clip::{ClipBindingValue, ShaderStackEntry};

/// テスト用の一時ディレクトリを作成し、そのパスを返します。
fn test_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("esotereel-save-test-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// 現行モデルのサンプルプロジェクト。クリップはチャンク跨ぎ配置で
/// 所有規則（チャンク0: 0〜29_999、チャンク1: 30_000〜）も検証可
fn sample_project() -> (Project, crate::project::ids::TimelineId) {
    let mut project = Project::new();
    let timeline_id = project.insert_timeline(TimelineConfig::new(30.0, Resolution::new(1920, 1080)));

    let folder_id = project
        .insert_folder_in_timeline(timeline_id, None, None, "Folder".to_string())
        .unwrap();
    let nested_layer_id = project
        .insert_layer_in_timeline(timeline_id, Some(folder_id), None, "Nested".to_string())
        .unwrap();
    let first_layer_id = *project
        .timeline_ref(timeline_id)
        .unwrap()
        .iter_layers()
        .find(|(_, layer)| layer.name == "Layer 1")
        .unwrap()
        .0;

    let mut properties = HashMap::new();
    properties.insert(
        PropertyKey::parse("std:video_source#media").unwrap(),
        ClipBindingValue::Static(FieldValue::Map(
            [
                (
                    "source".to_string(),
                    FieldValue::String("/media/clip1.mp4".to_string()),
                ),
                (
                    "source_offset".to_string(),
                    FieldValue::Int(0),
                ),
            ]
            .into_iter()
            .collect(),
        )),
    );
    properties.insert(
        PropertyKey::parse("std:transform#transform").unwrap(),
        ClipBindingValue::Static(FieldValue::Map(
            [
                (
                    "position".to_string(),
                    FieldValue::Array(vec![
                        FieldValue::Float(0.0),
                        FieldValue::Float(0.0),
                        FieldValue::Float(0.0),
                    ]),
                ),
                (
                    "scale".to_string(),
                    FieldValue::Array(vec![
                        FieldValue::Float(1.0),
                        FieldValue::Float(1.0),
                        FieldValue::Float(1.0),
                    ]),
                ),
            ]
            .into_iter()
            .collect(),
        )),
    );
    let clip_id = project
        .new_clip_in_timeline(
            timeline_id,
            first_layer_id,
            0,
            90,
            NamespacedID::new("std", "video").unwrap(),
            properties,
        )
        .unwrap();
    project
        .timeline_mut(timeline_id)
        .unwrap()
        .get_clip_mut(clip_id)
        .unwrap()
        .set_shader_stack(vec![ShaderStackEntry {
            shader_id: NamespacedID::new("std", "wave_compute").unwrap(),
            properties: [("amplitude".to_string(), FieldValue::Float(10.0))]
                .into_iter()
                .collect(),
        }]);

    // チャンク 0 に開始しチャンク 1 へはみ出す長いクリップ（所有は開始位置で決まる）。
    project
        .new_clip_in_timeline(
            timeline_id,
            first_layer_id,
            29_000,
            5_000,
            NamespacedID::new("std", "video").unwrap(),
            HashMap::new(),
        )
        .unwrap();
    // チャンク 1 に開始するクリップ。
    project
        .new_clip_in_timeline(
            timeline_id,
            nested_layer_id,
            35_000,
            120,
            NamespacedID::new("std", "video").unwrap(),
            HashMap::new(),
        )
        .unwrap();

    project
        .register_asset(Path::new("/media/clip1.mp4"))
        .unwrap();
    project
        .register_managed_asset(
            uuid::Uuid::new_v4(),
            "managed.mp4".to_string(),
            PathBuf::from("/data/assets/managed.mp4"),
        )
        .unwrap();
    project
        .assets_mut()
        .add(AssetEntry {
            id: uuid::Uuid::new_v4(),
            name: "gone.mp4".to_string(),
            source: AssetAvailability::Missing {
                previous_path: PathBuf::from("/media/gone.mp4"),
            },
            fingerprint: Some(AssetFingerprint {
                size: 4096,
                hash: Some(blake3::Hash::from_bytes([7u8; 32])),
            }),
            folder: "imported".to_string(),
        tree_path: None,
        position: None,
        derived_missing: false,
            size_mismatch: false,
        })
        .unwrap();

    (project, timeline_id)
}

/// フォルダ内の全ファイルを相対パス → パース済み JSON 値で集めます。
fn read_tree(dir: &Path) -> BTreeMap<PathBuf, serde_json::Value> {
    let mut out = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        for entry in fs::read_dir(&current).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let relative = path.strip_prefix(dir).unwrap().to_path_buf();
                let text = fs::read_to_string(&path).unwrap();
                out.insert(
                    relative,
                    serde_json::from_str(&text)
                        .unwrap_or_else(|_| panic!("{} is not valid JSON", path.display())),
                );
            }
        }
    }
    out
}

/// フォルダ内に一時ファイル（*.tmp）が残っていないことを確認します。
fn assert_no_tmp_files(dir: &Path) {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        for entry in fs::read_dir(&current).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                assert!(
                    !path.extension().is_some_and(|ext| ext == "tmp"),
                    "temporary file left behind: {}",
                    path.display()
                );
            }
        }
    }
}

/// save → load → save で等価になること（中核の契約）。`PartialEq` がない
/// ため再保存フォルダ全体をパース済み JSON 同士で比較（キー順は吸収）
#[test]
fn save_load_round_trip_preserves_project() {
    let dir = test_dir();
    let (project, timeline_id) = sample_project();
    let project_id = project.id();

    save_project(&project, &dir).unwrap();
    assert!(dir.join("project.json").exists());
    assert_no_tmp_files(&dir);

    let loaded = load_project(&dir).unwrap();
    assert_eq!(loaded.version, CURRENT_PROJECT_VERSION);
    assert_eq!(loaded.status, VersionStatus::Compatible);
    assert_eq!(loaded.project.id(), project_id);
    assert_eq!(loaded.project.timeline_count(), 1);
    assert_eq!(loaded.project.assets().iter().count(), 3);
    let timeline = loaded.project.timeline_ref(timeline_id).unwrap();
    // 遅延読み込みでは配置だけが常駐し、実体は未読み。
    assert_eq!(timeline.iter_placements().count(), 3);
    assert_eq!(timeline.iter_clips().count(), 0);

    // チャンクマニフェスト: 開始位置で 0 / 1 に分かれ、max_end は
    // チャンク 0 内の長いクリップの終了位置（29_000 + 5_000）になる。
    let timeline_text = fs::read_to_string(
        dir.join("timelines")
            .join(timeline_id.to_string())
            .join("timeline.json"),
    )
    .unwrap();
    let timeline_json: serde_json::Value = serde_json::from_str(&timeline_text).unwrap();
    let chunks = timeline_json["chunks"].as_array().unwrap();
    assert_eq!(chunks.len(), 2);
    assert_eq!(chunks[0]["index"], 0);
    assert_eq!(chunks[0]["max_end"], 34_000);
    assert_eq!(chunks[1]["index"], 1);
    assert_eq!(chunks[1]["max_end"], 35_120);

    // 再保存したフォルダ全体が、保存直後のフォルダと等価になる。
    // 新しいフォルダへの保存は引き継ぐファイルが無いため、先に
    // 全実体を読み込む。
    let mut loaded = loaded;
    loaded.project.ensure_all_chunks_loaded().unwrap();
    assert_eq!(
        loaded
            .project
            .timeline_ref(timeline_id)
            .unwrap()
            .iter_clips()
            .count(),
        3
    );
    let dir2 = test_dir();
    save_project(&loaded.project, &dir2).unwrap();
    assert_eq!(
        read_tree(&dir),
        read_tree(&dir2),
        "保存→読み込み→再保存で内容が変わっている"
    );

    // IdGenerator が復元され、新規 ID が既存と衝突しない。
    let mut reloaded = loaded.project;
    let new_id = reloaded.insert_timeline(TimelineConfig::new(24.0, Resolution::new(1920, 1080)));
    assert_ne!(new_id, timeline_id);
    assert_eq!(reloaded.timeline_count(), 2);

    fs::remove_dir_all(&dir).unwrap();
    fs::remove_dir_all(&dir2).unwrap();
}

/// save → load でタイムラインの解像度が保たれ、解像度を持たない
/// 旧ファイルは既定解像度で読めること。
#[test]
fn save_load_round_trip_preserves_timeline_resolution() {
    let dir = test_dir();
    let mut project = Project::new();
    let timeline_id = project.insert_timeline(TimelineConfig::new(30.0, Resolution::new(1920, 1080)));
    project
        .timeline_mut(timeline_id)
        .unwrap()
        .set_resolution(crate::project::Resolution::new(1280, 720));
    save_project(&project, &dir).unwrap();

    let loaded = load_project(&dir).unwrap();
    assert_eq!(
        loaded
            .project
            .timeline_ref(timeline_id)
            .unwrap()
            .resolution(),
        crate::project::Resolution::new(1280, 720)
    );

    // timeline.json から resolution を消した旧形式も既定解像度で読める。
    let timeline_path = dir
        .join("timelines")
        .join(timeline_id.to_string())
        .join("timeline.json");
    let mut timeline_json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&timeline_path).unwrap()).unwrap();
    timeline_json.as_object_mut().unwrap().remove("resolution");
    fs::write(
        &timeline_path,
        serde_json::to_string_pretty(&timeline_json).unwrap(),
    )
    .unwrap();
    let loaded = load_project(&dir).unwrap();
    assert_eq!(
        loaded
            .project
            .timeline_ref(timeline_id)
            .unwrap()
            .resolution(),
        Resolution::new(1920, 1080)
    );

    fs::remove_dir_all(&dir).unwrap();
}

/// ファイルのバージョンに対する判定が、段階（revision / minor）に
/// 応じた `VersionStatus` を返すこと。旧 1.x 系と下限未満は見える失敗になる。
#[test]
fn load_reports_version_status_for_newer_files() {
    let dir = test_dir();
    let write_project = |version: &str| {
        fs::write(
            dir.join("project.json"),
            format!(
                r#"{{"version": {version}, "id": "00000000-0000-0000-0000-000000000000", "timelines": [], "assets": {{"entries": {{}}, "order": []}}}}"#
            ),
        )
        .unwrap();
    };

    write_project(r#"{"major": 0, "minor": 2, "revision": 4}"#);
    assert_eq!(
        load_project(&dir).unwrap().status,
        VersionStatus::NewerRevision
    );

    write_project(r#"{"major": 0, "minor": 3, "revision": 0}"#);
    assert_eq!(
        load_project(&dir).unwrap().status,
        VersionStatus::NewerMinor
    );

    write_project(r#"{"major": 1, "minor": 2, "revision": 1}"#);
    assert!(
        matches!(
            load_project(&dir).unwrap_err(),
            SaveError::UnsupportedVersion { .. }
        ),
        "付け替え前の旧 1.x 系は対応外として拒否されるべき"
    );

    write_project(r#"{"major": 0, "minor": 0, "revision": 9}"#);
    assert!(
        matches!(
            load_project(&dir).unwrap_err(),
            SaveError::UnsupportedVersion { .. }
        ),
        "下限 0.1.0 未満は対応外として拒否されるべき"
    );

    fs::write(dir.join("project.json"), "this is not json").unwrap();
    assert!(
        matches!(load_project(&dir).unwrap_err(), SaveError::Format(_)),
        "壊れた project.json は Format エラーになるべき"
    );

    let err = load_project(&std::env::temp_dir().join(format!(
        "esotereel-no-such-project-{}",
        uuid::Uuid::new_v4()
    )))
    .unwrap_err();
    assert!(
        matches!(err, SaveError::Io(ref e) if e.kind() == std::io::ErrorKind::NotFound),
        "存在しないフォルダは Io エラーになるべき"
    );

    fs::remove_dir_all(&dir).unwrap();
}

/// `AssetRef` 型 source が save/load で保持されること。チャンク JSON では
/// タグ付き表現になることも確認（形式 0.1.0 の契約）
#[test]
fn save_load_round_trip_preserves_asset_ref_values() {
    let dir = test_dir();
    let mut project = Project::new();
    let timeline_id = project.insert_timeline(TimelineConfig::new(30.0, Resolution::new(1920, 1080)));
    let layer_id = *project
        .timeline_ref(timeline_id)
        .unwrap()
        .iter_layers()
        .next()
        .unwrap()
        .0;
    let asset_id = project
        .register_asset(Path::new("/media/clip1.mp4"))
        .unwrap();

    let mut properties = HashMap::new();
    properties.insert(
        PropertyKey::parse("std:video_source#media").unwrap(),
        ClipBindingValue::Static(FieldValue::Map(
            [
                ("source".to_string(), FieldValue::AssetRef(asset_id)),
                (
                    "source_offset".to_string(),
                    FieldValue::Int(0),
                ),
            ]
            .into_iter()
            .collect(),
        )),
    );
    let clip_id = project
        .new_clip_in_timeline(
            timeline_id,
            layer_id,
            0,
            90,
            NamespacedID::new("std", "video").unwrap(),
            properties,
        )
        .unwrap();

    save_project(&project, &dir).unwrap();

    // チャンク JSON 上の表現: 文字列ではなく AssetRef タグ付きで保存される。
    let chunk_text = fs::read_to_string(
        dir.join("timelines")
            .join(timeline_id.to_string())
            .join("chunks")
            .join("0.json"),
    )
    .unwrap();
    let expected = format!(r#""AssetRef": "{asset_id}""#);
    assert!(
        chunk_text.contains(&expected),
        "chunk JSON should contain {expected}, got: {chunk_text}"
    );
    let project_text = fs::read_to_string(dir.join("project.json")).unwrap();
    let project_json: serde_json::Value = serde_json::from_str(&project_text).unwrap();
    assert_eq!(project_json["version"]["major"], 0);
    assert_eq!(project_json["version"]["minor"], 2);

    let mut loaded = load_project(&dir).unwrap();
    loaded
        .project
        .timeline_mut(timeline_id)
        .unwrap()
        .ensure_clip_loaded(clip_id)
        .unwrap();
    let timeline = loaded.project.timeline_ref(timeline_id).unwrap();
    let clip = timeline.get_clip(clip_id).unwrap();
    let source_path =
        crate::plugin::property::PropertyPath::parse("std:video_source#media/source").unwrap();
    assert_eq!(
        clip.get_property_path(&source_path),
        Some(&FieldValue::AssetRef(asset_id))
    );

    fs::remove_dir_all(&dir).unwrap();
}

/// 旧形式（1.0.0、付け替え前の 1.x 系）のプロジェクトフォルダは
/// 互換対象外で、無言で壊れず明示的に拒否されること。
#[test]
fn load_rejects_legacy_1_0_0_project_with_string_sources() {
    let dir = test_dir();
    let (project, _timeline_id) = sample_project();
    save_project(&project, &dir).unwrap();

    let project_path = dir.join("project.json");
    let text = fs::read_to_string(&project_path).unwrap();
    let mut json: serde_json::Value = serde_json::from_str(&text).unwrap();
    json["version"] = serde_json::json!({"major": 1, "minor": 0, "revision": 0});
    fs::write(&project_path, json.to_string()).unwrap();

    assert!(matches!(
        load_project(&dir),
        Err(SaveError::UnsupportedVersion { supported, .. })
            if supported == MIN_SUPPORTED_PROJECT_VERSION
    ));

    fs::remove_dir_all(&dir).unwrap();
}

/// overview.json は再生成可能なキャッシュなので、欠落・破損・実体との
/// 不整合があっても、チャンク実体から配置を再生成して開けること。
/// 再生成の正しさは「再保存したフォルダが元の保存と等価」で検証します。
#[test]
fn load_regenerates_overview_from_chunks() {
    let pristine = test_dir();
    let (project, timeline_id) = sample_project();
    save_project(&project, &pristine).unwrap();
    let overview_path = |dir: &Path| {
        dir.join("timelines")
            .join(timeline_id.to_string())
            .join("overview.json")
    };

    // 欠落・破損・不整合の3パターンをそれぞれ壊してから読み直す。
    for damage in ["missing", "corrupt", "stale"] {
        let dir = test_dir();
        save_project(&project, &dir).unwrap();
        match damage {
            "missing" => fs::remove_file(overview_path(&dir)).unwrap(),
            "corrupt" => fs::write(overview_path(&dir), "not json").unwrap(),
            _ => {
                let text = fs::read_to_string(overview_path(&dir)).unwrap();
                let mut json: serde_json::Value = serde_json::from_str(&text).unwrap();
                json["placements"][0]["position"] = serde_json::json!(123_456);
                fs::write(overview_path(&dir), json.to_string()).unwrap();
            }
        }

        let loaded = load_project(&dir)
            .unwrap_or_else(|e| panic!("overview が {damage} でも開けるべき: {e}"));
        let resaved = test_dir();
        save_project(&loaded.project, &resaved).unwrap();
        assert_eq!(
            read_tree(&pristine),
            read_tree(&resaved),
            "overview が {damage} の場合の再生成結果が元の保存と異なる"
        );
        fs::remove_dir_all(&dir).unwrap();
        fs::remove_dir_all(&resaved).unwrap();
    }

    fs::remove_dir_all(&pristine).unwrap();
}

/// フォルダ形式の ChunkStore を付けたタイムラインは、チャンクを
/// アンロードしても配置が残り、読み戻しで実体が復元すること。
/// アンロード済みを含む独立化（deep_clone）も実体を取りこぼさないこと。
#[test]
fn folder_chunk_store_supports_unload_reload_and_independent_copy() {
    use crate::project::chunk::ChunkState;

    let dir = test_dir();
    let (project, timeline_id) = sample_project();
    save_project(&project, &dir).unwrap();

    let mut loaded = load_project(&dir).unwrap().project;
    loaded.attach_folder_chunk_stores(&dir);
    let timeline = loaded.timeline_mut(timeline_id).unwrap();
    let chunk0_clip = timeline
        .iter_placements()
        .find(|(_, placement)| placement.position < 30_000)
        .map(|(clip_id, _)| clip_id)
        .unwrap();

    timeline.unload_chunk(0).unwrap();
    assert_eq!(timeline.chunk_state(0), Some(ChunkState::Unloaded));
    assert!(timeline.get_clip(chunk0_clip).is_none());
    assert!(timeline.get_placement(chunk0_clip).is_some());

    // アンロード済みを含む独立化は、先に読み込んでから複製される。
    let copy_id = loaded.make_independent(timeline_id).unwrap();
    assert_eq!(
        loaded.timeline_ref(copy_id).unwrap().iter_clips().count(),
        3
    );

    let timeline = loaded.timeline_mut(timeline_id).unwrap();
    timeline.ensure_all_chunks_loaded().unwrap();
    assert_eq!(timeline.chunk_state(0), Some(ChunkState::Loaded));
    assert_eq!(timeline.iter_clips().count(), 3);

    fs::remove_dir_all(&dir).unwrap();
}

/// アンロード中のチャンクがある状態で同じフォルダへ保存すると、
/// そのチャンクのファイルは引き継がれ、読み戻しても全クリップが
/// 復元すること。
#[test]
fn save_preserves_unloaded_chunk_files() {
    use crate::project::chunk::ChunkState;

    let dir = test_dir();
    let (project, timeline_id) = sample_project();
    save_project(&project, &dir).unwrap();

    let mut loaded = load_project(&dir).unwrap().project;
    loaded.attach_folder_chunk_stores(&dir);
    let timeline = loaded.timeline_mut(timeline_id).unwrap();
    timeline.unload_chunk(1).unwrap();
    assert_eq!(timeline.chunk_state(1), Some(ChunkState::Unloaded));

    let chunk1_path = dir
        .join("timelines")
        .join(timeline_id.to_string())
        .join("chunks")
        .join("1.json");
    let chunk1_before = fs::read_to_string(&chunk1_path).unwrap();

    save_project(&loaded, &dir).unwrap();

    // アンロード中のチャンクファイルは書き換えられていない。
    assert_eq!(fs::read_to_string(&chunk1_path).unwrap(), chunk1_before);

    // 読み戻すと全クリップが揃う。
    let reloaded = load_project(&dir).unwrap().project;
    assert_eq!(
        reloaded
            .timeline_ref(timeline_id)
            .unwrap()
            .iter_placements()
            .count(),
        3
    );

    fs::remove_dir_all(&dir).unwrap();
}

/// アンロード中のチャンクがあるプロジェクトを新しいフォルダへ
/// 保存すると、実体を読まずにチャンクファイルが複製され、保存先を
/// 開き直しても全クリップが復元すること。元のチャンクは未読みの
/// ままであること。
#[test]
fn save_to_new_folder_copies_unloaded_chunk_files() {
    use crate::project::chunk::ChunkState;

    let dir = test_dir();
    let (project, timeline_id) = sample_project();
    save_project(&project, &dir).unwrap();

    let mut loaded = load_project(&dir).unwrap().project;
    loaded.attach_folder_chunk_stores(&dir);
    loaded
        .timeline_mut(timeline_id)
        .unwrap()
        .unload_chunk(1)
        .unwrap();

    let other = test_dir();
    save_project(&loaded, &other).unwrap();

    // 保存で実体化されていない。
    assert_eq!(
        loaded.timeline_ref(timeline_id).unwrap().chunk_state(1),
        Some(ChunkState::Unloaded)
    );
    // チャンクファイルはバイト単位で複製されている。
    let chunk_rel = Path::new("timelines")
        .join(timeline_id.to_string())
        .join("chunks")
        .join("1.json");
    assert_eq!(
        fs::read(other.join(&chunk_rel)).unwrap(),
        fs::read(dir.join(&chunk_rel)).unwrap()
    );
    // 保存先を開き直すと配置も実体も揃う。
    let mut reloaded = load_project(&other).unwrap().project;
    let timeline = reloaded.timeline_mut(timeline_id).unwrap();
    assert_eq!(timeline.iter_placements().count(), 3);
    timeline.ensure_all_chunks_loaded().unwrap();
    assert_eq!(timeline.iter_clips().count(), 3);

    fs::remove_dir_all(&dir).unwrap();
    fs::remove_dir_all(&other).unwrap();
}

/// アンロード中のチャンクがあり、複製元ストアも無いプロジェクトを
/// 新しいフォルダへ保存すると、黙って実体を落とさず失敗し、保存先に
/// project.json は書かれないこと。
#[test]
fn save_to_new_folder_with_unloaded_chunk_without_store_fails() {
    use crate::project::save::SaveError;

    let dir = test_dir();
    let (project, timeline_id) = sample_project();
    save_project(&project, &dir).unwrap();

    let mut loaded = load_project(&dir).unwrap().project;
    loaded.attach_folder_chunk_stores(&dir);
    let timeline = loaded.timeline_mut(timeline_id).unwrap();
    timeline.unload_chunk(1).unwrap();
    timeline.set_chunk_store(None);

    let other = test_dir();
    let result = save_project(&loaded, &other);
    assert!(matches!(result, Err(SaveError::Invalid(_))));
    assert!(!other.join("project.json").exists());

    fs::remove_dir_all(&dir).unwrap();
    fs::remove_dir_all(&other).unwrap();
}

/// 読み込み済みで変更の無いチャンクは、保存先にファイルがあれば
/// 書き直されないこと。
#[test]
fn save_skips_clean_loaded_chunks_with_existing_files() {
    let dir = test_dir();
    let (project, timeline_id) = sample_project();
    save_project(&project, &dir).unwrap();

    let mut loaded = load_project(&dir).unwrap().project;
    loaded.attach_folder_chunk_stores(&dir);
    let timeline = loaded.timeline_mut(timeline_id).unwrap();
    // アンロード→再読み込みで、チャンク 0 は変更なしの読み込み済みになる。
    timeline.unload_chunk(0).unwrap();
    timeline.ensure_chunk_loaded(0).unwrap();

    // チャンク 0 のファイルを、同じ JSON のコンパクト表記に書き換える。
    // 保存で書き直されれば pretty 表記に戻るため、書き直しの有無が見える。
    let chunk0_path = dir
        .join("timelines")
        .join(timeline_id.to_string())
        .join("chunks")
        .join("0.json");
    let value: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&chunk0_path).unwrap()).unwrap();
    let compact = serde_json::to_string(&value).unwrap();
    fs::write(&chunk0_path, &compact).unwrap();

    save_project(&loaded, &dir).unwrap();
    assert_eq!(fs::read_to_string(&chunk0_path).unwrap(), compact);

    fs::remove_dir_all(&dir).unwrap();
}

/// 引継ぎチャンクに削除済みレイヤーのクリップが混ざっても保存成功し、
/// 開き直しても戻らないこと。ファイルは書き直さず `deleted_clips` で
/// スキップ、再読み込み後の保存で実体も掃除されること
#[test]
fn save_records_deleted_clips_in_manifest_for_preserved_chunks() {
    let dir = test_dir();
    let (project, timeline_id) = sample_project();
    save_project(&project, &dir).unwrap();

    let mut loaded = load_project(&dir).unwrap().project;
    loaded.attach_folder_chunk_stores(&dir);
    let (layer1_id, nested_layer_id, deleted_clip_id) = {
        let timeline = loaded.timeline_ref(timeline_id).unwrap();
        let find = |name: &str| {
            *timeline
                .iter_layers()
                .find(|(_, layer)| layer.name == name)
                .unwrap()
                .0
        };
        let deleted_clip_id = timeline
            .iter_placements()
            .find(|(_, placement)| placement.position == 35_000)
            .map(|(clip_id, _)| clip_id)
            .unwrap();
        (find("Layer 1"), find("Nested"), deleted_clip_id)
    };
    // チャンク 1 に、生き残るレイヤーのクリップも置く（35_000 のクリップと同居）。
    loaded
        .new_clip_in_timeline(
            timeline_id,
            layer1_id,
            40_000,
            120,
            NamespacedID::new("std", "video").unwrap(),
            HashMap::new(),
        )
        .unwrap();

    let timeline = loaded.timeline_mut(timeline_id).unwrap();
    timeline.remove_layer(nested_layer_id).unwrap();
    timeline.unload_chunk(1).unwrap();

    let chunk1_path = dir
        .join("timelines")
        .join(timeline_id.to_string())
        .join("chunks")
        .join("1.json");
    let chunk1_before = fs::read_to_string(&chunk1_path).unwrap();

    // 保存は成功し、チャンク 1 のファイルは書き直されない。代わりに
    // マニフェストへ削除済みクリップが記録される。
    save_project(&loaded, &dir).unwrap();
    assert_eq!(fs::read_to_string(&chunk1_path).unwrap(), chunk1_before);
    let timeline_text = fs::read_to_string(
        dir.join("timelines")
            .join(timeline_id.to_string())
            .join("timeline.json"),
    )
    .unwrap();
    let timeline_json: serde_json::Value = serde_json::from_str(&timeline_text).unwrap();
    let chunks = timeline_json["chunks"].as_array().unwrap();
    let chunk1 = chunks.iter().find(|c| c["index"] == 1).unwrap();
    assert_eq!(
        chunk1["deleted_clips"].as_array().unwrap(),
        &vec![serde_json::json!(deleted_clip_id)]
    );

    // 開き直せて、削除したクリップは戻らない。
    let reloaded = load_project(&dir).unwrap().project;
    let timeline = reloaded.timeline_ref(timeline_id).unwrap();
    let mut positions: Vec<i64> = timeline
        .iter_placements()
        .map(|(_, placement)| placement.position)
        .collect();
    positions.sort_unstable();
    assert_eq!(positions, vec![0, 29_000, 40_000]);

    // 遅延読み込みのまま（チャンク 1 を読まずに）保存しても、
    // deleted_clips の記録は再出力され、ファイルは引き継がれる。
    // フラグだけ消えて削除済みクリップが復活することはない。
    save_project(&reloaded, &dir).unwrap();
    assert_eq!(fs::read_to_string(&chunk1_path).unwrap(), chunk1_before);
    let timeline_json: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(
            dir.join("timelines")
                .join(timeline_id.to_string())
                .join("timeline.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let chunk1 = timeline_json["chunks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["index"] == 1)
        .unwrap();
    assert_eq!(
        chunk1["deleted_clips"].as_array().unwrap(),
        &vec![serde_json::json!(deleted_clip_id)]
    );
    let mut reloaded = load_project(&dir).unwrap().project;
    assert_eq!(
        reloaded
            .timeline_ref(timeline_id)
            .unwrap()
            .iter_placements()
            .count(),
        3
    );

    // 別フォルダへ保存しても、チャンクファイル複製と deleted_clips の
    // 再出力で、削除したクリップは復活しない。
    let other = test_dir();
    save_project(&reloaded, &other).unwrap();
    let copied = load_project(&other).unwrap().project;
    let mut positions: Vec<i64> = copied
        .timeline_ref(timeline_id)
        .unwrap()
        .iter_placements()
        .map(|(_, placement)| placement.position)
        .collect();
    positions.sort_unstable();
    assert_eq!(positions, vec![0, 29_000, 40_000]);
    fs::remove_dir_all(&other).unwrap();

    // チャンクを読み込むと削除済み実体がフィルタされ、次の保存で
    // ファイルが書き直されて実体も記録も掃除される。
    reloaded
        .timeline_mut(timeline_id)
        .unwrap()
        .ensure_chunk_loaded(1)
        .unwrap();
    save_project(&reloaded, &dir).unwrap();
    let chunk1_json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&chunk1_path).unwrap()).unwrap();
    assert_eq!(chunk1_json["clips"].as_array().unwrap().len(), 1);
    let timeline_json: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(
            dir.join("timelines")
                .join(timeline_id.to_string())
                .join("timeline.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let chunk1 = timeline_json["chunks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["index"] == 1)
        .unwrap();
    assert!(chunk1.get("deleted_clips").is_none());

    // 掃除後も開き直せる。
    let reloaded = load_project(&dir).unwrap().project;
    assert_eq!(
        reloaded
            .timeline_ref(timeline_id)
            .unwrap()
            .iter_placements()
            .count(),
        3
    );

    fs::remove_dir_all(&dir).unwrap();
}

/// 読み込み済みで変更のあるチャンクは、保存先にファイルがあっても
/// 書き直され、変更が読み戻しに反映されること。
#[test]
fn save_rewrites_dirty_loaded_chunks() {
    let dir = test_dir();
    let (project, timeline_id) = sample_project();
    save_project(&project, &dir).unwrap();

    let mut loaded = load_project(&dir).unwrap().project;
    loaded.attach_folder_chunk_stores(&dir);
    let timeline = loaded.timeline_mut(timeline_id).unwrap();
    // アンロード→再読み込みで、チャンク 1 は変更なしの読み込み済みになる。
    timeline.unload_chunk(1).unwrap();
    timeline.ensure_chunk_loaded(1).unwrap();
    let clip_id = timeline
        .iter_placements()
        .find(|(_, placement)| placement.position == 35_000)
        .map(|(clip_id, _)| clip_id)
        .unwrap();

    // チャンク 1 のファイルをコンパクト表記に書き換える。保存で
    // 書き直されれば pretty 表記に戻るため、書き直しの有無が見える。
    let chunk1_path = dir
        .join("timelines")
        .join(timeline_id.to_string())
        .join("chunks")
        .join("1.json");
    let value: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&chunk1_path).unwrap()).unwrap();
    let compact = serde_json::to_string(&value).unwrap();
    fs::write(&chunk1_path, &compact).unwrap();

    // クリップを動かしてチャンクを変更ありにする。
    loaded
        .timeline_mut(timeline_id)
        .unwrap()
        .move_clip(clip_id, 36_000)
        .unwrap();

    save_project(&loaded, &dir).unwrap();
    assert_ne!(fs::read_to_string(&chunk1_path).unwrap(), compact);

    // 読み戻すと移動が反映されている。
    let reloaded = load_project(&dir).unwrap().project;
    let timeline = reloaded.timeline_ref(timeline_id).unwrap();
    assert!(
        timeline
            .iter_placements()
            .any(|(_, placement)| placement.position == 36_000),
        "移動したクリップが読み戻しに反映されていない"
    );
    assert_eq!(timeline.iter_placements().count(), 3);

    fs::remove_dir_all(&dir).unwrap();
}

/// 配置だけ常駐し実体は触れたチャンクのみ読み込み。無編集の初回保存で
/// チャンクファイル書き直しなし（clean 開始）
///
/// 判定法: ファイルをコンパクト表記化＋`file_size` 合わせ（書き直されれば
/// pretty に戻る）
#[test]
fn lazy_load_defers_bodies_and_clean_save_preserves_chunk_files() {
    use crate::project::chunk::ChunkState;

    let dir = test_dir();
    let (project, timeline_id) = sample_project();
    save_project(&project, &dir).unwrap();

    let timeline_dir = dir.join("timelines").join(timeline_id.to_string());
    let chunk0_path = timeline_dir.join("chunks").join("0.json");
    let value: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&chunk0_path).unwrap()).unwrap();
    let compact = serde_json::to_string(&value).unwrap();
    fs::write(&chunk0_path, &compact).unwrap();
    let timeline_path = timeline_dir.join("timeline.json");
    let mut timeline_json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&timeline_path).unwrap()).unwrap();
    for chunk in timeline_json["chunks"].as_array_mut().unwrap() {
        if chunk["index"] == 0 {
            chunk["file_size"] = serde_json::json!(compact.len());
        }
    }
    fs::write(
        &timeline_path,
        serde_json::to_string_pretty(&timeline_json).unwrap(),
    )
    .unwrap();

    let mut loaded = load_project(&dir).unwrap().project;
    {
        let timeline = loaded.timeline_ref(timeline_id).unwrap();
        assert_eq!(timeline.chunk_state(0), Some(ChunkState::Unloaded));
        assert_eq!(timeline.chunk_state(1), Some(ChunkState::Unloaded));
        assert_eq!(timeline.iter_placements().count(), 3);
        assert_eq!(timeline.iter_clips().count(), 0);
    }

    // 無編集で保存してもチャンクファイルは書き直されない。
    save_project(&loaded, &dir).unwrap();
    assert_eq!(fs::read_to_string(&chunk0_path).unwrap(), compact);

    // 触れたチャンクだけ実体が読み込まれる。
    let timeline = loaded.timeline_mut(timeline_id).unwrap();
    timeline.ensure_chunk_loaded(1).unwrap();
    assert_eq!(timeline.chunk_state(1), Some(ChunkState::Loaded));
    assert_eq!(timeline.chunk_state(0), Some(ChunkState::Unloaded));
    assert_eq!(timeline.iter_clips().count(), 1);

    // 遅延読み込み後も新規クリップ ID が既存配置と衝突しない。
    let layer_id = *timeline.iter_layers().next().unwrap().0;
    let existing: std::collections::HashSet<_> = timeline
        .iter_placements()
        .map(|(clip_id, _)| clip_id)
        .collect();
    let new_clip_id = loaded
        .new_clip_in_timeline(
            timeline_id,
            layer_id,
            60_000,
            60,
            NamespacedID::new("std", "video").unwrap(),
            HashMap::new(),
        )
        .unwrap();
    assert!(!existing.contains(&new_clip_id));

    fs::remove_dir_all(&dir).unwrap();
}

/// 遅延読み込み用メタデータ（指紋・ファイルサイズ）が無い旧ファイルは
/// 全実体を読むフォールバックで開け、次回保存でメタデータが付いて
/// 遅延読み込みできるようになること。
#[test]
fn load_without_lazy_metadata_falls_back_and_next_save_enables_lazy() {
    use crate::project::chunk::ChunkState;

    let dir = test_dir();
    let (project, timeline_id) = sample_project();
    save_project(&project, &dir).unwrap();

    // 0.2.0 以前のファイル相当に、メタデータを剥がす。
    let timeline_path = dir
        .join("timelines")
        .join(timeline_id.to_string())
        .join("timeline.json");
    let mut timeline_json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&timeline_path).unwrap()).unwrap();
    timeline_json
        .as_object_mut()
        .unwrap()
        .remove("overview_fingerprint");
    for chunk in timeline_json["chunks"].as_array_mut().unwrap() {
        chunk.as_object_mut().unwrap().remove("file_size");
    }
    fs::write(
        &timeline_path,
        serde_json::to_string_pretty(&timeline_json).unwrap(),
    )
    .unwrap();

    let loaded = load_project(&dir).unwrap().project;
    let timeline = loaded.timeline_ref(timeline_id).unwrap();
    assert_eq!(timeline.chunk_state(0), Some(ChunkState::Loaded));
    assert_eq!(timeline.iter_clips().count(), 3);

    // 保存するとメタデータが付き、次回は遅延読み込みになる。
    save_project(&loaded, &dir).unwrap();
    let reloaded = load_project(&dir).unwrap().project;
    let timeline = reloaded.timeline_ref(timeline_id).unwrap();
    assert_eq!(timeline.chunk_state(0), Some(ChunkState::Unloaded));
    assert_eq!(timeline.iter_placements().count(), 3);
    assert_eq!(timeline.iter_clips().count(), 0);

    fs::remove_dir_all(&dir).unwrap();
}

/// チャンクファイルがマニフェストと違うサイズ（保存途中クラッシュや
/// 外部編集で世代がずれた状態）なら、遅延読み込みせず全実体を
/// 読んで開けること。
#[test]
fn chunk_size_mismatch_falls_back_to_reading_bodies() {
    use crate::project::chunk::ChunkState;

    let dir = test_dir();
    let (project, timeline_id) = sample_project();
    save_project(&project, &dir).unwrap();

    // チャンクファイルの表記だけ変えてサイズをずらす（内容は同じ）。
    let chunk0_path = dir
        .join("timelines")
        .join(timeline_id.to_string())
        .join("chunks")
        .join("0.json");
    let value: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&chunk0_path).unwrap()).unwrap();
    fs::write(&chunk0_path, serde_json::to_string(&value).unwrap()).unwrap();

    let loaded = load_project(&dir).unwrap().project;
    let timeline = loaded.timeline_ref(timeline_id).unwrap();
    assert_eq!(timeline.chunk_state(0), Some(ChunkState::Loaded));
    assert_eq!(timeline.iter_clips().count(), 3);

    fs::remove_dir_all(&dir).unwrap();
}

/// チャンク幅はタイムラインごとに保持され、保存・読み込みでも
/// その幅で分割されること。
#[test]
fn chunk_width_is_per_timeline_and_survives_save_load() {
    use crate::project::TimelineConfig;
    use crate::project::chunk::ChunkState;

    let dir = test_dir();
    let mut project = Project::new();
    let narrow_id = project.insert_timeline(
        TimelineConfig::new(60.0, Resolution::new(1920, 1080)).with_chunk_ticks(1_000),
    );
    let wide_id = project.insert_timeline(TimelineConfig::default());
    for timeline_id in [narrow_id, wide_id] {
        let layer_id = *project
            .timeline_ref(timeline_id)
            .unwrap()
            .iter_layers()
            .next()
            .unwrap()
            .0;
        project
            .new_clip_in_timeline(
                timeline_id,
                layer_id,
                1_500,
                100,
                NamespacedID::new("std", "video").unwrap(),
                HashMap::new(),
            )
            .unwrap();
    }

    save_project(&project, &dir).unwrap();
    let loaded = load_project(&dir).unwrap().project;

    let narrow = loaded.timeline_ref(narrow_id).unwrap();
    assert_eq!(narrow.chunk_ticks(), 1_000);
    assert_eq!(narrow.chunk_of(1_500), 1);
    assert_eq!(narrow.chunk_state(1), Some(ChunkState::Unloaded));
    assert_eq!(narrow.iter_placements().count(), 1);

    let wide = loaded.timeline_ref(wide_id).unwrap();
    assert_eq!(wide.chunk_ticks(), 30_000);
    assert_eq!(wide.chunk_of(1_500), 0);
    assert_eq!(wide.chunk_state(0), Some(ChunkState::Unloaded));
    assert_eq!(wide.iter_placements().count(), 1);

    fs::remove_dir_all(&dir).unwrap();
}
