use esotereel_gui_lib::EsotereelError;
use esotereel_gui_lib::{
    Clip, ClipId, Layer, LayerFolder, LayerFolderId, LayerId, Timeline, TimelineTick,
    project_query::{
        timeline_can_place, timeline_clip_and_layer, timeline_folder_by_id, timeline_fps,
        timeline_layer_by_execution_index, timeline_layer_by_id,
        timeline_layer_id_at_execution_index, timeline_layers_count, timeline_resolution_height,
        timeline_resolution_width,
    },
};

use crate::{
    ffi::{option::FfiOption, result::FfiResult},
    slice_from_ptr_or_empty,
};

#[unsafe(no_mangle)]
pub unsafe extern "C" fn timeline_find_clip_by_id(
    ptr: *const Timeline,
    clip_id: ClipId,
    out_layer_id: *mut LayerId,
) -> FfiResult<FfiOption<*const Clip>> {
    fn inner(
        ptr: *const Timeline,
        clip_id: ClipId,
        out_layer_id: *mut LayerId,
    ) -> Result<Option<*const Clip>, EsotereelError> {
        if ptr.is_null() {
            return Err(EsotereelError::NullPointer("timeline".to_string()));
        }
        let timeline = unsafe { &*ptr };
        let Some((clip, layer_id)) = timeline_clip_and_layer(timeline, clip_id) else {
            return Ok(None);
        };
        unsafe {
            if !out_layer_id.is_null() {
                *out_layer_id = layer_id;
            }
        };
        Ok(Some(clip as *const Clip))
    }

    FfiResult::from_panic_result_result_option(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            inner(ptr, clip_id, out_layer_id)
        })),
        FfiOption::from_option,
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn timeline_can_place_clip_at(
    ptr: *const Timeline,
    layer_id: LayerId,
    position: TimelineTick,
    duration: TimelineTick,
    exclude_ids_ptr: *const u64,
    exclude_ids_len: usize,
) -> bool {
    if ptr.is_null() {
        return false;
    }
    let timeline = unsafe { &(*ptr) };
    let exclude_ids = unsafe { slice_from_ptr_or_empty(exclude_ids_ptr, exclude_ids_len) };
    timeline_can_place(timeline, layer_id, position, duration, exclude_ids)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn timeline_get_fps(ptr: *const Timeline) -> f64 {
    if ptr.is_null() {
        return f64::NAN;
    }
    timeline_fps(unsafe { &(*ptr) })
}

/// タイムラインの解像度の幅（ピクセル）を返します。null なら 0 です。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn timeline_get_resolution_width(ptr: *const Timeline) -> u32 {
    if ptr.is_null() {
        return 0;
    }
    timeline_resolution_width(unsafe { &(*ptr) })
}

/// タイムラインの解像度の高さ（ピクセル）を返します。null なら 0 です。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn timeline_get_resolution_height(ptr: *const Timeline) -> u32 {
    if ptr.is_null() {
        return 0;
    }
    timeline_resolution_height(unsafe { &(*ptr) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn timeline_get_layer_by_id(
    ptr: *const Timeline,
    layer_id: LayerId,
) -> *const Layer {
    if ptr.is_null() {
        return std::ptr::null();
    }
    timeline_layer_by_id(unsafe { &(*ptr) }, layer_id)
        .map(|layer| layer as *const Layer)
        .unwrap_or(std::ptr::null())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn timeline_get_folder_by_id(
    ptr: *const Timeline,
    folder_id: LayerFolderId,
) -> *const LayerFolder {
    if ptr.is_null() {
        return std::ptr::null();
    }
    timeline_folder_by_id(unsafe { &(*ptr) }, folder_id)
        .map(|layer| layer as *const LayerFolder)
        .unwrap_or(std::ptr::null())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn timeline_get_layer_by_execution_index(
    ptr: *const Timeline,
    index: usize,
) -> *const Layer {
    let Some(timeline) = (unsafe { ptr.as_ref() }) else {
        return std::ptr::null();
    };
    timeline_layer_by_execution_index(timeline, index)
        .map(|layer| layer as *const Layer)
        .unwrap_or(std::ptr::null())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn timeline_get_layers_count(ptr: *const Timeline) -> usize {
    if ptr.is_null() {
        return 0;
    }
    timeline_layers_count(unsafe { &*ptr })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn timeline_get_layer_id_at_execution_index(
    ptr: *const Timeline,
    index: usize,
) -> u64 {
    if ptr.is_null() {
        return 0;
    }
    timeline_layer_id_at_execution_index(unsafe { &(*ptr) }, index)
}
