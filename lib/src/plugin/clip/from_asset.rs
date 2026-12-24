//! 素材からクリップを追加するときの kind 判別（`from_asset`）
//!
//! kind は manifest（`clips/*.toml`）の `[[kinds.from_asset]]` に、素材から
//! 追加されるときの条件を複数ルール宣言できます。各ルールの `when` の各要素が
//! 1つの式で、要素同士は OR 式の中では `AND` / `OR` / `NOT` / 括弧が
//! 書けます。
//!
//! 原子は3種類で、書き方で区別します。
//!
//! - mime: `video/*`、`image/gif`（`/` を含む）
//! - 拡張子: `.png`
//! - probe 由来タグ: `#animated`、`#has-video-stream`、`#has-audio-stream`
//!
//! これは追加しやすくするためのデフォルト判別であって、kind の存在条件では
//! ありません。`from_asset` を書いていない kind も存在でき、明示指定や
//! ユーザー選択では選べます。当たったルールがある kind 同士では、kind ごとに
//! 当たったルールの `weight`（省略時 0）の最大値を比べ、大きい方が勝ちます。
//! 原子の種類による重み付けはしません。同点は設定 `core:media.kind_order` の
//! 並び順（前に書いた方が優先、設定に無い kind は後ろ）、さらに同点なら
//! 登録順で決めます。どのルールにも当たらない場合はエラーではなく
//! `None` を返し、呼び出し側がユーザーへ kind 選択を求めます。
//!
//! タグの語彙は core（このモジュール）が決めます。未知のタグはパース時点で
//! エラーにし、typo が「常に偽」として黙殺されるのを防ぎます。

use std::fmt;
use std::str::FromStr;

use enumset::{EnumSet, EnumSetType};
use strum::{AsRefStr, EnumString, VariantArray};

use crate::plugin::NamespacedID;
use crate::plugin::expr::{Node, ParseableAtom, parse_expr};
use crate::project::clip::ClipKind;

/// probe 結果から決定的に付く素材の特徴タグ
///
/// 語彙はここで固定します。新しいタグを足すときは、probe 側でそのタグを
/// 付ける条件も同時に決めてください。
#[derive(Debug, EnumSetType, AsRefStr, EnumString, VariantArray)]
#[strum(serialize_all = "snake_case")]
pub enum MediaTag {
    /// 複数フレームを持つ
    Animated,
    /// 表紙画像（attached_pic）と静止画ストリームを除く映像ストリームを持つ
    HasVideoStream,
    /// 音声ストリームを持つ
    HasAudioStream,
}

impl MediaTag {
    pub fn as_display_str(self) -> String {
        format!("#{self}")
    }
}

impl fmt::Display for MediaTag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_ref())
    }
}

/// 判別に使う素材の事実、mime と拡張子は素材の「名乗り」、
/// タグは probe で見た「実物の性質」
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AssetFacts {
    /// 小文字化済みの mime（例: `image/png`）。判定できなければ `None`。
    pub mime: Option<String>,
    /// 小文字化済みの拡張子（ドットなし、例: `png`）。無ければ `None`。
    pub extension: Option<String>,
    /// probe 由来タグ。
    pub tags: EnumSet<MediaTag>,
}

impl AssetFacts {
    /// 選択理由やエラーに載せる要約
    pub fn describe(&self) -> String {
        let mime = self.mime.as_deref().unwrap_or("(unknown mime)");

        let extension = self
            .extension
            .as_deref()
            .map(|ext| format!(".{ext}"))
            .unwrap_or_else(|| "(no extension)".to_string());

        let tags = self
            .tags
            .iter()
            .map(MediaTag::as_display_str)
            .collect::<Vec<_>>()
            .join(" ");

        if tags.is_empty() {
            format!("{mime}, {extension}")
        } else {
            format!("{mime}, {extension}, {tags}")
        }
    }
}
/// 判別式の原子
#[derive(Debug, Clone, PartialEq, Eq)]
enum CandidateAtom {
    /// mime 完全一致（`image/gif`）。
    MimeExact(String),
    /// mime ワイルドカード（`image/*` の `image` 部分）。
    MimeWildcard(String),
    /// 拡張子（ドットなし小文字）。
    Extension(String),
    /// probe 由来タグ。
    Tag(MediaTag),
}

