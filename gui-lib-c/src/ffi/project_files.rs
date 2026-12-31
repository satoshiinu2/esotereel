//! プロジェクトフォルダ開閉・保存、オートセーブ復旧、セッション状態の FFI
//! 開く流れは2段階: `req_inspect_project` でバージョン判定、C++ 側段階表示（警告・バックアップ選択）後に
//! `req_open_project`。結果は `client_take_*` で取得

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::Arc,
};

use esotereel_gui_lib::{
    AssetRef, EsotereelError, LayerId, TimelineId, TimelineTick, VersionStatus,
    project_files::{AssetAvailability, AssetLocation, AssetSearchStatus, asset_video_thumbnail},
    state::ClientState,
};

use crate::ffi::{
    array::FfiArray,
    option::FfiOption,
    permissions::CPermissionLevel,
    result::{FfiResult, FfiResultVoid},
    state::ClientStateHandle,
    stringview::{FfiOwnedString, FfiStringView},
};

/// `VersionStatus` の C 表現です。
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CVersionStatus {
    Compatible = 0,
    NewerRevision = 1,
    NewerMinor = 2,
    NewerMajor = 3,
}

impl From<VersionStatus> for CVersionStatus {
    fn from(status: VersionStatus) -> Self {
        match status {
            VersionStatus::Compatible => CVersionStatus::Compatible,
            VersionStatus::NewerRevision => CVersionStatus::NewerRevision,
            VersionStatus::NewerMinor => CVersionStatus::NewerMinor,
            VersionStatus::NewerMajor => CVersionStatus::NewerMajor,
        }
    }
}

/// プロジェクトフォルダの事前確認結果です。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CProjectInspection {
    pub path: FfiOwnedString,
    pub project_id: FfiOwnedString,
    pub version_major: u32,
    pub version_minor: u32,
    pub version_revision: u32,
    pub status: CVersionStatus,
}

/// プロジェクトを開いた結果です。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CProjectOpened {
    pub path: FfiOwnedString,
    pub version_major: u32,
    pub version_minor: u32,
    pub version_revision: u32,
    pub status: CVersionStatus,
    /// セッション設定と違う「希望」参加時デフォルト。ホスト確認用。
    pub desired_default_level: FfiOption<CPermissionLevel>,
}

/// オートセーブ世代1件です。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CAutosaveGeneration {
    pub id: FfiOwnedString,
    pub project_id: FfiOwnedString,
    pub created_at_ms: u64,
    pub size_bytes: u64,
    pub file_count: u64,
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn req_inspect_project(
    ptr_state: *const ClientStateHandle,
    path: FfiStringView,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        path: FfiStringView,
    ) -> Result<(), EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?
            .req_inspect_project(path.as_str()?.to_string());
        Ok(())
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, path))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn req_open_project(
    ptr_state: *const ClientStateHandle,
    path: FfiStringView,
    backup: bool,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        path: FfiStringView,
        backup: bool,
    ) -> Result<(), EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?
            .req_open_project(path.as_str()?.to_string(), backup);
        Ok(())
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, path, backup))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn req_save_project(
    ptr_state: *const ClientStateHandle,
    overwrite: bool,
) -> FfiResultVoid {
    fn inner(ptr_state: *const ClientStateHandle, overwrite: bool) -> Result<(), EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?.req_save_project(overwrite);
        Ok(())
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, overwrite))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn req_save_project_as(
    ptr_state: *const ClientStateHandle,
    path: FfiStringView,
    overwrite: bool,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        path: FfiStringView,
        overwrite: bool,
    ) -> Result<(), EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?
            .req_save_project_as(path.as_str()?.to_string(), overwrite);
        Ok(())
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, path, overwrite))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn req_list_autosave_generations(
    ptr_state: *const ClientStateHandle,
) -> FfiResultVoid {
    fn inner(ptr_state: *const ClientStateHandle) -> Result<(), EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?.req_list_autosave_generations();
        Ok(())
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn req_restore_autosave_generation(
    ptr_state: *const ClientStateHandle,
    generation_id: FfiStringView,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        generation_id: FfiStringView,
    ) -> Result<(), EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?
            .req_restore_autosave_generation(generation_id.as_str()?.to_string());
        Ok(())
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, generation_id))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

/// アセット参照（UUID）の FFI 表現です。文字列化してパースし直す
/// 受け渡しを避けるため、16 バイトのバイト列のまま境界を越えます。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CAssetRef {
    pub bytes: [u8; 16],
}

