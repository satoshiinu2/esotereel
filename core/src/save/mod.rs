//! プロジェクトフォルダ処理。方向ごとに分割
//! - `project`: 開閉・保存、差し替え
//! - `autosave`: 定期実行、世代一覧・復元
//! アセット表同期・操作は `crate::assets`、再発見検索は `crate::asset_search`、kind 表同期は
//! `crate::sync`、設定読み込みは `crate::settings`

pub mod autosave;
pub mod project;

#[cfg(test)]
#[path = "../../tests/unit/project_files_tests.rs"]
mod tests;
