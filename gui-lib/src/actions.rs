//! アクションの型付き API です。
//!
//! レイアウト解決・キー割り当て解決・アクション実行はここに置き、
//! C ABI 側は定義を C 構造体へ詰めるだけにします。実行は
//! クライアントだけで行い、スクリプトが積んだリクエストを
//! サーバーへ送ります。

use esotereel_lib::util::result::EsotereelError;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    str::FromStr,
    sync::{Arc, RwLock},
};

use esotereel_lib::{
    plugin::{
        NamespacedID, PluginLoader, PluginPermission,
        action::{
            ActionPlacement, ActionRegistry, ActionSpec, ActionStore, ActionType, MenuSpec,
            PanelSpec, PlacementRule, VariantArray, normalize_category, normalize_key_binding,
            normalize_menu_id,
        },
        property::value::FieldValue,
        script::{
            Dynamic, EvalAltResult,
            action::{
                ActionInvocation, ActionInvoker, HostEffect,
                PluginActionContext,
            },
        },
        settings::{Layer, declared},
    },
    project::{Project, ids::TimelineId},
    state::{ActionEngineCache, CommonState},
    util::result::LockExt,
};

use crate::{error::TypedResult, state::ClientState, vocab::VocabRegistry};

/// C ABI 側が変換に使う型の再エクスポートです。
pub use esotereel_lib::plugin::action::{
    ActionSpec as ActionSpecExport, PanelSpec as PanelSpecExport,
};
pub use esotereel_lib::plugin::script::action::ActionInvocation as ActionInvocationExport;
/// C ABI 側が変換に使う型の再エクスポートです。
pub use esotereel_lib::plugin::script::action::{AssetNavKind, HostCommand};

fn parse_placement(text: &str) -> anyhow::Result<ActionPlacement> {
    ActionPlacement::from_str(text).map_err(|_| {
        anyhow::anyhow!(
            "unknown placement `{text}`: expected {}",
            ActionPlacement::VARIANTS
                .iter()
                .map(|variant| AsRef::<str>::as_ref(variant))
                .collect::<Vec<_>>()
                .join(", ")
        )
    })
}

/// GUI が渡したタグ名の集合です。語彙は開いているため検証しません。
fn placement_tag_set(tags: &[String]) -> HashSet<String> {
    tags.iter().cloned().collect()
}

/// GUI へ返すアクション定義（現在のキー割り当て付き）です。
#[derive(Debug, Clone)]
pub struct ActionInfo {
    pub id: String,
    pub label: String,
    pub tooltip: String,
    pub icon: String,
    pub action_type: String,
    pub placements: Vec<String>,
    pub category: String,
    pub default_key: String,
    /// 現在のキー割り当て。未割り当てなら空文字列。
    pub key: String,
    /// 定義側デフォルト（編集 UI の差分表示用）。
    pub default_label: String,
    pub default_category: String,
    pub default_icon: String,
    /// 上書きされているフィールド名（key / placements / category /
    /// label / icon）。
    pub overridden_fields: Vec<String>,
    /// 実効 placements の編集用表現（`timeline_toolbar` /
    /// `menu:file` 形式。when 式は含みません）。
    pub placement_entries: Vec<String>,
    pub default_placement_entries: Vec<String>,
    /// メニュー一覧取得時に、そのメニューでの区切りグループ。
    pub menu_group: String,
}

/// GUI へ返すメニュー階層定義です。
#[derive(Debug, Clone)]
pub struct MenuInfo {
    pub id: String,
    pub label: String,
    pub parent: String,
}

/// 診断表示の1行です。
#[derive(Debug, Clone)]
pub struct ActionDiagnostic {
    pub id: String,
    pub label: String,
    /// 現在の文脈で表示される配置（`menu:file` 形式含む）。
    pub visible_in: Vec<String>,
    /// 出ていない理由・注意の一覧（空なら問題なし）。
    pub reasons: Vec<String>,
}

/// GUI が適用するホスト効果です。
#[derive(Debug, Clone, PartialEq)]
pub enum GuiHostEffect {
    ZoomBy(f64),
    TogglePlayback,
    OpenPanel(NamespacedID),
    AddClipFromFile {
        timeline_id: TimelineId,
        layer_id: u64,
        position: i64,
    },
    /// アセットパネルの表示移動。
    AssetPanelNav(AssetNavKind),
    HostCommand(HostCommand),
    /// 組み込みパネルの開く／閉じる／トグル要求（型付き）。
    Panel {
        panel_id: NamespacedID,
        operation: esotereel_lib::panel::PanelOperation,
    },
}

const OVERRIDES_KEY: &NamespacedID = &declared::ACTIONS_OVERRIDES;

/// 1アクション分のユーザー上書き（`core:actions.overrides`）です。
/// フィールド単位で定義側デフォルトを置き換えます。
#[derive(Debug, Default, Clone)]
struct ActionOverride {
    /// キーバインド上書き。空文字列は割り当て解除。
    key: Option<String>,
    placements: Option<Vec<PlacementRule>>,
    category: Option<String>,
    label: Option<String>,
    icon: Option<String>,
}

/// 上書きがあればそれ、無ければ定義側 placements です。
fn effective_placements<'a>(
    spec: &'a ActionSpec,
    overrides: &'a HashMap<NamespacedID, ActionOverride>,
) -> &'a [PlacementRule] {
    overrides
        .get(&spec.id)
        .and_then(|over| over.placements.as_deref())
        .unwrap_or(&spec.placements)
}

/// 宣言した引数をこの文脈で渡せるかです。判定は語彙レジストリの
/// 申告（出す側が宣言した供給条件）を見ます。レジストリに無い
/// 引数は渡せないものとして扱います。タグが渡されていない
/// （ツールバー等の常設表示）場合はフィルタしません。引数が
/// 渡せない文脈では表示から外します（キーバインドは対象外です）。
fn args_available(
    spec: &ActionSpec,
    placement: ActionPlacement,
    tags: &HashSet<String>,
    vocab: &VocabRegistry,
) -> bool {
    if tags.is_empty() {
        return true;
    }
    spec.args.iter().all(|arg| {
        vocab.resolve_arg(arg).is_some_and(|definition| {
            definition.is_suppliable(tags, AsRef::<str>::as_ref(&placement))
        })
    })
}

fn declares(rules: &[PlacementRule], placement: ActionPlacement) -> bool {
    rules.iter().any(|rule| rule.placement == placement)
}

/// パッチの一致判定です。メニュー配置はメニュー id まで含めて
/// 一致とみなします。
fn same_placement_target(a: &PlacementRule, b: &PlacementRule) -> bool {
    a.placement == b.placement && a.menu == b.menu
}

/// placements の編集・診断用表現です（`menu:file` 形式）。
fn placement_entry(rule: &PlacementRule) -> String {
    match &rule.menu {
        Some(menu) => format!("menu:{menu}"),
        None => AsRef::<str>::as_ref(&rule.placement).to_string(),
    }
}