impl From<CAssetRef> for AssetRef {
    fn from(value: CAssetRef) -> Self {
        AssetRef::from_bytes(value.bytes)
    }
}

impl From<AssetRef> for CAssetRef {
    fn from(value: AssetRef) -> Self {
        CAssetRef {
            bytes: *value.as_bytes(),
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn req_rename_asset(
    ptr_state: *const ClientStateHandle,
    asset_id: CAssetRef,
    name: FfiStringView,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        asset_id: CAssetRef,
        name: FfiStringView,
    ) -> Result<(), EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?
            .req_rename_asset(asset_id.into(), name.as_str()?.to_string());
        Ok(())
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, asset_id, name))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn req_remove_asset(
    ptr_state: *const ClientStateHandle,
    asset_id: CAssetRef,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        asset_id: CAssetRef,
    ) -> Result<(), EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?.req_remove_asset(asset_id.into());
        Ok(())
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, asset_id))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn req_relink_asset(
    ptr_state: *const ClientStateHandle,
    asset_id: CAssetRef,
    path: FfiStringView,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        asset_id: CAssetRef,
        path: FfiStringView,
    ) -> Result<(), EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?
            .req_relink_asset(asset_id.into(), path.as_str()?.to_string());
        Ok(())
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, asset_id, path))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn req_convert_asset_to_managed(
    ptr_state: *const ClientStateHandle,
    asset_id: CAssetRef,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        asset_id: CAssetRef,
    ) -> Result<(), EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?
            .req_convert_asset_to_managed(asset_id.into());
        Ok(())
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, asset_id))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

