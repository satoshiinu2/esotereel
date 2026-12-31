//! プロジェクト保存・読み込み（フォルダ形式）
//!
//! ```text
//! <folder>/
//!   project.json                  — version、プロジェクト ID、timeline 一覧、assets レジストリ
//!   assets/                       — 実体と `.esoref` 参照ファイル
//!   timelines/<id>/timeline.json  — tps、outline、レイヤー定義、チャンクマニフェスト
//!   timelines/<id>/overview.json  — 全クリップ配置（レイヤー・position・duration・kind_id）
//!   timelines/<id>/chunks/<n>.json — 開始位置が範囲内のクリップ実体
//! ```
//!
//! - チャンク幅はタイムラインごとの `chunk_ticks`、所有は開始位置のチャンク
//! - 書き込みは実ファイル先行、最後の project.json 差し替えがコミットポイント。
//!   各ファイルは一時ファイル＋リネームの原子書き込み
//! - ロードは遅延読み込み（配置は overview、実体はオンデマンド）。overview は
//!   キャッシュで正はチャンク実体。欠落・破損・古い場合は全実体読みで再生成。
//!   設計は `docs/architecture/lazy-chunk-loading.md`
//! - `IdGenerator` は保存せず、ロード時に全 ID を `observe_*` で引き上げ


mod format;
mod fsutil;
mod read;
mod write;

pub use format::{
    CURRENT_PROJECT_VERSION, LoadedProject, MIN_SUPPORTED_PROJECT_VERSION, ProjectVersion,
    SaveError, VersionStatus,
};
pub use fsutil::{backup_project_folder, copy_dir_recursive, inspect_project};
pub use read::load_project;
pub use write::save_project;
pub(crate) use format::{ChunkClip, ChunkFile};
pub(crate) use fsutil::write_atomic;

#[cfg(test)]
use std::{collections::BTreeMap, fs, path::{Path, PathBuf}};
#[cfg(test)]
use crate::project::project::Project;
#[cfg(test)]
#[path = "../../../tests/unit/project/save_tests.rs"]
mod tests;
