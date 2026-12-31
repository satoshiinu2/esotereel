//! タイムライン表示用レイヤー行構築
//! アウトライン走査・クリップ収集はここ、C ABI はフラットな C 配列への詰め替えのみ

use std::collections::HashSet;

use esotereel_lib::project::{
    Project, Timeline, TimelineConfig, TimelineTick,
    ids::{ClipId, LayerFolderId, LayerId, TimelineId},
    layer_outline::OutlineNode,
};

/// 行に含まれるクリップ1件分の表示情報です。
pub struct RenderClipInfo {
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
    pub timeline_id: TimelineId,
    pub depth: u32,
    pub is_folder_open: bool,
    pub clips: Vec<RenderClipInfo>,
}

/// 開いているフォルダを展開しながら、表示行の一覧を構築します。
/// プロジェクトが無い場合は空を返します。
pub fn build_render_rows(
    project: Option<&Project>,
    timeline: &Timeline,
    open_ids: &HashSet<u64>,
    open_folder_ids: &HashSet<u64>,
) -> Vec<LayerRow> {
    let Some(project) = project else {
        return Vec::new();
    };
    let mut layer_rows = Vec::new();
    build_layer_rows(
        project,
        timeline,
        &timeline.outline.roots,
        open_ids,
        open_folder_ids,
        0,
        0,
        &mut layer_rows,
    );
    layer_rows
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

fn build_layer_row_recursive(
    project: &Project,
    timeline: &Timeline,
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
                clips.push(RenderClipInfo {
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
mod tests {
    use super::*;
    use esotereel_lib::project::Resolution;

    #[test]
    fn build_layer_rows_preserves_insertion_order() {
        let mut project = Project::new();
        let timeline_id = project.insert_timeline(TimelineConfig::new(60.0, Resolution::new(1920, 1080)));

        let five = project
            .insert_layer_in_timeline(timeline_id, None, None, "five".into())
            .unwrap();
        let one = project
            .insert_layer_in_timeline(timeline_id, None, None, "one".into())
            .unwrap();
        let three = project
            .insert_layer_in_timeline(timeline_id, None, None, "three".into())
            .unwrap();

        let rows = {
            let timeline = project.timeline_ref(timeline_id).unwrap();
            build_render_rows(
                Some(&project),
                timeline,
                &HashSet::new(),
                &HashSet::new(),
            )
        };

        let ids: Vec<u64> = rows
            .iter()
            .filter_map(|row| match row.kind {
                LayerRowKind::Layer(id) => Some(id),
                LayerRowKind::Folder(_) => None,
            })
            .collect();

        // デフォルト4レイヤーの後ろに、insert順のままfive, one, threeが続く
        assert_eq!(&ids[ids.len() - 3..], &[five, one, three]);
    }
}