impl ParseableAtom for CandidateAtom {
    fn parse_atom(word: &str, source: &str) -> anyhow::Result<Self> {
        if let Some(tag_name) = word.strip_prefix('#') {
            return MediaTag::from_str(tag_name).map(CandidateAtom::Tag).map_err(|_| {
                let known = MediaTag::VARIANTS
                    .iter()
                    .map(|name| format!("#{name}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                anyhow::anyhow!(
                    "unknown tag `#{tag_name}` in from_asset expression `{source}` (known tags: {known})"
                )
            });
        }

        if let Some(extension) = word.strip_prefix('.') {
            let extension = extension.to_ascii_lowercase();
            if extension.is_empty()
                || !extension
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
            {
                anyhow::bail!(
                    "invalid extension atom `{word}` in from_asset expression `{source}`"
                );
            }
            return Ok(CandidateAtom::Extension(extension));
        }

        if let Some((kind, subtype)) = word.split_once('/') {
            let kind = kind.to_ascii_lowercase();
            let subtype = subtype.to_ascii_lowercase();
            let valid_token = |token: &str| {
                !token.is_empty()
                    && token
                        .chars()
                        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '.' | '_' | '+'))
            };

            if !valid_token(&kind) {
                anyhow::bail!("invalid mime atom `{word}` in from_asset expression `{source}`");
            }
            if subtype == "*" {
                return Ok(CandidateAtom::MimeWildcard(kind));
            }
            if !valid_token(&subtype) {
                anyhow::bail!("invalid mime atom `{word}` in from_asset expression `{source}`");
            }
            return Ok(CandidateAtom::MimeExact(format!("{kind}/{subtype}")));
        }

        anyhow::bail!(
            "invalid atom `{word}` in from_asset expression `{source}`: expected a mime (`image/png`, `image/*`), an extension (`.png`) or a tag (`#animated`)"
        )
    }

    // Candidateがアセットとマッチしてるか
    fn matches(&self, facts: &AssetFacts) -> bool {
        match self {
            CandidateAtom::MimeExact(mime) => facts.mime.as_deref() == Some(mime.as_str()),
            CandidateAtom::MimeWildcard(kind) => facts
                .mime
                .as_deref()
                .and_then(|mime| mime.split_once('/'))
                .is_some_and(|(mime_kind, _)| mime_kind == kind),
            CandidateAtom::Extension(extension) => {
                facts.extension.as_deref() == Some(extension.as_str())
            }
            CandidateAtom::Tag(tag) => facts.tags.contains(*tag),
        }
    }
}

impl CandidateAtom {
    fn describe(&self) -> String {
        match self {
            CandidateAtom::MimeExact(mime) => mime.clone(),
            CandidateAtom::MimeWildcard(kind) => format!("{kind}/*"),
            CandidateAtom::Extension(extension) => format!(".{extension}"),
            CandidateAtom::Tag(tag) => tag.as_display_str(),
        }
    }
}

/// 式が真になったときの一致情報,当たった原子の記録だけを持ち、
/// 勝者決定には使いません（スコアは manifest 宣言、並びは設定と登録順）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FromAssetMatch {
    /// 当たった正の原子の表記（選択理由の表示用）。
    pub matched_atoms: Vec<String>,
}

impl FromAssetMatch {
    fn zero() -> Self {
        Self {
            matched_atoms: Vec::new(),
        }
    }

    fn of_atom(atom: &CandidateAtom) -> Self {
        Self {
            matched_atoms: vec![atom.describe()],
        }
    }

    fn combine(mut self, other: FromAssetMatch) -> Self {
        self.matched_atoms.extend(other.matched_atoms);
        self
    }
}

/// パース済みの判別式元の文字列は理由表示のために保持します。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FromAssetExpr {
    source: String,
    node: Node<CandidateAtom>,
}

impl FromAssetExpr {
    /// 式文字列をパースします。未知の `#`タグや不正な原子はエラー
    pub fn parse(source: &str) -> anyhow::Result<Self> {
        let node = parse_expr(source)?;
        Ok(Self {
            source: source.to_string(),
            node,
        })
    }

    /// 元の式文字列
    pub fn source(&self) -> &str {
        &self.source
    }

    /// 事実に対して式を評価します。真なら一致情報、偽なら `None`
    pub fn evaluate(&self, facts: &AssetFacts) -> Option<FromAssetMatch> {
        self.node.evaluate(facts).into()
    }
}

/// `[[kinds.from_asset]]` 1ルール分の宣言
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FromAssetRule {
    /// 素材の事実に対する条件式の列（要素同士は OR）。
    pub when: Vec<FromAssetExpr>,
    /// このルールが当たったときの重み（manifest 省略時は 0）。
    pub weight: i64,
}