/// ファイルパスをアセット登録、採番参照返却
/// ドロップ経路（`req_cmd_add_clip_with_source`）同様、参照はクライアント採番＋ミラー登録、
/// サーバーへは参照登録のみ（クリップ作成なし）。参照はバイト列のまま返却
#[unsafe(no_mangle)]
pub unsafe extern "C" fn req_register_asset_reference(
    ptr_state: *const ClientStateHandle,
    path: FfiStringView,
) -> CAssetRefResult {
    fn inner(
        ptr_state: *const ClientStateHandle,
        path: FfiStringView,
    ) -> Result<CAssetRef, EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?;
        let asset_ref = ClientStateHandle::checked_from_ptr(ptr_state)?
            .req_register_asset_reference(path.as_str()?.to_string())?;
        Ok(asset_ref.into())
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, path))) {
        Ok(r) => FfiResult::from_result(r),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

pub type CAssetRefResult = FfiResult<CAssetRef>;
pub type CProjectInspectionResult = FfiResult<FfiOption<CProjectInspection>>;
pub type CProjectOpenedResult = FfiResult<FfiOption<CProjectOpened>>;
pub type COptionStringResult = FfiResult<FfiOption<FfiOwnedString>>;
pub type CAutosaveGenerationArrayResult = FfiResult<FfiArray<CAutosaveGeneration>>;

#[unsafe(no_mangle)]
pub extern "C" fn client_take_project_inspection(
    ptr_state: *const ClientStateHandle,
) -> CProjectInspectionResult {
    fn inner(
        ptr_state: *const ClientStateHandle,
    ) -> Result<Option<CProjectInspection>, EsotereelError> {
        Ok(ClientStateHandle::checked_from_ptr(ptr_state)?
            .take_project_inspection()?
            .map(|inspection| CProjectInspection {
                path: FfiOwnedString::from_string(inspection.path),
                project_id: FfiOwnedString::from_string(inspection.project_id),
                version_major: inspection.version_major,
                version_minor: inspection.version_minor,
                version_revision: inspection.version_revision,
                status: CVersionStatus::from(inspection.status),
            }))
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state))) {
        Ok(Ok(v)) => FfiResult::ok(FfiOption::from(v)),
        Ok(Err(e)) => FfiResult::err(e),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn client_take_project_opened(
    ptr_state: *const ClientStateHandle,
) -> CProjectOpenedResult {
    fn inner(
        ptr_state: *const ClientStateHandle,
    ) -> Result<Option<CProjectOpened>, EsotereelError> {
        Ok(ClientStateHandle::checked_from_ptr(ptr_state)?
            .take_project_opened()?
            .map(|opened| CProjectOpened {
                path: FfiOwnedString::from_string(opened.path),
                version_major: opened.version_major,
                version_minor: opened.version_minor,
                version_revision: opened.version_revision,
                status: CVersionStatus::from(opened.status),
                desired_default_level: FfiOption::from(
                    opened.desired_default_level.map(CPermissionLevel::from),
                ),
            }))
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state))) {
        Ok(Ok(v)) => FfiResult::ok(FfiOption::from(v)),
        Ok(Err(e)) => FfiResult::err(e),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn client_take_project_saved(
    ptr_state: *const ClientStateHandle,
) -> COptionStringResult {
    fn inner(
        ptr_state: *const ClientStateHandle,
    ) -> Result<Option<FfiOwnedString>, EsotereelError> {
        Ok(ClientStateHandle::checked_from_ptr(ptr_state)?
            .take_project_saved()?
            .map(FfiOwnedString::from_string))
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state))) {
        Ok(Ok(v)) => FfiResult::ok(FfiOption::from(v)),
        Ok(Err(e)) => FfiResult::err(e),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn client_take_autosave_generations(
    ptr_state: *const ClientStateHandle,
) -> CAutosaveGenerationArrayResult {
    fn inner(
        ptr_state: *const ClientStateHandle,
    ) -> Result<FfiArray<CAutosaveGeneration>, EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?;
        let generations: Vec<CAutosaveGeneration> = ClientStateHandle::checked_from_ptr(ptr_state)?
            .take_autosave_generations()?
            .into_iter()
            .map(|generation| CAutosaveGeneration {
                id: FfiOwnedString::from_string(generation.id),
                project_id: FfiOwnedString::from_string(generation.project_id.to_string()),
                created_at_ms: generation.created_at_ms,
                size_bytes: generation.size_bytes,
                file_count: generation.file_count as u64,
            })
            .collect();
        Ok(FfiArray::from_vec(generations))
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state))) {
        Ok(Ok(v)) => FfiResult::ok(v),
        Ok(Err(e)) => FfiResult::err(e),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn client_previous_session_abnormal(
    ptr_state: *const ClientStateHandle,
) -> FfiResult<bool> {
    fn inner(ptr_state: *const ClientStateHandle) -> Result<bool, EsotereelError> {
        Ok(ClientStateHandle::checked_from_ptr(ptr_state)?.was_previous_session_abnormal())
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state))) {
        Ok(Ok(v)) => FfiResult::ok(v),
        Ok(Err(e)) => FfiResult::err(e),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn client_current_project_folder(
    ptr_state: *const ClientStateHandle,
) -> COptionStringResult {
    fn inner(
        ptr_state: *const ClientStateHandle,
    ) -> Result<Option<FfiOwnedString>, EsotereelError> {
        Ok(ClientStateHandle::checked_from_ptr(ptr_state)?
            .current_project_folder_path()?
            .map(FfiOwnedString::from_string))
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state))) {
        Ok(Ok(v)) => FfiResult::ok(FfiOption::from(v)),
        Ok(Err(e)) => FfiResult::err(e),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn client_mark_clean_exit(ptr_state: *const ClientStateHandle) -> FfiResultVoid {
    fn inner(ptr_state: *const ClientStateHandle) -> Result<(), EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?.mark_clean_exit();
        Ok(())
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

/// 同期済みアセット1件。`id` は UUID 文字列化なしバイト列、`availability` は 0=External、
/// 1=Managed、2=Missing（導出欠落含む）
/// `path` は種別に応じたパス（Missing は以前のパス）、`size_mismatch` は実ファイルサイズと
/// fingerprint 不一致の警告状態
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CAssetEntry {
    pub id: CAssetRef,
    pub name: FfiOwnedString,
    pub availability: u8,
    pub path: FfiOwnedString,
    pub fingerprint_size: FfiOption<u64>,
    pub has_fingerprint_hash: bool,
    pub in_use: bool,
    pub size_mismatch: bool,
    /// 所属フォルダ（`assets/` からの相対パス、ルート直下は空）。
    pub folder: FfiOwnedString,
    /// 実配置（実体／参照ファイル）の相対パス。無ければ空。
    pub tree_path: FfiOwnedString,
    /// 2D配置座標。`has_position` が偽なら未配置（自動整列）。
    pub has_position: bool,
    pub position_x: f64,
    pub position_y: f64,
}

pub type CAssetEntryArrayResult = FfiResult<FfiArray<CAssetEntry>>;

/// 動画アセットの代表フレームサムネイル（RGBA8888）です。
/// `width == 0` は取得できなかったことを表します。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CAssetThumbnail {
    pub width: u32,
    pub height: u32,
    pub rgba: FfiArray<u8>,
}

/// ローカルファイルとして読める動画の代表フレームを返します。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn asset_video_thumbnail_ffi(
    path: FfiStringView,
    max_dimension: u32,
) -> FfiResult<CAssetThumbnail> {
    fn inner(path: FfiStringView, max_dimension: u32) -> Result<CAssetThumbnail, EsotereelError> {
        Ok(match asset_video_thumbnail(path.as_str()?, max_dimension) {
            Some(thumbnail) => CAssetThumbnail {
                width: thumbnail.width,
                height: thumbnail.height,
                rgba: FfiArray::from_vec(thumbnail.rgba),
            },
            None => CAssetThumbnail {
                width: 0,
                height: 0,
                rgba: FfiArray::from_vec(Vec::new()),
            },
        })
    }
    match catch_unwind(AssertUnwindSafe(|| inner(path, max_dimension))) {
        Ok(Ok(v)) => FfiResult::ok(v),
        Ok(Err(e)) => FfiResult::err(e),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

/// サーバーから同期されたアセット表を、同期された表示順のまま
/// 返します（第2段のアセット一覧表示用）。
#[unsafe(no_mangle)]
pub extern "C" fn client_synced_assets(
    ptr_state: *const ClientStateHandle,
) -> CAssetEntryArrayResult {
    fn inner(ptr_state: *const ClientStateHandle) -> Result<FfiArray<CAssetEntry>, EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?;
        let entries: Vec<CAssetEntry> = ClientStateHandle::checked_from_ptr(ptr_state)?
            .synced_assets()?
            .into_iter()
            .map(|synced| {
                let entry = synced.entry;
                let (availability, path) = match &entry.source {
                    AssetAvailability::Available(AssetLocation::External { path }) => (0, path),
                    AssetAvailability::Available(AssetLocation::Managed { path }) => (1, path),
                    AssetAvailability::Missing { previous_path } => (2, previous_path),
                };
                // 存在チェックで導出した欠落も Missing として見せる。
                let availability = if entry.derived_missing {
                    2
                } else {
                    availability
                };
                CAssetEntry {
                    id: entry.id.into(),
                    name: FfiOwnedString::from_string(entry.name.clone()),
                    availability,
                    path: FfiOwnedString::from_string(path.to_string_lossy().into_owned()),
                    fingerprint_size: FfiOption::from(
                        entry
                            .fingerprint
                            .as_ref()
                            .map(|fingerprint| fingerprint.size),
                    ),
                    has_fingerprint_hash: entry
                        .fingerprint
                        .as_ref()
                        .is_some_and(|fingerprint| fingerprint.hash.is_some()),
                    in_use: synced.in_use,
                    size_mismatch: entry.size_mismatch,
                    folder: FfiOwnedString::from_string(entry.folder.clone()),
                    tree_path: FfiOwnedString::from_string(
                        entry.tree_path.clone().unwrap_or_default(),
                    ),
                    has_position: entry.position.is_some(),
                    position_x: entry.position.map(|position| position.x).unwrap_or(0.0),
                    position_y: entry.position.map(|position| position.y).unwrap_or(0.0),
                }
            })
            .collect();
        Ok(FfiArray::from_vec(entries))
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state))) {
        Ok(Ok(v)) => FfiResult::ok(v),
        Ok(Err(e)) => FfiResult::err(e),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

/// 欠落アセットの再発見検索を要求します。`folder` が空文字列なら
/// 既定ルート（以前のパスのディレクトリとプロジェクトフォルダ）
/// だけを検索します。フォルダはサーバー側のパスです。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn req_search_missing_assets(
    ptr_state: *const ClientStateHandle,
    folder: FfiStringView,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        folder: FfiStringView,
    ) -> Result<(), EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?
            .req_search_missing_assets(folder.as_str()?.to_string());
        Ok(())
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, folder))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

