//! プロジェクトフォルダの開閉・保存、オートセーブ復旧、アセット表、
//! セッション状態に関する型付き API です。
//!
//! 開く流れは2段階です: `req_inspect_project` でバージョン判定を受け、
//! GUI 側が段階表示（警告・バックアップ選択）をしてから
//! `req_open_project` を送ります。結果は `take_*` で取り出します。

use esotereel_lib::{
    project::{asset::AssetEntry, ids::AssetRef},
    requests::Request,
    util::result::{EsotereelError, LockExt},
};

use crate::state::{ClientState, ProjectInspection, ProjectOpenedInfo};

/// C ABI 側が変換に使う型の再エクスポートです。
pub use esotereel_lib::{
    project::{
        asset::{AssetAvailability, AssetLocation},
        autosave::AutosaveGeneration,
    },
    responces::{AssetSearchOutcome, AssetSearchStatus},
};

/// 動画アセットの代表フレームサムネイル（RGBA8888）です。
pub use esotereel_lib::decode::thumbnail::Thumbnail as AssetThumbnail;

/// ローカルファイルとして読める動画の代表フレームを返します。
/// 読めない・映像が無い場合は `None` です（呼び出し側は種別
/// アイコンへフォールバックします）。
pub fn asset_video_thumbnail(path: &str, max_dimension: u32) -> Option<AssetThumbnail> {
    esotereel_lib::decode::thumbnail::video_thumbnail(
        std::path::Path::new(path),
        max_dimension,
    )
}

/// 同期済みアセット1件と、クリップから使用中かどうかです。
pub struct SyncedAsset {
    pub entry: AssetEntry,
    pub in_use: bool,
}

impl ClientState {
    pub fn req_inspect_project(&self, path: String) {
        self.network.send(&Request::InspectProject { path });
    }

    pub fn req_open_project(&self, path: String, backup: bool) {
        self.network.send(&Request::OpenProject { path, backup });
    }

    pub fn req_save_project(&self, overwrite: bool) {
        self.network.send(&Request::SaveProject { overwrite });
    }

    pub fn req_save_project_as(&self, path: String, overwrite: bool) {
        self.network
            .send(&Request::SaveProjectAs { path, overwrite });
    }

    pub fn req_list_autosave_generations(&self) {
        self.network.send(&Request::ListAutosaveGenerations);
    }

    pub fn req_restore_autosave_generation(&self, generation_id: String) {
        self.network
            .send(&Request::RestoreAutosaveGeneration { generation_id });
    }

    pub fn req_rename_asset(&self, asset_id: AssetRef, name: String) {
        self.network
            .send(&Request::RenameAsset { asset_id, name });
    }

    pub fn req_remove_asset(&self, asset_id: AssetRef) {
        self.network.send(&Request::RemoveAsset { asset_id });
    }

    pub fn req_relink_asset(&self, asset_id: AssetRef, path: String) {
        self.network
            .send(&Request::RelinkAsset { asset_id, path });
    }

    pub fn req_convert_asset_to_managed(&self, asset_id: AssetRef) {
        self.network
            .send(&Request::ConvertAssetToManaged { asset_id });
    }

    /// ファイルパスをアセットとして登録し、採番された参照を返します。
    ///
    /// ドロップ経路（`req_cmd_add_clip_with_source`）と同じく、参照は
    /// クライアントが採番してミラーへ登録し、サーバーへは参照登録だけを
    /// 送ります（クリップは作りません）。
    pub fn req_register_asset_reference(&self, path: String) -> anyhow::Result<AssetRef> {
        self.req_register_asset_reference_in_folder(path, String::new())
    }

    /// ファイルを指定フォルダへ新規アセットとして登録します。
    ///
    /// 同じ外部ファイルを複数フォルダへ入れた場合は、参照ファイル
    /// ごとに別 AssetRef になります（同一パスでも潰しません）。
    /// ミラーへも同じ ID・所属で登録し、サーバー側の実配置は
    /// 同期で収束します。
    pub fn req_register_asset_reference_in_folder(
        &self,
        path: String,
        folder: String,
    ) -> anyhow::Result<AssetRef> {
        let project_arc = self.project_arc();
        let mut project_guard = project_arc.write_or_err()?;
        let project = project_guard
            .as_mut()
            .ok_or(EsotereelError::ProjectNotFound)?;
        let asset_ref = AssetRef::new_v4();
        project.register_external_asset(asset_ref, std::path::Path::new(&path))?;
        let folder_name = if folder.is_empty() {
            "imported".to_string()
        } else {
            folder.clone()
        };
        project
            .assets_mut()
            .set_entry_placement(asset_ref, folder_name, None)?;
        drop(project_guard);
        self.network.send(&Request::RegisterAssetReference {
            asset_id: asset_ref,
            path,
            folder,
            add_clip: None,
        });
        Ok(asset_ref)
    }

    pub fn req_create_asset_folder(&self, folder: String) {
        self.network.send(&Request::CreateAssetFolder { folder });
    }

    pub fn req_move_asset(&self, asset_id: AssetRef, folder: String) {
        self.network
            .send(&Request::MoveAsset { asset_id, folder });
    }

