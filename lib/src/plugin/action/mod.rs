//! アクションの統一レジストリ
//!
//! 定義は `actions/` 配下 TOML（グループ単位、スクリプトも同グループ `.rhai`）。
//! 実行はクライアントのみ。解析エラーはその action だけ無効化しエラー一覧へ
//! （プラグイン全体は落とさない）

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::plugin::{
    NamespacedID,
    action::parse::{ActionRaw, PlacementRaw},
    expr::{Node, ParseableAtom, parse_expr},
};

mod parse;

pub use parse::PanelRaw;

/// GUI が描画面として持つルートコンテナ
/// 他のルートコンテナはメニューバーに出る
pub const GUI_SURFACE_ROOTS: [&str; 4] = [
    "timeline_toolbar",
    "timeline_context",
    "assets_context",
    "assets_nav",
];

/// 常設表示のルート（文脈タグなしで列挙、args フィルタなし）
pub const PERMANENT_ROOTS: [&str; 2] = ["timeline_toolbar", "assets_nav"];

/// コンテナ id が GUI 描画面のルートか、その配下か
pub fn is_surface_container(container: &str) -> bool {
    GUI_SURFACE_ROOTS
        .iter()
        .any(|root| container == *root || container.starts_with(&format!("{root}/")))
}

/// `container` が `ancestor` 自身か、そのサブツリーか
pub fn container_in_subtree(container: &str, ancestor: &str) -> bool {
    container == ancestor || container.starts_with(&format!("{ancestor}/"))
}

/// placements の `when` 条件式の対象タグ。素の文字列、語彙は開いている
///
/// GUI が対象タグ集合を渡し、条件が偽の placement では非表示。GUI が渡さない
/// タグは真にならない。未知タグの警告なし（タイプミスは静かに残る）。
/// 現在 GUI が渡すタグ: `clip` / `layer` / `folder`（レイヤー・アセット両方）/
/// `asset` / `empty`（対象なし）
pub type PlacementTag = String;

impl ParseableAtom for PlacementTag {
    type Facts = HashSet<PlacementTag>;

    fn parse_atom(word: &str, source: &str) -> anyhow::Result<Self> {
        let Some(tag_name) = word.strip_prefix('#') else {
            anyhow::bail!(
                "invalid atom `{word}` in placement condition `{source}`: expected a tag (`#clip`)"
            );
        };
        if tag_name.is_empty() {
            anyhow::bail!(
                "invalid atom `{word}` in placement condition `{source}`: tag name is empty"
            );
        }
        Ok(tag_name.to_string())
    }

    fn matches(&self, facts: &Self::Facts) -> bool {
        facts.contains(self)
    }
}

/// パース済みの placements 条件式です。元の文字列は表示のために保持します。
#[derive(Debug, Clone)]
pub struct PlacementCondition {
    source: String,
    node: Node<PlacementTag>,
}

impl PlacementCondition {
    /// 式文字列をパースします。タグ名の検証はしません。
    pub fn parse(source: &str) -> anyhow::Result<Self> {
        let node = parse_expr(source)?;
        Ok(Self {
            source: source.to_string(),
            node,
        })
    }

    /// 元の式文字列です。
    pub fn source(&self) -> &str {
        &self.source
    }

    /// 式に現れるタグ名です（診断表示用）。
    pub fn tags(&self) -> Vec<PlacementTag> {
        self.node.atoms()
    }

    /// 対象タグ集合に対して式を評価します。
    pub fn evaluate(&self, tags: &HashSet<PlacementTag>) -> bool {
        self.node.evaluate(tags).is_some()
    }
}

/// placements の1要素。葉ノード
/// `container` は入るコンテナのスラッシュパス、`when` 偽なら非表示
#[derive(Debug, Clone)]
pub struct PlacementRule {
    pub container: String,
    pub when: Option<PlacementCondition>,
    /// 区切りグループ。変わる境界に区切り線
    pub group: Option<String>,
    /// 親コンテナ内の兄弟位置。大きい方が先、同値は登録順
    pub weight: i64,
}

