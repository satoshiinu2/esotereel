//! 階層設定（ユーザー設定＋プロジェクト設定）の読み込みです。
//!
//! プロジェクトの保存とは別の方向で、リクエスト処理とオートセーブ
//! ループが現在の設定スナップショットを取るために使います。

use esotereel_lib::{plugin::settings::SettingsStore, util::result::LockExt};

use crate::state::ServerState;

/// 現在の階層設定を読みます（ユーザー設定＋プロジェクト設定）。
///
/// 読み込みに失敗したら警告を残して既定値で続けます（設定ファイルの
/// 不備でサーバー自体を止めないため。未知キーの無視と同じく、設定は
/// ベストエフォートで読む層です）。プラグインはサーバー側にないため、
/// レジストリは組み込みキーのみです。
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
