use esotereel_gui_lib::EsotereelError;
use std::{
    collections::HashSet,
    panic::{AssertUnwindSafe, catch_unwind},
};

use esotereel_gui_lib::{
    ClipId, LayerId, Project, Timeline, TimelineId, TimelineTick,
    render_rows::{LayerRowKind, build_render_rows},
};

use crate::{
    ffi::{log_if_panicked, result::FfiResultVoid},
    slice_from_ptr_or_empty,
};

#[repr(C)]
pub struct ClipRenderInfo {
    pub clip_id: ClipId,
    pub abs_frame: TimelineTick,
    pub duration: TimelineTick,
    pub is_composite: bool,
    pub is_open: bool,
}

#[repr(C)]
pub enum FfiLayerRowKind {
    Layer,
    Folder,
}

#[repr(C)]
pub struct FfiLayerRow {
    pub node_kind: FfiLayerRowKind,
    pub node_id: LayerId,
    pub timeline_id: TimelineId,
    pub depth: u32,
    pub is_folder_open: bool,
    pub clip_start: u32, // clips配列内の開始インデックス
    pub clip_count: u32,
}

pub struct RenderRowsResult {
    rows: Vec<FfiLayerRow>,
    clips: Vec<ClipRenderInfo>, // 全行ぶんのクリップを1本の配列にまとめたもの
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn render_rows_build(
    project: *const Option<Project>,
    timeline: *const Timeline,
    open_ids_ptr: *const u64,
    open_ids_len: usize,
    open_folder_ids_ptr: *const u64,
    open_folder_ids_len: usize,
    out: *mut *mut RenderRowsResult,
) -> FfiResultVoid {
    fn inner(
        project: *const Option<Project>,
        timeline: *const Timeline,
        open_ids_ptr: *const u64,
        open_ids_len: usize,
        open_folder_ids_ptr: *const u64,
        open_folder_ids_len: usize,
        out: *mut *mut RenderRowsResult,
    ) -> Result<(), EsotereelError> {
        if project.is_null() || timeline.is_null() || out.is_null() {
            return Err(EsotereelError::NullPointer("render_rows_build".to_string()));
        }
        let project = unsafe { &*project };
        let timeline = unsafe { &*timeline };
        let open_ids: HashSet<u64> = unsafe {
            slice_from_ptr_or_empty(open_ids_ptr, open_ids_len)
                .iter()
                .cloned()
                .collect()
        };
        let open_folder_ids: HashSet<u64> = unsafe {
            slice_from_ptr_or_empty(open_folder_ids_ptr, open_folder_ids_len)
                .iter()
                .cloned()
                .collect()
        };

        let layer_rows = build_render_rows(project.as_ref(), timeline, &open_ids, &open_folder_ids);

        // フラット化: rows + clips の2本の配列に変換
        let mut rows = Vec::with_capacity(layer_rows.len());
        let mut clips = Vec::new();
        for row in layer_rows {
            let clip_start = clips.len() as u32;
            let clip_count = row.clips.len() as u32;
            clips.extend(row.clips.into_iter().map(|clip| ClipRenderInfo {
                clip_id: clip.clip_id,
                abs_frame: clip.abs_frame,
                duration: clip.duration,
                is_composite: clip.is_composite,
                is_open: clip.is_open,
            }));
            let (node_kind, node_id) = match row.kind {
                LayerRowKind::Layer(id) => (FfiLayerRowKind::Layer, id),
                LayerRowKind::Folder(id) => (FfiLayerRowKind::Folder, id),
            };
            rows.push(FfiLayerRow {
                node_kind,
                node_id,
                timeline_id: row.timeline_id,
                depth: row.depth,
                is_folder_open: row.is_folder_open,
                clip_start,
                clip_count,
            });
        }

        unsafe { *out = Box::into_raw(Box::new(RenderRowsResult { rows, clips })) };
        Ok(())
    }
    FfiResultVoid::from_panic_result_result(catch_unwind(AssertUnwindSafe(|| {
        inner(
            project,
            timeline,
            open_ids_ptr,
            open_ids_len,
            open_folder_ids_ptr,
            open_folder_ids_len,
            out,
        )
    })))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn render_rows_free(ptr: *mut RenderRowsResult) {
    let result = catch_unwind(AssertUnwindSafe(|| {
        if !ptr.is_null() {
            drop(unsafe { Box::from_raw(ptr) });
        }
    }));
    if let Err(panic) = result {
        log_if_panicked(Err::<(), _>(panic), "render_rows_free");
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn render_rows_get_rows(
    ptr: *const RenderRowsResult,
    out_ptr: *mut *const FfiLayerRow,
    out_len: *mut usize,
) -> FfiResultVoid {
    fn inner(
        ptr: *const RenderRowsResult,
        out_ptr: *mut *const FfiLayerRow,
        out_len: *mut usize,
    ) -> Result<(), EsotereelError> {
        if ptr.is_null() || out_ptr.is_null() || out_len.is_null() {
            return Err(EsotereelError::NullPointer(
                "render_rows_get_rows".to_string(),
            ));
        }
        let result = unsafe { &*ptr };
        unsafe {
            *out_ptr = result.rows.as_ptr();
            *out_len = result.rows.len();
        }
        Ok(())
    }
    FfiResultVoid::from_panic_result_result(catch_unwind(AssertUnwindSafe(|| {
        inner(ptr, out_ptr, out_len)
    })))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn render_rows_get_clips(
    ptr: *const RenderRowsResult,
    out_ptr: *mut *const ClipRenderInfo,
    out_len: *mut usize,
) -> FfiResultVoid {
    fn inner(
        ptr: *const RenderRowsResult,
        out_ptr: *mut *const ClipRenderInfo,
        out_len: *mut usize,
    ) -> Result<(), EsotereelError> {
        if ptr.is_null() || out_ptr.is_null() || out_len.is_null() {
            return Err(EsotereelError::NullPointer(
                "render_rows_get_clips".to_string(),
            ));
        }
        let result = unsafe { &*ptr };
        unsafe {
            *out_ptr = result.clips.as_ptr();
            *out_len = result.clips.len();
        }
        Ok(())
    }
    FfiResultVoid::from_panic_result_result(catch_unwind(AssertUnwindSafe(|| {
        inner(ptr, out_ptr, out_len)
    })))
}
