use std::{
    ops::Range,
    path::Path,
    sync::{Arc, Mutex, RwLock},
};

use dashmap::DashMap;
use glam::{EulerRot, Mat4, Quat, Vec3};

use std::collections::BTreeMap;

use crate::{
    StreamState,
    decode::streamplayer::StreamPlayer,
    network::NetworkHandler,
    plugin::{
        PluginManifest, PluginPermission,
        property::{path::PropertyPath, value::FieldValue},
        script::{
            action::{PluginActionContext, register_history_api},
            render::register_render_api,
        },
        wasm::register_wasm_api,
    },
    project::{
        Project,
        clip::ClipBindingValue,
        ids::{ClipId, ResourceId, TimelineId},
    },
    render::{
        vertex::Vertex,
        video::{MediaFetchCache, builder::VertexBatch},
    },
    requests::Request,
    state::HostState,
    util::result::{LockExt, MutexExt},
};

/// Rhai の動的値を `FieldValue` に正規化します。
///
/// 型に応じて `Int`/`Float`/`Bool`/`String`/`Array`/`Map` に変換し、

/// クライアント/サーバー用の関数を登録
///
/// アクション系は権限でゲートする: `set_property` は `property_write`、
/// `undo` / `redo` は `history` がある場合だけ登録する。`get_property` は
/// 自プラグインの読み取りに権限が要らないため常時登録し、他プラグインの
/// 読み取りは実行時に `property_read` でゲートする。どの権限も無い
/// プラグインには ActionContext 自体を登録しない。
pub fn register_fn_for<T: HostState>(
    engine: &mut rhai::Engine,
    plugin_dir: &Path,
    manifest: &PluginManifest,
) {
    type NetworkHandlerT<T: HostState> = <T as HostState>::NetworkHandler;

    if manifest.has_permission(PluginPermission::Render) {
        register_render_api(engine, manifest);
    }

    if manifest.has_permission(PluginPermission::Wasm) {
        register_wasm_api(engine, manifest, plugin_dir);
    }

    // TODO: where is PluginPermission::PropertyRead

    if manifest.has_permission(PluginPermission::History) {
        register_history_api(engine);
    }
    if manifest.has_permission(PluginPermission::PropertyWrite) {
        // `ctx.set_property(clip_id, path, value)` — クリッププロパティを正規化付きで設定
        engine.register_fn(
            "set_property",
            |ctx: &mut PluginActionContext<NetworkHandlerT<T>>,
             clip_id: u64,
             path: &str,
             value: rhai::Dynamic|
             -> Result<(), Box<rhai::EvalAltResult>> {
                ctx.set_clip_property(clip_id, path, value)
            },
        );
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/plugin/script/api_render_tests.rs"]
mod render_tests;

#[cfg(test)]
#[path = "../../../tests/unit/plugin/script/api_normalization_tests.rs"]
mod normalization_tests;

#[cfg(test)]
#[path = "../../../tests/unit/plugin/script/api_property_read_tests.rs"]
mod property_read_tests;
