use super::*;

fn facts(mime: Option<&str>, extension: Option<&str>, tags: &[MediaTag]) -> AssetFacts {
    AssetFacts {
        mime: mime.map(str::to_string),
        extension: extension.map(str::to_string),
        tags: tags.iter().copied().collect(),
    }
}

fn kind(accepts: &[&str]) -> ClipKind {
    ClipKind {
        render_script: String::new(),
        tags: Default::default(),
        accepts: accepts
            .iter()
            .map(|source| AcceptExpr::parse(source).unwrap())
            .collect(),
        components: Vec::new(),
    }
}

fn std_kinds() -> Vec<(NamespacedID, ClipKind)> {
    vec![
        (
            NamespacedID::new("std", "video").unwrap(),
            kind(&["video/*", "#animated", "#has-video-stream"]),
        ),
        (
            NamespacedID::new("std", "image").unwrap(),
            kind(&["image/*", ".png", ".jpg"]),
        ),
        (
            NamespacedID::new("std", "audio").unwrap(),
            kind(&["audio/*", "#has-audio-stream AND (NOT #has-video-stream)"]),
        ),
    ]
}

fn select(facts: &AssetFacts, overrides: &[(String, String)]) -> anyhow::Result<KindSelection> {
    let kinds = std_kinds();
    select_clip_kind(kinds.iter().map(|(id, kind)| (id, kind)), facts, overrides)
}

#[test]
fn animated_gif_goes_to_video_by_tag_over_wildcard() {
    let selection = select(
        &facts(
            Some("image/gif"),
            Some("gif"),
            &[MediaTag::Animated, MediaTag::HasVideoStream],
        ),
        &[],
    )
    .unwrap();
    assert_eq!(selection.kind_id.full(), "std:video");
    assert!(selection.reason.contains("#animated"));
}

#[test]
fn still_png_goes_to_image() {
    // 静止画には #has-video-stream が付かない（probe 側の契約）。
    let selection = select(&facts(Some("image/png"), Some("png"), &[]), &[]).unwrap();
    assert_eq!(selection.kind_id.full(), "std:image");
}

#[test]
fn audio_only_mp4_goes_to_audio_by_not_expression() {
    let selection = select(
        &facts(Some("video/mp4"), Some("mp4"), &[MediaTag::HasAudioStream]),
        &[],
    )
    .unwrap();
    // video/*（ワイルドカード）対 #has-audio-stream（タグ）で audio が勝つ。
    assert_eq!(selection.kind_id.full(), "std:audio");
}

#[test]
fn mp4_with_video_and_audio_goes_to_video() {
    let selection = select(
        &facts(
            Some("video/mp4"),
            Some("mp4"),
            &[MediaTag::HasVideoStream, MediaTag::HasAudioStream],
        ),
        &[],
    )
    .unwrap();
    assert_eq!(selection.kind_id.full(), "std:video");
}

#[test]
fn exact_mime_beats_tag() {
    let kinds = vec![
        (
            NamespacedID::new("std", "image").unwrap(),
            kind(&["image/gif"]),
        ),
        (
            NamespacedID::new("std", "video").unwrap(),
            kind(&["#animated"]),
        ),
    ];
    let selection = select_clip_kind(
        kinds.iter().map(|(id, kind)| (id, kind)),
        &facts(Some("image/gif"), Some("gif"), &[MediaTag::Animated]),
        &[],
    )
    .unwrap();
    assert_eq!(selection.kind_id.full(), "std:image");
}

#[test]
fn tie_is_an_error_not_dictionary_order() {
    let kinds = vec![
        (NamespacedID::new("aaa", "one").unwrap(), kind(&["image/*"])),
        (NamespacedID::new("zzz", "two").unwrap(), kind(&["image/*"])),
    ];
    let error = select_clip_kind(
        kinds.iter().map(|(id, kind)| (id, kind)),
        &facts(Some("image/png"), Some("png"), &[]),
        &[],
    )
    .unwrap_err();
    assert!(error.to_string().contains("tie"), "{error}");
}

#[test]
fn no_match_is_an_error() {
    let error = select(&facts(Some("application/pdf"), Some("pdf"), &[]), &[]).unwrap_err();
    assert!(
        error.to_string().contains("no clip kind accepts"),
        "{error}"
    );
}

#[test]
fn user_override_wins_before_scoring() {
    let overrides = vec![(
        "image/gif AND #animated".to_string(),
        "std:image".to_string(),
    )];
    let selection = select(
        &facts(
            Some("image/gif"),
            Some("gif"),
            &[MediaTag::Animated, MediaTag::HasVideoStream],
        ),
        &overrides,
    )
    .unwrap();
    assert_eq!(selection.kind_id.full(), "std:image");
    assert!(selection.reason.contains("user override"));
}

#[test]
fn override_to_unknown_kind_is_an_error() {
    let overrides = vec![(".png".to_string(), "std:nope".to_string())];
    let error = select(&facts(Some("image/png"), Some("png"), &[]), &overrides).unwrap_err();
    assert!(error.to_string().contains("unknown clip kind"), "{error}");
}

#[test]
fn unknown_tag_is_a_parse_error() {
    let error = AcceptExpr::parse("#animted").unwrap_err();
    assert!(error.to_string().contains("unknown tag"), "{error}");
}

#[test]
fn expression_grammar_and_or_not_parens() {
    let expr = AcceptExpr::parse("NOT #animated AND (image/* OR .bmp)").unwrap();
    assert!(
        expr.evaluate(&facts(Some("image/png"), Some("png"), &[]))
            .is_some()
    );
    assert!(
        expr.evaluate(&facts(
            Some("image/gif"),
            Some("gif"),
            &[MediaTag::Animated]
        ))
        .is_none()
    );
    assert!(AcceptExpr::parse("image/* AND").is_err());
    assert!(AcceptExpr::parse("(image/*").is_err());
    assert!(AcceptExpr::parse("png").is_err());
    assert!(AcceptExpr::parse("").is_err());
}
