//! アクション（旧ツールバーボタン）の統一レジストリです。
//!
//! 1 action = id / label / tooltip / icon / entry（エントリ関数名の素の
//! 文字列）/ script / placements / action_type / 既定キーです。定義は
//! `actions/` 配下の TOML にグループ単位で置き、スクリプトも同じ
//! グループの `.rhai` に関数としてまとめます。実行は
//! クライアントだけで行い、サーバー実行経路はありません。
//!
//! 解析エラーはプラグイン全体を落とさず、その action だけを無効化して
//! エラー一覧に残します（呼び出し側がログ等で通知します）。

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    str::FromStr,
};

use crate::plugin::{
    NamespacedID,
    action::parse::{ActionRaw, PlacementRaw},
    expr::{Node, ParseableAtom, parse_expr},
};

mod parse;

pub use parse::PanelRaw;
use strum::{AsRefStr, EnumString};
pub use strum::VariantArray;

/// アクションの表示場所です。名前はこの4つに固定します。
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    serde::Deserialize,
    serde::Serialize,
    AsRefStr,
    EnumString,
    VariantArray,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum ActionPlacement {
    TimelineToolbar,
    TimelineContext,
    /// アセットパネルの右クリックメニュー。
    AssetsContext,
    /// アセットパネルのナビゲーションバー。
    AssetsNav,
}

impl ActionPlacement {
    /// この配置のレイアウトを保存する設定キーです。
    pub fn layout_key(self) -> NamespacedID {
        use crate::plugin::settings::declared;
        match self {
            ActionPlacement::TimelineToolbar => declared::ACTIONS_LAYOUT_TIMELINE_TOOLBAR,
            ActionPlacement::TimelineContext => declared::ACTIONS_LAYOUT_TIMELINE_CONTEXT,
            ActionPlacement::AssetsContext => declared::ACTIONS_LAYOUT_ASSETS_CONTEXT,
            ActionPlacement::AssetsNav => declared::ACTIONS_LAYOUT_ASSETS_NAV,
        }
    }
}

/// placements の `when` 条件式で使う対象タグです。
///
/// タグは素の文字列で、語彙は開いています。GUI がメニュー構築時に
/// 対象のタグ集合（文字列集合）を作って渡し、条件が偽のアクションは
/// その placement では表示されません。プラグインは自由に新しいタグを
/// 書けますが、GUI がそのタグを事実として渡さない限り条件は真に
/// なりません。未知タグの警告やエラーはありません（タイプミスは
/// 静かに残ります）。
///
/// GUI が現在渡すタグは `clip`（タイムライン上のクリップ）/ `layer`
/// （レイヤー行）/ `folder`（タイムラインのフォルダー行・アセット
/// フォルダー）/ `asset`（アセットパネルのアセット）/ `empty`
/// （特定の対象が無い空き領域）です。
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

    /// 対象タグ集合に対して式を評価します。
    pub fn evaluate(&self, tags: &HashSet<PlacementTag>) -> bool {
        self.node.evaluate(tags).is_some()
    }
}

/// placements の1要素です。`when` が無ければ無条件に表示され、
/// あれば対象タグ集合で条件が真のときだけ表示されます。
#[derive(Debug, Clone)]
pub struct PlacementRule {
    pub placement: ActionPlacement,
    pub when: Option<PlacementCondition>,
}

