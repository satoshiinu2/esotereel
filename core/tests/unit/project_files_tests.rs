use esotereel_lib::project::TimelineConfig;
use std::collections::{BTreeMap, HashMap};

use esotereel_lib::{
    plugin::{
        NamespacedID,
        property::{PropertyKey, value::FieldValue},
    },
    project::{Project, Resolution, clip::ClipBindingValue, ids::IdGenerator},
};

/// アセット in_use の近似: 未読みチャンクがある間は全アセットが
/// 使用中扱いになり、全チャンク読み込み後は正確な値になること。
#[test]
fn asset_in_use_is_conservative_while_chunks_are_unloaded() {
    use esotereel_lib::project::save::{load_project, save_project};

    // 使用中判定はプロパティ値の型走査なので、プラグイン定義は要らない。

    let mut project = Project::new();
    let timeline_id = project.insert_timeline(TimelineConfig::new(60.0, Resolution::new(1920, 1080)));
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
    let media_key = PropertyKey::new(NamespacedID::new("std", "video_source").unwrap(), "media").unwrap();
    let extra_key =
        PropertyKey::new(NamespacedID::new("std", "video_source").unwrap(), "extra").unwrap();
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
