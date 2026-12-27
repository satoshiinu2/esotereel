//! プロジェクトフォルダまわりの処理です。方向ごとに分けています。
//!
//! - `project`: フォルダの開閉・保存、プロジェクト差し替え
//! - `autosave`: オートセーブの定期実行と世代の一覧・復元
//!
//! アセット表の同期やアセット操作は `crate::assets`、欠落アセットの
//! 再発見検索は `crate::asset_search`、kind 表の同期は `crate::sync`、
//! 設定の読み込みは `crate::settings` 側です。

pub mod autosave;
pub mod project;

#[cfg(test)]
#[path = "../../tests/unit/project_files_tests.rs"]
mod tests;
