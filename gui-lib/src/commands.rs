use std::collections::VecDeque;

use esotereel_lib::{
    plugin::NamespacedID,
    project::{
        Project,
        command::{ClipMoveCtx, ClipResizeCtx, CommandRequest},
        ids::{AssetRef, LayerFolderId, LayerId, TimelineId},
    },
    requests::{AddClipFromAsset, Request},
    util::result::{EsotereelError, LockExt},
};

use crate::state::ClientState;
use crate::{error::TypedResult, network::ClientNetworkHandler};

#[derive(Debug)]
enum PendingRequest {
    Command((TimelineId, CommandRequest)),
    Request(Request),
}

#[derive(Default, Debug)]
pub struct CommandQueue {
    pending: VecDeque<PendingRequest>,
}

impl CommandQueue {
    pub fn enqueue(&mut self, timeline_id: TimelineId, command: CommandRequest) {
        self.pending
            .push_back(PendingRequest::Command((timeline_id, command)));
    }

    pub fn enqueue_request(&mut self, request: Request) {
        self.pending.push_back(PendingRequest::Request(request));
    }

    pub fn send_all(&mut self, network: &ClientNetworkHandler) {
        // キューに入れた順序を保って送る。コマンドは連続する範囲をまとめて
        // 1つの Command リクエストにし、その他のリクエストは単独で送る。
        let mut commands: VecDeque<(TimelineId, CommandRequest)> = VecDeque::new();
        while let Some(item) = self.pending.pop_front() {
            match item {
                PendingRequest::Command(command) => commands.push_back(command),
                PendingRequest::Request(request) => {
                    if !commands.is_empty() {
                        network.send(&Request::Command {
                            commands: std::mem::take(&mut commands),
                        });
                    }
                    network.send(&request);
                }
            }
        }
        if !commands.is_empty() {
            network.send(&Request::Command { commands });
        }
    }

    /// キューをクライアントのネットワークへ送信します。
    pub fn send_all_to(&mut self, state: &ClientState) {
        self.send_all(&state.network);
    }

    pub fn req_cmd_clip_move_mul(
        &mut self,
        project: Option<&Project>,
        timeline_id: TimelineId,
        clip_ids: &[u64],
        position_moved: i64,
        duration_added: i64,
        layer_moved: isize,
    ) -> Result<(), EsotereelError> {
        let project = project.ok_or(EsotereelError::ProjectNotFound)?;
        let timeline = project
            .timeline_ref(timeline_id)
            .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;

        let execution_order: Vec<u64> = timeline.outline.iter_execution_order().collect();

        let clip_data = clip_ids
            .iter()
            .map(|clip_id| {
                let (clip, layer_id) = timeline
                    .get_clip_and_layer(*clip_id)
                    .ok_or(EsotereelError::ClipNotFound(*clip_id))?;
                let current_index = execution_order
                    .iter()
                    .position(|&id| id == layer_id)
                    .ok_or(EsotereelError::LayerNotFound(layer_id))?;
                let new_layer_id = *current_index
                    .checked_add_signed(layer_moved)
                    .and_then(|index| execution_order.get(index))
                    .ok_or(EsotereelError::InvalidLayerMove)?;

                Ok(ClipMoveCtx {
                    clip_id: *clip_id,
                    base_position: clip.position,
                    base_duration: clip.duration,
                    new_position: clip.position + position_moved,
                    new_duration: clip.duration + duration_added,
                    new_layer_id,
                })
            })
            .collect::<Result<Vec<_>, EsotereelError>>()?;

        let command = CommandRequest::ClipsMove { clips: clip_data };
        self.enqueue(timeline_id, command);

        Ok(())
    }