/// 再発見検索1アセット分の結果。`status`: 0=自動付け替え済み（`path` が新所在、`also_found` は
/// 同内容の他コピー）、1=候補あり（`candidates` からユーザー選択）、2=見つからず
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CAssetSearchOutcome {
    pub id: CAssetRef,
    pub status: u8,
    pub path: FfiOwnedString,
    pub candidates: FfiArray<FfiOwnedString>,
    pub also_found: FfiArray<FfiOwnedString>,
}

pub type CAssetSearchResultResult = FfiResult<FfiOption<FfiArray<CAssetSearchOutcome>>>;

/// 再発見検索の結果を取り出します（取り出すと空になります）。
/// 結果がまだ無ければ空の Option を返します。
#[unsafe(no_mangle)]
pub extern "C" fn client_take_asset_search_result(
    ptr_state: *const ClientStateHandle,
) -> CAssetSearchResultResult {
    fn inner(
        ptr_state: *const ClientStateHandle,
    ) -> Result<Option<FfiArray<CAssetSearchOutcome>>, EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?;
        let Some(outcomes) =
            ClientStateHandle::checked_from_ptr(ptr_state)?.take_asset_search_result()?
        else {
            return Ok(None);
        };
        let outcomes: Vec<CAssetSearchOutcome> = outcomes
            .into_iter()
            .map(|outcome| {
                let (status, path, candidates, also_found) = match outcome.status {
                    AssetSearchStatus::Relinked { path, also_found } => {
                        (0, path, Vec::new(), also_found)
                    }
                    AssetSearchStatus::Candidates { paths } => {
                        (1, String::new(), paths, Vec::new())
                    }
                    AssetSearchStatus::NotFound => (2, String::new(), Vec::new(), Vec::new()),
                };
                CAssetSearchOutcome {
                    id: outcome.asset_id.into(),
                    status,
                    path: FfiOwnedString::from_string(path),
                    candidates: FfiArray::from_vec(
                        candidates
                            .into_iter()
                            .map(FfiOwnedString::from_string)
                            .collect(),
                    ),
                    also_found: FfiArray::from_vec(
                        also_found
                            .into_iter()
                            .map(FfiOwnedString::from_string)
                            .collect(),
                    ),
                }
            })
            .collect();
        Ok(Some(FfiArray::from_vec(outcomes)))
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state))) {
        Ok(Ok(v)) => FfiResult::ok(FfiOption::from(v)),
        Ok(Err(e)) => FfiResult::err(e),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

pub type CStringArrayResult = FfiResult<FfiArray<FfiOwnedString>>;

fn string_array_result(result: Result<Vec<String>, EsotereelError>) -> CStringArrayResult {
    match result {
        Ok(values) => FfiResult::ok(FfiArray::from_vec(
            values
                .into_iter()
                .map(FfiOwnedString::from_string)
                .collect(),
        )),
        Err(error) => FfiResult::err(error),
    }
}

/// 同期されたフォルダツリー（相対パスの集合）を返します。
#[unsafe(no_mangle)]
pub extern "C" fn client_synced_asset_folders(
    ptr_state: *const ClientStateHandle,
) -> CStringArrayResult {
    fn inner(ptr_state: *const ClientStateHandle) -> Result<Vec<String>, EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?.synced_asset_folders()
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state))) {
        Ok(result) => string_array_result(result),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

/// アセットツリーの通知を取り出します（取り出すと空になります）。
#[unsafe(no_mangle)]
pub extern "C" fn client_take_asset_tree_notices(
    ptr_state: *const ClientStateHandle,
) -> CStringArrayResult {
    fn inner(ptr_state: *const ClientStateHandle) -> Result<Vec<String>, EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?.take_asset_tree_notices()
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state))) {
        Ok(result) => string_array_result(result),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

/// ファイルを指定フォルダへ新規アセットとして登録します。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn req_register_asset_reference_in_folder(
    ptr_state: *const ClientStateHandle,
    path: FfiStringView,
    folder: FfiStringView,
) -> CAssetRefResult {
    fn inner(
        ptr_state: *const ClientStateHandle,
        path: FfiStringView,
        folder: FfiStringView,
    ) -> Result<CAssetRef, EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?;
        let asset_ref = ClientStateHandle::checked_from_ptr(ptr_state)?
            .req_register_asset_reference_in_folder(
                path.as_str()?.to_string(),
                folder.as_str()?.to_string(),
            )?;
        Ok(asset_ref.into())
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, path, folder))) {
        Ok(r) => FfiResult::from_result(r),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

/// アセットフォルダを作ります。`folder` は相対パスです。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn req_create_asset_folder(
    ptr_state: *const ClientStateHandle,
    folder: FfiStringView,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        folder: FfiStringView,
    ) -> Result<(), EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?
            .req_create_asset_folder(folder.as_str()?.to_string());
        Ok(())
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, folder))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

