use std::panic::{AssertUnwindSafe, catch_unwind};

use esotereel_gui_lib::{
    EsotereelError, TimelineId,
    render::{
        CameraInfo, PreviewTarget, RenderedFrame, WGpuUtil, flush_preview_target,
        render_frame_to_bytes,
    },
};

use crate::ffi::{array::FfiArray, result::FfiResult, state::ClientStateHandle};

/// 描画結果。非同期読み戻しのため返るのは1つ前のフレーム
/// has_frame=false は初回（前フレーム無し）。data は空
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FrameRenderResult {
    pub has_frame: bool,
    pub width: u32,
    pub height: u32,
    pub data: FfiArray<u8>,
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wgpuutil_render_frame_offscreen(
    ptr_wgpu: *mut WGpuUtil,
    ptr_offscreen: *mut PreviewTarget,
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
        let offscreen = unsafe { &mut *ptr_offscreen };
        let camera_info = unsafe { &*ptr_camera_info };

        let frame = render_frame_to_bytes(
            wgpuutil,
            offscreen,
            &state,
            camera_info,
            timeline_id,
            current_frame,
        )?;

        Ok(frame_result(frame))
    })))
}

/// 保留中フレームの取り出し（新規描画なし）
#[unsafe(no_mangle)]
pub unsafe extern "C" fn preview_target_flush(
    ptr_wgpu: *mut WGpuUtil,
    ptr_offscreen: *mut PreviewTarget,
) -> FfiResult<FrameRenderResult> {
    FfiResult::from_panic_result_result(catch_unwind(AssertUnwindSafe(|| {
        if ptr_wgpu.is_null() || ptr_offscreen.is_null() {
            return Err(EsotereelError::NullPointer("pointer is null".to_string()).into());
        }
        let wgpuutil = unsafe { &mut *ptr_wgpu };
        let offscreen = unsafe { &mut *ptr_offscreen };
        Ok(frame_result(flush_preview_target(wgpuutil, offscreen)?))
    })))
}

fn frame_result(frame: Option<RenderedFrame>) -> FrameRenderResult {
    match frame {
        Some(frame) => FrameRenderResult {
            has_frame: true,
            data: FfiArray::from_vec(frame.data),
            width: frame.width,
            height: frame.height,
        },
        None => FrameRenderResult {
            has_frame: false,
            data: FfiArray::from_vec(Vec::new()),
            width: 0,
            height: 0,
        },
    }
}
