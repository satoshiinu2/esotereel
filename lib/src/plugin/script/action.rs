use std::sync::{Arc, Mutex, RwLock};

use crate::{
    plugin::property::PropertyPath,
    project::{Project, ids::TimelineId},
    requests::Request,
    util::result::{LockExt, MutexExt},
};

use super::project::PluginProjectContext;

/// プラグインスクリプトからアクションを呼び出すためのコンテキスト
pub struct PluginActionContext {
    project: Arc<RwLock<Option<Project>>>,
    pub timeline_id: TimelineId,
    packets: Arc<Mutex<Vec<Request>>>,
    /// スクリプトを実行しているプラグインの ID（権限チェック用）。
    plugin_id: String,
    /// `cross_plugin` 権限の有無。他プラグイン所有のプロパティへの
    /// 書き込みを許可するか。
    allow_cross_plugin: bool,
    /// `property_read` 権限の有無。他プラグイン所有のプロパティの
    /// 読み取りを許可するか。
    allow_property_read: bool,
}

impl Clone for PluginActionContext {
    fn clone(&self) -> Self {
        Self {
            project: Arc::clone(&self.project),
            timeline_id: self.timeline_id,
            packets: Arc::clone(&self.packets),
            plugin_id: self.plugin_id.clone(),
            allow_cross_plugin: self.allow_cross_plugin,
            allow_property_read: self.allow_property_read,
        }
    }
}

impl PluginActionContext {
    pub fn new(
        project: Arc<RwLock<Option<Project>>>,
        timeline_id: TimelineId,
        plugin_id: String,
        allow_cross_plugin: bool,
        allow_property_read: bool,
    ) -> Self {
        Self {
            project,
            timeline_id,
            packets: Arc::new(Mutex::new(Vec::new())),
            plugin_id,
            allow_cross_plugin,
            allow_property_read,
        }
    }

    /// 書き込みリクエスト発行用のサブコンテキストを返します。
    ///
    /// 共有のパケットベクタを使うため、ここで発行したリクエストは
    /// `take_packets` で回収されます。
    pub fn project(&self) -> PluginProjectContext {
        PluginProjectContext::new(
            self.timeline_id,
            Arc::clone(&self.packets),
            self.plugin_id.clone(),
            self.allow_cross_plugin,
        )
    }

    pub fn take_packets(&self) -> Vec<Request> {
        match self.packets.lock_or_err() {
            Ok(mut guard) => std::mem::take(&mut *guard),
            Err(_) => {
                log::warn!("packets lock poisoned");
                Vec::new()
            }
        }
    }

    /// クリップのプロパティをパス指定で取得します。
    ///
    /// Rhai スクリプトから `get_property(clip_id, "std:media#media/source_offset")` のように
    /// 呼び出し、`set_property` が受け付けるのと同じ表現の値を返します。
    /// パスが指す値が存在しない場合は unit を返します。
    ///
    /// 自プラグインが所有するプロパティの読み取りは無条件に許可し、
    /// 他プラグインが所有するプロパティは `property_read` 権限がなければ拒否します。
    pub fn get_clip_property(
        &self,
        clip_id: u64,
        path: &str,
    ) -> Result<rhai::Dynamic, Box<rhai::EvalAltResult>> {
        let prop_path = PropertyPath::parse(path).map_err(|e| {
            Box::<rhai::EvalAltResult>::from(format!("invalid property path `{path}`: {e}"))
        })?;

        let owner_plugin = prop_path.root().owner().plugin_id();
        if owner_plugin != self.plugin_id && !self.allow_property_read {
            return Err(Box::<rhai::EvalAltResult>::from(format!(
                "permission denied: reading properties of plugin `{owner_plugin}` requires the `property_read` permission"
            )));
        }

        let project_guard = self
            .project
            .read_or_err()
            .map_err(|_| Box::<rhai::EvalAltResult>::from("project lock poisoned"))?;
        let project = project_guard
            .as_ref()
            .ok_or_else(|| Box::<rhai::EvalAltResult>::from("project not found"))?;

        let timeline = project
            .timeline_ref(self.timeline_id)
            .ok_or_else(|| Box::<rhai::EvalAltResult>::from("timeline not found"))?;

        let clip = timeline
            .get_clip(clip_id)
            .ok_or_else(|| Box::<rhai::EvalAltResult>::from(format!("clip {clip_id} not found")))?;

        Ok(clip
            .get_property_path(&prop_path)
            .map_or(rhai::Dynamic::UNIT, super::bridge::field_value_to_dynamic))
    }
}

/// ActionContext 型と読み取り API（`ctx.get_property`）を登録する。
///
/// 読み取りは直接行い、書き込みは `ctx.project.request_*` 経由で行う。
/// `get_property` は自プラグインの読み取りに権限が要らないため常時登録し、
/// 他プラグインの読み取りは実行時に `property_read` でゲートする。
pub(super) fn register_action_api(engine: &mut rhai::Engine) {
    engine.register_type_with_name::<PluginActionContext>("ActionContext");

    engine.register_fn(
        "get_property",
        |ctx: &mut PluginActionContext, clip_id: u64, path: &str| {
            ctx.get_clip_property(clip_id, path)
        },
    );
}