impl PlacementRule {
    /// 定義側・ユーザー上書き側で共通の検証です。未知の placement や
    /// 不正な `when` 式はエラーにします（タグ名自体は検証しません）。
    pub fn parse(where_: &str, when: Option<&str>) -> anyhow::Result<Self> {
        let placement = ActionPlacement::from_str(where_).map_err(|_| {
            anyhow::anyhow!(
                "unknown placement `{where_}`: expected {}",
                ActionPlacement::VARIANTS
                    .iter()
                    .map(|variant| AsRef::<str>::as_ref(variant))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })?;
        let when = when.map(PlacementCondition::parse).transpose()?;
        Ok(Self { placement, when })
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

/// アクション引数の語彙です。GUI が事実として渡せるものだけを置きます。
pub const ACTION_ARG_NAMES: [&str; 6] = ["clip", "clips", "layer", "asset", "folder", "time"];


/// `actions/*.toml` の解析結果です。無効化された action の理由は
/// `errors` に残ります。
#[derive(Debug, Default)]
pub struct ParsedActions {
    pub actions: Vec<ActionSpec>,
    pub errors: Vec<String>,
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
            match Self::parse_action(raw, plugin_id, default_script, default_category) {
                Ok(spec) => {
                    if seen.insert(spec.id.clone()) {
                        out.actions.push(spec);
                    } else {
                        out.errors
                            .push(format!("duplicate action id `{}` disabled", spec.id));
                    }
                }
                Err(error) => out.errors.push(format!("{error:#}")),
            }
        }
        Ok(out)
    }

    /// その placement を（条件付きでも）宣言しているかです。
    pub fn declares_placement(&self, placement: ActionPlacement) -> bool {
        self.placements
            .iter()
            .any(|rule| rule.placement == placement)
    }

    /// 対象タグ集合のもとでその placement に表示されるかです。
    /// 同じ placement のルールが複数あれば、いずれかが真なら表示します。
    pub fn visible_in(&self, placement: ActionPlacement, tags: &HashSet<PlacementTag>) -> bool {
        self.placements
            .iter()
            .any(|rule| rule.placement == placement && rule.matches(tags))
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
            let (text, when) = match raw_placement {
                PlacementRaw::Simple(text) => (text, None),
                PlacementRaw::Table { where_, when } => (where_, when.as_deref()),
            };
            let rule = PlacementRule::parse(text, when)
                .map_err(|error| anyhow::anyhow!("action `{id}` disabled: {error:#}"))?;
            parsed_placements.push(rule);
        }
        let (entry, script, panel) = match action_type {
            ActionType::RunScript => {
                let entry = raw
                    .entry
                    .unwrap_or_else(|| id.local_id().to_string());
                let script = raw
                    .script
                    .or_else(|| default_script.map(str::to_string))
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "action `{id}` disabled: script is required for run_script"
                        )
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
        for arg in &args {
            if !ACTION_ARG_NAMES.contains(&arg.as_str()) {
                anyhow::bail!(
                    "action `{id}` disabled: unknown arg `{arg}`: expected {}",
                    ACTION_ARG_NAMES.join(", ")
                );
            }
        }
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

/// キー割り当て表記を正規化します（例: `ctrl+shift+z` → `Ctrl+Shift+Z`）。
///
/// 修飾キーは Ctrl / Alt / Shift / Meta のみ、通常キーは1つだけです。
/// 空文字列は「割り当てなし」として呼び出し側で扱うため、ここでは
/// エラーにします。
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

/// 「どんなアクションが存在しうるか」の一覧です。登録順を保持します。
#[derive(Debug, Default)]
pub struct ActionRegistry {
    actions: Vec<ActionSpec>,
    index: HashMap<NamespacedID, usize>,
    panels: Vec<PanelSpec>,
    panel_index: HashMap<NamespacedID, usize>,
    /// 無効化された action / panel の理由です。
    pub errors: Vec<String>,
}

impl ActionRegistry {
    pub fn from_plugin_actions(
        plugin_actions: Vec<ActionSpec>,
        panels: Vec<PanelSpec>,
        errors: Vec<String>,
    ) -> Self {
        let mut registry = Self {
            errors,
            ..Self::default()
        };
        for spec in plugin_actions {
            if registry.index.contains_key(&spec.id) {
                registry
                    .errors
                    .push(format!("duplicate action id `{}` disabled", spec.id));
                continue;
            }
            registry
                .index
                .insert(spec.id.clone(), registry.actions.len());
            registry.actions.push(spec);
        }
        for panel in panels {
            if registry.panel_index.contains_key(&panel.id) {
                registry
                    .errors
                    .push(format!("duplicate panel id `{}` disabled", panel.id));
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

    pub fn get(&self, id: &NamespacedID) -> Option<&ActionSpec> {
        self.index.get(id).map(|&i| &self.actions[i])
    }

    pub fn get_panel(&self, id: &NamespacedID) -> Option<&PanelSpec> {
        self.panel_index.get(id).map(|&i| &self.panels[i])
    }

    pub fn actions_for_placement(&self, placement: ActionPlacement) -> Vec<&ActionSpec> {
        self.actions
            .iter()
            .filter(|a| a.declares_placement(placement))
            .collect()
    }

    /// 既定キー＋ユーザー上書きから、キー → action id の表を解決します。
    ///
    /// 上書き値が空文字列なら割り当て解除です。未知の action id、
    /// 不正なキー表記、同じキーへの複数割り当てはエラーにします
    /// （黙って上書きしません）。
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

/// レジストリ＋配置レイアウト（表示・順序）です。
#[derive(Debug, Default)]
pub struct ActionStore {
    pub registry: ActionRegistry,
    layouts: HashMap<ActionPlacement, Vec<NamespacedID>>,
}

impl ActionStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_plugin_actions(
        plugin_actions: Vec<ActionSpec>,
        panels: Vec<PanelSpec>,
        errors: Vec<String>,
    ) -> Self {
        Self {
            registry: ActionRegistry::from_plugin_actions(plugin_actions, panels, errors),
            layouts: HashMap::new(),
        }
    }

    /// 配置のレイアウトを返します。未設定ならレジストリ登録順のうち
    /// その placement を宣言したもの全部です。
    pub fn get_layout(&self, placement: ActionPlacement) -> Vec<NamespacedID> {
        match self.layouts.get(&placement) {
            Some(ids) => ids.clone(),
            None => self
                .registry
                .actions_for_placement(placement)
                .iter()
                .map(|a| a.id.clone())
                .collect(),
        }
    }

    /// 配置のレイアウトを設定します。未知の id や、その placement を
    /// 宣言していない action はエラーにします。
    pub fn set_layout(
        &mut self,
        placement: ActionPlacement,
        ordered_ids: Vec<NamespacedID>,
    ) -> anyhow::Result<()> {
        let mut seen = HashSet::new();
        for id in &ordered_ids {
            let spec = self
                .registry
                .get(id)
                .ok_or_else(|| anyhow::anyhow!("unknown action `{id}` in layout"))?;
            if !spec.declares_placement(placement) {
                anyhow::bail!(
                    "action `{id}` does not declare placement `{}`",
                    AsRef::<str>::as_ref(&placement)
                );
            }
            if !seen.insert(id.clone()) {
                anyhow::bail!("duplicate action `{id}` in layout");
            }
        }
        self.layouts.insert(placement, ordered_ids);
        Ok(())
    }

    pub fn clear_layout(&mut self, placement: ActionPlacement) {
        self.layouts.remove(&placement);
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/plugin/action/mod_tests.rs"]
mod tests;