/// コンテナ id（スラッシュパス）を検証・正規化
pub fn normalize_container_id(text: &str) -> anyhow::Result<String> {
    let segments: Vec<&str> = text.split('/').map(str::trim).collect();
    if segments.iter().any(|segment| {
        segment.is_empty()
            || !segment
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
    }) {
        anyhow::bail!(
            "invalid container id `{text}`: segments must be lowercase ascii, digits, `-` or `_`"
        );
    }
    Ok(segments.join("/"))
}

/// 編集・パッチ用の配置先文字列 → コンテナ id
/// 旧形式 `menu:file` は `file` へ読み替える
pub fn container_from_entry(entry: &str) -> anyhow::Result<String> {
    let text = entry.strip_prefix("menu:").unwrap_or(entry);
    normalize_container_id(text)
}

impl PlacementRule {
    /// 定義側・上書き側で共通の検証。タグ名自体は検証しない
    pub fn parse(where_: &str, when: Option<&str>) -> anyhow::Result<Self> {
        Self::parse_full(where_, when, None, None, 0)
    }

    /// `menu` は旧形式 `{ where = "menu", menu = "file" }` の読み替え用
    pub fn parse_full(
        where_: &str,
        when: Option<&str>,
        menu: Option<&str>,
        group: Option<&str>,
        weight: i64,
    ) -> anyhow::Result<Self> {
        let container = match (where_, menu) {
            ("menu", Some(menu)) => normalize_container_id(menu)?,
            ("menu", None) => {
                anyhow::bail!(
                    "placement `menu` requires a `menu` id (e.g. `menu = \"file\"`); write the container path in `where` instead"
                )
            }
            (_, Some(_)) => {
                anyhow::bail!("placement `menu` is only valid with `where = \"menu\"`")
            }
            (where_, None) => normalize_container_id(where_)?,
        };
        let when = when.map(PlacementCondition::parse).transpose()?;
        let group = match group {
            Some(group) => {
                let group = group.trim();
                if group.is_empty() {
                    anyhow::bail!("placement `group` must not be empty");
                }
                Some(group.to_string())
            }
            None => None,
        };
        Ok(Self {
            container,
            when,
            group,
            weight,
        })
    }

    pub fn matches(&self, tags: &HashSet<PlacementTag>) -> bool {
        self.when
            .as_ref()
            .is_none_or(|condition| condition.evaluate(tags))
    }
}

/// アクション実行時に何をするかです。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionType {
    /// 専用 Rhai スクリプトのエントリ関数を呼ぶ。
    RunScript,
    /// 対応する `[[panels]]` パネルを開く。
    OpenPanel,
}

impl ActionType {
    pub fn as_str(self) -> &'static str {
        match self {
            ActionType::RunScript => "run_script",
            ActionType::OpenPanel => "open_panel",
        }
    }

    pub fn parse(text: &str) -> anyhow::Result<Self> {
        match text {
            "run_script" => Ok(ActionType::RunScript),
            "open_panel" => Ok(ActionType::OpenPanel),
            other => {
                anyhow::bail!("unknown action_type `{other}`: expected run_script or open_panel")
            }
        }
    }
}

/// QML パネルの開き方です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelKind {
    Dock,
    Window,
}

impl PanelKind {
    pub fn as_str(self) -> &'static str {
        match self {
            PanelKind::Dock => "dock",
            PanelKind::Window => "window",
        }
    }

    pub fn parse(text: &str) -> anyhow::Result<Self> {
        match text {
            "dock" => Ok(PanelKind::Dock),
            "window" => Ok(PanelKind::Window),
            other => anyhow::bail!("unknown panel kind `{other}`: expected dock or window"),
        }
    }
}

