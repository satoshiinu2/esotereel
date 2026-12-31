use std::{
    ops::Range,
    sync::{Arc, RwLock},
};

use colored::Colorize;
use esotereel_lib::{
    StreamState,
    decode::streamplayer::{FetchState, StreamPlayer},
    permissions::{ClientInfo, PermissionLevel},
    plugin::{NamespacedID, property::PropertyKey},
    project::{
        Project, Resolution,
        asset::AssetEntry,
        autosave::AutosaveGeneration,
        clip::{Clip, ClipBindingValue},
        ids::{AssetRef, ClipId, LayerFolderId, LayerId, TimelineId},
        layer::LayerMeta,
        layer_outline::{Meta, OutlineNode},
        timeline::TimelineMeta,
    },
    responses::{ArchivedResponse, AssetSearchOutcome},
    util::{
        result::{ErrorHandling, EsotereelError, EsotereelResult, LockExt},
        rkyv_with::deserialize_validated,
    },
};
use log::info;

use crate::state::ClientState;

/// project の `Arc` とコールバック関数ポインタを取り出す。
/// ClientState 自体にロックは無く、メンバーはフィールド側の同期で保護される。
fn project_and_callback(
    state: &ClientState,
) -> (
    Arc<RwLock<Option<Project>>>,
    Arc<dyn Fn(TimelineId) + Send + Sync>,
) {
    (
        state.project_arc(),
        Arc::clone(&state.gui_callbacks.mark_dirty_timeline),
    )
}

/// デコード等の重い処理を他のロックなしで行うため、stream_players の
/// `Arc` だけを取り出す。
fn stream_players_of(
    state: &ClientState,
) -> Arc<dashmap::DashMap<esotereel_lib::project::ids::ResourceId, StreamPlayer>> {
    state.stream_players_arc()
}

