//! クリップ種別の素材判別式（`accepts`）です。
//!
//! kind は manifest（`clips/*.toml`）の `accepts` に、どの素材を受け付けるかを
//! 式の列で宣言します。各要素が1つの式で、要素同士は OR です。式の中では
//! `AND` / `OR` / `NOT` / 括弧の軽い条件分岐が書けます。
//!
//! 原子は3種類で、書き方で区別します。
//!
//! - mime: `video/*`、`image/gif`（`/` を含む）
//! - 拡張子: `.png`
//! - probe 由来タグ: `#animated`、`#has-video-stream`、`#has-audio-stream`
//!
//! 複数の kind が同時に真になった場合はスコアで競ります。真になった式について
//! 当たった正の原子の具体度を数え、mime 完全一致 > `#`タグ >
//! mime ワイルドカード > 拡張子の順に比べます。`NOT` の中身は数えません
//! （「無いこと」は積極的な証拠ではないため）。同点は辞書順などで黙って
//! 決めず、エラーとして可視化します。
//!
//! タグの語彙は core（このモジュール）が決めます。未知のタグはパース時点で
//! エラーにし、typo が「常に偽」として黙殺されるのを防ぎます。

use std::collections::BTreeSet;
use std::fmt;

use crate::plugin::NamespacedID;
use crate::project::clip::ClipKind;

/// probe 結果から決定的に付く素材の特徴タグです。
///
/// 語彙はここで固定します。新しいタグを足すときは、probe 側でそのタグを
/// 付ける条件も同時に決めてください。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MediaTag {
    /// 複数フレームを持つ（アニメ GIF / APNG / アニメ WebP 等）。
    Animated,
    /// 表紙画像（attached_pic）と静止画ストリームを除く映像ストリームを持つ。
    /// 静止画（PNG 等）にも付けてしまうと、タグのスコアが `image/*` の
    /// ワイルドカードに勝って静止画が video 側へ行くため、probe 側で除く。
    HasVideoStream,
    /// 音声ストリームを持つ。
    HasAudioStream,
}

impl MediaTag {
    /// 全タグと TOML / 式での表記です。
    pub const ALL: [(MediaTag, &'static str); 3] = [
        (MediaTag::Animated, "animated"),
        (MediaTag::HasVideoStream, "has-video-stream"),
        (MediaTag::HasAudioStream, "has-audio-stream"),
    ];

    /// `#` を除いた名前からタグを引きます。未知の名前は `None` です。
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .find(|(_, candidate)| *candidate == name)
            .map(|(tag, _)| *tag)
    }

    /// `#` 付きの表記です（選択理由の表示用）。
    pub fn as_str(&self) -> &'static str {
        match self {
            MediaTag::Animated => "#animated",
            MediaTag::HasVideoStream => "#has-video-stream",
            MediaTag::HasAudioStream => "#has-audio-stream",
        }
    }
}

impl fmt::Display for MediaTag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 判別に使う素材の事実です。mime と拡張子は素材の「名乗り」、
/// タグは probe で見た「実物の性質」です。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AssetFacts {
    /// 小文字化済みの mime（例: `image/png`）。判定できなければ `None`。
    pub mime: Option<String>,
    /// 小文字化済みの拡張子（ドットなし、例: `png`）。無ければ `None`。
    pub extension: Option<String>,
    /// probe 由来タグ。
    pub tags: BTreeSet<MediaTag>,
}

impl AssetFacts {
    /// 選択理由やエラーに載せる要約です。
    pub fn describe(&self) -> String {
        let mime = self.mime.as_deref().unwrap_or("(unknown mime)");
        let extension = match &self.extension {
            Some(extension) => format!(".{extension}"),
            None => "(no extension)".to_string(),
        };
        let tags = self
            .tags
            .iter()
            .map(|tag| tag.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        if tags.is_empty() {
            format!("{mime}, {extension}")
        } else {
            format!("{mime}, {extension}, {tags}")
        }
    }
}

/// 判別式の原子です。
#[derive(Debug, Clone, PartialEq, Eq)]
enum Atom {
    /// mime 完全一致（`image/gif`）。
    MimeExact(String),
    /// mime ワイルドカード（`image/*` の `image` 部分）。
    MimeWildcard(String),
    /// 拡張子（ドットなし小文字）。
    Extension(String),
    /// probe 由来タグ。
    Tag(MediaTag),
}

impl Atom {
    /// スコアの段です。小さいほど具体的です。
    fn tier(&self) -> usize {
        match self {
            Atom::MimeExact(_) => 0,
            Atom::Tag(_) => 1,
            Atom::MimeWildcard(_) => 2,
            Atom::Extension(_) => 3,
        }
    }

