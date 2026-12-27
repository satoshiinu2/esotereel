//! 素材追加時の kind 判別（`asset_candidate`）
//!
//! manifest の `[[kinds.asset_candidate]]` に複数ルール宣言可。`when` の要素同士は
//! OR、式内は `AND` / `OR` / `NOT` / 括弧。原子は書き方で区別:
//! mime（`video/*`）/ 拡張子（`.png`）/ probe タグ（`#animated` 等）。
//!
//! 追加用のデフォルト判別であり kind の存在条件ではない（未宣言 kind も明示指定・
//! ユーザー選択で選べる）。勝敗は当たったルールの `weight` 最大値（省略時 0、
//! 原子種別での重み付けなし）→ 同点は `core:media.kind_order` 順（未掲載は後ろ）
//! → 登録順。不一致はエラーでなく `None`（呼び出し側がユーザー選択を求める）。
//! 未知タグはパース時エラー（typo の「常に偽」黙殺防止）。タグ語彙の正はここ

use std::fmt;
use std::str::FromStr;

use enumset::{EnumSet, EnumSetType};
use strum::{AsRefStr, EnumString, VariantArray};

use crate::plugin::NamespacedID;
use crate::plugin::expr::{Node, ParseableAtom, parse_expr};
use crate::project::clip::ClipKind;

/// probe 結果から決定的に付く特徴タグ。語彙はここで固定。
/// 追加時は probe 側の付与条件も同時に決める
#[derive(Debug, EnumSetType, AsRefStr, EnumString, VariantArray)]
#[strum(serialize_all = "kebab_case")]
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
    type Facts = AssetFacts;

    fn parse_atom(word: &str, source: &str) -> anyhow::Result<Self> {
        if let Some(tag_name) = word.strip_prefix('#') {
            return MediaTag::from_str(tag_name).map(CandidateAtom::Tag).map_err(|_| {
                let known = MediaTag::VARIANTS
                    .iter()
                    .map(|name| format!("#{name}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                anyhow::anyhow!(
                    "unknown tag `#{tag_name}` in asset_candidate expression `{source}` (known tags: {known})"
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
                    "invalid extension atom `{word}` in asset_candidate expression `{source}`"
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
                anyhow::bail!("invalid mime atom `{word}` in asset_candidate expression `{source}`");
            }
            if subtype == "*" {
                return Ok(CandidateAtom::MimeWildcard(kind));
            }
            if !valid_token(&subtype) {
                anyhow::bail!("invalid mime atom `{word}` in asset_candidate expression `{source}`");
            }
            return Ok(CandidateAtom::MimeExact(format!("{kind}/{subtype}")));
        }

        anyhow::bail!(
            "invalid atom `{word}` in asset_candidate expression `{source}`: expected a mime (`image/png`, `image/*`), an extension (`.png`) or a tag (`#animated`)"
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
pub struct AssetCandidateMatch {
    /// 当たった正の原子の表記（選択理由の表示用）。
    pub matched_atoms: Vec<String>,
}


/// パース済みの判別式です。元の文字列は理由表示のために保持します。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetCandidateExpr {
    source: String,
    node: Node<CandidateAtom>,
}

impl AssetCandidateExpr {
    /// 式文字列をパースします。未知の `#`タグや不正な原子はエラーです。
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

    /// 事実に対して式を評価します。真なら一致情報、偽なら `None` です。
    pub fn evaluate(&self, facts: &AssetFacts) -> Option<AssetCandidateMatch> {
        self.node.evaluate(facts).map(|atoms| AssetCandidateMatch {
            matched_atoms: atoms.iter().map(CandidateAtom::describe).collect(),
        })
    }
}

/// `[[kinds.asset_candidate]]` 1ルール分の宣言です。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetCandidateRule {
    /// 素材の事実に対する条件式の列（要素同士は OR）。
    pub when: Vec<AssetCandidateExpr>,
    /// このルールが当たったときの重み（manifest 省略時は 0）。
    pub weight: i64,
}

/// kind 選択の結果選択理由をログ等に出せるよう保持します。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KindSelection {
    pub kind_id: NamespacedID,
    /// 人間向けの選択理由（例: `matched #animated in asset_candidate of std:video`）。
    pub reason: String,
}

/// 事実に対して kind を選ぶ。ユーザー上書き（式 → kind ID）を先に評価
///
/// 複数上書きが当たれば対象 kind の `kind_order` 順 → 上書き列順。上書きなしは
/// ルールの `weight` 最大値 → `kind_order` 順 → 登録順で競る。不一致は
/// `Ok(None)`。上書きの不備（未知 kind・不正な式）はエラー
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
        let mut hits: Vec<(usize, AssetCandidateMatch, NamespacedID, String)> = Vec::new();
        for (index, (source, kind_id_text)) in overrides.iter().enumerate() {
            let expr = AssetCandidateExpr::parse(source)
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
    let mut candidates: Vec<(usize, i64, AssetCandidateMatch, &NamespacedID, &str)> = Vec::new();
    for (index, (kind_id, kind)) in kinds.iter().enumerate() {
        let mut best: Option<(i64, AssetCandidateMatch, &str)> = None;
        for rule in &kind.asset_candidate {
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
            "matched [{}] in asset_candidate `{source}` of {} (weight {}) for asset ({})",
            matched.matched_atoms.join(", "),
            kind_id.full(),
            weight,
            facts.describe()
        ),
        kind_id: kind_id.clone(),
    }))
}

#[cfg(test)]
#[path = "../../../tests/unit/plugin/clip/asset_candidate_tests.rs"]
mod tests;
