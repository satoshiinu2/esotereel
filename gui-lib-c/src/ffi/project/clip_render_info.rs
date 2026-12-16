use std::collections::HashSet;
use std::panic::{AssertUnwindSafe, catch_unwind};

use esotereel_lib::project::{
    Project, Timeline, TimelineTick,
    ids::{ClipId, LayerFolderId, LayerId, TimelineId},
    layer_outline::OutlineNode,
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

pub enum LayerRowKind {
    Layer(LayerId),
    Folder(LayerFolderId),
}

pub struct LayerRow {
    pub kind: LayerRowKind,
    pub timeline_id: TimelineId, // どのTimelineに属する行か(Composite展開行対応)
    pub depth: u32,
    pub is_folder_open: bool,
    pub clips: Vec<ClipRenderInfo>,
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
    ) -> anyhow::Result<()> {
        if project.is_null() || timeline.is_null() || out.is_null() {
            anyhow::bail!("render_rows_build received a null required pointer");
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

        let Some(project) = project else {
            unsafe {
                *out = Box::into_raw(Box::new(RenderRowsResult {
                    rows: Vec::new(),
                    clips: Vec::new(),
                }))
            };
            return Ok(());
        };

        let mut layer_rows = Vec::new();
        build_layer_rows(
            project,
            timeline,
            &timeline.outline.roots,
            &open_ids,
            &open_folder_ids,
            0,
            0,
            &mut layer_rows,
        );

        // フラット化: rows + clips の2本の配列に変換
        let mut rows = Vec::with_capacity(layer_rows.len());
        let mut clips = Vec::new();
        for row in layer_rows {
            let clip_start = clips.len() as u32;
            let clip_count = row.clips.len() as u32;
            clips.extend(row.clips);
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
    ) -> anyhow::Result<()> {
        if ptr.is_null() || out_ptr.is_null() || out_len.is_null() {
            anyhow::bail!("render_rows_get_rows received a null required pointer");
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
    ) -> anyhow::Result<()> {
        if ptr.is_null() || out_ptr.is_null() || out_len.is_null() {
            anyhow::bail!("render_rows_get_clips received a null required pointer");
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

fn build_layer_rows(
    project: &Project,
    timeline: &Timeline,
    nodes: &[OutlineNode],
    open_ids: &HashSet<u64>,
    open_folder_ids: &HashSet<u64>,
    parent_abs_frame: TimelineTick,
    depth: u32,
    result: &mut Vec<LayerRow>,
) {
    for node in nodes {
        build_layer_row_recursive(
            project,
            timeline,
            node,
            open_ids,
            open_folder_ids,
            parent_abs_frame,
            depth,
            result,
        );
    }
}

fn build_layer_row_recursive<'a>(
    project: &'a Project,
    timeline: &'a Timeline,
    node: &OutlineNode,
    open_ids: &HashSet<u64>,
    open_folder_ids: &HashSet<u64>,
    parent_abs_frame: TimelineTick,
    depth: u32,
    result: &mut Vec<LayerRow>,
) {
    match *node {
        OutlineNode::Layer(layer_id) => {
            let Some(layer) = timeline.get_layer(layer_id) else {
                return;
            };
            let mut clips = Vec::new();

            for (&pos, &clip_id) in &layer.clips {
                let Some(clip) = timeline.get_clip(clip_id) else {
                    continue;
                };
                let abs_frame = parent_abs_frame + pos;
                clips.push(ClipRenderInfo {
                    clip_id: clip.id,
                    abs_frame,
                    duration: clip.duration,
                    is_composite: false,
                    is_open: false,
                });
            }

            result.push(LayerRow {
                kind: LayerRowKind::Layer(layer_id),
                timeline_id: timeline.id,
                depth,
                is_folder_open: false,
                clips,
            });
        }
        OutlineNode::Folder(folder_id) => {
            let Some(folder) = timeline.outline.get_folder(folder_id) else {
                return;
            };
            let is_open = open_folder_ids.contains(&folder_id);

            result.push(LayerRow {
                kind: LayerRowKind::Folder(folder_id),
                timeline_id: timeline.id,
                depth,
                is_folder_open: is_open,
                clips: Vec::new(),
            });

            if is_open {
                build_layer_rows(
                    project,
                    timeline,
                    &folder.children,
                    open_ids,
                    open_folder_ids,
                    parent_abs_frame,
                    depth + 1,
                    result,
                );
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/ffi/project/clip_render_info_tests.rs"]
mod tests;
