//! プロジェクトの保存・読み込みです（フォルダ形式）。
//!
//! ```text
//! <folder>/
//!   project.json                  — version、プロジェクト ID、timeline 一覧、assets レジストリ
//!   assets/                       — アセットの実ディレクトリ（実体と `.esoref` 参照ファイル）
//!   timelines/<id>/timeline.json  — tps、outline、レイヤー定義、チャンクマニフェスト
//!   timelines/<id>/overview.json  — 全クリップの配置（所属レイヤー・position・duration・kind_id）
//!   timelines/<id>/chunks/<n>.json — 開始位置がその時間範囲に入るクリップ実体
//! ```
//!
//! - チャンク幅は実行時の `CHUNK_TICKS`（30_000 tick）に合わせます。
//!   クリップの所有は開始位置が属するチャンクです。
//! - 書き込みは実ファイル（chunks / overview / timeline）を先に書き、
//!   最後に project.json を差し替えるのがコミットポイントです。
//!   各ファイルは一時ファイル＋リネームの原子書き込みです。
//! - ロードは遅延読み込みです。配置は overview から復元し、クリップ
//!   実体はチャンクストア経由でオンデマンドに読み込みます。overview は
//!   配置のキャッシュで、正はチャンク実体です。overview が欠落・破損・
//!   古い（指紋／チャンクサイズの不一致）場合は、全実体を読んで
//!   overview を作り直すフォールバックで復旧します。設計は
//!   `docs/architecture/lazy-chunk-loading.md` を参照。
//! - `IdGenerator` は保存せず、ロード時にリセットして読み込んだ全 ID を
//!   `observe_*` で引き上げます。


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