    fn matches(&self, facts: &AssetFacts) -> bool {
        match self {
            Atom::MimeExact(mime) => facts.mime.as_deref() == Some(mime.as_str()),
            Atom::MimeWildcard(kind) => facts
                .mime
                .as_deref()
                .and_then(|mime| mime.split_once('/'))
                .is_some_and(|(mime_kind, _)| mime_kind == kind),
            Atom::Extension(extension) => facts.extension.as_deref() == Some(extension.as_str()),
            Atom::Tag(tag) => facts.tags.contains(tag),
        }
    }

    fn describe(&self) -> String {
        match self {
            Atom::MimeExact(mime) => mime.clone(),
            Atom::MimeWildcard(kind) => format!("{kind}/*"),
            Atom::Extension(extension) => format!(".{extension}"),
            Atom::Tag(tag) => tag.as_str().to_string(),
        }
    }
}

/// 式が真になったときの一致情報です。スコアと比較理由（当たった原子）を持ちます。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptMatch {
    /// 段ごとの一致数（mime 完全一致、タグ、mime ワイルドカード、拡張子）。
    /// 辞書式に比べることで、具体度の高い段の一致が常に勝ちます。
    counts: [u32; 4],
    /// 当たった正の原子の表記（選択理由の表示用）。
    pub matched_atoms: Vec<String>,
}

impl AcceptMatch {
    fn zero() -> Self {
        Self {
            counts: [0; 4],
            matched_atoms: Vec::new(),
        }
    }

    fn of_atom(atom: &Atom) -> Self {
        let mut counts = [0; 4];
        counts[atom.tier()] = 1;
        Self {
            counts,
            matched_atoms: vec![atom.describe()],
        }
    }

    fn combine(mut self, other: AcceptMatch) -> Self {
        for (count, other_count) in self.counts.iter_mut().zip(other.counts) {
            *count += other_count;
        }
        self.matched_atoms.extend(other.matched_atoms);
        self
    }

    /// スコアの要約です（同点エラーの表示用）。
    pub fn describe_score(&self) -> String {
        format!(
            "exact-mime {}, tag {}, wildcard-mime {}, extension {}",
            self.counts[0], self.counts[1], self.counts[2], self.counts[3]
        )
    }
}

impl Ord for AcceptMatch {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.counts.cmp(&other.counts)
    }
}

impl PartialOrd for AcceptMatch {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// パース済みの判別式です。元の文字列は理由表示のために保持します。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptExpr {
    source: String,
    node: Node,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Node {
    Atom(Atom),
    Not(Box<Node>),
    And(Box<Node>, Box<Node>),
    Or(Box<Node>, Box<Node>),
}

impl AcceptExpr {
    /// 式文字列をパースします。未知の `#`タグや不正な原子はエラーです。
    pub fn parse(source: &str) -> anyhow::Result<Self> {
        let tokens = tokenize(source)?;
        let mut parser = Parser {
            source,
            tokens: &tokens,
            position: 0,
        };
        let node = parser.parse_or()?;
        if parser.position != tokens.len() {
            anyhow::bail!("unexpected trailing input in accepts expression `{source}`");
        }
        Ok(Self {
            source: source.to_string(),
            node,
        })
    }

    /// 元の式文字列です。
    pub fn source(&self) -> &str {
        &self.source
    }