/// ルールを上書き設定へ保存する値へ戻します。`when` / `menu` /
/// `group` が無ければ文字列省略形、あればテーブル形です。
fn rule_to_override_value(rule: &PlacementRule) -> FieldValue {
    if rule.when.is_none() && rule.menu.is_none() && rule.group.is_none() {
        return FieldValue::String(AsRef::<str>::as_ref(&rule.placement).to_string());
    }
    let mut map = BTreeMap::from([(
        "where".to_string(),
        FieldValue::String(AsRef::<str>::as_ref(&rule.placement).to_string()),
    )]);
    if let Some(when) = &rule.when {
        map.insert(
            "when".to_string(),
            FieldValue::String(when.source().to_string()),
        );
    }
    if let Some(menu) = &rule.menu {
        map.insert("menu".to_string(), FieldValue::String(menu.clone()));
    }
    if let Some(group) = &rule.group {
        map.insert("group".to_string(), FieldValue::String(group.clone()));
    }
    FieldValue::Map(map)
}

/// 編集 UI のチェックリスト（配置名列）を完全置換の上書き値へ変換
/// します。既存の実効ルールと同じ配置先が残っている場合は、その
/// ルールをそのまま引き継ぎ、`when` 条件式やメニューの `group` を
/// 静かに落としません。新しく付けた配置は条件なしで追加します。
fn placement_entries_override(
    existing: &[PlacementRule],
    entries: &[&str],
) -> anyhow::Result<Vec<FieldValue>> {
    let mut items = Vec::new();
    for entry in entries {
        let probe = if let Some(menu) = entry.strip_prefix("menu:") {
            PlacementRule::parse_full("menu", None, Some(menu), None)?
        } else {
            PlacementRule::parse(entry, None)?
        };
        let kept: Vec<&PlacementRule> = existing
            .iter()
            .filter(|rule| same_placement_target(rule, &probe))
            .collect();
        if kept.is_empty() {
            items.push(rule_to_override_value(&probe));
        } else {
            items.extend(kept.into_iter().map(rule_to_override_value));
        }
    }
    Ok(items)
}

/// 上書き1要素（文字列省略形／`{ where, when }` テーブル形）を検証します。
fn parse_override_rule(value: &FieldValue) -> anyhow::Result<PlacementRule> {
    match value {
        FieldValue::String(text) => PlacementRule::parse(text, None),
        FieldValue::Map(map) => {
            let where_ = match map.get("where") {
                Some(FieldValue::String(text)) => text,
                Some(_) => anyhow::bail!("placement `where` must be a string"),
                None => anyhow::bail!("placement table requires `where`"),
            };
            let when = match map.get("when") {
                Some(FieldValue::String(text)) => Some(text.as_str()),
                Some(_) => anyhow::bail!("placement `when` must be a string"),
                None => None,
            };
            let menu = match map.get("menu") {
                Some(FieldValue::String(text)) => Some(text.as_str()),
                Some(_) => anyhow::bail!("placement `menu` must be a string"),
                None => None,
            };
            let group = match map.get("group") {
                Some(FieldValue::String(text)) => Some(text.as_str()),
                Some(_) => anyhow::bail!("placement `group` must be a string"),
                None => None,
            };
            if let Some(key) = map
                .keys()
                .find(|key| !matches!(key.as_str(), "where" | "when" | "menu" | "group"))
            {
                anyhow::bail!(
                    "unknown placement key `{key}`: expected `where`, `when`, `menu` or `group`"
                );
            }
            PlacementRule::parse_full(where_, when, menu, group)
        }
        _ => {
            anyhow::bail!("placement must be a string or a `{{ where, when, menu, group }}` table")
        }
    }
}

/// `ctx.actions(id)` の再帰実行器です。状態全体は持たず、実行に必要な
/// 共有ハンドルだけを持ちます。
struct ActionExecutor {
    project: Arc<RwLock<Option<Project>>>,
    plugin_loader: Arc<RwLock<PluginLoader>>,
    action_engines: ActionEngineCache,
    actions: Arc<RwLock<ActionStore>>,
}

impl ActionExecutor {
    fn spec(&self, id: &NamespacedID) -> anyhow::Result<ActionSpec> {
        let store = self.actions.read_or_err()?;
        store.registry.get(id).cloned().ok_or_else(|| {
            anyhow::anyhow!(EsotereelError::InvalidInput(format!(
                "action `{id}` not found"
            )))
        })
    }

    fn execute(
        &self,
        id: &NamespacedID,
        parent: &PluginActionContext,
        nested: bool,
    ) -> Result<Dynamic, Box<EvalAltResult>> {
        let spec = self
            .spec(id)
            .map_err(|e| Box::<EvalAltResult>::from(e.to_string()))?;
        let plugin_id = id.plugin_id();
        let (allow_cross_plugin, allow_property_read, script) = {
            let loader = self
                .plugin_loader
                .read_or_err()
                .map_err(|_| Box::<EvalAltResult>::from("plugin loader lock poisoned"))?;
            (
                loader.plugin_allows(plugin_id, PluginPermission::CrossPlugin),
                loader.plugin_allows(plugin_id, PluginPermission::PropertyRead),
                loader.get_action_script(id).cloned(),
            )
        };
        let ctx = parent.child_for_action(
            plugin_id.to_owned(),
            allow_cross_plugin,
            allow_property_read,
        );
        // `ctx.actions` 経由の入れ子呼び出しは経路を script にします。
        let ctx = if nested {
            ctx.with_trigger("script")
        } else {
            ctx
        };
        match spec.action_type {
            ActionType::OpenPanel => {
                let panel = spec.panel.ok_or_else(|| {
                    Box::<EvalAltResult>::from(format!("action `{id}` has no panel"))
                })?;
                ctx.push_open_panel(panel);
                Ok(Dynamic::UNIT)
            }
            ActionType::RunScript => {
                let script = script.ok_or_else(|| {
                    Box::<EvalAltResult>::from(format!("script for action `{id}` not found"))
                })?;
                let engine = CommonState::script_engine_from(
                    &self.plugin_loader,
                    &self.action_engines,
                    plugin_id,
                )
                .map_err(|e| Box::<EvalAltResult>::from(e.to_string()))?;
                if spec.entry_arity == 2 {
                    let arg = ctx.action_arg();
                    script.call::<Dynamic>(&engine, &spec.entry, (ctx, arg))
                } else {
                    script.call::<Dynamic>(&engine, &spec.entry, (ctx,))
                }
                .map_err(|e| Box::<EvalAltResult>::from(format!("{e:#}")))
            }
        }
    }
}

impl ActionInvoker for ActionExecutor {
    fn invoke(
        &self,
        action_id: &str,
        ctx: &PluginActionContext,
    ) -> Result<Dynamic, Box<EvalAltResult>> {
        let id = NamespacedID::parse(action_id).map_err(|e| {
            Box::<EvalAltResult>::from(format!("invalid action id `{action_id}`: {e}"))
        })?;
        self.execute(&id, ctx, true)
    }
}

/// 上書き要素の配列を検証します。
fn parse_override_rules(items: &[FieldValue]) -> anyhow::Result<Vec<PlacementRule>> {
    items.iter().map(parse_override_rule).collect()
}

