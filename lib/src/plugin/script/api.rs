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
            assets::register_assets_api,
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

/// クライアント／サーバー用関数登録
///
/// 書き込みは `ctx.project.request_*` 経由、読み取りは直接。`request_undo` /
/// `request_redo` は `history` 権限時、プロパティ書き込み系は
/// `property_write` 権限時のみ登録。`get_property` と `ctx.project` は常時登録
/// （他プラグイン読み取りは実行時に `property_read` でゲート）
pub fn register_fn_for(engine: &mut rhai::Engine, plugin_dir: &Path, manifest: &PluginManifest) {
    if manifest.has_permission(PluginPermission::Render) {
        register_render_api(engine, manifest);
    }

    if manifest.has_permission(PluginPermission::Wasm) {
        register_wasm_api(engine, manifest, plugin_dir);
    }

    register_action_api(engine);
    register_project_api(engine, manifest);
    register_assets_api(engine, manifest);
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
