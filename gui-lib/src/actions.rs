//! アクションの型付き API です。
//!
//! レイアウト解決・キー割り当て解決・アクション実行はここに置き、
//! C ABI 側は定義を C 構造体へ詰めるだけにします。実行は
//! クライアントだけで行い、スクリプトが積んだリクエストを
//! サーバーへ送ります。

use esotereel_lib::util::result::EsotereelError;
use std::{
    collections::BTreeMap,
    str::FromStr,
    sync::{Arc, RwLock},
};

use esotereel_lib::{
    plugin::{
        NamespacedID, PluginLoader, PluginPermission,
        action::{
            ActionPlacement, ActionRegistry, ActionSpec, ActionStore, ActionType, PanelSpec,
            EnumSet, PlacementTag, VariantArray, normalize_key_binding,
        },
        property::value::FieldValue,
        script::{
            Dynamic, EvalAltResult,
            action::{ActionInvocation, ActionInvoker, HostEffect, PluginActionContext},
        },
        settings::{Layer, declared},
    },
    project::{Project, ids::TimelineId},
    state::{ActionEngineCache, CommonState},
    util::result::LockExt,
};

use crate::state::ClientState;

/// C ABI 側が変換に使う型の再エクスポートです。
pub use esotereel_lib::plugin::action::{
    ActionSpec as ActionSpecExport, PanelSpec as PanelSpecExport,
};
pub use esotereel_lib::plugin::script::action::ActionInvocation as ActionInvocationExport;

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

fn parse_placement_tags(tags: &[String]) -> anyhow::Result<EnumSet<PlacementTag>> {
    let mut set = EnumSet::empty();
    for tag in tags {
        let parsed = PlacementTag::from_str(tag).map_err(|_| {
            anyhow::anyhow!(
                "unknown placement tag `{tag}`: expected {}",
                PlacementTag::VARIANTS
                    .iter()
                    .map(|variant| AsRef::<str>::as_ref(variant))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })?;
        set.insert(parsed);
    }
    Ok(set)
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
    pub default_key: String,
    /// 現在のキー割り当て。未割り当てなら空文字列。
    pub key: String,
}

/// GUI が適用するホスト効果です。
#[derive(Debug, Clone, PartialEq)]
pub enum GuiHostEffect {
    ZoomBy(f64),
    TogglePlayback,
    OpenPanel(String),
    AddClipFromFile {
        timeline_id: TimelineId,
        layer_id: u64,
        position: i64,
    },
    /// アセットパネルの表示移動（"back" / "forward" / "up" / "toggle_view"）。
    AssetPanelNav(String),
}

const KEYBINDINGS_KEY: &NamespacedID = &declared::ACTIONS_KEYBINDINGS;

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
                script
                    .call::<Dynamic>(&engine, &spec.entry, (ctx,))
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
        self.execute(&id, ctx)
    }
}

impl ClientState {
    fn keybinding_overrides(&self) -> anyhow::Result<BTreeMap<String, String>> {
        let value = self.settings_get_value(KEYBINDINGS_KEY)?;
        let mut out = BTreeMap::new();
        if let Some(FieldValue::Map(map)) = value {
            for (id, value) in map {
                if let FieldValue::String(key) = value {
                    out.insert(id, key);
                }
            }
        }
        Ok(out)
    }

    fn action_info(
        &self,
        spec: &ActionSpec,
        keys: &std::collections::HashMap<NamespacedID, String>,
    ) -> ActionInfo {
        ActionInfo {
            id: spec.id.full().to_string(),
            label: spec.label.clone(),
            tooltip: spec.tooltip.clone(),
            icon: spec.icon.clone().unwrap_or_default(),
            action_type: spec.action_type.as_str().to_string(),
            placements: {
                let mut names: Vec<String> = Vec::new();
                for rule in &spec.placements {
                    let name = AsRef::<str>::as_ref(&rule.placement).to_string();
                    if !names.contains(&name) {
                        names.push(name);
                    }
                }
                names
            },
            default_key: spec.default_key.clone().unwrap_or_default(),
            key: keys.get(&spec.id).cloned().unwrap_or_default(),
        }
    }

    fn current_keys(
        &self,
        registry: &ActionRegistry,
    ) -> anyhow::Result<std::collections::HashMap<NamespacedID, String>> {
        registry.keybinding_by_action(&self.keybinding_overrides()?)
    }