/// パッチ形式（`{ add, remove, set }`）を定義側 placements へ適用します。
///
/// 適用順序は remove → set → add です。`remove` は where が一致する
/// ルールを全て外し、`set` は where が一致するルールを全て差し替え
/// （無ければ追加）、`add` は同じ where が既にあれば何もしません
/// （既存の `when` を残すため。条件を変えたいときは `set` を使います）。
fn apply_placement_patch(
    base: &[PlacementRule],
    patch: &BTreeMap<String, FieldValue>,
) -> anyhow::Result<Vec<PlacementRule>> {
    for key in patch.keys() {
        if key != "add" && key != "remove" && key != "set" {
            anyhow::bail!("unknown placements patch key `{key}`: expected add, remove or set");
        }
    }
    let mut rules = base.to_vec();
    if let Some(value) = patch.get("remove") {
        let FieldValue::Array(items) = value else {
            anyhow::bail!("placements patch `remove` must be an array of placement names");
        };
        for item in items {
            let FieldValue::String(text) = item else {
                anyhow::bail!("placements patch `remove` must be an array of placement names");
            };
            // `menu:file` 形式ならそのメニューだけ、`menu` なら
            // メニュー配置全部を外します。
            if let Some(menu) = text.strip_prefix("menu:") {
                let menu = normalize_menu_id(menu)?;
                rules.retain(|rule| rule.menu.as_deref() != Some(menu.as_str()));
            } else {
                let placement = parse_placement(text)?;
                rules.retain(|rule| rule.placement != placement);
            }
        }
    }
    if let Some(value) = patch.get("set") {
        let FieldValue::Array(items) = value else {
            anyhow::bail!("placements patch `set` must be an array");
        };
        for rule in parse_override_rules(items)? {
            rules.retain(|existing| !same_placement_target(existing, &rule));
            rules.push(rule);
        }
    }
    if let Some(value) = patch.get("add") {
        let FieldValue::Array(items) = value else {
            anyhow::bail!("placements patch `add` must be an array");
        };
        for rule in parse_override_rules(items)? {
            if !rules
                .iter()
                .any(|existing| same_placement_target(existing, &rule))
            {
                rules.push(rule);
            }
        }
    }
    Ok(rules)
}

/// 設定値をアクション上書きへ解決します。不正なフィールドはその
/// フィールドだけ無視して定義側へ戻し、理由をエラー一覧へ返します。
/// 存在しないアクション ID への上書きは無視します（設定からは
/// 消しません）が、無言にはせずエラー一覧へ残して診断に出します。
fn resolve_action_overrides(
    value: Option<FieldValue>,
    registry: &ActionRegistry,
) -> (HashMap<NamespacedID, ActionOverride>, Vec<EsotereelError>) {
    let mut overrides = HashMap::new();
    let mut errors = Vec::new();
    let Some(FieldValue::Map(map)) = value else {
        return (overrides, errors);
    };
    for (id_text, value) in map {
        let id = match NamespacedID::parse(&id_text) {
            Ok(id) => id,
            Err(error) => {
                errors.push(EsotereelError::ActionOverrideInvalid {
                    action_id: None,
                    action_id_text: id_text,
                    field: None,
                    reason: Box::new(error),
                });
                continue;
            }
        };
        let Some(spec) = registry.get(&id) else {
            errors.push(EsotereelError::ActionOverrideInvalid {
                action_id: Some(id.clone()),
                action_id_text: id.full().to_string(),
                field: None,
                reason: Box::new(EsotereelError::InvalidInput(
                    "action does not exist; override is kept in settings but ignored".to_string(),
                )),
            });
            continue;
        };
        let FieldValue::Map(fields) = value else {
            errors.push(EsotereelError::ActionOverrideInvalid {
                action_id: Some(id.clone()),
                action_id_text: id.full().to_string(),
                field: None,
                reason: Box::new(EsotereelError::InvalidInput(
                    "value must be a table".to_string(),
                )),
            });
            continue;
        };
        let mut over = ActionOverride::default();
        for (field, value) in &fields {
            let result: anyhow::Result<()> = (|| {
                match field.as_str() {
                    "key" => {
                        let FieldValue::String(text) = value else {
                            anyhow::bail!("`key` must be a string");
                        };
                        over.key = Some(text.clone());
                    }
                    "placements" => {
                        // 配列は完全置換、テーブルは定義側へのパッチ適用です。
                        over.placements = Some(match value {
                            FieldValue::Array(items) => parse_override_rules(items)?,
                            FieldValue::Map(patch) => {
                                apply_placement_patch(&spec.placements, patch)?
                            }
                            _ => anyhow::bail!(
                                "`placements` must be an array or a `{{ add, remove, set }}` table"
                            ),
                        });
                    }
                    "category" => {
                        let FieldValue::String(text) = value else {
                            anyhow::bail!("`category` must be a string");
                        };
                        over.category =
                            Some(esotereel_lib::plugin::action::normalize_category(text)?);
                    }
                    "label" => {
                        let FieldValue::String(text) = value else {
                            anyhow::bail!("`label` must be a string");
                        };
                        if text.trim().is_empty() {
                            anyhow::bail!("`label` must not be empty");
                        }
                        over.label = Some(text.clone());
                    }
                    "icon" => {
                        let FieldValue::String(text) = value else {
                            anyhow::bail!("`icon` must be a string");
                        };
                        over.icon = Some(text.clone());
                    }
                    other => anyhow::bail!(
                        "unknown override field `{other}`: expected key, placements, category, label or icon"
                    ),
                }
                Ok(())
            })();
            if let Err(error) = result {
                errors.push(EsotereelError::ActionOverrideInvalid {
                    action_id: Some(id.clone()),
                    action_id_text: id.full().to_string(),
                    field: Some(field.clone()),
                    reason: Box::new(EsotereelError::from_anyhow(&error)),
                });
            }
        }
        overrides.insert(id, over);
    }
    (overrides, errors)
}

impl ClientState {
    /// アクション上書き（`core:actions.overrides`）を解決します。
    /// 参照時に解決するので設定変更が即時反映されます。
    fn action_overrides(
        &self,
        registry: &ActionRegistry,
    ) -> anyhow::Result<(HashMap<NamespacedID, ActionOverride>, Vec<EsotereelError>)> {
        Ok(resolve_action_overrides(
            self.settings_get_value(OVERRIDES_KEY)?,
            registry,
        ))
    }

    fn keybinding_overrides(
        &self,
        registry: &ActionRegistry,
    ) -> anyhow::Result<BTreeMap<String, String>> {
        let (overrides, _) = self.action_overrides(registry)?;
        Ok(overrides
            .into_iter()
            .filter_map(|(id, over)| over.key.map(|key| (id.full().to_string(), key)))
            .collect())
    }

