//! プロジェクトデータモデル（`Project` / `Timeline` / `Layer` / `Clip` 等）

pub mod asset;
pub mod asset_tree;
pub mod asset_search;
pub mod autosave;
pub mod camera;
pub mod change;
pub mod chunk;
pub mod chunk_store;
pub mod clip;
pub mod command;
pub mod ids;
pub mod kind_table;
pub mod layer;
pub mod layer_outline;
pub mod project;
pub mod save;
pub mod settings;
pub mod size;
pub mod template;
pub mod timeline;
pub mod util;
pub mod value;

pub use {
    clip::Clip, layer::Layer, layer_outline::LayerFolder, project::Project,
    settings::{NewTimelineDefaults, ProjectSettings}, size::Resolution, timeline::Timeline,
};

/// タイムライン上の時刻を表すティック単位の ID（`i64`）です。
///
/// フレームレートに依存しない整数時刻として使用し、クリップの位置・長さに用いられます。
pub type TimelineTick = i64;

/// メディアの秒数を表す浮動小数点数（`f64`）です。
///
/// シーク位置や再生時間など、秒単位の時刻に使用されます。
pub type MediaSec = f64;
