//! プラグインシステムのモジュールです。
//!
//! プラグインは `manifest.toml`、`settings.toml`、`clips/`、`components/`、`shaders/`、
//! `actions/`、`script.rhai` で構成され、`PluginLoader` によりディスクから読み込まれます。
//! 各プラグインは `ClipKind`（クリップ種別）、`ComponentDefinition`（コンポーネント定義）、
//! `PropertySchema`（プロパティスキーマ）、Rhai スクリプトを登録します。
//!
//! ## 設計上の注意
//! - プロパティ ID（`NamespacedID`）はハードコードせず、コンポーネントが宣言する
//!   能力（`ComponentCapability`）から解決して参照します（AGENTS.md 第9条）。
//! - プラグイン読み込みは `tokio::task::spawn_blocking` で並列実行され、
//!   1 つのプラグインの失敗が全体を止めません（`load_from_disk`）。
//!
//! 分割: [`id`]（NamespacedID）、[`manifest`]（権限・マニフェスト）、
//! [`plugin`]（読み込まれたプラグイン実体）、[`loader`]（全プラグイン管理）。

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
