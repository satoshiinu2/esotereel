//! アクション実行器です。スクリプト実行と `ctx.actions` の
//! 入れ子呼び出し（権限チェック・再帰深度管理）を担います。

use esotereel_lib::util::result::EsotereelError;
use std::sync::{Arc, RwLock};

use esotereel_lib::{
    plugin::{
        NamespacedID, PluginLoader, PluginPermission,
        action::{
            ActionSpec, ActionStore, ActionType, normalize_key_binding,
        },
        script::{
            Dynamic, EvalAltResult,
            action::{ActionInvocation, ActionInvoker, HostEffect, PluginActionContext},
        },
    },
    project::Project,
    state::{ActionEngineCache, CommonState},
    util::result::LockExt,
};

use crate::{error::TypedResult, state::ClientState};

use super::info::GuiHostEffect;

pub(super) struct ActionExecutor {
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

impl ClientState {
    fn executor(&self) -> ActionExecutor {
        ActionExecutor {
            project: self.project_arc(),
            plugin_loader: Arc::clone(&self.common.plugin_loader),
            action_engines: self.common.action_engine_cache(),
            actions: self.actions_arc(),
        }
    }

    // 未知パネル ID の検証。申告前（レジストリ空）は誤検知回避で素通し。
    // 効果は従来通り GUI へ渡し、ここでは StatusBar 級で報告のみ
    fn report_unknown_panel(&self, panel: &NamespacedID) {
        let known = match self.panels.read_or_err() {
            Ok(registry) => registry.list().is_empty() || registry.resolve(panel).is_some(),
            Err(_) => true,
        };
        if !known {
            self.report_async_error(EsotereelError::InvalidInput(format!(
                "unknown panel `{panel}`"
            )));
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
                    self.report_unknown_panel(&panel);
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
                    self.report_unknown_panel(&request.panel);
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
}