/// `[[panels]]` で宣言される QML パネルです。
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
pub struct PanelSpec {
    pub id: NamespacedID,
    pub title: String,
    /// QML ファイルパス。読み込み時にプラグインディレクトリからの
    /// 相対パスを絶対パスへ解決します。
    pub qml: String,
    pub kind: PanelKind,
    /// デフォルトのドック位置（`left` / `right` / `top` / `bottom`）。
    #[serde(default)]
    pub dock_position: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ActionSpec {
    pub id: NamespacedID,
    pub label: String,
    pub tooltip: String,
    pub icon: Option<String>,
    /// エントリ関数名（素の文字列）。省略時はローカル ID と同名に解決
    /// されます。`open_panel` では空です。
    pub entry: String,
    /// エントリ関数を持つ Rhai スクリプト（プラグインディレクトリからの
    /// 相対パス）。省略時は定義ファイルと同名の `.rhai` に解決されます。
    /// `open_panel` では持ちません。
    pub script: Option<String>,
    /// 表示場所と表示条件。省略はエラー（その action だけ無効化）です。
    /// 空配列はキー割り当て専用（どこにも表示しない）です。
    pub placements: Vec<PlacementRule>,
    pub action_type: ActionType,
    /// `open_panel` が開くパネル ID。
    pub panel: Option<NamespacedID>,
    /// 既定のキー割り当て（正規化済み表記）。未指定なら割り当てなし。
    pub default_key: Option<String>,
    /// GUI から受け取る引数の宣言。宣言した引数を渡せない文脈では
    /// placements 経由の表示から外れます（キーバインドは無効化しません）。
    pub args: Vec<String>,
    /// エントリ関数の引数数（1 = `fn name(ctx)`、2 = `fn name(ctx, arg)`）。
    /// スクリプト読み込み時に確定します。
    pub entry_arity: usize,
    /// 階層カテゴリ（スラッシュ区切りパス。例: `Timeline/Clip`）。
    /// 設定画面のツリー表示に使います。id とは独立です。
    pub category: String,
}

/// 定義ファイルの stem から既定カテゴリを作ります。番号プレフィックス
/// （`10-timeline` の `10-`）を外し、`-` / `_` を空白に変えて各語の
/// 先頭を大文字にします（`10-timeline` → `Timeline`）。
pub fn category_from_file_stem(stem: &str) -> String {
    let stem = stem.trim_start_matches(|c: char| c.is_ascii_digit());
    let stem = stem.trim_start_matches(['-', '_']);
    let words: Vec<String> = stem
        .split(['-', '_'])
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect();
    if words.is_empty() {
        "General".to_string()
    } else {
        words.join(" ")
    }
}

/// 明示カテゴリを検証・正規化します（各セグメントを trim）。
pub fn normalize_category(text: &str) -> anyhow::Result<String> {
    let segments: Vec<&str> = text.split('/').map(str::trim).collect();
    if segments.iter().any(|segment| segment.is_empty()) {
        anyhow::bail!("invalid category `{text}`: segments must not be empty");
    }
    Ok(segments.join("/"))
}

// 引数語彙はここで固定しない。出す側が gui-lib レジストリへ申告し、未知の
// 引数名は読み込みエラーにせず診断表示（`crate::vocab`）
/// 無効化された action / panel / menu の理由。診断用に元の id（不正なら
/// 書かれた文字列そのまま）と label を保持。ファイル単位エラーでは空
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryError {
    pub id: String,
    pub label: String,
    pub message: String,
}

impl RegistryError {
    pub fn new(message: String) -> Self {
        Self {
            id: String::new(),
            label: String::new(),
            message,
        }
    }