    fn action_info(
        &self,
        spec: &ActionSpec,
        placements: &[PlacementRule],
        over: Option<&ActionOverride>,
        keys: &HashMap<NamespacedID, String>,
    ) -> ActionInfo {
        ActionInfo {
            id: spec.id.full().to_string(),
            label: over
                .and_then(|over| over.label.clone())
                .unwrap_or_else(|| spec.label.clone()),
            tooltip: spec.tooltip.clone(),
            icon: over
                .and_then(|over| over.icon.clone())
                .unwrap_or_else(|| spec.icon.clone().unwrap_or_default()),
            action_type: spec.action_type.as_str().to_string(),
            placements: {
                let mut names: Vec<String> = Vec::new();
                for rule in placements {
                    let name = AsRef::<str>::as_ref(&rule.placement).to_string();
                    if !names.contains(&name) {
                        names.push(name);
                    }
                }
                names
            },
            category: over
                .and_then(|over| over.category.clone())
                .unwrap_or_else(|| spec.category.clone()),
            default_key: spec.default_key.clone().unwrap_or_default(),
            key: keys.get(&spec.id).cloned().unwrap_or_default(),
            default_label: spec.label.clone(),
            default_category: spec.category.clone(),
            default_icon: spec.icon.clone().unwrap_or_default(),
            overridden_fields: {
                let mut fields = Vec::new();
                if let Some(over) = over {
                    if over.key.is_some() {
                        fields.push("key".to_string());
                    }
                    if over.placements.is_some() {
                        fields.push("placements".to_string());
                    }
                    if over.category.is_some() {
                        fields.push("category".to_string());
                    }
                    if over.label.is_some() {
                        fields.push("label".to_string());
                    }
                    if over.icon.is_some() {
                        fields.push("icon".to_string());
                    }
                }
                fields
            },
            placement_entries: placements.iter().map(placement_entry).collect(),
            default_placement_entries: spec.placements.iter().map(placement_entry).collect(),
            menu_group: String::new(),
        }
    }

    fn current_keys(
        &self,
        registry: &ActionRegistry,
    ) -> anyhow::Result<std::collections::HashMap<NamespacedID, String>> {
        registry.keybinding_by_action(&self.keybinding_overrides(registry)?)
    }

    /// 全アクション定義（現在のキー割り当て付き）を返します。
    pub fn actions_all(&self) -> Result<Vec<ActionInfo>, EsotereelError> {
        let store = self.actions_arc();
        let store = store.read_or_err().typed()?;
        let keys = self.current_keys(&store.registry).typed()?;
        let (overrides, _) = self.action_overrides(&store.registry).typed()?;
        Ok(store
            .registry
            .actions()
            .iter()
            .map(|spec| {
                self.action_info(
                    spec,
                    effective_placements(spec, &overrides),
                    overrides.get(&spec.id),
                    &keys,
                )
            })
            .collect())
    }

    /// 指定 placement のレイアウト順にアクション定義を返します。
    /// レイアウトは設定（プロジェクト層がユーザー層を上書き）で決まり、
    /// 未設定なら登録順です。保存済みレイアウトに残った未知の id や
    /// その placement を宣言しなくなった action は、警告を出して
    /// 読み飛ばします（配置が廃止されてもツールバー全体を落としません）。
    /// `tags` はメニュー対象のタグ名（`clip` / `layer` / `folder` /
    /// `asset` / `empty`）です。placements の `when` 条件が偽の
    /// アクションは返しません。レイアウト（並び順）とは直交します。
    pub fn actions_for_placement(
        &self,
        placement: &str,
        tags: &[String],
    ) -> Result<Vec<ActionInfo>, EsotereelError> {
        let placement = parse_placement(placement).typed()?;
        let tags = placement_tag_set(tags);
        let store = self.actions_arc();
        let store = store.read_or_err().typed()?;
        let keys = self.current_keys(&store.registry).typed()?;
        let (overrides, _) = self.action_overrides(&store.registry).typed()?;
        let vocab = self.vocab.read_or_err().typed()?;
        let ids = match self.settings_get_value(&placement.layout_key())? {
            Some(FieldValue::Array(items)) => {
                let mut ids = Vec::new();
                for item in items {
                    let FieldValue::String(text) = item else {
                        return Err(EsotereelError::InvalidInput(
                            "action layout must be an array of action id strings".to_string(),
                        ));
                    };
                    ids.push(NamespacedID::parse(&text)?);
                }
                ids.retain(|id| {
                    let keep = store.registry.get(id).is_some_and(|spec| {
                        declares(effective_placements(spec, &overrides), placement)
                    });
                    if !keep {
                        log::warn!(
                            "ignoring stale action `{id}` in {} layout",
                            AsRef::<str>::as_ref(&placement)
                        );
                    }
                    keep
                });
                ids
            }
            // 未設定なら登録順のうち、実効 placements がこの配置を含むもの全部。
            _ => store
                .registry
                .actions()
                .iter()
                .filter(|spec| declares(effective_placements(spec, &overrides), placement))
                .map(|spec| spec.id.clone())
                .collect(),
        };
        Ok(ids
            .iter()
            .filter_map(|id| store.registry.get(id))
            .filter(|spec| {
                args_available(spec, placement, &tags, &vocab)
                    && effective_placements(spec, &overrides)
                        .iter()
                        .any(|rule| rule.placement == placement && rule.matches(&tags))
            })
            .map(|spec| {
                self.action_info(
                    spec,
                    effective_placements(spec, &overrides),
                    overrides.get(&spec.id),
                    &keys,
                )
            })
            .collect())
    }

    /// 全パネル定義を返します。
    pub fn actions_panels(&self) -> Result<Vec<PanelSpec>, EsotereelError> {
        let store = self.actions_arc();
        let store = store.read_or_err().typed()?;
        Ok(store.registry.panels().to_vec())
    }

    /// メニュー階層定義を登録順に返します。
    pub fn actions_menus(&self) -> Result<Vec<MenuInfo>, EsotereelError> {
        let store = self.actions_arc();
        let store = store.read_or_err().typed()?;
        Ok(store
            .registry
            .menus()
            .iter()
            .map(|menu: &MenuSpec| MenuInfo {
                id: menu.id.clone(),
                label: menu.label.clone(),
                parent: menu.parent_id().unwrap_or_default().to_string(),
            })
            .collect())
    }

    /// 指定メニューに入るアクションを登録順に返します。when 条件と
    /// args 宣言の表示フィルタは文脈メニューと同じ規則です。
    /// 上書き（完全置換・パッチ）も効きます。
    pub fn actions_for_menu(
        &self,
        menu_id: &str,
        tags: &[String],
    ) -> Result<Vec<ActionInfo>, EsotereelError> {
        let menu_id = normalize_menu_id(menu_id).typed()?;
        let tags = placement_tag_set(tags);
        let store = self.actions_arc();
        let store = store.read_or_err().typed()?;
        let keys = self.current_keys(&store.registry).typed()?;
        let (overrides, _) = self.action_overrides(&store.registry).typed()?;
        let vocab = self.vocab.read_or_err().typed()?;
        let mut infos = Vec::new();
        for spec in store.registry.actions() {
            let rules = effective_placements(spec, &overrides);
            let Some(rule) = rules.iter().find(|rule| {
                rule.placement == ActionPlacement::Menu
                    && rule.menu.as_deref() == Some(menu_id.as_str())
                    && rule.matches(&tags)
            }) else {
                continue;
            };
            if !args_available(spec, ActionPlacement::Menu, &tags, &vocab) {
                continue;
            }
            let mut info = self.action_info(spec, rules, overrides.get(&spec.id), &keys);
            info.menu_group = rule.group.clone().unwrap_or_default();
            infos.push(info);
        }
        Ok(infos)
    }

    /// 無効化された action / panel と、不正なアクション上書きの
    /// 理由一覧を返します。
    pub fn actions_errors(&self) -> Result<Vec<String>, EsotereelError> {
        let store = self.actions_arc();
        let store = store.read_or_err().typed()?;
        let mut errors: Vec<String> = store
            .registry
            .errors
            .iter()
            .map(ToString::to_string)
            .collect();
        let (_, override_errors) = self.action_overrides(&store.registry).typed()?;
        errors.extend(override_errors.iter().map(ToString::to_string));
        Ok(errors)
    }

