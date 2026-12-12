use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

use rhai::Dynamic;

use crate::{
    plugin::{
        PluginManifest, PluginPermission,
        property::PropertyPath,
        script::action::PluginActionContext,
    },
    project::{
        clip::ClipBindingValue,
        command::CommandRequest,
        ids::TimelineId,
    },
    requests::Request,
    util::{
        result::MutexExt,
        rhai_type::dynamic_to_field_value,
    },
};

/// プラグインスクリプトからプロジェクトへの書き込みリクエストを発行する
/// ためのコンテキスト。`ctx.project` で渡される。
///
/// 書き込みそのものは行わない。ホストが回収した `Request` をサーバーへ
/// 送り、サーバー側でコマンド実行と履歴記録を行う。読み取りは
/// `ctx.get_property` など直接の API を使う。
#[derive(Clone)]
pub struct PluginProjectContext {
    timeline_id: TimelineId,
    packets: Arc<Mutex<Vec<Request>>>,
    plugin_id: String,
    allow_cross_plugin: bool,
}

impl PluginProjectContext {
    pub(crate) fn new(
        timeline_id: TimelineId,
        packets: Arc<Mutex<Vec<Request>>>,
        plugin_id: String,
        allow_cross_plugin: bool,
    ) -> Self {
        Self {
            timeline_id,
            packets,
            plugin_id,
            allow_cross_plugin,
        }
    }

    fn push(&self, request: Request) -> Result<(), Box<rhai::EvalAltResult>> {
        match self.packets.lock_or_err() {
            Ok(mut guard) => {
                guard.push(request);
                Ok(())
            }
            Err(_) => Err("packets lock poisoned".into()),
        }
    }

    fn timeline_id_from(&self, timeline_id: i64) -> Result<TimelineId, Box<rhai::EvalAltResult>> {
        TimelineId::try_from(timeline_id)
            .map_err(|_| Box::<rhai::EvalAltResult>::from("timeline_id must not be negative"))
    }

    /// 対象タイムラインの Undo リクエストを発行します。
    pub fn request_undo(&self) -> Result<(), Box<rhai::EvalAltResult>> {
        self.push(Request::Undo {
            timeline_id: self.timeline_id,
        })
    }

    /// タイムライン ID を明示して Undo リクエストを発行します。
    pub fn request_undo_on(
        &self,
        timeline_id: i64,
    ) -> Result<(), Box<rhai::EvalAltResult>> {
        let timeline_id = self.timeline_id_from(timeline_id)?;
        self.push(Request::Undo { timeline_id })
    }

    /// 対象タイムラインの Redo リクエストを発行します。
    pub fn request_redo(&self) -> Result<(), Box<rhai::EvalAltResult>> {
        self.push(Request::Redo {
            timeline_id: self.timeline_id,
        })
    }

    /// タイムライン ID を明示して Redo リクエストを発行します。
    pub fn request_redo_on(
        &self,
        timeline_id: i64,
    ) -> Result<(), Box<rhai::EvalAltResult>> {
        let timeline_id = self.timeline_id_from(timeline_id)?;
        self.push(Request::Redo { timeline_id })
    }

    /// クリッププロパティの値を設定するリクエストを発行します。
    ///
    /// 値の正規化規則は旧 `ctx.set_property` と同じです。クリップの
    /// 存在やスキーマの検証はサーバー側のコマンド実行で行うため、ここでは
    /// パスの構文と `cross_plugin` の所有者チェックだけを行います。
    pub fn request_set_clip_property_value(
        &self,
        clip_id: u64,
        path: &str,
        value: Dynamic,
    ) -> Result<(), Box<rhai::EvalAltResult>> {
        let prop_path = PropertyPath::parse(path).map_err(|e| {
            Box::<rhai::EvalAltResult>::from(format!("invalid property path `{path}`: {e}"))
        })?;

        let owner_plugin = prop_path.root().owner().plugin_id();
        if owner_plugin != self.plugin_id && !self.allow_cross_plugin {
            return Err(Box::<rhai::EvalAltResult>::from(format!(
                "permission denied: writing properties of plugin `{owner_plugin}` requires the `cross_plugin` permission"
            )));
        }

        let normalized = dynamic_to_field_value(value).map_err(|e| {
            Box::<rhai::EvalAltResult>::from(format!("value normalization failed: {e}"))
        })?;

        self.push_command(CommandRequest::SetClipPropertyValue {
            clip_id,
            key: prop_path,
            value: ClipBindingValue::Static(normalized),
        })
    }

    /// `CommandRequest` を1件だけ含む `Request::Command` を積みます。
    fn push_command(&self, command: CommandRequest) -> Result<(), Box<rhai::EvalAltResult>> {
        self.push(Request::Command {
            commands: VecDeque::from([(self.timeline_id, command)]),
        })
    }
}

/// `ctx.project` のゲッターと `request_*` をエンジンへ登録する。
///
/// `ctx.project` 自体と読み取り API は常時登録する。`request_undo` /
/// `request_redo` は `history` 権限がある場合だけ登録する。
pub fn register_project_api(engine: &mut rhai::Engine, manifest: &PluginManifest) {
    engine.register_type_with_name::<PluginProjectContext>("ProjectContext");
    engine.register_get(
        "project",
        |ctx: &mut PluginActionContext| ctx.project(),
    );

    if manifest.has_permission(PluginPermission::History) {
        engine.register_fn(
            "request_undo",
            |project: &mut PluginProjectContext| project.request_undo(),
        );
        engine.register_fn(
            "request_undo",
            |project: &mut PluginProjectContext, timeline_id: i64| {
                project.request_undo_on(timeline_id)
            },
        );
        engine.register_fn(
            "request_redo",
            |project: &mut PluginProjectContext| project.request_redo(),
        );
        engine.register_fn(
            "request_redo",
            |project: &mut PluginProjectContext, timeline_id: i64| {
                project.request_redo_on(timeline_id)
            },
        );
    }

    if manifest.has_permission(PluginPermission::PropertyWrite) {
        engine.register_fn(
            "request_set_clip_property_value",
            |project: &mut PluginProjectContext,
             clip_id: u64,
             path: &str,
             value: Dynamic| {
                project.request_set_clip_property_value(clip_id, path, value)
            },
        );
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/plugin/script/project_tests.rs"]
mod tests;
