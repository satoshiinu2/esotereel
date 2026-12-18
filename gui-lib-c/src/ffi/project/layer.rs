use std::panic::{AssertUnwindSafe, catch_unwind};

use esotereel_gui_lib::{
    Clip, EsotereelError, Layer, LayerFolder, Timeline, TimelineTick,
    project_query::{
        layer_clip_at_index, layer_clip_at_position, layer_clips_count,
        layer_clip_at_frame, layer_folder_name, layer_name,
    },
};

use crate::ffi::{result::FfiResult, stringview::FfiStringView};

#[unsafe(no_mangle)]
pub extern "C" fn layer_find_clip_at_frame(
    layer_ptr: *const Layer,
    timeline_ptr: *const Timeline,
    frame: TimelineTick,
) -> FfiResult<*const Clip> {
    fn inner(
        layer_ptr: *const Layer,
        timeline_ptr: *const Timeline,
        frame: TimelineTick,
    ) -> anyhow::Result<*const Clip> {
        if layer_ptr.is_null() || timeline_ptr.is_null() {
            anyhow::bail!(EsotereelError::NullPointer("layer_ptr".to_string()));
        }
        let layer = unsafe { &(*layer_ptr) };
        let timeline = unsafe { &(*timeline_ptr) };
        Ok(layer_clip_at_frame(layer, timeline, frame)? as *const Clip)
    }

    FfiResult::from_panic_result_result(catch_unwind(AssertUnwindSafe(|| {
        inner(layer_ptr, timeline_ptr, frame)
    })))
}

#[unsafe(no_mangle)]
pub extern "C" fn layer_get_clips_count(ptr: *const Layer) -> usize {
    if ptr.is_null() {
        return 0;
    }
    layer_clips_count(unsafe { &*ptr })
}

// Layerのライフタイム内ならStringViewは有効
#[unsafe(no_mangle)]
pub extern "C" fn layer_get_name(ptr: *const Layer) -> FfiResult<FfiStringView> {
    if ptr.is_null() {
        return FfiResult::err(EsotereelError::NullPointer("layer_ptr".to_string()).into());
    }
    FfiResult::ok(FfiStringView::from_str(layer_name(unsafe { &*ptr })))
}

// のライフタイム内ならStringViewは有効
#[unsafe(no_mangle)]
pub extern "C" fn layer_folder_get_name(ptr: *const LayerFolder) -> FfiResult<FfiStringView> {
    if ptr.is_null() {
        return FfiResult::err(EsotereelError::NullPointer("layer_folder_ptr".to_string()).into());
    }
    FfiResult::ok(FfiStringView::from_str(layer_folder_name(unsafe {
        &*ptr
    })))
}

// Index-based clip access - replaces iterator pattern
#[unsafe(no_mangle)]
pub extern "C" fn layer_get_clip_at_index(
    layer_ptr: *const Layer,
    timeline_ptr: *const Timeline,
    index: usize,
) -> FfiResult<*const Clip> {
    fn inner(
        layer_ptr: *const Layer,
        timeline_ptr: *const Timeline,
        index: usize,
    ) -> anyhow::Result<*const Clip> {
        if layer_ptr.is_null() || timeline_ptr.is_null() {
            anyhow::bail!(EsotereelError::NullPointer(
                "One or more pointers are null".to_string()
            ));
        }
        let layer = unsafe { &(*layer_ptr) };
        let timeline = unsafe { &(*timeline_ptr) };
        Ok(layer_clip_at_index(layer, timeline, index)? as *const Clip)
    }

    FfiResult::from_panic_result_result(catch_unwind(AssertUnwindSafe(|| {
        inner(layer_ptr, timeline_ptr, index)
    })))
}

#[unsafe(no_mangle)]
pub extern "C" fn layer_get_clip_at_position(
    layer_ptr: *const Layer,
    timeline_ptr: *const Timeline,
    position: TimelineTick,
) -> FfiResult<*const Clip> {
    fn inner(
        layer_ptr: *const Layer,
        timeline_ptr: *const Timeline,
        position: TimelineTick,
    ) -> anyhow::Result<*const Clip> {
        if layer_ptr.is_null() || timeline_ptr.is_null() {
            anyhow::bail!(EsotereelError::NullPointer(
                "One or more pointers are null".to_string()
            ));
        }
        let layer = unsafe { &(*layer_ptr) };
        let timeline = unsafe { &(*timeline_ptr) };
        Ok(layer_clip_at_position(layer, timeline, position)? as *const Clip)
    }

    FfiResult::from_panic_result_result(catch_unwind(AssertUnwindSafe(|| {
        inner(layer_ptr, timeline_ptr, position)
    })))
}