    fn executor(&self) -> ActionExecutor {
        ActionExecutor {
            project: self.project_arc(),
            plugin_loader: Arc::clone(&self.common.plugin_loader),
            action_engines: self.common.action_engine_cache(),
            actions: self.actions_arc(),
        }
    }

    /// アクションを実行し、GUI が適用すべきホスト効果を返します。
    pub fn actions_execute(
        &self,
        action_id: &str,
        invocation: ActionInvocation,
    ) -> Result<Vec<GuiHostEffect>, EsotereelError> {
        let id = NamespacedID::parse(action_id)?;
        let executor = Arc::new(self.executor());
        let plugin_id = id.plugin_id();
        let (allow_cross_plugin, allow_property_read) = {
            let loader = self.common.plugin_loader.read_or_err().typed()?;
            (
                loader.plugin_allows(plugin_id, PluginPermission::CrossPlugin),
                loader.plugin_allows(plugin_id, PluginPermission::PropertyRead),
            )
        };
        let context = PluginActionContext::new(
            self.project_arc(),
            invocation.timeline_id,
            plugin_id.to_owned(),
            allow_cross_plugin,
            allow_property_read,
        )
        .with_invocation(invocation)
        .with_invoker(executor.clone());
        // 深度0の親から実行する（child 化で深度1になる）。
        let root = context.child_for_action(
            plugin_id.to_owned(),
            allow_cross_plugin,
            allow_property_read,
        );
        executor
            .execute(&id, &root, false)
            .map_err(|e| anyhow::Error::msg(e.to_string()))
            .typed()?;

        for req in &context.take_packets() {
            self.network.send(req);
        }
        let mut gui_effects = Vec::new();
        for effect in context
            .take_effects()
            .map_err(|error| anyhow::anyhow!(error))
            .typed()?
        {
            match effect {
                HostEffect::ZoomBy(factor) => gui_effects.push(GuiHostEffect::ZoomBy(factor)),
                HostEffect::TogglePlayback => gui_effects.push(GuiHostEffect::TogglePlayback),
                HostEffect::OpenPanel(panel) => {
                    gui_effects.push(GuiHostEffect::OpenPanel(panel))
                }
                HostEffect::AddClipFromFile { layer_id, position } => {
                    gui_effects.push(GuiHostEffect::AddClipFromFile {
                        timeline_id: context.timeline_id,
                        layer_id,
                        position,
                    });
                }
                HostEffect::AssetPanelNav(kind) => {
                    gui_effects.push(GuiHostEffect::AssetPanelNav(kind));
                }
                HostEffect::HostCommand(command) => {
                    gui_effects.push(GuiHostEffect::HostCommand(command));
                }
                HostEffect::Panel(request) => {
                    gui_effects.push(GuiHostEffect::Panel {
                        panel_id: request.panel,
                        operation: request.operation,
                    });
                }
            }
        }
        Ok(gui_effects)
    }

    /// キー割り当てを引いてアクションを実行します。割り当てが無ければ
    /// `None` を返し、呼び出し側は通常のキー処理へ落とせます。
    pub fn actions_execute_key(
        &self,
        key: &str,
        mut invocation: ActionInvocation,
    ) -> Result<Option<Vec<GuiHostEffect>>, EsotereelError> {
        // キーバインド経由は引数空（arg は全て unit）で、経路は
        // ctx.trigger で判別します。
        invocation.trigger = "keybinding".to_string();
        let normalized = normalize_key_binding(key).typed()?;
        let by_key = {
            let store = self.actions_arc();
            let store = store.read_or_err().typed()?;
            store
                .registry
                .resolve_keybindings(&self.keybinding_overrides(&store.registry).typed()?)
                .typed()?
        };
        let Some(id) = by_key.get(&normalized) else {
            return Ok(None);
        };
        Ok(Some(self.actions_execute(id.full(), invocation)?))
    }

    /// 指定層のレイアウトを設定します（表示・順序）。
    pub fn actions_set_layout(
        &self,
        layer: Layer,
        placement: &str,
        ids: Vec<String>,
    ) -> Result<(), EsotereelError> {
        let placement = parse_placement(placement).typed()?;
        let parsed: Vec<NamespacedID> = ids
            .iter()
            .map(|text| NamespacedID::parse(text))
            .collect::<Result<_, _>>()?;
        {
            let store = self.actions_arc();
            let store = store.read_or_err().typed()?;
            let (overrides, _) = self.action_overrides(&store.registry).typed()?;
            let mut specs = store.registry.actions().to_vec();
            for spec in &mut specs {
                if let Some(rules) = overrides
                    .get(&spec.id)
                    .and_then(|over| over.placements.as_ref())
                {
                    spec.placements = rules.clone();
                }
            }
            let mut check = ActionStore::from_plugin_actions(
                specs,
                store.registry.panels().to_vec(),
                Vec::new(),
            );
            check.set_layout(placement, parsed).typed()?;
        }
        let value = FieldValue::Array(ids.into_iter().map(FieldValue::String).collect());
        self.settings_set(layer, &placement.layout_key(), value)
    }

    /// 指定層のレイアウト設定を消します（登録順に戻ります）。
    pub fn actions_reset_layout(
        &self,
        layer: Layer,
        placement: &str,
    ) -> Result<(), EsotereelError> {
        let placement = parse_placement(placement).typed()?;
        self.settings_reset(layer, &placement.layout_key())
    }

    /// 指定層の上書きマップ生値です（他フィールドを壊さずに
    /// key だけ書き換えるため）。
    fn layer_overrides(&self, layer: Layer) -> anyhow::Result<BTreeMap<String, FieldValue>> {
        let settings = self.settings_arc();
        let settings = settings.read_or_err()?;
        match settings.layer_value(layer, OVERRIDES_KEY) {
            Some(FieldValue::Map(map)) => Ok(map),
            _ => Ok(BTreeMap::new()),
        }
    }

    fn save_layer_overrides(
        &self,
        layer: Layer,
        map: BTreeMap<String, FieldValue>,
    ) -> Result<(), EsotereelError> {
        self.settings_set(layer, OVERRIDES_KEY, FieldValue::Map(map))
    }

    /// 指定層でアクションのキー割り当てを変更します。空文字列で
    /// 割り当て解除です。実効割り当てと競合する場合は保存せず
    /// エラーにします。
    pub fn actions_set_keybinding(
        &self,
        layer: Layer,
        action_id: &str,
        key: &str,
    ) -> Result<(), EsotereelError> {
        let id = NamespacedID::parse(action_id)?;
        let normalized = if key.trim().is_empty() {
            String::new()
        } else {
            normalize_key_binding(key).typed()?
        };
        // 実効割り当てへ仮適用して競合を検証する。
        {
            let store = self.actions_arc();
            let store = store.read_or_err().typed()?;
            let mut effective = self.keybinding_overrides(&store.registry).typed()?;
            effective.insert(id.full().to_string(), normalized.clone());
            store.registry.resolve_keybindings(&effective).typed()?;
        }
        let mut layer_map = self.layer_overrides(layer).typed()?;
        let entry = layer_map
            .entry(id.full().to_string())
            .or_insert_with(|| FieldValue::Map(BTreeMap::new()));
        if !matches!(entry, FieldValue::Map(_)) {
            *entry = FieldValue::Map(BTreeMap::new());
        }
        if let FieldValue::Map(fields) = entry {
            fields.insert("key".to_string(), FieldValue::String(normalized));
        }
        self.save_layer_overrides(layer, layer_map)
    }

