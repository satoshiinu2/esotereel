//! サーバーへの単発リクエスト送信の型付き API です。

use esotereel_lib::permissions::PermissionLevel;
use esotereel_lib::project::ProjectSettings;
use esotereel_lib::project::ids::ClientId;
use esotereel_lib::util::result::EsotereelError;
use esotereel_lib::{
    decode::streamplayer::FetchState,
    project::{TimelineTick, ids::TimelineId},
    render::video::request::request_stream_packets_for_time,
    requests::Request,
    util::result::LockExt,
};

use crate::{error::TypedResult, state::ClientState};

impl ClientState {
    pub fn req_test(&self) {
        self.network.send(&Request::Test);
    }

    pub fn req_new_project(&self) {
        self.network.send(&Request::NewProject {
            defaults: self.new_timeline_defaults(),
        });
    }

    /// サーバー権威のプロジェクト設定変更を送る。
    pub fn req_set_project_settings(&self, settings: ProjectSettings) {
        self.network
            .send(&Request::SetProjectSettings { settings });
    }

    /// プロジェクト全体のメタ情報取得。Remote 参加時の初期同期用。
    pub fn req_project_all(&self) {
        self.network.send(&Request::ProjectAll);
    }

    /// 接続のレベル変更（昇格・降格）。ADMIN のみ通る。
    pub fn req_set_client_level(&self, client_id: ClientId, level: PermissionLevel) {
        self.network
            .send(&Request::SetClientLevel { client_id, level });
    }

    /// 参加時デフォルトレベルの変更。ADMIN のみ通る。
    pub fn req_set_default_level(&self, level: PermissionLevel) {
        self.network.send(&Request::SetDefaultLevel { level });
    }

    pub fn req_project_log(&self) {
        self.network.send(&Request::DebugFetchProjectStruct);
    }

    pub fn req_load_stream(&self, path: String) {
        self.network.send(&Request::InitStream { path });
    }

    /// 可視範囲のクリップとメディアパケットのフェッチを要求します。
    /// 直前と同一の要求は重複抑制します（クリップ範囲は失敗から
    /// 一定時間空けば再試行します）。
    pub fn req_fetch_frame(
        &self,
        timeline_id: TimelineId,
        visible_range_start: TimelineTick,
        visible_range_end: TimelineTick,
    ) -> Result<(), EsotereelError> {
        // ロックの取り方（docs/architecture/lock-order.md）:
        // Project ロックと他のメンバーのロックを同時に保持しない。
        // Phase 1: 必要な Arc を取り出す。
        let (network, project_arc, stream_state_map, stream_players, media_fetch_cache) = (
            self.network_arc(),
            self.project_arc(),
            self.stream_state_map_arc(),
            self.stream_players_arc(),
            self.media_fetch_cache_arc(),
        );

        // Phase 2: Project の read ロックだけでフェッチ要求を組み立てる。
        let req = {
            let project_guard = project_arc.read_or_err().typed()?;
            let project = project_guard
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!(EsotereelError::ProjectNotFound))
                .typed()?;

            project
                .timeline_ref(timeline_id)
                .ok_or_else(|| {
                    anyhow::anyhow!(EsotereelError::InvalidInput(
                        "invalid timeline id".to_string()
                    ))
                })
                .typed()?;

            request_stream_packets_for_time(&stream_state_map, &stream_players, &media_fetch_cache)
        };

        // Phase 3: 重複抑制の記録だけを行う
        // （この時点では Project ロックは保持していない）。
        let (requests_to_send, send_clips, clips_range) = {
            // 組み立てたフェッチ要求のうち、直前と全く同じもの（同一リソースへの
            // 同一レンジ要求）は重複パケットになるため間引く。クリップ範囲要求
            // も、可視範囲が変わっていなければ再送しない。
            let mut requests_to_send = Vec::with_capacity(req.len());
            for r in req.into_iter() {
                match r {
                    Request::FetchStreamData {
                        resource_id,
                        ranges,
                    } => {
                        let is_duplicate = self
                            .last_stream_fetch
                            .get(&resource_id)
                            .map_or(false, |last| *last == ranges);
                        if is_duplicate {
                            log::debug!(
                                "Skip duplicate FetchStreamData for resource_id: {} ranges: {:?}",
                                resource_id,
                                ranges
                            );
                            // 実際には送信しないため、request_stream_packets_for_time が
                            // 設定したフェッチ中状態をアイドルに戻す
                            if let Some(mut player) = stream_players.get_mut(&resource_id) {
                                player.fetch_state = FetchState::Idle;
                            }
                            continue;
                        }
                        self.last_stream_fetch.insert(resource_id, ranges.clone());
                        requests_to_send.push(Request::FetchStreamData {
                            resource_id,
                            ranges,
                        });
                    }
                    other => requests_to_send.push(other),
                }
            }

            let clips_range = visible_range_start..visible_range_end;
            let send_clips = self
                .last_clips_fetch
                .get(&timeline_id)
                .map_or(true, |last| {
                    let (start, end, failed_at) = *last;
                    if (start, end) != (visible_range_start, visible_range_end) {
                        return true;
                    }
                    // 同じ範囲でも、失敗から間隔が空いていれば再試行する。
                    match failed_at {
                        Some(failed_at) => failed_at.elapsed() >= std::time::Duration::from_secs(5),
                        None => false,
                    }
                });
            if send_clips {
                self.last_clips_fetch
                    .insert(timeline_id, (visible_range_start, visible_range_end, None));
            }

            (requests_to_send, send_clips, clips_range)
        };

        // Phase 4: ロックを保持せずに送信する
        for r in &requests_to_send {
            network.send(r);
        }

        if send_clips {
            network.send(&Request::FetchClipsInRange {
                timeline_id,
                range: clips_range,
            });
        } else {
            log::debug!(
                "Skip duplicate FetchClipsInRange for timeline_id: {} range: {:?}",
                timeline_id,
                clips_range
            );
        }

        Ok(())
    }
}
