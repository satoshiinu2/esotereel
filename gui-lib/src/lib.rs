//! GUI クライアント側の処理（純 Rust）。
//!
//! C ABI への変換は `esotereel_gui_lib_c` が担い、このクレートはポインターや
//! `extern "C"` 型を持たない。`unsafe` はここでは使わない。

#![forbid(unsafe_code)]

pub mod actions;
pub mod clip_drag;
pub mod clip_property;
pub mod commands;
pub mod debug_streams;
mod error;
#[cfg(feature = "internal-server")]
pub mod internal_server;
pub mod logger;
pub mod network;
pub mod panels;
pub mod project_files;
pub mod project_query;
pub mod render;
pub mod render_rows;
pub mod requests;
pub mod responses;
pub mod settings;
pub mod state;
pub mod vocab;

/// C ABI 側変換用の `esotereel_lib` 型再エクスポート。`esotereel_gui_lib_c` は
/// `esotereel_lib` へ直接依存せずここから受領
/// 実装・検証・状態操作はこのクレートの型付き API（`ClientState` メソッド等）側
pub use esotereel_lib::{
    decode::streamplayer::StreamPlayer,
    dirs::Directories,
    permissions::PermissionLevel,
    plugin::{
        NamespacedID,
        property::{
            PropertyKey, PropertyPath, PropertySchema,
            value::{FieldTypeKind, FieldValue},
        },
    },
    project::{
        Clip, Layer, LayerFolder, Project, Resolution, Timeline, TimelineConfig, TimelineTick,
        clip::{ClipBindingValue, ShaderStackEntry},
        ids::{
            AssetRef, ClientId, ClipId, LayerDelta, LayerFolderId, LayerId, ResourceId, ScriptId,
            TimelineId,
        },
        layer::LayerMeta,
        save::VersionStatus,
    },
    responses::{ProjectMeta, Response},
    util::{
        color::RgbaColor,
        result::{EsotereelError, LockExt, MutexExt, format_any_error},
    },
};