    /// 全アクション定義（現在のキー割り当て付き）を返します。
    pub fn actions_all(&self) -> anyhow::Result<Vec<ActionInfo>> {
        let store = self.actions_arc();
        let store = store.read_or_err()?;
        let keys = self.current_keys(&store.registry)?;
        Ok(store
            .registry
            .actions()
            .iter()
            .map(|spec| self.action_info(spec, &keys))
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
    ) -> anyhow::Result<Vec<ActionInfo>> {
        let placement = parse_placement(placement)?;
        let tags = parse_placement_tags(tags)?;
        let store = self.actions_arc();
        let store = store.read_or_err()?;
        let keys = self.current_keys(&store.registry)?;
        let ids = match self.settings_get_value(&placement.layout_key())? {
            Some(FieldValue::Array(items)) => {
                let mut ids = Vec::new();
                for item in items {
                    let FieldValue::String(text) = item else {
                        anyhow::bail!(EsotereelError::InvalidInput(
                            "action layout must be an array of action id strings".to_string()
                        ));
                    };
                    ids.push(NamespacedID::parse(&text)?);
                }
                ids.retain(|id| {
                    let keep = store
                        .registry
                        .get(id)
                        .is_some_and(|spec| spec.declares_placement(placement));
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
            _ => store.get_layout(placement),
        };
        Ok(ids
            .iter()
            .filter_map(|id| store.registry.get(id))
            .filter(|spec| spec.visible_in(placement, tags))
            .map(|spec| self.action_info(spec, &keys))
            .collect())
    }

    /// 全パネル定義を返します。
    pub fn actions_panels(&self) -> anyhow::Result<Vec<PanelSpec>> {
        let store = self.actions_arc();
        let store = store.read_or_err()?;
        Ok(store.registry.panels().to_vec())
    }

    /// 無効化された action / panel の理由一覧を返します。
    pub fn actions_errors(&self) -> anyhow::Result<Vec<String>> {
        let store = self.actions_arc();
        let store = store.read_or_err()?;
        Ok(store.registry.errors.clone())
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
    ) -> anyhow::Result<Vec<GuiHostEffect>> {
        let id = NamespacedID::parse(action_id)?;
        let executor = Arc::new(self.executor());
        let plugin_id = id.plugin_id();
        let (allow_cross_plugin, allow_property_read) = {
            let loader = self.common.plugin_loader.read_or_err()?;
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
            .execute(&id, &root)
            .map_err(|e| anyhow::Error::msg(e.to_string()))?;

        for req in &context.take_packets() {
            self.network.send(req);
        }
        let mut gui_effects = Vec::new();
        for effect in context.take_effects() {
            match effect {
                HostEffect::ZoomBy(factor) => gui_effects.push(GuiHostEffect::ZoomBy(factor)),
                HostEffect::TogglePlayback => gui_effects.push(GuiHostEffect::TogglePlayback),
                HostEffect::OpenPanel(panel) => {
                    gui_effects.push(GuiHostEffect::OpenPanel(panel.full().to_string()))
                }
                HostEffect::AddClipFromFile { layer_id, position } => {
                    gui_effects.push(GuiHostEffect::AddClipFromFile {
                        timeline_id: context.timeline_id,
                        layer_id,
                        position,
                    });
                }
                HostEffect::AssetPanelNav(kind) => {
                    gui_effects.push(GuiHostEffect::AssetPanelNav(kind.as_str().to_string()));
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
        invocation: ActionInvocation,
    ) -> anyhow::Result<Option<Vec<GuiHostEffect>>> {
        let normalized = normalize_key_binding(key)?;
        let by_key = {
            let store = self.actions_arc();
            let store = store.read_or_err()?;
            store
                .registry
                .resolve_keybindings(&self.keybinding_overrides()?)?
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
    ) -> anyhow::Result<()> {
        let placement = parse_placement(placement)?;
        let parsed: Vec<NamespacedID> = ids
            .iter()
            .map(|text| NamespacedID::parse(text))
            .collect::<Result<_, _>>()?;
        {
            let store = self.actions_arc();
            let store = store.read_or_err()?;
            let mut check = ActionStore::from_plugin_actions(
                store.registry.actions().to_vec(),
                store.registry.panels().to_vec(),
                Vec::new(),
            );
            check.set_layout(placement, parsed)?;
        }
        let value = FieldValue::Array(ids.into_iter().map(FieldValue::String).collect());
        self.settings_set(layer, &placement.layout_key(), value)
    }

    /// 指定層のレイアウト設定を消します（登録順に戻ります）。
    pub fn actions_reset_layout(&self, layer: Layer, placement: &str) -> anyhow::Result<()> {
        let placement = parse_placement(placement)?;
        self.settings_reset(layer, &placement.layout_key())
    }

    fn layer_keybindings(&self, layer: Layer) -> anyhow::Result<BTreeMap<String, String>> {
        let settings = self.settings_arc();
        let settings = settings.read_or_err()?;
        let mut out = BTreeMap::new();
        if let Some(FieldValue::Map(map)) = settings.layer_value(layer, KEYBINDINGS_KEY) {
            for (id, value) in map {
                if let FieldValue::String(key) = value {
                    out.insert(id, key);
                }
            }
        }
        Ok(out)
    }

    fn save_layer_keybindings(
        &self,
        layer: Layer,
        map: BTreeMap<String, String>,
    ) -> anyhow::Result<()> {
        let value = FieldValue::Map(
            map.into_iter()
                .map(|(id, key)| (id, FieldValue::String(key)))
                .collect(),
        );
        self.settings_set(layer, KEYBINDINGS_KEY, value)
    }

    /// 指定層でアクションのキー割り当てを変更します。空文字列で
    /// 割り当て解除です。実効割り当てと競合する場合は保存せず
    /// エラーにします。
    pub fn actions_set_keybinding(
        &self,
        layer: Layer,
        action_id: &str,
        key: &str,
    ) -> anyhow::Result<()> {
        let id = NamespacedID::parse(action_id)?;
        let normalized = if key.trim().is_empty() {
            String::new()
        } else {
            normalize_key_binding(key)?
        };
        // 実効割り当てへ仮適用して競合を検証する。
        let mut effective = self.keybinding_overrides()?;
        effective.insert(id.full().to_string(), normalized.clone());
        {
            let store = self.actions_arc();
            let store = store.read_or_err()?;
            store.registry.resolve_keybindings(&effective)?;
        }
        let mut layer_map = self.layer_keybindings(layer)?;
        layer_map.insert(id.full().to_string(), normalized);
        self.save_layer_keybindings(layer, layer_map)
    }

    /// 指定層のキー割り当て上書きを1件消します（既定に戻ります）。
    pub fn actions_reset_keybinding(&self, layer: Layer, action_id: &str) -> anyhow::Result<()> {
        let id = NamespacedID::parse(action_id)?;
        let mut layer_map = self.layer_keybindings(layer)?;
        layer_map.remove(id.full());
        self.save_layer_keybindings(layer, layer_map)
    }
}