/// アセットを別フォルダへ移動します。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn req_move_asset(
    ptr_state: *const ClientStateHandle,
    asset_id: CAssetRef,
    folder: FfiStringView,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        asset_id: CAssetRef,
        folder: FfiStringView,
    ) -> Result<(), EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?
            .req_move_asset(asset_id.into(), folder.as_str()?.to_string());
        Ok(())
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, asset_id, folder))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

/// アセットの2D配置座標を更新します。
#[unsafe(no_mangle)]
pub extern "C" fn req_set_asset_position(
    ptr_state: *const ClientStateHandle,
    asset_id: CAssetRef,
    x: f64,
    y: f64,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        asset_id: CAssetRef,
        x: f64,
        y: f64,
    ) -> Result<(), EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?.req_set_asset_position(
            asset_id.into(),
            x,
            y,
        );
        Ok(())
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, asset_id, x, y))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

/// `assets/` の再スキャンを要求します。
#[unsafe(no_mangle)]
pub extern "C" fn req_rescan_asset_tree(ptr_state: *const ClientStateHandle) -> FfiResultVoid {
    fn inner(ptr_state: *const ClientStateHandle) -> Result<(), EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?.req_rescan_asset_tree();
        Ok(())
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

/// アセットフォルダを改名します。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn req_rename_asset_folder(
    ptr_state: *const ClientStateHandle,
    folder: FfiStringView,
    new_name: FfiStringView,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        folder: FfiStringView,
        new_name: FfiStringView,
    ) -> Result<(), EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?
            .req_rename_asset_folder(folder.as_str()?.to_string(), new_name.as_str()?.to_string());
        Ok(())
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, folder, new_name))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