    pub fn with_identity(id: String, label: String, message: String) -> Self {
        Self { id, label, message }
    }
}

impl std::fmt::Display for RegistryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// `actions/*.toml` の解析結果です。無効化された action の理由は
/// `errors` に残ります。
#[derive(Debug, Default)]
pub struct ParsedActions {
    pub actions: Vec<ActionSpec>,
    pub errors: Vec<RegistryError>,
}

impl ActionSpec {
    /// `default_script` は `script` 省略時に使うプラグインルート相対
    /// パス（定義ファイルと同名の `.rhai`）です。`None` のときは
    /// `script` 省略がエラーになります。
    pub fn parse_toml(
        text: &str,
        plugin_id: &str,
        default_script: Option<&str>,
        default_category: Option<&str>,
    ) -> anyhow::Result<ParsedActions> {
        let parsed: parse::ActionsFile = toml::from_str(text)
            .map_err(|e| anyhow::anyhow!("failed to parse actions TOML in {plugin_id}: {e}"))?;

        let mut out = ParsedActions::default();
        let mut seen: HashSet<NamespacedID> = HashSet::new();
        for raw in parsed.actions {
            // 無効化されても診断で特定できるよう、元の id / label を保持します。
            // id 自体が不正な場合は書かれた文字列そのままを残します。
            let id_text = NamespacedID::new(plugin_id, &raw.id)
                .map(|id| id.full().to_string())
                .unwrap_or_else(|_| raw.id.clone());
            let label = raw.label.clone();
            match Self::parse_action(raw, plugin_id, default_script, default_category) {
                Ok(spec) => {
                    if seen.insert(spec.id.clone()) {
                        out.actions.push(spec);
                    } else {
                        out.errors.push(RegistryError::with_identity(
                            spec.id.full().to_string(),
                            spec.label.clone(),
                            format!("duplicate action id `{}` disabled", spec.id),
                        ));
                    }
                }
                Err(error) => out.errors.push(RegistryError::with_identity(
                    id_text,
                    label,
                    format!("{error:#}"),
                )),
            }
        }
        Ok(out)
    }

    /// そのコンテナを（条件付きでも）宣言しているか
    pub fn declares_container(&self, container: &str) -> bool {
        self.placements
            .iter()
            .any(|rule| rule.container == container)
    }

    /// 対象タグ集合のもとでそのコンテナに表示されるか
    /// 同じコンテナのルールが複数あれば、いずれか真で表示
    pub fn visible_in(&self, container: &str, tags: &HashSet<PlacementTag>) -> bool {
        self.placements
            .iter()
            .any(|rule| rule.container == container && rule.matches(tags))
    }

    fn parse_action(
        raw: ActionRaw,
        plugin_id: &str,
        default_script: Option<&str>,
        default_category: Option<&str>,
    ) -> anyhow::Result<ActionSpec> {
        let id = NamespacedID::new(plugin_id, &raw.id)?;
        let action_type = match raw.action_type.as_deref() {
            None => ActionType::RunScript,
            Some(text) => ActionType::parse(text)
                .map_err(|e| anyhow::anyhow!("action `{id}` disabled: {e}"))?,
        };
        let placements = raw
            .placements
            .ok_or_else(|| anyhow::anyhow!("action `{id}` disabled: placements is required"))?;
        let mut parsed_placements = Vec::new();
        for raw_placement in &placements {
            let (text, when, menu, group, weight) = match raw_placement {
                PlacementRaw::Simple(text) => (text, None, None, None, 0),
                PlacementRaw::Table {
                    where_,
                    when,
                    menu,
                    group,
                    weight,
                } => (
                    where_,
                    when.as_deref(),
                    menu.as_deref(),
                    group.as_deref(),
                    *weight,
                ),
            };
            let rule = PlacementRule::parse_full(text, when, menu, group, weight)
                .map_err(|error| anyhow::anyhow!("action `{id}` disabled: {error:#}"))?;
            parsed_placements.push(rule);
        }
        let (entry, script, panel) = match action_type {
            ActionType::RunScript => {
                let entry = raw.entry.unwrap_or_else(|| id.local_id().to_string());
                let script = raw
                    .script
                    .or_else(|| default_script.map(str::to_string))
                    .ok_or_else(|| {
                        anyhow::anyhow!("action `{id}` disabled: script is required for run_script")
                    })?;
                (entry, Some(script), None)
            }
            ActionType::OpenPanel => {
                let panel = raw.panel.ok_or_else(|| {
                    anyhow::anyhow!("action `{id}` disabled: panel is required for open_panel")
                })?;
                let panel = NamespacedID::new(plugin_id, &panel)
                    .map_err(|e| anyhow::anyhow!("action `{id}` disabled: {e}"))?;
                (String::new(), None, Some(panel))
            }
        };
        let category = match raw.category.as_deref() {
            Some(text) => normalize_category(text)
                .map_err(|e| anyhow::anyhow!("action `{id}` disabled: {e}"))?,
            None => default_category.unwrap_or("General").to_string(),
        };
        let args = raw.args.unwrap_or_default();
        let default_key = match raw.default_key.as_deref() {
            None => None,
            Some(text) => Some(
                normalize_key_binding(text)
                    .map_err(|e| anyhow::anyhow!("action `{id}` disabled: {e}"))?,
            ),
        };
        Ok(ActionSpec {
            id,
            label: raw.label,
            tooltip: raw.tooltip.unwrap_or_default(),
            icon: raw.icon,
            entry,
            script,
            placements: parsed_placements,
            action_type,
            panel,
            default_key,
            args,
            entry_arity: 1,
            category,
        })
    }
}

/// キー表記正規化（`ctrl+shift+z` → `Ctrl+Shift+Z`）。修飾は
/// Ctrl / Alt / Shift / Meta のみ、通常キー1つ。空文字列はエラー
/// （「割り当てなし」は呼び出し側扱い）
pub fn normalize_key_binding(text: &str) -> anyhow::Result<String> {
    let mut ctrl = false;
    let mut alt = false;
    let mut shift = false;
    let mut meta = false;
    let mut key: Option<String> = None;
    for part in text.split('+') {
        let part = part.trim();
        if part.is_empty() {
            anyhow::bail!("invalid key binding `{text}`: empty component");
        }
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => ctrl = true,
            "alt" => alt = true,
            "shift" => shift = true,
            "meta" | "cmd" | "command" | "super" | "win" => meta = true,
            _ => {
                if key.is_some() {
                    anyhow::bail!("invalid key binding `{text}`: multiple keys");
                }
                key = Some(normalize_key_name(part).ok_or_else(|| {
                    anyhow::anyhow!("invalid key binding `{text}`: unknown key `{part}`")
                })?);
            }
        }
    }
    let key = key.ok_or_else(|| anyhow::anyhow!("invalid key binding `{text}`: no key"))?;
    let mut out = String::new();
    if ctrl {
        out.push_str("Ctrl+");
    }
    if alt {
        out.push_str("Alt+");
    }
    if shift {
        out.push_str("Shift+");
    }
    if meta {
        out.push_str("Meta+");
    }
    out.push_str(&key);
    Ok(out)
}

