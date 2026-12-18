use std::panic::{AssertUnwindSafe, catch_unwind};

use esotereel_gui_lib::{
    EsotereelError, TimelineId,
    render::{CameraInfo, OffscreenTarget, WGpuUtil, render_frame_to_bytes},
};

use crate::ffi::{array::FfiArray, result::FfiResult, state::ClientStateHandle};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct FrameRenderResult {
    pub width: u32,
    pub height: u32,
    pub data: FfiArray<u8>,
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wgpuutil_render_frame_offscreen(
    ptr_wgpu: *mut WGpuUtil,
    ptr_offscreen: *mut OffscreenTarget,
    ptr_state: *const ClientStateHandle,
    ptr_camera_info: *const CameraInfo,
    timeline_id: TimelineId,
    current_frame: i64,
) -> FfiResult<FrameRenderResult> {
    FfiResult::from_panic_result_result(catch_unwind(AssertUnwindSafe(|| {
        if ptr_wgpu.is_null()
            || ptr_offscreen.is_null()
            || ptr_state.is_null()
            || ptr_camera_info.is_null()
        {
            return Err(EsotereelError::NullPointer("pointer is null".to_string()).into());
        }

        let state = ClientStateHandle::from_ptr(ptr_state);
        let wgpuutil = unsafe { &mut *ptr_wgpu };
        let offscreen = unsafe { &*ptr_offscreen };
        let camera_info = unsafe { &*ptr_camera_info };

        let frame = render_frame_to_bytes(
            wgpuutil,
            offscreen,
            &state,
            camera_info,
            timeline_id,
            current_frame,
        )?;

        Ok(FrameRenderResult {
            data: FfiArray::from_vec(frame.data),
            width: frame.width,
            height: frame.height,
        })
    })))
}
