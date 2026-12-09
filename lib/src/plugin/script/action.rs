use std::sync::{Arc, Mutex, RwLock};

use crate::{
    network::NetworkHandler,
    plugin::property::PropertyPath,
    project::{Project, clip::ClipBindingValue, ids::TimelineId},
    requests::Request,
    state::HostState,
    util::{
        result::{LockExt, MutexExt},
        rhai_type::dynamic_to_field_value,
    },
};

/// ネットワーク通信（パケット発行）専用のサブコンテキスト
#[deprecated = "use an alternative like PluginMessage and ProjectActionRequest instead"]
pub struct PluginNetworkContext<T> {
    pub timeline_id: TimelineId,
    packets: Arc<Mutex<Vec<T>>>,
}

impl<T> Clone for PluginNetworkContext<T> {
    fn clone(&self) -> Self {
        Self {
            timeline_id: self.timeline_id,
            packets: Arc::clone(&self.packets),
        }
    }
}
/// プラグインスクリプトからアクションを呼び出すためのコンテキスト
pub struct PluginActionContext<N: NetworkHandler> {
    project: Arc<RwLock<Option<Project>>>,
    pub timeline_id: TimelineId,
    packets: Arc<Mutex<Vec<Request>>>,
    network: Arc<N>,
    /// スクリプトを実行しているプラグインの ID（権限チェック用）。
    plugin_id: String,
    /// `cross_plugin` 権限の有無。他プラグイン所有のプロパティへの
    /// 書き込みを許可するか。
    allow_cross_plugin: bool,
    /// `property_read` 権限の有無。他プラグイン所有のプロパティの
    /// 読み取りを許可するか。
    allow_property_read: bool,
}

impl<N: NetworkHandler> Clone for PluginActionContext<N> {
    fn clone(&self) -> Self {
        Self {
            project: Arc::clone(&self.project),
            timeline_id: self.timeline_id,
            packets: Arc::clone(&self.packets),
            network: Arc::clone(&self.network),
            plugin_id: self.plugin_id.clone(),
            allow_cross_plugin: self.allow_cross_plugin,
            allow_property_read: self.allow_property_read,
        }
    }
}

impl<N: NetworkHandler> PluginActionContext<N> {
    pub fn new(
        network: Arc<N>,
        project: Arc<RwLock<Option<Project>>>,
        timeline_id: TimelineId,
        plugin_id: String,
        allow_cross_plugin: bool,
        allow_property_read: bool,
    ) -> Self {
        Self {
            project,
            timeline_id,
            network,
            packets: Arc::new(Mutex::new(Vec::new())),
            plugin_id,
            allow_cross_plugin,
            allow_property_read,
        }
    }

    pub fn network(&self) -> PluginNetworkContext<Request> {
        PluginNetworkContext {
            timeline_id: self.timeline_id,
            packets: Arc::clone(&self.packets),
        }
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

    /// クリップのプロパティをパス指定で設定します。
    ///
    /// Rhai スクリプトから `set_property(clip_id, "std:media#media/source_offset", 100)` のように
    /// 呼び出し、値を型に応じて正規化（int⇄float 相互変換、文字列→数値パース、bool パースなど）
    /// した上でクリッププロパティに書き込みます。
    pub fn set_clip_property(
        &self,
        clip_id: u64,
        path: &str,
        value: rhai::Dynamic,
    ) -> Result<(), Box<rhai::EvalAltResult>> {
        let prop_path = PropertyPath::parse(path).map_err(|e| {
            Box::<rhai::EvalAltResult>::from(format!("invalid property path `{path}`: {e}"))
        })?;

        // 他プラグインが所有するプロパティへの書き込みは `cross_plugin`
        // 権限がなければ拒否する（自プラグインのプロパティは対象外）。
        let owner_plugin = prop_path.root().owner().plugin_id();
        if owner_plugin != self.plugin_id && !self.allow_cross_plugin {
            return Err(Box::<rhai::EvalAltResult>::from(format!(
                "permission denied: writing properties of plugin `{owner_plugin}` requires the `cross_plugin` permission"
            )));
        }

        let normalized = dynamic_to_field_value(value).map_err(|e| {
            Box::<rhai::EvalAltResult>::from(format!("value normalization failed: {e}"))
        })?;

        let mut project_guard = self
            .project
            .write_or_err()
            .map_err(|_| Box::<rhai::EvalAltResult>::from("project lock poisoned"))?;
        let project = project_guard
            .as_mut()
            .ok_or_else(|| Box::<rhai::EvalAltResult>::from("project not found"))?;

        let timeline = project
            .timeline_mut(self.timeline_id)
            .ok_or_else(|| Box::<rhai::EvalAltResult>::from("timeline not found"))?;

        let clip = timeline
            .get_clip_mut(clip_id)
            .ok_or_else(|| Box::<rhai::EvalAltResult>::from(format!("clip {clip_id} not found")))?;

        clip.set_property_path(&prop_path, ClipBindingValue::Static(normalized))
            .map_err(|e| Box::<rhai::EvalAltResult>::from(format!("failed to set property: {e}")))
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

pub(super) fn register_network_api<T: HostState>(engine: &mut rhai::Engine) {
    type NetworkHandlerT<T: HostState> = <T as HostState>::NetworkHandler;

    engine.register_type_with_name::<PluginActionContext<NetworkHandlerT<T>>>("ActionContext");
    engine.register_type_with_name::<PluginNetworkContext<Request>>("NetworkContext");

    // `ctx.network` のゲッター
    engine.register_get(
        "network",
        |ctx: &mut PluginActionContext<NetworkHandlerT<T>>| ctx.network(),
    );

    // `ctx.get_property(clip_id, path)` — 自プラグイン分は無条件、
    // 他プラグイン分はコンテキスト側で `property_read` を確認する
    engine.register_fn(
        "get_property",
        |ctx: &mut PluginActionContext<NetworkHandlerT<T>>,
         clip_id: u64,
         path: &str|
         -> Result<rhai::Dynamic, Box<rhai::EvalAltResult>> {
            ctx.get_clip_property(clip_id, path)
        },
    );
}

/// `history` 権限の API（NetworkContext の undo / redo）を登録する。
pub(super) fn register_history_api(engine: &mut rhai::Engine) {
    engine.register_fn("undo", |net: &mut PluginNetworkContext<Request>| {
        if let Ok(mut guard) = net.packets.lock_or_err() {
            guard.push(Request::Undo {
                timeline_id: net.timeline_id,
            });
        } else {
            log::warn!("packets lock poisoned");
        }
    });
    engine.register_fn(
        "undo",
        |net: &mut PluginNetworkContext<Request>, timeline_id: i64| {
            if let Ok(mut guard) = net.packets.lock_or_err() {
                guard.push(Request::Undo {
                    timeline_id: timeline_id as u64,
                });
            } else {
                log::warn!("packets lock poisoned");
            }
        },
    );

    engine.register_fn("redo", |net: &mut PluginNetworkContext<Request>| {
        if let Ok(mut guard) = net.packets.lock_or_err() {
            guard.push(Request::Redo {
                timeline_id: net.timeline_id,
            });
        } else {
            log::warn!("packets lock poisoned");
        }
    });
    engine.register_fn(
        "redo",
        |net: &mut PluginNetworkContext<Request>, timeline_id: i64| {
            if let Ok(mut guard) = net.packets.lock_or_err() {
                guard.push(Request::Redo {
                    timeline_id: timeline_id as u64,
                });
            } else {
                log::warn!("packets lock poisoned");
            }
        },
    );
}
