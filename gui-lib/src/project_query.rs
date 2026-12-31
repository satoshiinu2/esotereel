//! Project / Timeline / Layer / Clip への読み取りアクセサです。
//!
//! C ABI 側はポインター変換だけを行い、フィールド参照や検索はここに置きます。

use esotereel_lib::{
    project::{
        Clip, Layer, LayerFolder, Project, Timeline, TimelineTick,
        ids::{ClipId, LayerFolderId, LayerId, TimelineId},
    },
    util::result::EsotereelError,
};

pub fn project_timeline(project: &Option<Project>, id: TimelineId) -> Option<&Timeline> {
    project.as_ref().and_then(|p| p.timeline_ref(id))
}

pub fn project_timeline_count(project: &Option<Project>) -> usize {
    project.as_ref().map_or(0, Project::timeline_count)
}

pub fn clip_id(clip: &Clip) -> ClipId {
    clip.id
}

pub fn clip_position(clip: &Clip) -> TimelineTick {
    clip.position
}

pub fn clip_duration(clip: &Clip) -> TimelineTick {
    clip.duration
}

pub fn layer_clip_at_frame<'a>(
    layer: &Layer,
    timeline: &'a Timeline,
    frame: TimelineTick,
) -> Result<&'a Clip, EsotereelError> {
    let clip_id = layer
        .get_clip_id_at(frame)
        .ok_or(EsotereelError::ClipNotFoundAt(frame))?;
    timeline
        .get_clip(clip_id)
        .ok_or_else(|| EsotereelError::ClipNotFound(clip_id).into())
}

pub fn layer_clips_count(layer: &Layer) -> usize {
    layer.clips.len()
}

pub fn layer_name(layer: &Layer) -> &str {
    &layer.name
}

pub fn layer_folder_name(folder: &LayerFolder) -> &str {
    &folder.name
}

pub fn layer_clip_at_index<'a>(
    layer: &Layer,
    timeline: &'a Timeline,
    index: usize,
) -> Result<&'a Clip, EsotereelError> {
    let clip_id = layer
        .clips
        .iter()
        .nth(index)
        .map(|(_, &id)| id)
        .ok_or(EsotereelError::ClipNotFoundAt(index as i64))?;
    timeline
        .get_clip(clip_id)
        .ok_or_else(|| EsotereelError::ClipNotFound(clip_id).into())
}

pub fn layer_clip_at_position<'a>(
    layer: &Layer,
    timeline: &'a Timeline,
    position: TimelineTick,
) -> Result<&'a Clip, EsotereelError> {
    layer_clip_at_frame(layer, timeline, position)
}

pub fn timeline_clip_and_layer(timeline: &Timeline, clip_id: ClipId) -> Option<(&Clip, LayerId)> {
    timeline.get_clip_and_layer(clip_id)
}

pub fn timeline_can_place(
    timeline: &Timeline,
    layer_id: LayerId,
    position: TimelineTick,
    duration: TimelineTick,
    exclude_ids: &[u64],
) -> bool {
    timeline.can_place_clip_at(layer_id, position, duration, exclude_ids)
}

pub fn timeline_fps(timeline: &Timeline) -> f64 {
    timeline.tps()
}

pub fn timeline_resolution_width(timeline: &Timeline) -> u32 {
    timeline.resolution().width
}

pub fn timeline_resolution_height(timeline: &Timeline) -> u32 {
    timeline.resolution().height
}

pub fn timeline_layer_by_id(timeline: &Timeline, layer_id: LayerId) -> Option<&Layer> {
    timeline.get_layer(layer_id)
}

pub fn timeline_folder_by_id(
    timeline: &Timeline,
    folder_id: LayerFolderId,
) -> Option<&LayerFolder> {
    timeline.get_folder(folder_id)
}

pub fn timeline_layer_by_execution_index(timeline: &Timeline, index: usize) -> Option<&Layer> {
    timeline
        .outline
        .iter_execution_order()
        .nth(index)
        .and_then(|id| timeline.get_layer(id))
}

pub fn timeline_layers_count(timeline: &Timeline) -> usize {
    timeline.outline.iter_execution_order().count()
}

pub fn timeline_layer_id_at_execution_index(timeline: &Timeline, index: usize) -> LayerId {
    timeline
        .outline
        .iter_execution_order()
        .nth(index)
        .unwrap_or(0)
}