    /// 指定層のキー割り当て上書きを1件消します（既定に戻ります）。
    pub fn actions_reset_keybinding(
        &self,
        layer: Layer,
        action_id: &str,
    ) -> Result<(), EsotereelError> {
        self.actions_reset_override(layer, action_id, "key")
    }

    /// 指定層でアクション上書きの1フィールドを変更します。
    /// `field` は key / placements / category / label / icon です。
    /// placements の値はカンマ区切りの配置名列（`timeline_toolbar` /
    /// `menu:file` 形式）で、完全置換として保存します。残っている
    /// 配置の `when` 式とメニューの `group` は既存の実効ルールから
    /// 引き継ぎます（手書き設定のパッチ形式は編集 UI では作りません）。
    pub fn actions_set_override(
        &self,
        layer: Layer,
        action_id: &str,
        field: &str,
        value: &str,
    ) -> Result<(), EsotereelError> {
        let id = NamespacedID::parse(action_id)?;
        let stored = match field {
            "key" => {
                let normalized = if value.trim().is_empty() {
                    String::new()
                } else {
                    normalize_key_binding(value).typed()?
                };
                let store = self.actions_arc();
                let store = store.read_or_err().typed()?;
                let mut effective = self.keybinding_overrides(&store.registry).typed()?;
                effective.insert(id.full().to_string(), normalized.clone());
                store.registry.resolve_keybindings(&effective).typed()?;
                FieldValue::String(normalized)
            }
            "placements" => {
                let entries: Vec<&str> = value
                    .split(',')
                    .map(str::trim)
                    .filter(|e| !e.is_empty())
                    .collect();
                let store = self.actions_arc();
                let store = store.read_or_err().typed()?;
                // 残っている配置は既存の実効ルールを引き継ぎ、
                // `when` / `group` を落としません。
                let existing = match store.registry.get(&id) {
                    Some(spec) => {
                        let (overrides, _) = self.action_overrides(&store.registry).typed()?;
                        effective_placements(spec, &overrides).to_vec()
                    }
                    None => Vec::new(),
                };
                let items = placement_entries_override(&existing, &entries).typed()?;
                // 検証（未知メニュー等は保存前に弾く）。
                let rules = parse_override_rules(&items).typed()?;
                for rule in &rules {
                    if let Some(menu) = &rule.menu {
                        if !store.registry.has_menu(menu) {
                            return Err(EsotereelError::InvalidInput(format!(
                                "menu `{menu}` does not exist"
                            )));
                        }
                    }
                }
                FieldValue::Array(items)
            }
            "category" => FieldValue::String(normalize_category(value).typed()?),
            "label" => {
                if value.trim().is_empty() {
                    return Err(EsotereelError::InvalidInput(
                        "`label` must not be empty".to_string(),
                    ));
                }
                FieldValue::String(value.to_string())
            }
            "icon" => FieldValue::String(value.to_string()),
            other => {
                return Err(EsotereelError::InvalidInput(format!(
                    "unknown override field `{other}`: expected key, placements, category, label or icon"
                )));
            }
        };
        let mut layer_map = self.layer_overrides(layer).typed()?;
        let entry = layer_map
            .entry(id.full().to_string())
            .or_insert_with(|| FieldValue::Map(BTreeMap::new()));
        if !matches!(entry, FieldValue::Map(_)) {
            *entry = FieldValue::Map(BTreeMap::new());
        }
        if let FieldValue::Map(fields) = entry {
            fields.insert(field.to_string(), stored);
        }
        self.save_layer_overrides(layer, layer_map)
    }

    /// 指定層のアクション上書きを消します。`field` が空なら全フィールド、
    /// そうでなければそのフィールドだけ既定に戻します。
    pub fn actions_reset_override(
        &self,
        layer: Layer,
        action_id: &str,
        field: &str,
    ) -> Result<(), EsotereelError> {
        let id = NamespacedID::parse(action_id)?;
        let mut layer_map = self.layer_overrides(layer).typed()?;
        if field.is_empty() {
            layer_map.remove(id.full());
        } else if let Some(FieldValue::Map(fields)) = layer_map.get_mut(id.full()) {
            fields.remove(field);
            if fields.is_empty() {
                layer_map.remove(id.full());
            }
        }
        self.save_layer_overrides(layer, layer_map)
    }