    pub fn req_cmd_clip_resize_mul(
        &mut self,
        project: Option<&Project>,
        timeline_id: TimelineId,
        clip_ids: &[u64],
        left_edge: bool,
        frame_delta: i64,
    ) -> Result<(), EsotereelError> {
        let project = project.ok_or(EsotereelError::ProjectNotFound)?;
        let timeline = project
            .timeline_ref(timeline_id)
            .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;

        let clip_data = clip_ids
            .iter()
            .filter_map(|clip_id| {
                let (clip, _) = timeline.get_clip_and_layer(*clip_id)?;
                let (new_position, new_duration) = if left_edge {
                    (clip.position + frame_delta, clip.duration - frame_delta)
                } else {
                    (clip.position, clip.duration + frame_delta)
                };
                Some(ClipResizeCtx {
                    clip_id: *clip_id,
                    left_edge,
                    base_position: clip.position,
                    base_duration: clip.duration,
                    new_position,
                    new_duration,
                })
            })
            .collect();

        let command = CommandRequest::ClipsResize { clips: clip_data };
        self.enqueue(timeline_id, command);

        Ok(())
    }

    pub fn req_cmd_add_clip_with_source(
        &mut self,
        state: &ClientState,
        timeline_id: TimelineId,
        position: i64,
        layer_id: LayerId,
        source_path: &str,
    ) -> Result<(), EsotereelError> {
        // kind はサーバー判別（kind_id: None）。アセット参照（UUID）はクライアント採番、
        // サーバー参照登録とクライアント側レジストリ登録を対にし、クリップ参照とプレビュー解決参照を一致させる
        // プロジェクトなしはサーバー側でも失敗するためここで同じエラー
        let project_arc = state.project_arc();
        let mut project_guard = project_arc.write_or_err().typed()?;
        let project = project_guard
            .as_mut()
            .ok_or(EsotereelError::ProjectNotFound)?;
        let asset_ref = project
            .register_asset(std::path::Path::new(source_path))
            .typed()?;
        drop(project_guard);
        let (fit_to_screen, kind_overrides, kind_order) = state.clip_drop_preferences();

        self.enqueue_request(Request::RegisterAssetReference {
            asset_id: asset_ref,
            path: source_path.to_string(),
            // タイムラインへ直接入れた素材は imported フォルダへ。
            folder: String::new(),
            add_clip: Some(AddClipFromAsset {
                timeline_id,
                layer_id,
                position,
                duration: 50,
                kind_id: None,
                fit_to_screen,
                kind_overrides,
                kind_order,
            }),
        });

        Ok(())
    }

    /// 登録済みアセット参照からクリップ追加
    /// パスはクライアント側ミラーのレジストリから ID 解決。ミラーとサーバーのパス一致により
    /// `register_external_asset` は冪等成功、FileDropContext 経由で同一 ID が
    /// `AssetRef` として渡る
    /// Missing は解決失敗としてここで表面化
    pub fn req_cmd_add_clip_from_asset(
        &mut self,
        state: &ClientState,
        timeline_id: TimelineId,
        position: i64,
        layer_id: LayerId,
        asset_id: AssetRef,
    ) -> Result<(), EsotereelError> {
        self.add_clip_from_asset(state, timeline_id, position, layer_id, asset_id, None)
    }

    /// kind を明示指定して登録済みアセットからクリップを追加します。
    /// 判別に当たらずプロンプトで選んだ場合の再送経路で、サーバー側の
    /// 判別（`asset_candidate`）は経由しません。
    pub fn req_cmd_add_clip_from_asset_with_kind(
        &mut self,
        state: &ClientState,
        timeline_id: TimelineId,
        position: i64,
        layer_id: LayerId,
        asset_id: AssetRef,
        kind_id: &str,
    ) -> Result<(), EsotereelError> {
        let kind_id = NamespacedID::parse(kind_id)?;
        self.add_clip_from_asset(
            state,
            timeline_id,
            position,
            layer_id,
            asset_id,
            Some(kind_id),
        )
    }