fn normalize_key_name(part: &str) -> Option<String> {
    if part.len() == 1 {
        let c = part.chars().next()?;
        if c.is_ascii_alphanumeric() {
            return Some(c.to_ascii_uppercase().to_string());
        }
        return Some(part.to_string());
    }
    let lower = part.to_ascii_lowercase();
    // F1..F24
    if let Some(num) = lower.strip_prefix('f') {
        if let Ok(n) = num.parse::<u32>() {
            if (1..=24).contains(&n) {
                return Some(format!("F{n}"));
            }
        }
    }
    let name = match lower.as_str() {
        "space" => "Space",
        "escape" | "esc" => "Escape",
        "delete" | "del" => "Delete",
        "backspace" => "Backspace",
        "tab" => "Tab",
        "return" | "enter" => "Return",
        "left" => "Left",
        "right" => "Right",
        "up" => "Up",
        "down" => "Down",
        "home" => "Home",
        "end" => "End",
        "pageup" | "page_up" | "pgup" => "PageUp",
        "pagedown" | "page_down" | "pgdown" => "PageDown",
        "comma" => ",",
        "period" => ".",
        "slash" => "/",
        "backslash" => "\\",
        "minus" => "-",
        "equal" => "=",
        "semicolon" => ";",
        "apostrophe" => "'",
        "bracketleft" => "[",
        "bracketright" => "]",
        "grave" => "`",
        _ => return None,
    };
    Some(name.to_string())
}

/// 配置コンテナ1件。id はスラッシュパス（`file/export`）で
/// プラグイン横断共有。ルートもサブも同じノード、std とプラグインに
/// 区別なし、id 衝突は後登録側を無効化
#[derive(Debug, Clone)]
pub struct ContainerSpec {
    pub id: String,
    pub label: String,
    pub plugin_id: String,
    /// 親の中の兄弟位置。省略時 0、大きい方が先、同値は定義順
    /// placement rule の weight と同じ意味
    pub weight: i64,
    /// 区切りグループ。変わる境界に区切り線
    pub group: Option<String>,
}