/// アセットフォルダを別の親フォルダ配下へ移動します。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn req_move_asset_folder(
    ptr_state: *const ClientStateHandle,
    folder: FfiStringView,
    dest_parent: FfiStringView,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        folder: FfiStringView,
        dest_parent: FfiStringView,
    ) -> Result<(), EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?.req_move_asset_folder(
            folder.as_str()?.to_string(),
            dest_parent.as_str()?.to_string(),
        );
        Ok(())
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, folder, dest_parent))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

/// アセットフォルダを中身ごと削除します。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn req_delete_asset_folder(
    ptr_state: *const ClientStateHandle,
    folder: FfiStringView,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        folder: FfiStringView,
    ) -> Result<(), EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?
            .req_delete_asset_folder(folder.as_str()?.to_string());
        Ok(())
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, folder))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

/// kind 選択プロンプト1件分の FFI 表現です。候補は kind ID 文字列の列
/// （表示名は ID そのもの）で、選んだ ID を明示指定の再送に使います。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CKindSelectionPrompt {
    pub asset_id: CAssetRef,
    pub path: FfiOwnedString,
    pub timeline_id: TimelineId,
    pub layer_id: LayerId,
    pub position: TimelineTick,
    pub duration: TimelineTick,
    pub candidates: FfiArray<FfiOwnedString>,
}

pub type CKindSelectionPromptResult = FfiResult<FfiOption<CKindSelectionPrompt>>;

/// kind 選択プロンプトを1件取り出します（取り出すと列から消えます）。
/// 無ければ空の Option を返します。
#[unsafe(no_mangle)]
pub extern "C" fn client_take_kind_selection_prompt(
    ptr_state: *const ClientStateHandle,
) -> CKindSelectionPromptResult {
    fn inner(
        ptr_state: *const ClientStateHandle,
    ) -> Result<Option<CKindSelectionPrompt>, EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?;
        let Some(prompt) =
            ClientStateHandle::checked_from_ptr(ptr_state)?.take_kind_selection_prompt()?
        else {
            return Ok(None);
        };
        Ok(Some(CKindSelectionPrompt {
            asset_id: prompt.asset_id.into(),
            path: FfiOwnedString::from_string(prompt.path),
            timeline_id: prompt.timeline_id,
            layer_id: prompt.layer_id,
            position: prompt.position,
            duration: prompt.duration,
            candidates: FfiArray::from_vec(
                prompt
                    .candidates
                    .into_iter()
                    .map(FfiOwnedString::from_string)
                    .collect(),
            ),
        }))
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state))) {
        Ok(Ok(v)) => FfiResult::ok(FfiOption::from(v)),
        Ok(Err(e)) => FfiResult::err(e),
        Err(panic) => FfiResult::err_panic(panic),
    }
}