    /// 事実に対して式を評価します。真なら一致情報、偽なら `None` です。
    pub fn evaluate(&self, facts: &AssetFacts) -> Option<AcceptMatch> {
        self.node.evaluate(facts)
    }
}

impl Node {
    fn evaluate(&self, facts: &AssetFacts) -> Option<AcceptMatch> {
        match self {
            Node::Atom(atom) => atom.matches(facts).then(|| AcceptMatch::of_atom(atom)),
            // NOT はスコアに数えない。当たった原子も残さない。
            Node::Not(inner) => inner.evaluate(facts).is_none().then(AcceptMatch::zero),
            Node::And(left, right) => {
                let left_match = left.evaluate(facts)?;
                let right_match = right.evaluate(facts)?;
                Some(left_match.combine(right_match))
            }
            Node::Or(left, right) => match (left.evaluate(facts), right.evaluate(facts)) {
                (Some(left_match), Some(right_match)) => Some(if right_match > left_match {
                    right_match
                } else {
                    left_match
                }),
                (Some(only), None) | (None, Some(only)) => Some(only),
                (None, None) => None,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Atom(Atom),
    And,
    Or,
    Not,
    OpenParen,
    CloseParen,
}

fn tokenize(source: &str) -> anyhow::Result<Vec<Token>> {
    let mut tokens = Vec::new();
    let mut chars = source.chars().peekable();
    while let Some(&ch) = chars.peek() {
        match ch {
            ch if ch.is_whitespace() => {
                chars.next();
            }
            '(' => {
                chars.next();
                tokens.push(Token::OpenParen);
            }
            ')' => {
                chars.next();
                tokens.push(Token::CloseParen);
            }
            _ => {
                let mut word = String::new();
                while let Some(&ch) = chars.peek() {
                    if ch.is_whitespace() || ch == '(' || ch == ')' {
                        break;
                    }
                    word.push(ch);
                    chars.next();
                }
                tokens.push(parse_word(&word, source)?);
            }
        }
    }
    if tokens.is_empty() {
        anyhow::bail!("empty accepts expression");
    }
    Ok(tokens)
}

fn parse_word(word: &str, source: &str) -> anyhow::Result<Token> {
    if word.eq_ignore_ascii_case("and") {
        return Ok(Token::And);
    }
    if word.eq_ignore_ascii_case("or") {
        return Ok(Token::Or);
    }
    if word.eq_ignore_ascii_case("not") {
        return Ok(Token::Not);
    }
    Ok(Token::Atom(parse_atom(word, source)?))
}

fn parse_atom(word: &str, source: &str) -> anyhow::Result<Atom> {
    if let Some(tag_name) = word.strip_prefix('#') {
        return MediaTag::from_name(tag_name).map(Atom::Tag).ok_or_else(|| {
            let known = MediaTag::ALL
                .iter()
                .map(|(_, name)| format!("#{name}"))
                .collect::<Vec<_>>()
                .join(", ");
            anyhow::anyhow!(
                "unknown tag `#{tag_name}` in accepts expression `{source}` (known tags: {known})"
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
            anyhow::bail!("invalid extension atom `{word}` in accepts expression `{source}`");
        }
        return Ok(Atom::Extension(extension));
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
            anyhow::bail!("invalid mime atom `{word}` in accepts expression `{source}`");
        }
        if subtype == "*" {
            return Ok(Atom::MimeWildcard(kind));
        }
        if !valid_token(&subtype) {
            anyhow::bail!("invalid mime atom `{word}` in accepts expression `{source}`");
        }
        return Ok(Atom::MimeExact(format!("{kind}/{subtype}")));
    }
    anyhow::bail!(
        "invalid atom `{word}` in accepts expression `{source}`: expected a mime (`image/png`, `image/*`), an extension (`.png`) or a tag (`#animated`)"
    )
}

struct Parser<'a> {
    source: &'a str,
    tokens: &'a [Token],
    position: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.position)
    }

    fn parse_or(&mut self) -> anyhow::Result<Node> {
        let mut node = self.parse_and()?;
        while self.peek() == Some(&Token::Or) {
            self.position += 1;
            let right = self.parse_and()?;
            node = Node::Or(Box::new(node), Box::new(right));
        }
        Ok(node)
    }

    fn parse_and(&mut self) -> anyhow::Result<Node> {
        let mut node = self.parse_unary()?;
        while self.peek() == Some(&Token::And) {
            self.position += 1;
            let right = self.parse_unary()?;
            node = Node::And(Box::new(node), Box::new(right));
        }
        Ok(node)
    }

    fn parse_unary(&mut self) -> anyhow::Result<Node> {
        match self.peek() {
            Some(Token::Not) => {
                self.position += 1;
                Ok(Node::Not(Box::new(self.parse_unary()?)))
            }
            Some(Token::OpenParen) => {
                self.position += 1;
                let node = self.parse_or()?;
                if self.peek() != Some(&Token::CloseParen) {
                    anyhow::bail!(
                        "missing closing parenthesis in accepts expression `{}`",
                        self.source
                    );
                }
                self.position += 1;
                Ok(node)
            }
            Some(Token::Atom(atom)) => {
                let atom = atom.clone();
                self.position += 1;
                Ok(Node::Atom(atom))
            }
            _ => anyhow::bail!(
                "expected an atom, NOT or `(` in accepts expression `{}`",
                self.source
            ),
        }
    }
}

/// kind 選択の結果です。選択理由をログ等に出せるよう保持します。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KindSelection {
    pub kind_id: NamespacedID,
    /// 人間向けの選択理由（例: `matched #animated in accepts of std:video`）。
    pub reason: String,
}

/// 事実に対して kind を選びます。
///
/// ユーザー上書き（式文字列 → kind ID 文字列の列）をスコア競合の前に評価し、
/// 当たれば確定します。複数の上書きが当たった場合は上書き同士でスコアを
/// 比べ、同点ならエラーです。上書きが無ければ各 kind の `accepts` を評価し、
/// 最高スコアの kind を選びます。同点・不一致はエラーです。
pub fn select_clip_kind<'a>(
    kinds: impl Iterator<Item = (&'a NamespacedID, &'a ClipKind)>,
    facts: &AssetFacts,
    overrides: &[(String, String)],
) -> anyhow::Result<KindSelection> {
    let kinds: Vec<(&NamespacedID, &ClipKind)> = kinds.collect();

    if !overrides.is_empty() {
        let mut best: Option<(AcceptMatch, NamespacedID, String)> = None;
        let mut tied: Vec<String> = Vec::new();
        for (source, kind_id_text) in overrides {
            let expr = AcceptExpr::parse(source)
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
            let Some(matched) = expr.evaluate(facts) else {
                continue;
            };
            match &best {
                None => {
                    best = Some((matched, kind_id, source.clone()));
                    tied.clear();
                }
                Some((best_match, best_kind, _)) if matched > *best_match => {
                    best = Some((matched, kind_id, source.clone()));
                    tied.clear();
                }
                Some((best_match, best_kind, _))
                    if matched == *best_match && kind_id != *best_kind =>
                {
                    tied.push(kind_id.full().to_string());
                }
                _ => {}
            }
        }
        if let Some((matched, kind_id, source)) = best {
            if !tied.is_empty() {
                anyhow::bail!(
                    "kind overrides tie for asset ({}) at score ({}): {} vs {}",
                    facts.describe(),
                    matched.describe_score(),
                    kind_id.full(),
                    tied.join(", ")
                );
            }
            return Ok(KindSelection {
                reason: format!(
                    "user override `{source}` matched [{}] for asset ({})",
                    matched.matched_atoms.join(", "),
                    facts.describe()
                ),
                kind_id,
            });
        }
    }

    let mut best: Option<(AcceptMatch, &NamespacedID, &str)> = None;
    let mut tied: Vec<String> = Vec::new();
    for (kind_id, kind) in &kinds {
        for expr in &kind.accepts {
            let Some(matched) = expr.evaluate(facts) else {
                continue;
            };
            match &best {
                None => {
                    best = Some((matched, kind_id, expr.source()));
                    tied.clear();
                }
                Some((best_match, _, _)) if matched > *best_match => {
                    best = Some((matched, kind_id, expr.source()));
                    tied.clear();
                }
                Some((best_match, best_kind, _))
                    if matched == *best_match && *kind_id != *best_kind =>
                {
                    tied.push(kind_id.full().to_string());
                }
                _ => {}
            }
        }
    }

    let Some((matched, kind_id, source)) = best else {
        anyhow::bail!("no clip kind accepts asset ({})", facts.describe());
    };
    if !tied.is_empty() {
        anyhow::bail!(
            "clip kinds tie for asset ({}) at score ({}): {} vs {}",
            facts.describe(),
            matched.describe_score(),
            kind_id.full(),
            tied.join(", ")
        );
    }
    Ok(KindSelection {
        reason: format!(
            "matched [{}] in accepts `{source}` of {} for asset ({})",
            matched.matched_atoms.join(", "),
            kind_id.full(),
            facts.describe()
        ),
        kind_id: kind_id.clone(),
    })
}

#[cfg(test)]
#[path = "../../../tests/unit/plugin/clip/accepts_tests.rs"]
mod tests;