impl ContainerSpec {
    pub fn parent_id(&self) -> Option<&str> {
        self.id.rsplit_once('/').map(|(parent, _)| parent)
    }

    /// `containers/*.toml` の `[[containers]]` を解析
    /// 旧形式 `[[menus]]` も同じ形で読む。不正なものはその分だけ無効化
    pub fn parse_toml(text: &str, plugin_id: &str) -> anyhow::Result<ParsedContainers> {
        #[derive(serde::Deserialize)]
        struct ContainersFile {
            #[serde(default)]
            containers: Vec<ContainerRaw>,
            #[serde(default)]
            menus: Vec<ContainerRaw>,
        }
        #[derive(serde::Deserialize)]
        struct ContainerRaw {
            id: String,
            label: String,
            #[serde(default)]
            weight: i64,
            #[serde(default)]
            group: Option<String>,
        }
        let parsed: ContainersFile = toml::from_str(text)
            .map_err(|e| anyhow::anyhow!("failed to parse containers TOML in {plugin_id}: {e}"))?;
        let mut out = ParsedContainers::default();
        for raw in parsed.containers.into_iter().chain(parsed.menus) {
            let id_text = raw.id.clone();
            let label = raw.label.clone();
            match Self::validate(raw.id, raw.label, raw.weight, raw.group, plugin_id) {
                Ok(spec) => {
                    if out.containers.iter().any(|c| c.id == spec.id) {
                        out.errors.push(RegistryError::with_identity(
                            spec.id.clone(),
                            spec.label.clone(),
                            format!("duplicate container id `{}` disabled", spec.id),
                        ));
                    } else {
                        out.containers.push(spec);
                    }
                }
                Err(error) => out.errors.push(RegistryError::with_identity(
                    id_text,
                    label,
                    format!("{error:#}"),
                )),
            }
        }
        Ok(out)
    }

    fn validate(
        id: String,
        label: String,
        weight: i64,
        group: Option<String>,
        plugin_id: &str,
    ) -> anyhow::Result<Self> {
        let id =
            normalize_container_id(&id).map_err(|e| anyhow::anyhow!("container disabled: {e}"))?;
        if label.trim().is_empty() {
            anyhow::bail!("container `{id}` disabled: label must not be empty");
        }
        let group = match group {
            Some(group) => {
                let group = group.trim();
                if group.is_empty() {
                    anyhow::bail!("container `{id}` disabled: group must not be empty");
                }
                Some(group.to_string())
            }
            None => None,
        };
        Ok(Self {
            id,
            label,
            plugin_id: plugin_id.to_string(),
            weight,
            group,
        })
    }
}

/// `containers/*.toml` の解析結果
#[derive(Debug, Default)]
pub struct ParsedContainers {
    pub containers: Vec<ContainerSpec>,
    pub errors: Vec<RegistryError>,
}

/// 「どんなアクションが存在しうるか」の一覧。登録順を保持
#[derive(Debug, Default)]
pub struct ActionRegistry {
    actions: Vec<ActionSpec>,
    index: HashMap<NamespacedID, usize>,
    panels: Vec<PanelSpec>,
    panel_index: HashMap<NamespacedID, usize>,
    containers: Vec<ContainerSpec>,
    /// 無効化された action / panel / container の理由
    pub errors: Vec<RegistryError>,
}

impl ActionRegistry {
    pub fn from_plugin_actions(
        plugin_actions: Vec<ActionSpec>,
        panels: Vec<PanelSpec>,
        errors: Vec<RegistryError>,
    ) -> Self {
        Self::from_plugin_actions_and_containers(plugin_actions, panels, Vec::new(), errors)
    }

