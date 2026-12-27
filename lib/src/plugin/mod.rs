//! プラグインシステム
//!
//! 構成は `manifest.toml` / `settings.toml` / `clips/` / `components/` /
//! `shaders/` / `actions/` / `script.rhai`。`PluginLoader` が並列読み込みし、
//! 1つの失敗で全体を止めない。プロパティ ID はハードコードせず
//! `ComponentCapability` から解決（AGENTS.md 第9条）

pub mod action;
pub mod clip;
pub mod expr;
mod id;
mod loader;
mod manifest;
mod plugin;
pub mod property;
pub mod registry;
pub mod script;
pub mod settings;
pub mod shader;
pub mod wasm;

pub use id::{ArchivedNamespacedID, NamespacedID, NamespacedIDCheckError};
pub use loader::{PluginLoadedResult, PluginLoader};
pub use manifest::{PluginManifest, PluginPermission};
pub use plugin::Plugin;

// テストモジュールが `super::*` / `crate::plugin::` 経由で参照する互換用。
#[cfg(test)]
use std::path::Path;
#[cfg(test)]
pub(crate) use clip::component::{ComponentCapability, parse_component_definitions};
#[cfg(test)]
pub(crate) use script::CompiledScript;

#[path = "../../tests/unit/plugin/archive_tests.rs"]
mod archive_tests;

#[cfg(test)]
#[path = "../../tests/unit/plugin/shader_loading_tests.rs"]
mod shader_loading_tests;

#[cfg(test)]
#[path = "../../tests/unit/plugin/manifest_tests.rs"]
mod manifest_tests;
