use super::*;
use esotereel_lib::project::Resolution;

use std::collections::BTreeMap;

use esotereel_lib::{
    plugin::{
        NamespacedID, PluginLoader,
        property::{PropertyKey, value::FieldValue},
    },
    project::{clip::ClipBindingValue, ids::IdGenerator},
};

#[test]
fn convert_legacy_media_sources_rewrites_string_sources_via_schema_types() {
    // 旧形式プロジェクトを開くときの変換ドライバの契約:
    // クリップ種別スキーマの asset-ref 型宣言から source のパスを解決し、文字列 source を
    // 登録したうえで AssetRef 値へ変換する。変換は冪等。
    let mut loader = PluginLoader::new();
    loader
        .load_additional_plugin(std::path::Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../plugins/std"
        )))
        .unwrap();

    let kind_id = NamespacedID::new("std", "video").unwrap();
    let media_key = PropertyKey::new(NamespacedID::new("std", "media").unwrap(), "media").unwrap();
    let properties = HashMap::from([(
        media_key,
        ClipBindingValue::Static(FieldValue::Map(BTreeMap::from([(
            "source".to_string(),
            FieldValue::String("/tmp/legacy-driver.mp4".to_string()),
        )]))),
    )]);

    let mut project = Project::new();
    let timeline_id = project.insert_timeline(60.0, Resolution::new(1920, 1080));
    let layer_id = *project
        .timeline_ref(timeline_id)
        .unwrap()
        .iter_layers()
        .next()
        .unwrap()
        .0;
    let mut ids = IdGenerator::default();
    let clip_id = project
        .timeline_mut(timeline_id)
        .unwrap()
        .new_clip_in(layer_id, &mut ids, 0, 50, kind_id, properties)
        .unwrap();

    assert_eq!(convert_legacy_media_sources(&mut project, &loader), 1);

    let clip = project
        .timeline_ref(timeline_id)
        .unwrap()
        .get_clip(clip_id)
        .unwrap();
    let source_path = PropertyPath::parse("std:media#media/source").unwrap();
    let FieldValue::AssetRef(asset_ref) = clip.get_property_path(&source_path).unwrap() else {
        panic!("legacy string source must be converted to an asset reference value");
    };
    assert_eq!(
        project.assets().resolve(*asset_ref).unwrap(),
        std::path::Path::new("/tmp/legacy-driver.mp4")
    );

    // 冪等: 変換済みのプロジェクトでは変換対象が無い。
    assert_eq!(convert_legacy_media_sources(&mut project, &loader), 0);
}