    /// 診断表示用に、各アクションが現在の文脈でどこに出て、なぜ
    /// 出ていないかを計算します。開いたときだけ呼ぶ想定で、実行時の
    /// 警告は増やしません。`tags` は文脈タグ（右クリック対象相当）です。
    pub fn actions_diagnostics(
        &self,
        tags: &[String],
    ) -> Result<Vec<ActionDiagnostic>, EsotereelError> {
        let tags = placement_tag_set(tags);
        let store = self.actions_arc();
        let store = store.read_or_err().typed()?;
        let (overrides, override_errors) = self.action_overrides(&store.registry).typed()?;
        // 出す側が申告した語彙（診断ビュー内でのみ未知判定に使います）。
        let vocab = self.vocab.read_or_err().typed()?;
        let mut diagnostics = Vec::new();
        for spec in store.registry.actions() {
            let over = overrides.get(&spec.id);
            let rules = effective_placements(spec, &overrides);
            let mut reasons = Vec::new();
            let mut visible_in = Vec::new();
            if rules.is_empty() {
                if over.is_some_and(|over| over.placements.is_some()) {
                    reasons.push(
                        "placements is empty because of a user override (hidden everywhere)"
                            .to_string(),
                    );
                } else {
                    reasons.push(
                        "placements is empty in the definition (keybinding only)".to_string(),
                    );
                }
            }
            let empty_tags = HashSet::new();
            for rule in rules {
                let entry = placement_entry(rule);
                // 常設配置（ツールバー／ナビバー）は文脈タグなしで列挙されるため、
                // when は空タグで、args フィルタは適用なしで判定します。
                let permanent = matches!(
                    rule.placement,
                    ActionPlacement::TimelineToolbar | ActionPlacement::AssetsNav
                );
                let rule_tags = if permanent { &empty_tags } else { &tags };
                if !rule.matches(rule_tags) {
                    if let Some(when) = &rule.when {
                        reasons.push(format!(
                            "hidden in {entry}: when `{}` is false for the current context",
                            when.source()
                        ));
                        for tag in when.tags() {
                            if !vocab.has_tag(&tag) {
                                reasons.push(format!(
                                    "when in {entry} uses tag `#{tag}`, which no supplier declares"
                                ));
                            }
                        }
                    }
                    continue;
                }
                if !permanent && !args_available(spec, rule.placement, &tags, &vocab) {
                    reasons.push(format!(
                        "hidden in {entry}: declared args [{}] cannot be supplied here",
                        spec.args.join(", ")
                    ));
                    for arg in &spec.args {
                        if vocab.resolve_arg(arg).is_none() {
                            reasons.push(format!(
                                "declared arg `{arg}` is not declared by any supplier"
                            ));
                        }
                    }
                    continue;
                }
                if !visible_in.contains(&entry) {
                    visible_in.push(entry);
                }
            }
            // 定義側にあった配置が上書きで消えたもの。
            if over.is_some_and(|over| over.placements.is_some()) {
                for rule in &spec.placements {
                    let entry = placement_entry(rule);
                    if !rules.iter().any(|r| placement_entry(r) == entry) {
                        reasons.push(format!("removed from {entry} by a user override"));
                    }
                }
            }
            for error in &override_errors {
                if let EsotereelError::ActionOverrideInvalid {
                    action_id: Some(action_id),
                    ..
                } = error
                {
                    if *action_id == spec.id {
                        reasons.push(format!("invalid override ignored: {error}"));
                    }
                }
            }
            diagnostics.push(ActionDiagnostic {
                id: spec.id.full().to_string(),
                label: over
                    .and_then(|over| over.label.clone())
                    .unwrap_or_else(|| spec.label.clone()),
                visible_in,
                reasons,
            });
        }
        // 無効化されたアクション（entry 欠落・未知メニュー等）も行として出す。
        // 元の id / label を保持し、どのアクションか特定できるようにします。
        for error in &store.registry.errors {
            diagnostics.push(ActionDiagnostic {
                id: error.id.clone(),
                label: if error.label.is_empty() {
                    "(disabled)".to_string()
                } else {
                    error.label.clone()
                },
                visible_in: Vec::new(),
                reasons: vec![error.message.clone()],
            });
        }
        // 対象アクションが無い上書き（未知 ID・不正 ID）も行として出す。
        for error in &override_errors {
            if let EsotereelError::ActionOverrideInvalid {
                action_id,
                action_id_text,
                ..
            } = error
            {
                let known = action_id
                    .as_ref()
                    .is_some_and(|id| store.registry.get(id).is_some());
                if !known {
                    diagnostics.push(ActionDiagnostic {
                        id: action_id_text.clone(),
                        label: "(unknown action)".to_string(),
                        visible_in: Vec::new(),
                        reasons: vec![format!("override ignored: {error}")],
                    });
                }
            }
        }
        Ok(diagnostics)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registry() -> ActionRegistry {
        let text = r#"
[[actions]]
id = "split"
label = "Split"
script = "actions/group.rhai"
placements = ["timeline_toolbar"]
"#;
        let parsed = ActionSpec::parse_toml(text, "std", None, None).unwrap();
        ActionRegistry::from_plugin_actions(parsed.actions, Vec::new(), Vec::new())
    }

    fn placements_field(value: FieldValue) -> FieldValue {
        FieldValue::Map(BTreeMap::from([("placements".to_string(), value)]))
    }

    fn override_value(entries: Vec<(&str, FieldValue)>) -> Option<FieldValue> {
        Some(FieldValue::Map(
            entries
                .into_iter()
                .map(|(id, value)| (id.to_string(), value))
                .collect(),
        ))
    }

    #[test]
    fn placements_override_replaces_and_empty_hides() {
        let registry = registry();
        let split = NamespacedID::parse("std:split").unwrap();

        let (overrides, errors) = resolve_action_overrides(
            override_value(vec![(
                "std:split",
                placements_field(FieldValue::Array(vec![FieldValue::Map(
                    [
                        (
                            "where".to_string(),
                            FieldValue::String("timeline_context".into()),
                        ),
                        ("when".to_string(), FieldValue::String("#clip".into())),
                    ]
                    .into_iter()
                    .collect(),
                )])),
            )]),
            &registry,
        );
        assert!(errors.is_empty(), "{errors:?}");
        let rules = overrides[&split].placements.as_ref().unwrap();
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].placement, ActionPlacement::TimelineContext);
        assert!(rules[0].matches(&HashSet::from(["clip".to_string()])));
        assert!(!rules[0].matches(&HashSet::new()));

