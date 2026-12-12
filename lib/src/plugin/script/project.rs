use std::sync::{Arc, Mutex};

use crate::{
    plugin::{PluginManifest, PluginPermission, script::action::PluginActionContext},
    project::ids::TimelineId,
    requests::Request,
    util::result::MutexExt,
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
    // Used by request_set_clip_property_value (next commit) for the
    // cross_plugin owner check.
    #[allow(dead_code)]
    plugin_id: String,
    #[allow(dead_code)]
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
}

#[cfg(test)]
#[path = "../../../tests/unit/plugin/script/project_tests.rs"]
mod tests;