/// kind 選択の結果選択理由をログ等に出せるよう保持します。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KindSelection {
    pub kind_id: NamespacedID,
    /// 人間向けの選択理由（例: `matched #animated in from_asset of std:video`）。
    pub reason: String,
}

/// 事実に対して kind を選びます。
///
/// ユーザー上書き（式文字列 → kind ID 文字列の列）を先に評価し、当たれば
/// 確定します。複数の上書きが当たった場合は、対象 kind の `kind_order`
/// 順、次に上書き列の順で決めます。上書きが無ければ各 kind の
/// `from_asset` ルールを評価し、kind ごとに当たったルールの `weight`
/// 最大値を比べて選びます。同点は `kind_order` の並び順（前に書いた方が
/// 優先、設定に無い kind は後ろ）、さらに同点なら登録順（`kinds` の順）で
/// 決めます。どのルールにも当たらなければ `Ok(None)` です（呼び出し側が
/// ユーザーへ選択を求める）。上書きの不備（未知の kind・不正な式）は
/// エラー
pub fn select_clip_kind<'a>(
    kinds: impl Iterator<Item = (&'a NamespacedID, &'a ClipKind)>,
    facts: &AssetFacts,
    overrides: &[(String, String)],
    kind_order: &[String],
) -> anyhow::Result<Option<KindSelection>> {
    let kinds: Vec<(&NamespacedID, &ClipKind)> = kinds.collect();
    let rank = |kind_id: &NamespacedID| {
        kind_order
            .iter()
            .position(|ordered| ordered.as_str() == kind_id.full())
            .unwrap_or(usize::MAX)
    };

    if !overrides.is_empty() {
        let mut hits: Vec<(usize, FromAssetMatch, NamespacedID, String)> = Vec::new();
        for (index, (source, kind_id_text)) in overrides.iter().enumerate() {
            let expr = FromAssetExpr::parse(source)
                .map_err(|error| anyhow::anyhow!("invalid kind override expression: {error:#}"))?;
            let kind_id = NamespacedID::parse(kind_id_text).map_err(|error| {
                anyhow::anyhow!(
                    "invalid kind id `{kind_id_text}` in kind override `{source}`: {error:#}"
                )
            })?;
            if !kinds.iter().any(|(id, _)| *id == &kind_id) {
                anyhow::bail!(
                    "kind override `{source}` points at unknown clip kind `{kind_id_text}`"
                );
            }
            if let Some(matched) = expr.evaluate(facts) {
                hits.push((index, matched, kind_id, source.clone()));
            }
        }
        hits.sort_by_key(|(index, _, kind_id, _)| (rank(kind_id), *index));
        if let Some((_, matched, kind_id, source)) = hits.into_iter().next() {
            return Ok(Some(KindSelection {
                reason: format!(
                    "user override `{source}` matched [{}] for asset ({})",
                    matched.matched_atoms.join(", "),
                    facts.describe()
                ),
                kind_id,
            }));
        }
    }

    // kind ごとに、当たったルールの中で weight 最大のものを代表にする。
    let mut candidates: Vec<(usize, i64, FromAssetMatch, &NamespacedID, &str)> = Vec::new();
    for (index, (kind_id, kind)) in kinds.iter().enumerate() {
        let mut best: Option<(i64, FromAssetMatch, &str)> = None;
        for rule in &kind.from_asset {
            for expr in &rule.when {
                if let Some(matched) = expr.evaluate(facts) {
                    if best
                        .as_ref()
                        .is_none_or(|(weight, _, _)| rule.weight > *weight)
                    {
                        best = Some((rule.weight, matched, expr.source()));
                    }
                    break;
                }
            }
        }
        if let Some((weight, matched, source)) = best {
            candidates.push((index, weight, matched, kind_id, source));
        }
    }
    candidates.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| rank(a.3).cmp(&rank(b.3)))
            .then_with(|| a.0.cmp(&b.0))
    });
    let Some((_, weight, matched, kind_id, source)) = candidates.into_iter().next() else {
        return Ok(None);
    };
    Ok(Some(KindSelection {
        reason: format!(
            "matched [{}] in from_asset `{source}` of {} (weight {}) for asset ({})",
            matched.matched_atoms.join(", "),
            kind_id.full(),
            weight,
            facts.describe()
        ),
        kind_id: kind_id.clone(),
    }))
}

#[cfg(test)]
#[path = "../../../tests/unit/plugin/clip/from_asset_tests.rs"]
mod tests;
