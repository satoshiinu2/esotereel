use std::collections::BTreeMap;
use std::path::Path;

use uuid::Uuid;

use super::*;
use crate::{
    plugin::{NamespacedID, property::value::FieldValue},
    project::{
        Project, Timeline,
        ids::{AssetRef, IdGenerator},
    },
    render::RenderSnapshot,
};

fn snapshot_with_asset_ref(project: &Project, asset_ref: AssetRef) -> RenderSnapshot {
    let kind = NamespacedID::new("std", "video").unwrap();
    let media_key = PropertyKey::new(NamespacedID::new("std", "video_source").unwrap(), "media").unwrap();
    let mut media = BTreeMap::new();
    media.insert("source".to_string(), FieldValue::AssetRef(asset_ref));
    let properties = HashMap::from([(media_key, ClipBindingValue::Static(FieldValue::Map(media)))]);

    let mut ids = IdGenerator::default();
    let mut timeline = Timeline::new_empty(1, 60.0);
    let layer = timeline
        .insert_layer(&mut ids, "Video".into(), None, None)
        .unwrap();
    timeline
        .new_clip_in(layer, &mut ids, 0, 60, kind, properties)
        .unwrap();

    RenderSnapshot::capture(project, &timeline, 0)
}

#[test]
fn snapshot_resolves_asset_ref_through_registry() {
    let mut project = Project::new();
    let id = project.register_asset(Path::new("/tmp/video.mp4")).unwrap();
    let snapshot = snapshot_with_asset_ref(&project, id);

    // アセット参照 → スナップショット抽出時にレジストリ経由で実パスに解決
    assert_eq!(snapshot.resolve_asset(id), Some("/tmp/video.mp4"));
}

#[test]
fn snapshot_skips_unregistered_asset_ref() {
    let project = Project::new();
    let unknown = Uuid::new_v4();
    let snapshot = snapshot_with_asset_ref(&project, unknown);
    // 未登録のアセット参照は None を返し、存在しないパスを初期化しない
    assert_eq!(snapshot.resolve_asset(unknown), None);
}