/// 遅延読み込みで未読みだったチャンクの旧形式 source が、そのチャンクを
/// 読み込んだ時点で変換されること（開く時点では変換されない）。
#[test]
fn legacy_sources_convert_when_chunk_loads_lazily() {
    use esotereel_lib::project::save::{load_project, save_project};
    use std::sync::{Arc, RwLock};

    let mut loader = PluginLoader::new();
    loader
        .load_additional_plugin(std::path::Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../plugins/std"
        )))
        .unwrap();

    let kind_id = NamespacedID::new("std", "video").unwrap();
    let media_key = PropertyKey::new(NamespacedID::new("std", "media").unwrap(), "media").unwrap();
    let properties = HashMap::from([(
        media_key,
        ClipBindingValue::Static(FieldValue::Map(BTreeMap::from([(
            "source".to_string(),
            FieldValue::String("/tmp/legacy-lazy.mp4".to_string()),
        )]))),
    )]);

    let mut project = Project::new();
    let timeline_id = project.insert_timeline(60.0, Resolution::new(1920, 1080));
    let layer_id = *project
        .timeline_ref(timeline_id)
        .unwrap()
        .iter_layers()
        .next()
        .unwrap()
        .0;
    let mut ids = IdGenerator::default();
    let clip_id = project
        .timeline_mut(timeline_id)
        .unwrap()
        .new_clip_in(layer_id, &mut ids, 0, 50, kind_id, properties)
        .unwrap();

    let dir = std::env::temp_dir().join(format!(
        "esotereel-legacy-lazy-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    save_project(&project, &dir).unwrap();

    // 遅延読み込み直後は実体が無く、変換も登録もされていない。
    let mut loaded = load_project(&dir).unwrap().project;
    assert_eq!(
        loaded
            .timeline_ref(timeline_id)
            .unwrap()
            .iter_clips()
            .count(),
        0
    );
    assert_eq!(loaded.assets().iter().count(), 0);

    let hook = legacy_conversion_hook(Arc::new(RwLock::new(loader)), &loaded);
    loaded.set_chunk_body_load_hook(Some(hook));
    loaded
        .timeline_mut(timeline_id)
        .unwrap()
        .ensure_clip_loaded(clip_id)
        .unwrap();

    let clip = loaded
        .timeline_ref(timeline_id)
        .unwrap()
        .get_clip(clip_id)
        .unwrap();
    let source_path = PropertyPath::parse("std:media#media/source").unwrap();
    let FieldValue::AssetRef(asset_ref) = clip.get_property_path(&source_path).unwrap() else {
        panic!("legacy string source must be converted when the chunk loads");
    };
    assert_eq!(
        loaded.assets().resolve(*asset_ref).unwrap(),
        std::path::Path::new("/tmp/legacy-lazy.mp4")
    );

    std::fs::remove_dir_all(&dir).unwrap();
}

/// アセット in_use の近似: 未読みチャンクがある間は全アセットが
/// 使用中扱いになり、全チャンク読み込み後は正確な値になること。
#[test]
fn asset_in_use_is_conservative_while_chunks_are_unloaded() {
    use esotereel_lib::project::save::{load_project, save_project};

    // 使用中判定はプロパティ値の型走査なので、プラグイン定義は要らない。

    let mut project = Project::new();
    let timeline_id = project.insert_timeline(60.0, Resolution::new(1920, 1080));
    let layer_id = *project
        .timeline_ref(timeline_id)
        .unwrap()
        .iter_layers()
        .next()
        .unwrap()
        .0;
    let used_id = project
        .register_asset(std::path::Path::new("/tmp/in-use-used.mp4"))
        .unwrap();
    let unused_id = project
        .register_asset(std::path::Path::new("/tmp/in-use-unused.mp4"))
        .unwrap();
    // media source ではない場所（map / array の中）に埋まった参照も
    // 型走査で拾われること。
    let nested_id = project
        .register_asset(std::path::Path::new("/tmp/in-use-nested.mp4"))
        .unwrap();
    let media_key = PropertyKey::new(NamespacedID::new("std", "media").unwrap(), "media").unwrap();
    let extra_key =
        PropertyKey::new(NamespacedID::new("std", "media").unwrap(), "extra").unwrap();
    let properties = HashMap::from([
        (
            media_key,
            ClipBindingValue::Static(FieldValue::Map(BTreeMap::from([(
                "source".to_string(),
                FieldValue::AssetRef(used_id),
            )]))),
        ),
        (
            extra_key,
            ClipBindingValue::Static(FieldValue::Array(vec![FieldValue::Map(
                BTreeMap::from([("font".to_string(), FieldValue::AssetRef(nested_id))]),
            )])),
        ),
    ]);
    let mut ids = IdGenerator::default();
    project
        .timeline_mut(timeline_id)
        .unwrap()
        .new_clip_in(
            layer_id,
            &mut ids,
            0,
            50,
            NamespacedID::new("std", "video").unwrap(),
            properties,
        )
        .unwrap();

    let dir = std::env::temp_dir().join(format!(
        "esotereel-in-use-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    save_project(&project, &dir).unwrap();

    let mut loaded = load_project(&dir).unwrap().project;
    let in_use_of = |project: &Project, id| {
        project.asset_entries_with_in_use()
            .into_iter()
            .find(|(entry, _)| entry.id == id)
            .map(|(_, in_use)| in_use)
            .unwrap()
    };
    // 未読みチャンクがある間は、未使用アセットも使用中扱い。
    assert!(in_use_of(&loaded, used_id));
    assert!(in_use_of(&loaded, unused_id));

    loaded.ensure_all_chunks_loaded().unwrap();
    assert!(in_use_of(&loaded, used_id));
    assert!(in_use_of(&loaded, nested_id));
    assert!(!in_use_of(&loaded, unused_id));

    std::fs::remove_dir_all(&dir).unwrap();
}