    pub fn from_plugin_actions_and_containers(
        plugin_actions: Vec<ActionSpec>,
        panels: Vec<PanelSpec>,
        containers: Vec<ContainerSpec>,
        errors: Vec<RegistryError>,
    ) -> Self {
        let mut registry = Self {
            errors,
            ..Self::default()
        };
        let mut containers = containers;
        // 親が子より先に解決されるよう階層の浅い順（同階層は登録順）
        containers.sort_by_key(|c| c.id.chars().filter(|ch| *ch == '/').count());
        for container in containers {
            if registry
                .containers
                .iter()
                .any(|existing| existing.id == container.id)
            {
                registry.errors.push(RegistryError::with_identity(
                    container.id.clone(),
                    container.label.clone(),
                    format!("duplicate container id `{}` disabled", container.id),
                ));
                continue;
            }
            // 親不在はサブツリーごと無効化（全プラグイン読み込み後に解決）
            if let Some(parent) = container.parent_id() {
                if !registry.containers.iter().any(|c| c.id == parent) {
                    registry.errors.push(RegistryError::with_identity(
                        container.id.clone(),
                        container.label.clone(),
                        format!(
                            "container `{}` disabled: parent container `{parent}` does not exist",
                            container.id
                        ),
                    ));
                    continue;
                }
            }
            registry.containers.push(container);
        }
        // 表示順は親ごとにまとめ、weight の大きい順
        // 安定ソートなので同値は定義順
        registry.containers.sort_by(|a, b| {
            a.parent_id()
                .cmp(&b.parent_id())
                .then_with(|| b.weight.cmp(&a.weight))
        });
        for spec in plugin_actions {
            // 存在しないコンテナを指すアクションは無効化
            if let Some(rule) = spec
                .placements
                .iter()
                .find(|rule| !registry.has_container(&rule.container))
            {
                registry.errors.push(RegistryError::with_identity(
                    spec.id.full().to_string(),
                    spec.label.clone(),
                    format!(
                        "action `{}` disabled: container `{}` does not exist",
                        spec.id, rule.container
                    ),
                ));
                continue;
            }
            if registry.index.contains_key(&spec.id) {
                registry.errors.push(RegistryError::with_identity(
                    spec.id.full().to_string(),
                    spec.label.clone(),
                    format!("duplicate action id `{}` disabled", spec.id),
                ));
                continue;
            }
            registry
                .index
                .insert(spec.id.clone(), registry.actions.len());
            registry.actions.push(spec);
        }
        for panel in panels {
            if registry.panel_index.contains_key(&panel.id) {
                registry.errors.push(RegistryError::with_identity(
                    panel.id.full().to_string(),
                    panel.title.clone(),
                    format!("duplicate panel id `{}` disabled", panel.id),
                ));
                continue;
            }
            registry
                .panel_index
                .insert(panel.id.clone(), registry.panels.len());
            registry.panels.push(panel);
        }
        registry
    }

    pub fn actions(&self) -> &[ActionSpec] {
        &self.actions
    }

    pub fn panels(&self) -> &[PanelSpec] {
        &self.panels
    }

    pub fn containers(&self) -> &[ContainerSpec] {
        &self.containers
    }

    pub fn has_container(&self, id: &str) -> bool {
        self.containers.iter().any(|c| c.id == id)
    }

    pub fn container(&self, id: &str) -> Option<&ContainerSpec> {
        self.containers.iter().find(|c| c.id == id)
    }

    /// 親直下の子コンテナ。`None` はルート群。weight 順
    pub fn child_containers(&self, parent: Option<&str>) -> Vec<&ContainerSpec> {
        self.containers
            .iter()
            .filter(|c| c.parent_id() == parent)
            .collect()
    }

    pub fn get(&self, id: &NamespacedID) -> Option<&ActionSpec> {
        self.index.get(id).map(|&i| &self.actions[i])
    }

    pub fn get_panel(&self, id: &NamespacedID) -> Option<&PanelSpec> {
        self.panel_index.get(id).map(|&i| &self.panels[i])
    }

    pub fn actions_for_container(&self, container: &str) -> Vec<&ActionSpec> {
        self.actions
            .iter()
            .filter(|a| a.declares_container(container))
            .collect()
    }