    pub fn req_set_asset_position(&self, asset_id: AssetRef, x: f64, y: f64) {
        self.network.send(&Request::SetAssetPosition {
            asset_id,
            x,
            y,
        });
    }

    pub fn req_rescan_asset_tree(&self) {
        self.network.send(&Request::RescanAssetTree);
    }

    pub fn req_rename_asset_folder(&self, folder: String, new_name: String) {
        self.network.send(&Request::RenameAssetFolder {
            folder,
            new_name,
        });
    }

    pub fn req_move_asset_folder(&self, folder: String, dest_parent: String) {
        self.network.send(&Request::MoveAssetFolder {
            folder,
            dest_parent,
        });
    }

    pub fn req_delete_asset_folder(&self, folder: String) {
        self.network.send(&Request::DeleteAssetFolder { folder });
    }

    /// 同期されたフォルダツリーを返します。
    pub fn synced_asset_folders(&self) -> anyhow::Result<Vec<String>> {
        let slot = self
            .synced_asset_folders
            .lock()
            .map_err(|_| anyhow::anyhow!(EsotereelError::LockPoisoned("synced asset folders".to_string())))?;
        Ok(slot.clone())
    }

    /// アセットツリーの通知を取り出します（取り出すと空になります）。
    pub fn take_asset_tree_notices(&self) -> anyhow::Result<Vec<String>> {
        let mut slot = self
            .asset_tree_notices
            .lock()
            .map_err(|_| anyhow::anyhow!(EsotereelError::LockPoisoned("asset tree notices".to_string())))?;
        Ok(std::mem::take(&mut *slot))
    }

    pub fn take_project_inspection(&self) -> anyhow::Result<Option<ProjectInspection>> {
        let mut slot = self
            .project_inspection
            .lock()
            .map_err(|_| anyhow::anyhow!(EsotereelError::LockPoisoned("project inspection".to_string())))?;
        Ok(slot.take())
    }

    pub fn take_project_opened(&self) -> anyhow::Result<Option<ProjectOpenedInfo>> {
        let mut slot = self
            .project_opened
            .lock()
            .map_err(|_| anyhow::anyhow!(EsotereelError::LockPoisoned("project opened".to_string())))?;
        Ok(slot.take())
    }

    pub fn take_project_saved(&self) -> anyhow::Result<Option<String>> {
        let mut slot = self
            .project_saved
            .lock()
            .map_err(|_| anyhow::anyhow!(EsotereelError::LockPoisoned("project saved".to_string())))?;
        Ok(slot.take())
    }

    pub fn take_autosave_generations(&self) -> anyhow::Result<Vec<AutosaveGeneration>> {
        let mut slot = self
            .autosave_generations
            .lock()
            .map_err(|_| anyhow::anyhow!(EsotereelError::LockPoisoned("autosave generations".to_string())))?;
        Ok(slot.drain(..).collect())
    }

    /// 前回セッションが異常終了したかどうかを返します。
    pub fn was_previous_session_abnormal(&self) -> bool {
        self.previous_session_abnormal
    }

    /// サーバーが現在開いているプロジェクトフォルダを返します。
    pub fn current_project_folder_path(&self) -> anyhow::Result<Option<String>> {
        let folder = self
            .current_project_folder
            .read()
            .map_err(|_| anyhow::anyhow!(EsotereelError::LockPoisoned("current project folder".to_string())))?;
        Ok(folder.clone())
    }

    /// サーバーから同期されたアセット表を、同期された表示順のまま返します。
    pub fn synced_assets(&self) -> anyhow::Result<Vec<SyncedAsset>> {
        let in_use = self
            .synced_assets_in_use
            .lock()
            .map_err(|_| anyhow::anyhow!(EsotereelError::LockPoisoned("synced assets in use".to_string())))?
            .clone();
        let slot = self
            .synced_assets
            .lock()
            .map_err(|_| anyhow::anyhow!(EsotereelError::LockPoisoned("synced assets".to_string())))?;
        Ok(slot
            .iter()
            .map(|entry| SyncedAsset {
                in_use: in_use.contains(&entry.id),
                entry: entry.clone(),
            })
            .collect())
    }

    /// 欠落アセットの再発見検索を要求します。`folder` が空文字列なら
    /// 既定ルート（以前のパスのディレクトリとプロジェクトフォルダ）
    /// だけを検索します。フォルダはサーバー側のパスです。
    pub fn req_search_missing_assets(&self, folder: String) {
        self.network.send(&Request::SearchMissingAssets {
            asset_id: None,
            folder: (!folder.is_empty()).then_some(folder),
        });
    }

    /// 再発見検索の結果を取り出します（取り出すと空になります）。
    /// 結果がまだ無ければ `None` を返します。
    pub fn take_asset_search_result(
        &self,
    ) -> anyhow::Result<Option<Vec<AssetSearchOutcome>>> {
        let outcomes = self
            .asset_search_result
            .lock()
            .map_err(|_| anyhow::anyhow!(EsotereelError::LockPoisoned("asset search result".to_string())))?
            .take();
        Ok(outcomes)
    }
}