        let (overrides, errors) = resolve_action_overrides(
            override_value(vec![(
                "std:split",
                placements_field(FieldValue::Array(Vec::new())),
            )]),
            &registry,
        );
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(overrides[&split].placements.as_ref().unwrap().len(), 0);
    }

    #[test]
    fn invalid_placements_override_falls_back_with_error() {
        let registry = registry();
        let split = NamespacedID::parse("std:split").unwrap();
        for bad in [
            FieldValue::Array(vec![FieldValue::String("nowhere".into())]),
            FieldValue::String("timeline_context".into()),
        ] {
            let (overrides, errors) = resolve_action_overrides(
                override_value(vec![("std:split", placements_field(bad))]),
                &registry,
            );
            assert!(overrides[&split].placements.is_none(), "{overrides:?}");
            assert_eq!(errors.len(), 1, "{errors:?}");
        }

        // 存在しないアクションへの上書きは無視されるが、無言ではなく
        // 診断に出るようエラー一覧へ残る。
        let (overrides, errors) = resolve_action_overrides(
            override_value(vec![(
                "std:missing",
                placements_field(FieldValue::Array(vec![FieldValue::String(
                    "timeline_toolbar".into(),
                )])),
            )]),
            &registry,
        );
        assert!(overrides.is_empty());
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(matches!(
            &errors[0],
            EsotereelError::ActionOverrideInvalid {
                action_id: Some(id),
                ..
            } if id.full() == "std:missing"
        ));
    }

    fn patch_value(entries: Vec<(&str, FieldValue)>) -> FieldValue {
        FieldValue::Map(
            entries
                .into_iter()
                .map(|(key, value)| (key.to_string(), value))
                .collect(),
        )
    }

    fn rule_table(where_: &str, when: Option<&str>) -> FieldValue {
        let mut map =
            BTreeMap::from([("where".to_string(), FieldValue::String(where_.to_string()))]);
        if let Some(when) = when {
            map.insert("when".to_string(), FieldValue::String(when.to_string()));
        }
        FieldValue::Map(map)
    }

    #[test]
    fn placements_patch_add_remove_set() {
        // 定義側: timeline_context（#clip 条件付き）だけ。
        let text = r##"
[[actions]]
id = "split"
label = "Split"
script = "actions/group.rhai"
placements = [{ where = "timeline_context", when = "#clip" }]
"##;
        let parsed = ActionSpec::parse_toml(text, "std", None, None).unwrap();
        let registry = ActionRegistry::from_plugin_actions(parsed.actions, Vec::new(), Vec::new());
        let split = NamespacedID::parse("std:split").unwrap();
        let resolve = |value: FieldValue| {
            resolve_action_overrides(
                override_value(vec![("std:split", placements_field(value))]),
                &registry,
            )
        };

        // add は既存の when を残したまま足す。同じ where の add は重複させない。
        let (overrides, errors) = resolve(patch_value(vec![(
            "add",
            FieldValue::Array(vec![
                FieldValue::String("timeline_toolbar".into()),
                rule_table("timeline_context", None),
            ]),
        )]));
        assert!(errors.is_empty(), "{errors:?}");
        let rules = overrides[&split].placements.as_ref().unwrap();
        assert_eq!(rules.len(), 2);
        assert!(rules.iter().any(|rule| {
            rule.placement == ActionPlacement::TimelineContext
                && rule.matches(&HashSet::from(["clip".to_string()]))
                && !rule.matches(&HashSet::new())
        }));

        // remove → set → add の順で適用される。
        let (overrides, errors) = resolve(patch_value(vec![
            (
                "remove",
                FieldValue::Array(vec![FieldValue::String("timeline_context".into())]),
            ),
            (
                "set",
                FieldValue::Array(vec![rule_table("assets_context", Some("#asset"))]),
            ),
            (
                "add",
                FieldValue::Array(vec![FieldValue::String("timeline_context".into())]),
            ),
        ]));
        assert!(errors.is_empty(), "{errors:?}");
        let rules = overrides[&split].placements.as_ref().unwrap();
        assert_eq!(rules.len(), 2);
        assert!(declares(rules, ActionPlacement::AssetsContext));
        assert!(rules.iter().any(|rule| {
            rule.placement == ActionPlacement::TimelineContext && rule.matches(&HashSet::new())
        }));

        // set は既存の where を差し替える（when の付け替え）。
        let (overrides, errors) = resolve(patch_value(vec![(
            "set",
            FieldValue::Array(vec![rule_table("timeline_context", Some("#layer"))]),
        )]));
        assert!(errors.is_empty(), "{errors:?}");
        let rules = overrides[&split].placements.as_ref().unwrap();
        assert_eq!(rules.len(), 1);
        assert!(!rules[0].matches(&HashSet::from(["clip".to_string()])));
        assert!(rules[0].matches(&HashSet::from(["layer".to_string()])));

        // 不正なパッチはそのアクションだけ無視される。
        for bad in [
            patch_value(vec![("append", FieldValue::Array(Vec::new()))]),
            patch_value(vec![(
                "remove",
                FieldValue::Array(vec![FieldValue::String("nowhere".into())]),
            )]),
            patch_value(vec![("add", FieldValue::String("timeline_toolbar".into()))]),
        ] {
            let (overrides, errors) = resolve(bad);
            assert!(overrides[&split].placements.is_none(), "{overrides:?}");
            assert_eq!(errors.len(), 1, "{errors:?}");
        }
    }

    #[test]
    fn args_declaration_filters_context_listing() {
        let text = r#"
[[actions]]
id = "split"
label = "Split"
script = "actions/group.rhai"
args = ["clip", "time"]
placements = ["timeline_context"]
"#;
        let parsed = ActionSpec::parse_toml(text, "std", None, None).unwrap();
        let spec = &parsed.actions[0];
        // GUI の申告に相当する語彙レジストリを用意する。
        let mut vocab = VocabRegistry::default();
        vocab.register(
            Vec::new(),
            vec![
                crate::vocab::ActionArgDefinition {
                    name: "clip".to_string(),
                    source: "gui".to_string(),
                    supplied_when_tags: vec!["clip".to_string()],
                    supplied_in_placements: Vec::new(),
                },
                crate::vocab::ActionArgDefinition {
                    name: "time".to_string(),
                    source: "gui".to_string(),
                    supplied_when_tags: Vec::new(),
                    supplied_in_placements: vec![
                        "timeline_toolbar".to_string(),
                        "timeline_context".to_string(),
                    ],
                },
            ],
        );
        let clip_tags: HashSet<String> = ["clip".to_string()].into_iter().collect();
        let layer_tags: HashSet<String> = ["layer".to_string()].into_iter().collect();
        assert!(args_available(
            spec,
            ActionPlacement::TimelineContext,
            &clip_tags,
            &vocab
        ));
        assert!(!args_available(
            spec,
            ActionPlacement::TimelineContext,
            &layer_tags,
            &vocab
        ));
        // タグなし（ツールバー等の常設表示）ではフィルタしない。
        assert!(args_available(
            spec,
            ActionPlacement::TimelineToolbar,
            &HashSet::new(),
            &vocab
        ));
    }

    #[test]
    fn action_overrides_unified_fields() {
        let registry = registry();
        let split = NamespacedID::parse("std:split").unwrap();
        let (overrides, errors) = resolve_action_overrides(
            override_value(vec![(
                "std:split",
                patch_value(vec![
                    ("key", FieldValue::String("Ctrl+Shift+S".into())),
                    ("category", FieldValue::String("My / Clips".into())),
                    ("label", FieldValue::String("Cut".into())),
                    ("icon", FieldValue::String(":/icons/cut.svg".into())),
                    // 不正フィールドはそのフィールドだけ無視される。
                    ("bogus", FieldValue::String("x".into())),
                ]),
            )]),
            &registry,
        );
        assert_eq!(errors.len(), 1, "{errors:?}");
        let over = &overrides[&split];
        assert_eq!(over.key.as_deref(), Some("Ctrl+Shift+S"));
        assert_eq!(over.category.as_deref(), Some("My/Clips"));
        assert_eq!(over.label.as_deref(), Some("Cut"));
        assert_eq!(over.icon.as_deref(), Some(":/icons/cut.svg"));
        assert!(over.placements.is_none());
    }

    #[test]
    fn override_error_detail_attributes_exact_action_id() {
        // ID が部分文字列関係（core:cut と core:cut_all）でも、
        // エラー詳細の action_id で正確に帰属できること。
        let text = r#"
[[actions]]
id = "cut"
label = "Cut"
script = "actions/group.rhai"
placements = ["timeline_toolbar"]

[[actions]]
id = "cut_all"
label = "Cut All"
script = "actions/group.rhai"
placements = ["timeline_toolbar"]
"#;
        let parsed = ActionSpec::parse_toml(text, "core", None, None).unwrap();
        let registry = ActionRegistry::from_plugin_actions(parsed.actions, Vec::new(), Vec::new());
        let (_, errors) = resolve_action_overrides(
            override_value(vec![(
                "core:cut_all",
                placements_field(FieldValue::String("timeline_context".into())),
            )]),
            &registry,
        );
        assert_eq!(errors.len(), 1, "{errors:?}");
        let EsotereelError::ActionOverrideInvalid {
            action_id, field, ..
        } = &errors[0]
        else {
            panic!("expected ActionOverrideInvalid, got {:?}", errors[0]);
        };
        assert_eq!(
            action_id.as_ref().map(|id| id.full().to_string()),
            Some("core:cut_all".to_string())
        );
        assert_eq!(field.as_deref(), Some("placements"));
        assert!(
            errors[0]
                .to_string()
                .starts_with("action override `placements` for `core:cut_all` ignored: "),
            "{}",
            errors[0]
        );
    }

    #[test]
    fn placement_entries_override_keeps_when_and_group() {
        let existing = vec![
            PlacementRule::parse_full("timeline_context", Some("#clip"), None, None).unwrap(),
            PlacementRule::parse_full("menu", None, Some("window"), Some("panels")).unwrap(),
            PlacementRule::parse("timeline_toolbar", None).unwrap(),
        ];
        // timeline_toolbar のチェックを外し、assets_context を新規追加。
        let items = placement_entries_override(
            &existing,
            &["timeline_context", "menu:window", "assets_context"],
        )
        .unwrap();
        let rules = parse_override_rules(&items).unwrap();
        assert_eq!(rules.len(), 3);
        assert!(rules[0].matches(&HashSet::from(["clip".to_string()])));
        assert!(!rules[0].matches(&HashSet::new()));
        assert_eq!(rules[1].menu.as_deref(), Some("window"));
        assert_eq!(rules[1].group.as_deref(), Some("panels"));
        assert_eq!(rules[2].placement, ActionPlacement::AssetsContext);
        assert!(rules[2].when.is_none());
    }
}
