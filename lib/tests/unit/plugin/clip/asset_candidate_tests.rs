use super::*;

fn facts(mime: Option<&str>, extension: Option<&str>, tags: &[MediaTag]) -> AssetFacts {
    AssetFacts {
        mime: mime.map(str::to_string),
        extension: extension.map(str::to_string),
        tags: tags.iter().copied().collect(),
    }
}

fn kind(when: &[&str]) -> ClipKind {
    kind_weighted(when, 0)
}

fn kind_weighted(when: &[&str], weight: i64) -> ClipKind {
    kind_rules(&[(when, weight)])
}

fn kind_rules(rules: &[(&[&str], i64)]) -> ClipKind {
    ClipKind {
        render_script: String::new(),
        tags: Default::default(),
        asset_candidate: rules
            .iter()
            .map(|(when, weight)| AssetCandidateRule {
                when: when
                    .iter()
                    .map(|source| AssetCandidateExpr::parse(source).unwrap())
                    .collect(),
                weight: *weight,
            })
            .collect(),
        components: Vec::new(),
    }
}

/// std manifest と同じ宣言（video は weight 1 / 2 の2ルール）に、
/// 音声 kind の例を足したもの。
fn std_kinds() -> Vec<(NamespacedID, ClipKind)> {
    vec![
        (
            NamespacedID::new("std", "video").unwrap(),
            kind_rules(&[(&["video/*", "#has-video-stream"], 1), (&["#animated"], 2)]),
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

fn select(
    facts: &AssetFacts,
    overrides: &[(String, String)],
) -> anyhow::Result<Option<KindSelection>> {
    select_ordered(facts, overrides, &[])
}

fn select_ordered(
    facts: &AssetFacts,
    overrides: &[(String, String)],
    kind_order: &[&str],
) -> anyhow::Result<Option<KindSelection>> {
    let kinds = std_kinds();
    let kind_order: Vec<String> = kind_order.iter().map(|id| id.to_string()).collect();
    select_clip_kind(
        kinds.iter().map(|(id, kind)| (id, kind)),
        facts,
        overrides,
        &kind_order,
    )
}

#[test]
fn animated_gif_goes_to_video_by_declared_weight() {
    let selection = select(
        &facts(
            Some("image/gif"),
            Some("gif"),
            &[MediaTag::Animated, MediaTag::HasVideoStream],
        ),
        &[],
    )
    .unwrap()
    .unwrap();
    assert_eq!(selection.kind_id.full(), "std:video");
    assert!(selection.reason.contains("#animated"));
}

#[test]
fn still_png_goes_to_image() {
    // 静止画には #has-video-stream が付かない（probe 側の契約）。
    let selection = select(&facts(Some("image/png"), Some("png"), &[]), &[])
        .unwrap()
        .unwrap();
    assert_eq!(selection.kind_id.full(), "std:image");
}

#[test]
fn audio_only_mp4_follows_weight_then_kind_order() {
    let facts = facts(Some("video/mp4"), Some("mp4"), &[MediaTag::HasAudioStream]);
    // video/* と音声式の両方が真。原子の種類では比べず、宣言 weight
    // （video = 1、audio = 0）で video が勝つ。
    let selection = select(&facts, &[]).unwrap().unwrap();
    assert_eq!(selection.kind_id.full(), "std:video");
    // weight が同点なら kind_order の並びで決まる（ここでは audio を前に
    // 置いても weight 差が先に効くため video のまま）。
    let selection = select_ordered(&facts, &[], &["std:audio", "std:video"])
        .unwrap()
        .unwrap();
    assert_eq!(selection.kind_id.full(), "std:video");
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
    .unwrap()
    .unwrap();
    assert_eq!(selection.kind_id.full(), "std:video");
}

#[test]
fn declared_weight_wins_regardless_of_atom_kind() {
    // mime 完全一致（image/gif）対タグ（#animated）でも、原子の具体度では
    // 比べず宣言 weight だけで決まる。
    let facts = facts(Some("image/gif"), Some("gif"), &[MediaTag::Animated]);
    let kinds = vec![
        (
            NamespacedID::new("std", "image").unwrap(),
            kind(&["image/gif"]),
        ),
        (
            NamespacedID::new("std", "video").unwrap(),
            kind_weighted(&["#animated"], 1),
        ),
    ];
    let selection = select_clip_kind(kinds.iter().map(|(id, kind)| (id, kind)), &facts, &[], &[])
        .unwrap()
        .unwrap();
    assert_eq!(selection.kind_id.full(), "std:video");

    let kinds = vec![
        (
            NamespacedID::new("std", "image").unwrap(),
            kind_weighted(&["image/gif"], 1),
        ),
        (
            NamespacedID::new("std", "video").unwrap(),
            kind(&["#animated"]),
        ),
    ];
    let selection = select_clip_kind(kinds.iter().map(|(id, kind)| (id, kind)), &facts, &[], &[])
        .unwrap()
        .unwrap();
    assert_eq!(selection.kind_id.full(), "std:image");
}

#[test]
fn tie_falls_back_to_kind_order_then_registration_order() {
    let kinds = vec![
        (NamespacedID::new("aaa", "one").unwrap(), kind(&["image/*"])),
        (NamespacedID::new("zzz", "two").unwrap(), kind(&["image/*"])),
    ];
    let facts = facts(Some("image/png"), Some("png"), &[]);
    // 設定が無ければ登録順（先に登録された方）。
    let selection = select_clip_kind(kinds.iter().map(|(id, kind)| (id, kind)), &facts, &[], &[])
        .unwrap()
        .unwrap();
    assert_eq!(selection.kind_id.full(), "aaa:one");
    // kind_order に書いた方が優先される。設定に無い kind は後ろ。
    let selection = select_clip_kind(
        kinds.iter().map(|(id, kind)| (id, kind)),
        &facts,
        &[],
        &["zzz:two".to_string()],
    )
    .unwrap()
    .unwrap();
    assert_eq!(selection.kind_id.full(), "zzz:two");
}

#[test]
fn multiple_overrides_follow_kind_order_then_override_order() {
    let facts = facts(Some("image/png"), Some("png"), &[]);
    let overrides = vec![
        (".png".to_string(), "std:image".to_string()),
        ("image/*".to_string(), "std:video".to_string()),
    ];
    // kind_order が無ければ上書き列の順。
    let selection = select(&facts, &overrides).unwrap().unwrap();
    assert_eq!(selection.kind_id.full(), "std:image");
    // kind_order に書いた kind の上書きが優先される。
    let selection = select_ordered(&facts, &overrides, &["std:video"])
        .unwrap()
        .unwrap();
    assert_eq!(selection.kind_id.full(), "std:video");
}

#[test]
fn no_match_returns_none_for_user_selection() {
    // 当たらなければエラーではなく None。呼び出し側がプロンプトで
    // kind を選ばせる（判別はデフォルト補助であって強制ではない）。
    let selection = select(&facts(Some("application/pdf"), Some("pdf"), &[]), &[]).unwrap();
    assert!(selection.is_none());
}

#[test]
fn kind_without_asset_candidate_is_not_auto_selected_but_override_can_pick_it() {
    // asset_candidate 無しの kind は自動判別の候補に出ないが、存在自体は
    // 普通にでき、上書き（明示指定に相当）では選べる。
    let kinds = vec![
        (
            NamespacedID::new("std", "image").unwrap(),
            kind(&["image/*"]),
        ),
        (NamespacedID::new("std", "text").unwrap(), kind_rules(&[])),
    ];
    let facts = facts(Some("image/png"), Some("png"), &[]);
    let selection = select_clip_kind(kinds.iter().map(|(id, kind)| (id, kind)), &facts, &[], &[])
        .unwrap()
        .unwrap();
    assert_eq!(selection.kind_id.full(), "std:image");

    let overrides = vec![("image/*".to_string(), "std:text".to_string())];
    let selection = select_clip_kind(
        kinds.iter().map(|(id, kind)| (id, kind)),
        &facts,
        &overrides,
        &[],
    )
    .unwrap()
    .unwrap();
    assert_eq!(selection.kind_id.full(), "std:text");
}

#[test]
fn multiple_rules_use_the_max_matched_weight() {
    // kind ごとに当たったルールの weight 最大値で比べる。
    // アニメ GIF では video の #animated ルール（weight 2）が効き、
    // 静止 GIF ではそのルールが当たらないので image（weight 0）と
    // video の image/* ルール（weight 0）の同点になり登録順で決まる。
    let kinds = vec![
        (
            NamespacedID::new("std", "video").unwrap(),
            kind_rules(&[(&["image/*"], 0), (&["#animated"], 2)]),
        ),
        (
            NamespacedID::new("std", "image").unwrap(),
            kind_weighted(&["image/gif"], 1),
        ),
    ];
    let animated = facts(Some("image/gif"), Some("gif"), &[MediaTag::Animated]);
    let selection = select_clip_kind(
        kinds.iter().map(|(id, kind)| (id, kind)),
        &animated,
        &[],
        &[],
    )
    .unwrap()
    .unwrap();
    assert_eq!(selection.kind_id.full(), "std:video");

    let still = facts(Some("image/gif"), Some("gif"), &[]);
    let selection = select_clip_kind(kinds.iter().map(|(id, kind)| (id, kind)), &still, &[], &[])
        .unwrap()
        .unwrap();
    assert_eq!(selection.kind_id.full(), "std:image");
}

#[test]
fn user_override_wins_before_weight() {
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
    .unwrap()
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
    let error = AssetCandidateExpr::parse("#animted").unwrap_err();
    assert!(error.to_string().contains("unknown tag"), "{error}");
}

#[test]
fn expression_grammar_and_or_not_parens() {
    let expr = AssetCandidateExpr::parse("NOT #animated AND (image/* OR .bmp)").unwrap();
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
    assert!(AssetCandidateExpr::parse("image/* AND").is_err());
    assert!(AssetCandidateExpr::parse("(image/*").is_err());
    assert!(AssetCandidateExpr::parse("png").is_err());
    assert!(AssetCandidateExpr::parse("").is_err());
}
