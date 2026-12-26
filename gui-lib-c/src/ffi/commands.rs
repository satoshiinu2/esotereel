use std::panic::{AssertUnwindSafe, catch_unwind};

use esotereel_gui_lib::{
    AssetRef, EsotereelError, LayerFolderId, LayerId, TimelineId, TimelineTick,
};

use esotereel_gui_lib::commands::CommandQueue;

use crate::{
    ffi::{
        project_files::CAssetRef,
        result::FfiResultVoid,
        state::{ClientStateHandle, OptionProject},
        stringview::FfiStringView,
    },
    slice_from_ptr_or_empty,
};

#[unsafe(no_mangle)]
pub unsafe extern "C" fn command_queue_new() -> *mut CommandQueue {
    Box::into_raw(Box::new(CommandQueue::default()))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn command_queue_drop(ptr: *mut CommandQueue) -> FfiResultVoid {
    fn inner(ptr: *mut CommandQueue) -> Result<(), EsotereelError> {
        if ptr.is_null() {
            return Err(EsotereelError::NullPointer("ptr_queue".to_owned()));
        }
        catch_unwind(AssertUnwindSafe(|| {
            unsafe { drop(Box::from_raw(ptr)) };
        }))
        .map_err(|_| EsotereelError::Panic("panic while dropping command queue".to_string()))
    }
    FfiResultVoid::from_result(inner(ptr))
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn command_queue_send_all(
    ptr_queue: *mut CommandQueue,
    ptr_state: *const ClientStateHandle,
) -> FfiResultVoid {
    fn inner(
        ptr_queue: *mut CommandQueue,
        ptr_state: *const ClientStateHandle,
    ) -> Result<(), EsotereelError> {
        if ptr_queue.is_null() {
            return Err(EsotereelError::NullPointer("ptr_queue".to_owned()));
        }
        if ptr_state.is_null() {
            return Err(EsotereelError::NullPointer("ptr_state".to_owned()));
        }

        let state = ClientStateHandle::from_ptr(ptr_state);

        catch_unwind(AssertUnwindSafe(|| {
            let queue = unsafe { &mut *ptr_queue };
            queue.send_all_to(&state);
        }))
        .map_err(|_| EsotereelError::Panic("panic while sending command queue".to_string()))
    }
    FfiResultVoid::from_result(inner(ptr_queue, ptr_state))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn req_cmd_clip_move_mul(
    ptr_queue: *mut CommandQueue,
    ptr_opt_project: *const OptionProject,
    timeline_id: TimelineId,
    ptr: *const u64,
    len: usize,
    position_moved: TimelineTick,
    duration_added: TimelineTick,
    layer_moved: isize,
) -> FfiResultVoid {
    fn inner(
        ptr_queue: *mut CommandQueue,
        ptr_opt_project: *const OptionProject,
        timeline_id: TimelineId,
        ptr: *const u64,
        len: usize,
        position_moved: TimelineTick,
        duration_added: TimelineTick,
        layer_moved: isize,
    ) -> Result<(), EsotereelError> {
        if ptr_queue.is_null() {
            return Err(EsotereelError::NullPointer("ptr_queue".to_owned()));
        }
        if ptr_opt_project.is_null() {
            return Err(EsotereelError::NullPointer("ptr_opt_project".to_owned()));
        }

        let project = unsafe { &*ptr_opt_project }.as_ref();

        let clip_ids = unsafe { slice_from_ptr_or_empty(ptr, len) };

        let queue = unsafe { &mut *ptr_queue };
        queue.req_cmd_clip_move_mul(
            project,
            timeline_id,
            clip_ids,
            position_moved,
            duration_added,
            layer_moved,
        )?;

        Ok(())
    }

    FfiResultVoid::from_panic_result_result(catch_unwind(AssertUnwindSafe(|| {
        inner(
            ptr_queue,
            ptr_opt_project,
            timeline_id,
            ptr,
            len,
            position_moved,
            duration_added,
            layer_moved,
        )
    })))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn req_cmd_clip_resize_mul(
    ptr_queue: *mut CommandQueue,
    ptr_opt_project: *const OptionProject,
    timeline_id: TimelineId,
    ptr: *const u64,
    len: usize,
    left_edge: bool,
    frame_delta: TimelineTick,
) -> FfiResultVoid {
    fn inner(
        ptr_queue: *mut CommandQueue,
        ptr_opt_project: *const OptionProject,
        timeline_id: TimelineId,
        ptr: *const u64,
        len: usize,
        left_edge: bool,
        frame_delta: TimelineTick,
    ) -> Result<(), EsotereelError> {
        if ptr_queue.is_null() {
            return Err(EsotereelError::NullPointer("ptr_queue".to_owned()));
        }
        if ptr_opt_project.is_null() {
            return Err(EsotereelError::NullPointer("ptr_opt_project".to_owned()));
        }

        let project = unsafe { &*ptr_opt_project }.as_ref();

        let clip_ids = unsafe { slice_from_ptr_or_empty(ptr, len) };

        let queue = unsafe { &mut *ptr_queue };
        queue.req_cmd_clip_resize_mul(project, timeline_id, clip_ids, left_edge, frame_delta)?;

        Ok(())
    }

    FfiResultVoid::from_panic_result_result(catch_unwind(AssertUnwindSafe(|| {
        inner(
            ptr_queue,
            ptr_opt_project,
            timeline_id,
            ptr,
            len,
            left_edge,
            frame_delta,
        )
    })))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn req_cmd_add_clip_with_source(
    ptr_queue: *mut CommandQueue,
    ptr_state: *const ClientStateHandle,
    timeline_id: TimelineId,
    position: TimelineTick,
    layer_id: LayerId,
    source_path: FfiStringView,
) -> FfiResultVoid {
    fn inner(
        ptr_queue: *mut CommandQueue,
        ptr_state: *const ClientStateHandle,
        timeline_id: TimelineId,
        position: TimelineTick,
        layer_id: LayerId,
        source_path: FfiStringView,
    ) -> Result<(), EsotereelError> {
        if ptr_queue.is_null() {
            return Err(EsotereelError::NullPointer("ptr_queue".to_string()));
        }
        if ptr_state.is_null() {
            return Err(EsotereelError::NullPointer("ptr_state".to_string()));
        }

        let state = ClientStateHandle::from_ptr(ptr_state);

        let queue = unsafe { &mut *ptr_queue };
        queue.req_cmd_add_clip_with_source(
            &state,
            timeline_id,
            position,
            layer_id,
            source_path.as_str().unwrap_or(""),
        )?;

        Ok(())
    }

    FfiResultVoid::from_panic_result_result(catch_unwind(AssertUnwindSafe(|| {
        inner(
            ptr_queue,
            ptr_state,
            timeline_id,
            position,
            layer_id,
            source_path,
        )
    })))
}

/// 登録済みアセットの参照（16 バイトのまま）からクリップを追加します。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn req_cmd_add_clip_from_asset(
    ptr_queue: *mut CommandQueue,
    ptr_state: *const ClientStateHandle,
    timeline_id: TimelineId,
    position: TimelineTick,
    layer_id: LayerId,
    asset_id: CAssetRef,
) -> FfiResultVoid {
    fn inner(
        ptr_queue: *mut CommandQueue,
        ptr_state: *const ClientStateHandle,
        timeline_id: TimelineId,
        position: TimelineTick,
        layer_id: LayerId,
        asset_id: CAssetRef,
    ) -> Result<(), EsotereelError> {
        if ptr_queue.is_null() {
            return Err(EsotereelError::NullPointer("ptr_queue".to_string()));
        }
        if ptr_state.is_null() {
            return Err(EsotereelError::NullPointer("ptr_state".to_string()));
        }

        let state = ClientStateHandle::from_ptr(ptr_state);

        let queue = unsafe { &mut *ptr_queue };
        queue.req_cmd_add_clip_from_asset(
            &state,
            timeline_id,
            position,
            layer_id,
            AssetRef::from_bytes(asset_id.bytes),
        )?;

        Ok(())
    }

    FfiResultVoid::from_panic_result_result(catch_unwind(AssertUnwindSafe(|| {
        inner(
            ptr_queue,
            ptr_state,
            timeline_id,
            position,
            layer_id,
            asset_id,
        )
    })))
}

/// kind を明示指定して登録済みアセットからクリップを追加します。
/// 判別に当たらずプロンプトで選んだ場合の再送経路です。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn req_cmd_add_clip_from_asset_with_kind(
    ptr_queue: *mut CommandQueue,
    ptr_state: *const ClientStateHandle,
    timeline_id: TimelineId,
    position: TimelineTick,
    layer_id: LayerId,
    asset_id: CAssetRef,
    kind_id: FfiStringView,
) -> FfiResultVoid {
    fn inner(
        ptr_queue: *mut CommandQueue,
        ptr_state: *const ClientStateHandle,
        timeline_id: TimelineId,
        position: TimelineTick,
        layer_id: LayerId,
        asset_id: CAssetRef,
        kind_id: FfiStringView,
    ) -> Result<(), EsotereelError> {
        if ptr_queue.is_null() {
            return Err(EsotereelError::NullPointer("ptr_queue".to_string()));
        }
        if ptr_state.is_null() {
            return Err(EsotereelError::NullPointer("ptr_state".to_string()));
        }
        let state = ClientStateHandle::from_ptr(ptr_state);
        let queue = unsafe { &mut *ptr_queue };
        queue.req_cmd_add_clip_from_asset_with_kind(
            &state,
            timeline_id,
            position,
            layer_id,
            AssetRef::from_bytes(asset_id.bytes),
            kind_id.as_str()?,
        )?;
        Ok(())
    }
    FfiResultVoid::from_panic_result_result(catch_unwind(AssertUnwindSafe(|| {
        inner(
            ptr_queue,
            ptr_state,
            timeline_id,
            position,
            layer_id,
            asset_id,
            kind_id,
        )
    })))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn req_cmd_set_timeline_resolution(
    ptr_queue: *mut CommandQueue,
    timeline_id: TimelineId,
    width: u32,
    height: u32,
) -> FfiResultVoid {
    fn inner(
        ptr_queue: *mut CommandQueue,
        timeline_id: TimelineId,
        width: u32,
        height: u32,
    ) -> Result<(), EsotereelError> {
        if ptr_queue.is_null() {
            return Err(EsotereelError::NullPointer("ptr_queue".to_string()));
        }

        let queue = unsafe { &mut *ptr_queue };
        queue.req_cmd_set_timeline_resolution(timeline_id, width, height);
        Ok(())
    }

    FfiResultVoid::from_panic_result_result(catch_unwind(AssertUnwindSafe(|| {
        inner(ptr_queue, timeline_id, width, height)
    })))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn req_cmd_add_layer(
    ptr_queue: *mut CommandQueue,
    timeline_id: TimelineId,
    has_parent: bool,
    parent_folder_id: LayerFolderId,
    has_insert_index: bool,
    insert_index: usize,
    name: FfiStringView,
) -> FfiResultVoid {
    fn inner(
        ptr_queue: *mut CommandQueue,
        timeline_id: TimelineId,
        has_parent: bool,
        parent_folder_id: LayerFolderId,
        has_insert_index: bool,
        insert_index: usize,
        name: FfiStringView,
    ) -> Result<(), EsotereelError> {
        if ptr_queue.is_null() {
            return Err(EsotereelError::NullPointer("ptr_queue".to_string()));
        }

        let queue = unsafe { &mut *ptr_queue };
        queue.req_cmd_add_layer(
            timeline_id,
            has_parent,
            parent_folder_id,
            has_insert_index,
            insert_index,
            name.as_str().unwrap_or(""),
        );
        Ok(())
    }

    FfiResultVoid::from_panic_result_result(catch_unwind(AssertUnwindSafe(|| {
        inner(
            ptr_queue,
            timeline_id,
            has_parent,
            parent_folder_id,
            has_insert_index,
            insert_index,
            name,
        )
    })))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn req_cmd_add_folder(
    ptr_queue: *mut CommandQueue,
    timeline_id: TimelineId,
    has_parent: bool,
    parent_folder_id: LayerFolderId,
    has_insert_index: bool,
    insert_index: usize,
    name: FfiStringView,
) -> FfiResultVoid {
    fn inner(
        ptr_queue: *mut CommandQueue,
        timeline_id: TimelineId,
        has_parent: bool,
        parent_folder_id: LayerFolderId,
        has_insert_index: bool,
        insert_index: usize,
        name: FfiStringView,
    ) -> Result<(), EsotereelError> {
        if ptr_queue.is_null() {
            return Err(EsotereelError::NullPointer("ptr_queue".to_string()));
        }

        let queue = unsafe { &mut *ptr_queue };
        queue.req_cmd_add_folder(
            timeline_id,
            has_parent,
            parent_folder_id,
            has_insert_index,
            insert_index,
            name.as_str().unwrap_or(""),
        );

        Ok(())
    }

    FfiResultVoid::from_panic_result_result(catch_unwind(AssertUnwindSafe(|| {
        inner(
            ptr_queue,
            timeline_id,
            has_parent,
            parent_folder_id,
            has_insert_index,
            insert_index,
            name,
        )
    })))
}
