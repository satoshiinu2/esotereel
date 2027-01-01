use super::*;

use esotereel_lib::plugin::property::value::FieldValue;
use esotereel_lib::project::{Resolution, clip::ClipBindingValue};
use esotereel_lib::project::TimelineConfig;

fn hex_bytes(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&hex[index..index + 2], 16).unwrap())
        .collect()
}

/// 4x4 の静止 PNG です。
const STILL_PNG_HEX: &str = "89504e470d0a1a0a0000000d4948445200000004000000040802000000269309290000001049444154789c63fccf80004c0c44710033d101073a843eb80000000049454e44ae426082";
/// 4x4・2フレームのアニメ GIF です。
const ANIMATED_GIF_HEX: &str = "47494638396104000400810000ff000000000000000000000021ff0b4e45545343415045322e30030100000021f904000a0000002c00000000040004000008090001081c48b02080800021f904010a0001002c00000000040004008100ff0000000000000000000008090001081c48b0208080003b";

fn std_loader() -> Arc<RwLock<PluginLoader>> {
    let mut loader = PluginLoader::new();
    loader
        .load_additional_plugin(Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../plugins/std"
        )))
        .unwrap();
    Arc::new(RwLock::new(loader))
}

fn add_asset_clip(name: &str, bytes: &[u8]) -> anyhow::Result<(Project, TimelineId)> {
    let path = std::env::temp_dir().join(format!(
        "esotereel-add-clip-test-{}-{name}",
        std::process::id()
    ));
    std::fs::write(&path, bytes).unwrap();

    let mut project = Project::new();
    let timeline_id = project.insert_timeline(TimelineConfig::new(60.0, Resolution::new(1920, 1080)));
    let layer_id = *project
        .timeline_ref(timeline_id)
        .unwrap()
        .iter_layers()
        .next()
        .unwrap()
        .0;
    let add_clip = AddClipFromAsset {
        timeline_id,
        layer_id,
        position: 0,
        duration: 50,
        kind_id: None,
        fit_to_screen: false,
        kind_overrides: Vec::new(),
        kind_order: Vec::new(),
    };
    let result = add_clip_from_asset(
        &mut project,
        &std_loader(),
        esotereel_lib::project::ids::AssetRef::new_v4(),
        &add_clip,
        path.to_str().unwrap(),
    );
    std::fs::remove_file(&path).unwrap();
    result.map(|()| (project, timeline_id))
}

#[test]
fn dropped_png_becomes_image_clip_with_default_duration() {
    let (project, timeline_id) = add_asset_clip("still.png", &hex_bytes(STILL_PNG_HEX)).unwrap();
    let timeline = project.timeline_ref(timeline_id).unwrap();
    let (_, clip) = timeline.iter_clips().next().unwrap();
    assert_eq!(clip.kind_id.full(), "std:image");
    // 静止画は既定長 10 秒（60tps で 600 tick）。
    assert_eq!(clip.duration, 600);
    // image コンポーネントは source_offset を持たない。
    let media_key = esotereel_lib::plugin::property::PropertyKey::parse("std:image_source#media").unwrap();
    let Some(ClipBindingValue::Static(FieldValue::Map(media))) = clip.properties.get(&media_key)
    else {
        panic!("image clip must have std:image_source#media properties");
    };
    assert!(matches!(media.get("source"), Some(FieldValue::AssetRef(_))));
    assert!(!media.contains_key("source_offset"));
}

#[test]
fn dropped_animated_gif_becomes_video_clip() {
    let (project, timeline_id) = add_asset_clip("anim.gif", &hex_bytes(ANIMATED_GIF_HEX)).unwrap();
    let timeline = project.timeline_ref(timeline_id).unwrap();
    let (_, clip) = timeline.iter_clips().next().unwrap();
    assert_eq!(clip.kind_id.full(), "std:video");
}

#[test]
fn dropped_unknown_file_requires_kind_selection_not_a_fallback_kind() {
    // 判別に当たらなければ失敗ではなく、プロンプト分類の例外で
    // 候補（登録済み全 kind）と再送文脈を返す。黙って別の kind にはしない。
    let error = add_asset_clip("doc.pdf", b"%PDF-1.4 not a real pdf").unwrap_err();
    let selection = error
        .downcast_ref::<EsotereelError>()
        .expect("selection exception must keep its type");
    assert_eq!(
        selection.handling(),
        esotereel_lib::util::result::ErrorHandling::Prompt
    );
    let EsotereelError::ClipKindSelectionRequired {
        add_clip,
        candidates,
        ..
    } = selection
    else {
        panic!("expected ClipKindSelectionRequired, got {selection:?}");
    };
    assert_eq!(add_clip.position, 0);
    let candidate_ids: Vec<&str> = candidates.iter().map(|id| id.full()).collect();
    assert!(candidate_ids.contains(&"std:video"), "{candidate_ids:?}");
    assert!(candidate_ids.contains(&"std:image"), "{candidate_ids:?}");
}
