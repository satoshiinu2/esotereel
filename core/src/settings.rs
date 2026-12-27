//! 階層設定（ユーザー＋プロジェクト）読み込み
//! プロジェクト保存とは別方向、リクエスト処理とオートセーブループの設定スナップショット取得用

use esotereel_lib::{plugin::settings::SettingsStore, util::result::LockExt};

use crate::state::ServerState;

/// 階層設定読み込み（ユーザー＋プロジェクト）
/// 失敗時は警告＋既定値で継続（設定不備でサーバーを止めないため、未知キー無視と同じくベストエフォート）。
/// プラグインはサーバー側に無いためレジストリは組み込みキーのみ
pub fn load_settings_store(state: &ServerState) -> SettingsStore {
    let mut store = SettingsStore::new();
    if let Ok(path) = state.dir.client_settings_path() {
        if let Err(error) = store.load_user_layer(&path) {
            log::warn!("failed to load user settings, using defaults: {error:#}");
        }
    }
    let project_dir = state
        .project_folder
        .read_or_err()
        .ok()
        .and_then(|guard| guard.clone());
    if let Err(error) = store.sync_project_layer(project_dir.as_deref()) {
        log::warn!("failed to load project settings, using defaults: {error:#}");
    }
    store
}
