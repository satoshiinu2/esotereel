use super::*;

use crate::plugin::{ComponentCapability, parse_component_definitions};

const KIND: &str = r#"
[[kinds]]
id = "video"
render_script = "render"
tags = ["media"]
components = ["video_source", "other:transform"]
"#;

#[test]
fn parse_clip_kinds_from_toml() {
    let kinds = ClipKind::parse_toml(KIND, "std").unwrap();
    assert_eq!(kinds.len(), 1);

    let (id, video) = &kinds[0];
    assert_eq!(id.full(), "std:video");
    assert_eq!(video.render_script, "render");
    // asset_candidate 省略時はルール無し（明示指定・ユーザー選択でのみ使える）。
    assert!(video.asset_candidate.is_empty());
    assert!(video.tags.contains("media"));
    // ローカル ID は自プラグインの名前空間で、`plugin:local` 形式はそのまま解決される。
    assert_eq!(
        video.components,
        vec![
            NamespacedID::new("std", "video_source").unwrap(),
            NamespacedID::new("other", "transform").unwrap(),
        ]
    );
}

#[test]
fn parse_clip_kinds_reads_asset_candidate_rules() {
    let text = format!(
        "{KIND}[[kinds.asset_candidate]]\nwhen = [\"video/*\", \"#has-video-stream\"]\nweight = 1\n\n[[kinds.asset_candidate]]\nwhen = [\"#animated\"]\nweight = 2\n"
    );
    let kinds = ClipKind::parse_toml(&text, "std").unwrap();
    let rules = &kinds[0].1.asset_candidate;
    assert_eq!(rules.len(), 2);
    assert_eq!(rules[0].weight, 1);
    assert_eq!(rules[0].when.len(), 2);
    assert_eq!(rules[1].weight, 2);
}

#[test]
fn parse_clip_kinds_asset_candidate_weight_defaults_to_zero() {
    let text = format!("{KIND}[[kinds.asset_candidate]]\nwhen = [\"image/*\"]\n");
    let kinds = ClipKind::parse_toml(&text, "std").unwrap();
    assert_eq!(kinds[0].1.asset_candidate[0].weight, 0);
}

#[test]
fn parse_clip_kinds_rejects_legacy_accepts_and_score() {
    // 旧形式（accepts / score 直書き）は互換を残さず、未知フィールド
    // として読み込みエラーにする（黙って判別が消えるのを防ぐ）。
    let legacy = format!("{KIND}accepts = [\"video/*\"]\nscore = 1\n");
    assert!(ClipKind::parse_toml(&legacy, "std").is_err());
}

#[test]
fn parse_clip_kinds_rejects_duplicate_ids() {
    let duplicate = format!("{KIND}\n{KIND}");
    assert!(ClipKind::parse_toml(&duplicate, "std").is_err());
}

#[test]
fn parse_component_definitions_from_component_toml() {
    let text = r#"
[[components]]
id = "video"
name = "Video"
capabilities = ["frame-provider", "prefetchable"]
editor = "video"
script = "video.rhai"
properties = [
  { key = "source", label = "Source", kind = { type = "string" } },
]
"#;
    let map = parse_component_definitions(text, "std").unwrap();
    assert_eq!(map.len(), 1);

    let video = map
        .get(&NamespacedID::new("std", "video").unwrap())
        .unwrap();
    assert!(
        video
            .capabilities
            .contains(&ComponentCapability::FrameProvider)
    );
    assert_eq!(video.properties.len(), 1);
    assert_eq!(video.properties[0].key.address(), "std:video#source");
}

#[test]
fn parse_component_definitions_rejects_duplicate_ids() {
    let text = r#"
[[components]]
id = "dup"
name = "Dup"
[[components]]
id = "dup"
name = "Dup again"
"#;
    assert!(parse_component_definitions(text, "std").is_err());
}
