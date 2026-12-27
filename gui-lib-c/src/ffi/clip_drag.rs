//! クリップのパネル間ドラッグ用 FFI です。処理は gui-lib の
//! `clip_drag` にあり、ここはポインター変換だけを行います。

use esotereel_gui_lib::{
    EsotereelError, LayerId, TimelineId, TimelineTick, clip_drag::resolve_drop_mode,
};

use crate::{
    ffi::{
        result::{FfiResult, FfiResultVoid},
        state::ClientStateHandle,
        stringview::{FfiOwnedString, FfiStringView},
    },
    slice_from_ptr_or_empty,
};

/// ドロップ操作種別の C 表現です（0=Move, 1=Copy, 2=Link）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn clip_drop_mode(
    same_project: bool,
    ctrl: bool,
    shift: bool,
    alt: bool,
) -> u8 {
    match resolve_drop_mode(same_project, ctrl, shift, alt) {
        esotereel_gui_lib::clip_drag::ClipDropMode::Move => 0,
        esotereel_gui_lib::clip_drag::ClipDropMode::Copy => 1,
        esotereel_gui_lib::clip_drag::ClipDropMode::Link => 2,
    }
}

/// 現在のプロジェクト ID（UUID 文字列、無ければ空）を返します。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn project_id_ffi(
    ptr_state: *const ClientStateHandle,
) -> FfiResult<FfiOwnedString> {
    fn inner(ptr_state: *const ClientStateHandle) -> Result<FfiOwnedString, EsotereelError> {
        let state = ClientStateHandle::checked_from_ptr(ptr_state)?;
        Ok(FfiOwnedString::from_string(state.project_id()?))
    }
    FfiResult::from_result(inner(ptr_state))
}

/// 選択クリップのテンプレート形式 JSON を返します（遅延生成用）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn clip_template_json_ffi(
    ptr_state: *const ClientStateHandle,
    timeline_id: TimelineId,
    clip_ids_ptr: *const u64,
    clip_ids_len: usize,
    name: FfiStringView,
) -> FfiResult<FfiOwnedString> {
    fn inner(
        ptr_state: *const ClientStateHandle,
        timeline_id: TimelineId,
        clip_ids_ptr: *const u64,
        clip_ids_len: usize,
        name: FfiStringView,
    ) -> Result<FfiOwnedString, EsotereelError> {
        let state = ClientStateHandle::checked_from_ptr(ptr_state)?;
        let clip_ids = unsafe { slice_from_ptr_or_empty(clip_ids_ptr, clip_ids_len) };
        Ok(FfiOwnedString::from_string(state.clip_template_json(
            timeline_id,
            clip_ids,
            name.as_str()?.to_string(),
        )?))
    }
    FfiResult::from_result(inner(
        ptr_state,
        timeline_id,
        clip_ids_ptr,
        clip_ids_len,
        name,
    ))
}

/// 同一プロジェクト内のタイムライン間移動／複写を要求します。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn transfer_clips_ffi(
    ptr_state: *const ClientStateHandle,
    from_timeline_id: TimelineId,
    to_timeline_id: TimelineId,
    clip_ids_ptr: *const u64,
    clip_ids_len: usize,
    layer_id: LayerId,
    position: TimelineTick,
    move_clips: bool,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        from_timeline_id: TimelineId,
        to_timeline_id: TimelineId,
        clip_ids_ptr: *const u64,
        clip_ids_len: usize,
        layer_id: LayerId,
        position: TimelineTick,
        move_clips: bool,
    ) -> Result<(), EsotereelError> {
        let state = ClientStateHandle::checked_from_ptr(ptr_state)?;
        let clip_ids = unsafe { slice_from_ptr_or_empty(clip_ids_ptr, clip_ids_len) };
        state.req_transfer_clips(
            from_timeline_id,
            to_timeline_id,
            clip_ids.to_vec(),
            layer_id,
            position,
            move_clips,
        );
        Ok(())
    }
    FfiResultVoid::from_result(inner(
        ptr_state,
        from_timeline_id,
        to_timeline_id,
        clip_ids_ptr,
        clip_ids_len,
        layer_id,
        position,
        move_clips,
    ))
}

/// テンプレート形式ペイロードの展開を要求します（copy-on-drop）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn expand_clip_template_data_ffi(
    ptr_state: *const ClientStateHandle,
    template_json: FfiStringView,
    timeline_id: TimelineId,
    layer_id: LayerId,
    position: TimelineTick,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        template_json: FfiStringView,
        timeline_id: TimelineId,
        layer_id: LayerId,
        position: TimelineTick,
    ) -> Result<(), EsotereelError> {
        let state = ClientStateHandle::checked_from_ptr(ptr_state)?;
        state.req_expand_clip_template_data(
            template_json.as_str()?.to_string(),
            timeline_id,
            layer_id,
            position,
        );
        Ok(())
    }
    FfiResultVoid::from_result(inner(
        ptr_state,
        template_json,
        timeline_id,
        layer_id,
        position,
    ))
}

/// クリップ削除を要求します。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn remove_clips_ffi(
    ptr_state: *const ClientStateHandle,
    timeline_id: TimelineId,
    clip_ids_ptr: *const u64,
    clip_ids_len: usize,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        timeline_id: TimelineId,
        clip_ids_ptr: *const u64,
        clip_ids_len: usize,
    ) -> Result<(), EsotereelError> {
        let state = ClientStateHandle::checked_from_ptr(ptr_state)?;
        let clip_ids = unsafe { slice_from_ptr_or_empty(clip_ids_ptr, clip_ids_len) };
        state.req_remove_clips(timeline_id, clip_ids.to_vec());
        Ok(())
    }
    FfiResultVoid::from_result(inner(ptr_state, timeline_id, clip_ids_ptr, clip_ids_len))
}
