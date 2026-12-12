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
    plugin::{
        PluginManifest, PluginPermission,
        property::{path::PropertyPath, value::FieldValue},
        script::{
            action::{PluginActionContext, register_action_api},
            project::register_project_api,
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
    util::result::{LockExt, MutexExt},
};

/// Rhai の動的値を `FieldValue` に正規化します。
///
/// 型に応じて `Int`/`Float`/`Bool`/`String`/`Array`/`Map` に変換し、

/// クライアント/サーバー用の関数を登録
///
/// 書き込みは `ctx.project.request_*` 経由で行い、読み取りは直接行う。
/// `request_undo` / `request_redo` は `history` 権限がある場合だけ登録し、
/// `set_property` は `property_write` 権限がある場合だけ登録する（直接
/// 書き込みの `set_property` は次の整理で request 化されるまでの暫定）。
/// `get_property` は自プラグインの読み取りに権限が要らないため常時登録し、
/// 他プラグインの読み取りは実行時に `property_read` でゲートする。
/// `ctx.project` 自体は常時登録する。
pub fn register_fn_for(
    engine: &mut rhai::Engine,
    plugin_dir: &Path,
    manifest: &PluginManifest,
) {
    if manifest.has_permission(PluginPermission::Render) {
        register_render_api(engine, manifest);
    }

    if manifest.has_permission(PluginPermission::Wasm) {
        register_wasm_api(engine, manifest, plugin_dir);
    }

    register_action_api(engine);
    register_project_api(engine, manifest);

    if manifest.has_permission(PluginPermission::PropertyWrite) {
        // `ctx.set_property(clip_id, path, value)` — クリッププロパティを正規化付きで設定
        engine.register_fn(
            "set_property",
            |ctx: &mut PluginActionContext,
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