    /// 既定キー＋上書きからキー → action 表を解決。空文字列上書きは解除。
    /// 未知 id・不正表記・同一キー複数割り当てはエラー（黙って上書きしない）
    pub fn resolve_keybindings(
        &self,
        overrides: &BTreeMap<String, String>,
    ) -> anyhow::Result<HashMap<String, NamespacedID>> {
        let mut by_action: HashMap<NamespacedID, String> = HashMap::new();
        for spec in &self.actions {
            if let Some(key) = &spec.default_key {
                by_action.insert(spec.id.clone(), key.clone());
            }
        }
        for (id_text, key_text) in overrides {
            let id = NamespacedID::parse(id_text)
                .map_err(|e| anyhow::anyhow!("invalid keybinding action id `{id_text}`: {e}"))?;
            if self.get(&id).is_none() {
                anyhow::bail!("keybinding for unknown action `{id}`");
            }
            if key_text.trim().is_empty() {
                by_action.remove(&id);
            } else {
                by_action.insert(id, normalize_key_binding(key_text)?);
            }
        }
        let mut by_key: HashMap<String, NamespacedID> = HashMap::new();
        for (id, key) in by_action {
            if let Some(existing) = by_key.insert(key.clone(), id.clone()) {
                anyhow::bail!(
                    "keybinding conflict: `{key}` is assigned to both `{existing}` and `{id}`"
                );
            }
        }
        Ok(by_key)
    }

    /// action id → 現在のキー割り当て（未割り当ては含みません）。
    pub fn keybinding_by_action(
        &self,
        overrides: &BTreeMap<String, String>,
    ) -> anyhow::Result<HashMap<NamespacedID, String>> {
        let by_key = self.resolve_keybindings(overrides)?;
        Ok(by_key.into_iter().map(|(key, id)| (id, key)).collect())
    }
}

/// レジストリ＋コンテナ単位レイアウト（表示・順序）
/// layout 要素は action id か `container:<path>`（子コンテナの位置）
#[derive(Debug, Default)]
pub struct ActionStore {
    pub registry: ActionRegistry,
    layouts: HashMap<String, Vec<String>>,
}

impl ActionStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_plugin_actions(
        plugin_actions: Vec<ActionSpec>,
        panels: Vec<PanelSpec>,
        errors: Vec<RegistryError>,
    ) -> Self {
        Self {
            registry: ActionRegistry::from_plugin_actions(plugin_actions, panels, errors),
            layouts: HashMap::new(),
        }
    }

    pub fn from_plugin_actions_and_containers(
        plugin_actions: Vec<ActionSpec>,
        panels: Vec<PanelSpec>,
        containers: Vec<ContainerSpec>,
        errors: Vec<RegistryError>,
    ) -> Self {
        Self {
            registry: ActionRegistry::from_plugin_actions_and_containers(
                plugin_actions,
                panels,
                containers,
                errors,
            ),
            layouts: HashMap::new(),
        }
    }

    /// 保存済みレイアウト。未設定なら `None`（weight → 登録順で並ぶ）
    pub fn get_layout(&self, container: &str) -> Option<&[String]> {
        self.layouts.get(container).map(Vec::as_slice)
    }

    /// レイアウトを設定。未知 id や、そのコンテナを宣言していない
    /// action、子でないコンテナはエラー
    pub fn set_layout(
        &mut self,
        container: &str,
        ordered_entries: Vec<String>,
    ) -> anyhow::Result<()> {
        let mut seen = HashSet::new();
        for entry in &ordered_entries {
            if let Some(child) = entry.strip_prefix("container:") {
                let spec = self
                    .registry
                    .container(child)
                    .ok_or_else(|| anyhow::anyhow!("unknown container `{child}` in layout"))?;
                let parent = spec.parent_id().unwrap_or_default();
                if parent != container {
                    anyhow::bail!("container `{child}` is not a child of `{container}`");
                }
            } else {
                let id = NamespacedID::parse(entry)?;
                let spec = self
                    .registry
                    .get(&id)
                    .ok_or_else(|| anyhow::anyhow!("unknown action `{id}` in layout"))?;
                if !spec.declares_container(container) {
                    anyhow::bail!("action `{id}` does not declare container `{container}`");
                }
            }
            if !seen.insert(entry.clone()) {
                anyhow::bail!("duplicate entry `{entry}` in layout");
            }
        }
        self.layouts.insert(container.to_string(), ordered_entries);
        Ok(())
    }

    pub fn clear_layout(&mut self, container: &str) {
        self.layouts.remove(container);
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/plugin/action/mod_tests.rs"]
mod tests;