    fn add_clip_from_asset(
        &mut self,
        state: &ClientState,
        timeline_id: TimelineId,
        position: i64,
        layer_id: LayerId,
        asset_id: AssetRef,
        kind_id: Option<NamespacedID>,
    ) -> Result<(), EsotereelError> {
        // kind_id が None ならサーバーが素材を判別して決める。
        let project_arc = state.project_arc();
        let project_guard = project_arc.read_or_err().typed()?;
        let project = project_guard
            .as_ref()
            .ok_or(EsotereelError::ProjectNotFound)?;
        let path = project.assets().resolve(asset_id).typed()?.to_path_buf();
        drop(project_guard);
        let (fit_to_screen, kind_overrides, kind_order) = state.clip_drop_preferences();

        self.enqueue_request(Request::RegisterAssetReference {
            asset_id,
            path: path.to_string_lossy().into_owned(),
            folder: String::new(),
            add_clip: Some(AddClipFromAsset {
                timeline_id,
                layer_id,
                position,
                duration: 50,
                kind_id,
                fit_to_screen,
                kind_overrides,
                kind_order,
            }),
        });

        Ok(())
    }

    pub fn req_cmd_set_timeline_resolution(
        &mut self,
        timeline_id: TimelineId,
        width: u32,
        height: u32,
    ) {
        let command = CommandRequest::SetTimelineResolution { width, height };

        self.enqueue(timeline_id, command);
    }

    pub fn req_cmd_add_layer(
        &mut self,
        timeline_id: TimelineId,
        has_parent: bool,
        parent_folder_id: LayerFolderId,
        has_insert_index: bool,
        insert_index: usize,
        name: &str,
    ) {
        let command = CommandRequest::AddLayer {
            parent_folder_id: has_parent.then_some(parent_folder_id),
            insert_index: has_insert_index.then_some(insert_index),
            name: name.to_string(),
        };

        self.enqueue(timeline_id, command);
    }

    pub fn req_cmd_add_folder(
        &mut self,
        timeline_id: TimelineId,
        has_parent: bool,
        parent_folder_id: LayerFolderId,
        has_insert_index: bool,
        insert_index: usize,
        name: &str,
    ) {
        let command = CommandRequest::AddFolder {
            parent_folder_id: has_parent.then_some(parent_folder_id),
            insert_index: has_insert_index.then_some(insert_index),
            name: name.to_string(),
        };

        self.enqueue(timeline_id, command);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use esotereel_lib::project::{Resolution, TimelineConfig};

    #[test]
    fn move_rejects_the_entire_selection_before_enqueueing() {
        let mut project = Project::new();
        let timeline =
            project.insert_timeline(TimelineConfig::new(30.0, Resolution::new(1920, 1080)));
        let layers: Vec<_> = project
            .timeline_ref(timeline)
            .unwrap()
            .outline
            .iter_execution_order()
            .collect();
        let [first, last] = [layers[0], *layers.last().unwrap()].map(|layer| {
            project
                .new_clip_in_timeline(
                    timeline,
                    layer,
                    0,
                    30,
                    NamespacedID::parse("std:video_source").unwrap(),
                    Default::default(),
                )
                .unwrap()
        });
        let mut queue = CommandQueue::default();
        for (clips, delta) in [([first, last], 1), ([last, first], -1)] {
            assert!(matches!(
                queue.req_cmd_clip_move_mul(Some(&project), timeline, &clips, 0, 0, delta),
                Err(EsotereelError::InvalidLayerMove)
            ));
            assert!(queue.pending.is_empty());
        }
        assert!(matches!(
            queue.req_cmd_clip_move_mul(Some(&project), timeline, &[first, u64::MAX], 0, 0, 0),
            Err(EsotereelError::ClipNotFound(u64::MAX))
        ));
        assert!(queue.pending.is_empty());

        queue
            .req_cmd_clip_move_mul(Some(&project), timeline, &[first, last], 10, 0, 0)
            .unwrap();
        let Some(PendingRequest::Command((_, CommandRequest::ClipsMove { clips }))) =
            queue.pending.pop_front()
        else {
            panic!("expected a move command");
        };
        assert_eq!(clips.len(), 2);
        assert_eq!([clips[0].clip_id, clips[1].clip_id], [first, last]);
        assert!(clips.iter().all(|clip| clip.new_position == 10));
        assert!(queue.pending.is_empty());
    }
}