pub fn on_responce_recveve(
    responce: &ArchivedResponse,
    state: &ClientState,
) -> EsotereelResult<()> {
    match responce {
        ArchivedResponse::Test => {}
        ArchivedResponse::ProjectState(project_state) => {
            let Some(meta) = project_state.as_ref() else {
                if let Ok(mut slot) = state.current_project_id.write_or_err() {
                    *slot = None;
                }
                if let Ok(mut slot) = state.project_settings.write_or_err() {
                    *slot = None;
                }
                if let Ok(mut folder) = state.current_project_folder.write_or_err() {
                    *folder = None;
                }
                if let Err(error) = state.sync_project_layer() {
                    log::warn!("failed to sync project layer settings: {error:#}");
                }
                if let Ok(mut generations) = state.autosave_generations.lock() {
                    generations.clear();
                }
                if let Ok(mut assets) = state.synced_assets.lock() {
                    assets.clear();
                }
                if let Ok(mut in_use) = state.synced_assets_in_use.lock() {
                    in_use.clear();
                }
                if let Ok(mut folders) = state.synced_asset_folders.lock() {
                    *folders = vec!["imported".to_string()];
                }
                let timeline_len = {
                    let mut project_guard = state.project.write_or_err()?;
                    let timeline_len = project_guard
                        .as_ref()
                        .map_or(0, |project| project.timeline_count());
                    *project_guard = None;
                    timeline_len
                };
                state.last_clips_fetch.clear();
                (state.gui_callbacks.on_assets_changed)();
                let fn_ptr = Arc::clone(&state.gui_callbacks.mark_dirty_timeline);
                for i in 0..timeline_len {
                    fn_ptr(i as TimelineId);
                }
                return Ok(());
            };

            if let Ok(mut slot) = state.current_project_id.write_or_err() {
                *slot = Some(meta.project_id.as_str().to_string());
            }
            if let Ok(mut slot) = state.project_settings.write_or_err() {
                *slot = Some(deserialize_validated(&meta.settings));
            }
            if let Err(error) = state.sync_project_layer() {
                log::warn!("failed to sync project layer settings: {error:#}");
            }
            let timeline_metas: Vec<TimelineMeta> = meta
                .timelines
                .iter()
                .map(|archived| {
                    let layer_metas: Vec<LayerMeta> = archived
                        .layers
                        .iter()
                        .map(|al| LayerMeta {
                            id: al.id,
                            name: al.name.as_str().to_string(),
                            enabled: al.enabled,
                        })
                        .collect();

                    let outline = deserialize_validated(&archived.outline);

                    TimelineMeta {
                        id: archived.id,
                        fps: archived.fps,
                        chunk_ticks: archived.chunk_ticks,
                        resolution: Resolution {
                            width: archived.resolution.width,
                            height: archived.resolution.height,
                        },
                        layers: layer_metas,
                        outline,
                    }
                })
                .collect();
            info!("timeline_metas: {:?}", &timeline_metas);

            let real_project = Project::from_meta(timeline_metas);
            let timeline_len = real_project.timeline_count();

            // 差し替えは Arc の付け替えではなく、既存の RwLock への
            // インプレース書き込みで行う。C++ が read ガードを保持中なら
            // その解放まで待つ（ガードはフレーム単位で短命）。
            *state.project.write_or_err()? = Some(real_project);
            // プロジェクトが再初期化されたため、タイムラインごとの最後の
            // FetchClipsInRange 送信記録をクリアする（新しいプロジェクトでの
            // 重複送信抑制が誤って働かないようにする）
            state.last_clips_fetch.clear();

            let fn_ptr = Arc::clone(&state.gui_callbacks.mark_dirty_timeline);

            for i in 0..timeline_len {
                fn_ptr(i as TimelineId);
            }
        }
        ArchivedResponse::ProjectSettingsChanged { settings } => {
            let settings = deserialize_validated(settings);
            if let Ok(mut slot) = state.project_settings.write_or_err() {
                *slot = Some(settings);
            }
        }
        ArchivedResponse::UpdateClip { timeline_id, clips } => {
            let (project_arc, fn_ptr) = project_and_callback(state);

            // Project ロック前にデシリアライズ完了。
            // ミラーのアセットレジストリはアセットテーブル同期
            // （AssetTableSync / AssetTableUpdated）で収束、クリップ source から個別登録しない
            // source は AssetRef 型で届くため文字列解釈不要
            let deserialized: Vec<(LayerId, Clip)> = clips
                .iter()
                .map(|(layer_id, archived_clip)| (*layer_id, deserialize_validated(archived_clip)))
                .collect();

            let mut project_guard = project_arc.write_or_err()?;
            let project = project_guard
                .as_mut()
                .ok_or(EsotereelError::ProjectNotFound)?;

            {
                let timeline = project
                    .timeline_mut(*timeline_id)
                    .ok_or(EsotereelError::TimelineNotFound(*timeline_id))?;

                for (layer_id, clip) in deserialized {
                    timeline.upsert_clip_from_network(layer_id, clip);
                }
            }

            drop(project_guard);
            (fn_ptr)(*timeline_id);
        }
        ArchivedResponse::UpdateClipProperty {
            timeline_id,
            clip_id,
            key,
            value,
        } => {
            let (project_arc, fn_ptr) = project_and_callback(state);
            let mut project_guard = project_arc.write_or_err()?;
            let project = project_guard
                .as_mut()
                .ok_or(EsotereelError::ProjectNotFound)?;

            {
                let timeline = project
                    .timeline_mut(*timeline_id)
                    .ok_or(EsotereelError::TimelineNotFound(*timeline_id))?;

                let clip_id: ClipId = deserialize_validated(clip_id);
                let key: PropertyKey = deserialize_validated(key);
                let value: ClipBindingValue = deserialize_validated(value);

                if let Some(clip) = timeline.get_clip_mut(clip_id) {
                    clip.set_property_value(key, value)?;
                }
            }

            drop(project_guard);
            (fn_ptr)(*timeline_id);
        }
        ArchivedResponse::RemoveClip {
            timeline_id,
            clip_ids,
        } => {
            let (project_arc, fn_ptr) = project_and_callback(state);
            let mut project_guard = project_arc.write_or_err()?;
            let project = project_guard
                .as_mut()
                .ok_or(EsotereelError::ProjectNotFound)?;

            {
                let timeline = project
                    .timeline_mut(*timeline_id)
                    .ok_or(EsotereelError::TimelineNotFound(*timeline_id))?;

                for (layer_id, clip_id) in clip_ids.iter() {
                    timeline.remove_clip_by_id_in(*layer_id, *clip_id);
                }
            }

            drop(project_guard);
            (fn_ptr)(*timeline_id);
        }
        ArchivedResponse::CommandRejected {
            timeline_id,
            clip_id,
            current_position,
            current_duration,
            current_layer_id,
        } => {
            let (project_arc, fn_ptr) = project_and_callback(state);
            let mut project_guard = project_arc.write_or_err()?;
            let project = project_guard
                .as_mut()
                .ok_or(EsotereelError::ProjectNotFound)?;

            let timeline = project
                .timeline_mut(*timeline_id)
                .ok_or(EsotereelError::TimelineNotFound(*timeline_id))?;

            // サーバーが通知した正しい状態でローカルのクリップを上書きし、
            // 次の操作でステールネスエラーが再発しないようにする。
            // 配置（レイヤー索引・チャンク所有）ごと更新するため、
            // 実体だけを書き換えず set_clip_placement を経由する。
            if !timeline.set_clip_placement(
                *clip_id,
                *current_layer_id,
                *current_position,
                *current_duration,
            ) {
                // クリップか移動先レイヤーがミラーに無い場合は、この
                // 応答だけでは寄せられない。再同期分類として全量を
                // 取り直し、失敗自体もユーザーへ出す。
                log::warn!(
                    "CommandRejected: clip {} could not be resynced to layer {}",
                    *clip_id,
                    *current_layer_id
                );
                state.report_async_error(EsotereelError::ClipNotFound(*clip_id));
                state
                    .network
                    .send(&esotereel_lib::requests::Request::ProjectAll);
            }

            drop(project_guard);
            (fn_ptr)(*timeline_id);
        }

        ArchivedResponse::UpdateLayer {
            timeline_id,
            layers,
        } => {
            let (project_arc, fn_ptr) = project_and_callback(state);
            let mut project_guard = project_arc.write_or_err()?;
            let project = project_guard
                .as_mut()
                .ok_or(EsotereelError::ProjectNotFound)?;

            {
                let timeline = project
                    .timeline_mut(*timeline_id)
                    .ok_or(EsotereelError::TimelineNotFound(*timeline_id))?;

                for archived_layer in layers.iter() {
                    let meta = LayerMeta {
                        id: archived_layer.id,
                        name: archived_layer.name.as_str().to_string(),
                        enabled: archived_layer.enabled,
                    };
                    timeline.apply_layer_meta(meta);
                }
            }

            drop(project_guard);
            (fn_ptr)(*timeline_id);
        }
        ArchivedResponse::UpdateTimelineResolution {
            timeline_id,
            width,
            height,
        } => {
            let (project_arc, fn_ptr) = project_and_callback(state);
            let mut project_guard = project_arc.write_or_err()?;
            let project = project_guard
                .as_mut()
                .ok_or(EsotereelError::ProjectNotFound)?;

            {
                let timeline = project
                    .timeline_mut(*timeline_id)
                    .ok_or(EsotereelError::TimelineNotFound(*timeline_id))?;

                // ミラー側の差分記録は使わない（クライアントは差分を送らない）が、
                // 解像度の反映は set_resolution に一本化する。
                timeline.set_resolution(Resolution::new(*width, *height));
            }

            drop(project_guard);
            (fn_ptr)(*timeline_id);
        }
        ArchivedResponse::RemoveLayer {
            timeline_id,
            layer_ids,
        } => {
            let (project_arc, fn_ptr) = project_and_callback(state);
            let mut project_guard = project_arc.write_or_err()?;
            let project = project_guard
                .as_mut()
                .ok_or(EsotereelError::ProjectNotFound)?;

            {
                let timeline = project
                    .timeline_mut(*timeline_id)
                    .ok_or(EsotereelError::TimelineNotFound(*timeline_id))?;

                for archived_id in layer_ids.iter() {
                    let id: LayerId = deserialize_validated(archived_id);
                    timeline.remove_layer_local(id); // サーバー側のremove_layerと違い、
                    // parentのchildren書き換えは不要
                    // (親も別途upsertで送られてくるので)
                }
            }

            drop(project_guard);
            (fn_ptr)(*timeline_id);
        }

        ArchivedResponse::UpdateOutline {
            timeline_id,
            folders,
            children,
        } => {
            let (project_arc, fn_ptr) = project_and_callback(state);
            let mut project_guard = project_arc.write_or_err()?;
            let project = project_guard
                .as_mut()
                .ok_or(EsotereelError::ProjectNotFound)?;

            {
                let timeline = project
                    .timeline_mut(*timeline_id)
                    .ok_or(EsotereelError::TimelineNotFound(*timeline_id))?;

                for (id, meta) in folders.iter() {
                    let meta: Meta = deserialize_validated(meta);
                    timeline.apply_outline_folder_meta(*id, meta);
                }
                for (parent, kids) in children.iter() {
                    let parent: Option<LayerFolderId> = deserialize_validated(parent);
                    let kids: Vec<OutlineNode> = deserialize_validated(kids);
                    timeline.apply_outline_children(parent, kids);
                }
            }

            drop(project_guard);
            (fn_ptr)(*timeline_id);
        }

        ArchivedResponse::Removes {
            timeline_id,
            folder_ids,
        } => {
            let (project_arc, fn_ptr) = project_and_callback(state);
            let mut project_guard = project_arc.write_or_err()?;
            let project = project_guard
                .as_mut()
                .ok_or(EsotereelError::ProjectNotFound)?;

            {
                let timeline = project
                    .timeline_mut(*timeline_id)
                    .ok_or(EsotereelError::TimelineNotFound(*timeline_id))?;
                for archived_id in folder_ids.iter() {
                    let id: LayerFolderId = deserialize_validated(archived_id);
                    timeline.remove_outline_folder_local(id);
                }
            }

            drop(project_guard);
            (fn_ptr)(*timeline_id);
        }

        ArchivedResponse::StreamMetadata {
            path,
            resource_id,
            codec_id,
            width,
            height,
            time_base,
            extradata,
            ..
        } => {
            let player = StreamPlayer::new_from_wire_metadata(
                *codec_id,
                *width,
                *height,
                *time_base,
                extradata.as_slice(),
            )
            .map_err(|e| EsotereelError::DecodeError(e.to_string()))?;

            {
                // DashMap への挿入のみ（各フィールドの内部同期で保護される）
                state.stream_players.insert(*resource_id, player);
                state
                    .stream_state_map
                    .insert(path.as_ref().to_owned(), StreamState::Loaded(*resource_id));
                // 新しいストリームプレイヤーが割り当てられたため、過去の
                // FetchStreamData 送信記録をクリアする（別メディアの同じ
                // resource_id に旧記録が誤って効かないようにする）
                state.last_stream_fetch.remove(resource_id);
            }

            log::info!(
                "Player initialized for resource: {} ({})",
                resource_id,
                path
            );
        }
        ArchivedResponse::StreamData {
            resource_id,
            data,
            pts,
            dts,
            is_key,
            discontinuous,
            generation,
        } => {
            let pts: Option<i64> = deserialize_validated(pts);
            let dts: Option<i64> = deserialize_validated(dts);

            {
                // デコードは重い処理のため、State ロックを保持したまま行わない
                let stream_players = stream_players_of(state);
                if let Some(mut player) = stream_players.get_mut(resource_id) {
                    // パケットをデコードしてフレームを取得
                    player
                        .process_packet(data, pts, dts, *is_key, *discontinuous, *generation)
                        .map_err(|e| EsotereelError::DecodeError(e.to_string()))?;
                }
            }
        }
        ArchivedResponse::StreamDataEnd {
            resource_id,
            fetched_ranges,
            generation: _,
        } => {
            let fetched_ranges: Vec<Range<f64>> = deserialize_validated(fetched_ranges);

            let stream_players = stream_players_of(state);
            if let Some(mut player) = stream_players.get_mut(resource_id) {
                player.fetch_state = FetchState::Idle;
                player.free_no_needed_frames(&fetched_ranges); // Vec対応版
            }
        }
        ArchivedResponse::AssetImported { asset_id } => {
            info!(
                "asset import succeeded: {}",
                AssetRef::from_bytes(*asset_id)
            );
        }
        ArchivedResponse::SessionEnded { error } => {
            let error: EsotereelError = deserialize_validated(error);
            state.end_session(error);
        }
        ArchivedResponse::Failed { error } => {
            let error: EsotereelError = deserialize_validated(error);
            // プロンプト分類の例外は失敗表示ではなく、ユーザー選択待ちの
            // プロンプトとして GUI へ渡す。
            if error.handling() == ErrorHandling::Prompt {
                if let EsotereelError::ClipKindSelectionRequired {
                    asset_id,
                    path,
                    add_clip,
                    candidates,
                } = error
                {
                    if let Ok(mut prompts) = state.kind_selection_prompts.lock() {
                        prompts.push_back(crate::state::KindSelectionPrompt {
                            asset_id,
                            path,
                            timeline_id: add_clip.timeline_id,
                            layer_id: add_clip.layer_id,
                            position: add_clip.position,
                            duration: add_clip.duration,
                            candidates: candidates.iter().map(|id| id.full().to_string()).collect(),
                        });
                    }
                }
                return Ok(());
            }
            // ログだけでなく GUI が回収する非同期エラー置き場にも残し、
            // ステータスバーで失敗が見えるようにする。
            match error.handling() {
                ErrorHandling::Resync => {
                    // 不整合は再同期で取り返す。全量を取り直しつつ、
                    // 失敗自体も下部に表示する。
                    state.report_async_error(error.clone());
                    state
                        .network
                        .send(&esotereel_lib::requests::Request::ProjectAll);
                }
                ErrorHandling::EndSession => {
                    state.end_session(error.clone());
                }
                _ => state.report_async_error(error.clone()),
            }
            // FetchClipsInRange の失敗なら、同じ表示範囲でも後で再試行
            // できるよう送信記録に失敗時刻を付ける（記録を消すだけだと
            // 描画のたびに再送してしまうため、再試行間隔は送信側で空ける）。
            for mut record in state.last_clips_fetch.iter_mut() {
                record.2 = Some(std::time::Instant::now());
            }
            return Err(error.into());
        }
        ArchivedResponse::DebugProjectStruct(server_str) => {
            let (project_arc, _) = project_and_callback(state);
            let project_guard = project_arc.read_or_err()?;

            if let Some(project) = project_guard.as_ref() {
                let client_str = format!("{:#?}", project);

                info!("Client: {}", client_str.green());
            } else {
                info!("Client project is None");
            }

            if let Some(server_str) = server_str.as_deref() {
                info!("Server: {}", server_str.red());
            } else {
                info!("Server project is None");
            }
        }
        ArchivedResponse::ProjectInspected {
            path,
            version,
            status,
            project_id,
        } => {
            let inspection = crate::state::ProjectInspection {
                path: path.to_string(),
                version_major: version.major,
                version_minor: version.minor,
                version_revision: version.revision,
                status: deserialize_validated(status),
                project_id: project_id.to_string(),
            };
            info!(
                "project inspected: {} (version {}.{}.{}, status {:?})",
                inspection.path,
                inspection.version_major,
                inspection.version_minor,
                inspection.version_revision,
                inspection.status
            );
            if let Ok(mut slot) = state.project_inspection.lock() {
                *slot = Some(inspection);
            }
        }
        ArchivedResponse::ProjectOpened {
            path,
            version,
            status,
            desired_default_level,
        } => {
            let opened = crate::state::ProjectOpenedInfo {
                path: path.to_string(),
                version_major: version.major,
                version_minor: version.minor,
                version_revision: version.revision,
                status: deserialize_validated(status),
                desired_default_level: deserialize_validated(desired_default_level),
            };
            info!("project opened: {}", opened.path);
            if let Ok(mut folder) = state.current_project_folder.write_or_err() {
                *folder = Some(opened.path.clone());
            }
            if let Ok(mut slot) = state.project_opened.lock() {
                *slot = Some(opened);
            }
        }
        ArchivedResponse::ProjectSaved { path } => {
            info!("project saved: {path}");
            if let Ok(mut folder) = state.current_project_folder.write_or_err() {
                *folder = Some(path.to_string());
            }
            if let Ok(mut slot) = state.project_saved.lock() {
                *slot = Some(path.to_string());
            }
        }
        ArchivedResponse::KindTableSync { entries } => {
            // 権威（core）からの全量配信でミラーの表を置き換える。
            let (project_arc, _) = project_and_callback(state);
            let project_guard = project_arc.read_or_err()?;
            if let Some(project) = project_guard.as_ref() {
                let parsed = parse_kind_entries(entries.iter().map(|name| name.as_str()));
                project.replace_kind_table(parsed);
            }
        }
        ArchivedResponse::KindTableAppended { start, entries } => {
            let (project_arc, _) = project_and_callback(state);
            let project_guard = project_arc.read_or_err()?;
            if let Some(project) = project_guard.as_ref() {
                let parsed = parse_kind_entries(entries.iter().map(|name| name.as_str()));
                if !project.append_kind_entries(*start, &parsed) {
                    log::error!(
                        "kind table append from server disagrees with the local mirror (start {start}); keeping local table"
                    );
                    drop(project_guard);
                    state.report_async_error(EsotereelError::Unclassified(format!(
                        "kind table from server disagrees with local mirror (start {start}); resyncing"
                    )));
                    state
                        .network
                        .send(&esotereel_lib::requests::Request::ProjectAll);
                    return Ok(());
                }
            }
        }
        ArchivedResponse::AutosaveGenerations { generations } => {
            let generations: Vec<AutosaveGeneration> = deserialize_validated(generations);
            info!("autosave generations received: {}", generations.len());
            if let Ok(mut slot) = state.autosave_generations.lock() {
                *slot = generations;
            }
        }
        ArchivedResponse::AutosaveRestored { generation_id } => {
            info!("autosave generation restored: {generation_id}");
        }
        ArchivedResponse::AssetTableSync {
            entries,
            in_use,
            folders,
        } => {
            let entries: Vec<AssetEntry> = deserialize_validated(entries);
            let in_use: Vec<AssetRef> = deserialize_validated(in_use);
            let folders: Vec<String> = deserialize_validated(folders);
            info!("asset table sync received: {} entries", entries.len());
            if let Ok(mut slot) = state.synced_asset_folders.lock() {
                *slot = folders.clone();
            }
            // 同期済みアセット表を差し替える（一覧表示用の FFI が読む）。
            if let Ok(mut slot) = state.synced_assets.lock() {
                *slot = entries.clone();
            }
            if let Ok(mut slot) = state.synced_assets_in_use.lock() {
                *slot = in_use.into_iter().collect();
            }
            // ミラーのレジストリを権威側の内容へ収束させる。全量配信は
            // プロジェクト開始時に限られ、その時点のミラーは ProjectState
            // で作り直された直後なので、丸ごと置き換えてよい（ローカルで
            // 登録した分もサーバー側の登録として増分で再配信される）。
            let (project_arc, _) = project_and_callback(state);
            let mut project_guard = project_arc.write_or_err()?;
            if let Some(project) = project_guard.as_mut() {
                project
                    .assets_mut()
                    .replace_all_with_folders(entries, folders);
            }
            (state.gui_callbacks.on_assets_changed)();
        }
        ArchivedResponse::AssetTableUpdated {
            upserts,
            in_use,
            removed,
            folders,
        } => {
            let upserts: Vec<AssetEntry> = deserialize_validated(upserts);
            let in_use: Vec<AssetRef> = deserialize_validated(in_use);
            let removed: Vec<AssetRef> = deserialize_validated(removed);
            let folders: Vec<String> = deserialize_validated(folders);
            if let Ok(mut slot) = state.synced_asset_folders.lock() {
                *slot = folders.clone();
            }
            if let Ok(mut slot) = state.synced_assets.lock() {
                for entry in &upserts {
                    match slot.iter_mut().find(|existing| existing.id == entry.id) {
                        Some(existing) => *existing = entry.clone(),
                        None => slot.push(entry.clone()),
                    }
                }
                if !removed.is_empty() {
                    slot.retain(|entry| !removed.contains(&entry.id));
                }
            }
            if let Ok(mut slot) = state.synced_assets_in_use.lock() {
                for entry in &upserts {
                    if in_use.contains(&entry.id) {
                        slot.insert(entry.id);
                    } else {
                        slot.remove(&entry.id);
                    }
                }
                for id in &removed {
                    slot.remove(id);
                }
            }
            let (project_arc, _) = project_and_callback(state);
            let mut project_guard = project_arc.write_or_err()?;
            if let Some(project) = project_guard.as_mut() {
                for entry in upserts {
                    project.assets_mut().upsert_entry(entry);
                }
                for id in &removed {
                    let _ = project.assets_mut().remove(*id);
                }
                project.assets_mut().set_folders(folders);
            }
            (state.gui_callbacks.on_assets_changed)();
        }
        ArchivedResponse::AssetTreeNotices { notices } => {
            let notices: Vec<String> = deserialize_validated(notices);
            for notice in &notices {
                log::info!("asset tree: {notice}");
            }
            if let Ok(mut slot) = state.asset_tree_notices.lock() {
                slot.extend(notices);
            }
            (state.gui_callbacks.on_assets_changed)();
        }
        ArchivedResponse::AssetSearchResult { outcomes } => {
            let outcomes: Vec<AssetSearchOutcome> = deserialize_validated(outcomes);
            info!("asset search result received: {} outcomes", outcomes.len());
            if let Ok(mut slot) = state.asset_search_result.lock() {
                *slot = Some(outcomes);
            }
            // 結果の取り出しはアセット一覧の再表示に相乗りする。
            (state.gui_callbacks.on_assets_changed)();
        }
        ArchivedResponse::HelloAck {
            client_id,
            level,
            is_local,
        } => {
            let level: PermissionLevel = deserialize_validated(level);
            if let Ok(mut info) = state.connection.lock() {
                info.client_id = Some(*client_id);
                info.level = level;
                info.is_local = *is_local;
            }
            log::info!("connected as client {client_id}: level={level} local={is_local}");
        }
        ArchivedResponse::ClientList { clients } => {
            let clients: Vec<ClientInfo> = deserialize_validated(clients);
            if let Ok(mut slot) = state.client_list.lock() {
                *slot = clients;
            }
        }
        ArchivedResponse::LevelChanged { level } => {
            let level: PermissionLevel = deserialize_validated(level);
            if let Ok(mut info) = state.connection.lock() {
                info.level = level;
            }
            log::info!("own level changed to {level}");
        }
    }
    Ok(())
}

/// 配信された kind 名一覧を解釈します。解釈できない名前は警告を残して
/// 除きます（連番がずれるため、以降の追加配信は整合チェックで弾かれます）。
fn parse_kind_entries<'a>(entries: impl Iterator<Item = &'a str>) -> Vec<NamespacedID> {
    entries
        .filter_map(|name| match NamespacedID::parse(name) {
            Ok(kind) => Some(kind),
            Err(error) => {
                log::warn!("ignoring unparseable kind name `{name}` from server: {error}");
                None
            }
        })
        .collect()
}
