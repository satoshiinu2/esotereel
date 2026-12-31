use std::{
    ops::Range,
    path::Path,
    sync::{Arc, RwLock},
};

use esotereel_lib::{
    StreamState,
    decode::{
        probe::{asset_facts, probe_media},
        videostreamer::VideoStreamer,
    },
    permissions::PermissionLevel,
    plugin::{
        PluginLoader,
        clip::component::Scheduler,
    },
    project::{
        NewProjectDefaults, Project, ProjectSettings,
        chunk::CHUNK_TICKS,
        command::CommandRequest,
        ids::{AssetRef, ClientId, TimelineId},
    },
    requests::{AddClipFromAsset, ArchivedAddClipFromAsset, ArchivedRequest},
    responses::Response,
    util::{
        result::{EsotereelError, EsotereelResult, FailedOperation, LockExt, MutexExt},
        rkyv_with::deserialize_validated,
    },
};

use crate::{
    asset_search, assets,
    network::ServerNetworkHandler,
    permissions,
    project::{
        clip_add_core,
        commands::command_to_history,
        history::{HistoryStack, execute_command_with_history, redo_command, undo_command},
    },
    save,
    state::ServerState,
    sync, templates,
};

pub fn on_request_receive(
    request: &ArchivedRequest,
    client_id: ClientId,
    state: &Arc<ServerState>,
) -> EsotereelResult<()> {
    // 両軸検査。Hello だけが挨拶処理へ直行する
    if let ArchivedRequest::Hello { local_token } = request {
        let local_token: Option<String> = deserialize_validated(local_token);
        let session = permissions::greet(state, client_id, local_token.as_deref())?;
        state.network.send(
            client_id,
            &Response::HelloAck {
                client_id,
                level: session.level,
                is_local: session.is_local,
            },
        );
        state.broadcast_client_list();
        return Ok(());
    }
    let session = match permissions::authorize(state, client_id, request) {
        Ok(session) => session,
        Err(error) => {
            // 権限不足は操作失敗として返して接続は続ける。
            // 認証失敗は EndSession 分類なのでそのまま返して切断させる
            if matches!(error, EsotereelError::PermissionDenied { .. }) {
                state.network.send(client_id, &Response::Failed { error });
                return Ok(());
            }
            return Err(error.into());
        }
    };
    match request {
        ArchivedRequest::Hello { .. } => unreachable!("handled above"),
        ArchivedRequest::SetClientLevel {
            client_id: target_id,
            level,
        } => {
            let level: PermissionLevel = deserialize_validated(level);
            match set_client_level(state, *target_id, level) {
                Ok(()) => {
                    state
                        .network
                        .send(*target_id, &Response::LevelChanged { level });
                    state.broadcast_client_list();
                }
                Err(error) => {
                    state.network.send(client_id, &Response::Failed { error });
                }
            }
        }
        ArchivedRequest::SetDefaultLevel { level } => {
            let level: PermissionLevel = deserialize_validated(level);
            if level == PermissionLevel::Host {
                state.network.send(
                    client_id,
                    &Response::Failed {
                        error: EsotereelError::InvalidInput(
                            "default level cannot be host".to_string(),
                        ),
                    },
                );
            } else {
                let mut config = state.session_config.write_or_err()?;
                config.default_level = level;

                // 現在のプロジェクトの「希望」にも書く。次回開くときの
                // ホスト確認はこの値とセッション設定の差分で出る
                let mut guard = state.project.write_or_err()?;
                if let Some(project) = guard.as_mut() {
                    project.set_desired_default_level(Some(level));
                    state
                        .project_dirty
                        .store(true, std::sync::atomic::Ordering::SeqCst);
                }

                log::info!("default level set to {level} by client {client_id}");
            }
        }
        ArchivedRequest::SetProjectSettings { settings } => {
            let settings: ProjectSettings = deserialize_validated(settings);
            let normalized = settings.normalized();
            let mut guard = state.project.write_or_err()?;
            let Some(project) = guard.as_mut() else {
                state.network.send(
                    client_id,
                    &Response::Failed {
                        error: EsotereelError::ProjectNotFound,
                    },
                );
                return Ok(());
            };
            project.set_settings(normalized);
            drop(guard);
            state
                .project_dirty
                .store(true, std::sync::atomic::Ordering::SeqCst);
            state
                .network
                .send_all(&Response::ProjectSettingsChanged {
                    settings: normalized,
                });
        }
        ArchivedRequest::Test => {}
        ArchivedRequest::NewProject { defaults } => {
            log::info!(
                "Server: Handling NewProject request from client {}",
                client_id
            );

            let defaults: NewProjectDefaults = deserialize_validated(defaults);
            if !defaults.fps.is_finite() || !(0.0 < defaults.fps && defaults.fps <= 1000.0) {
                anyhow::bail!(EsotereelError::InvalidInput(format!(
                    "invalid initial fps: {}",
                    defaults.fps
                )));
            }
            if !defaults.resolution.is_valid() {
                anyhow::bail!(EsotereelError::InvalidInput(format!(
                    "invalid initial resolution: {}x{}",
                    defaults.resolution.width, defaults.resolution.height
                )));
            }
            if defaults.chunk_ticks != CHUNK_TICKS {
                anyhow::bail!(EsotereelError::InvalidInput(format!(
                    "dynamic chunk width is not supported yet: {} (runtime {CHUNK_TICKS})",
                    defaults.chunk_ticks
                )));
            }
            let mut new_project = Project::new();
            let timeline_key = new_project.insert_timeline(defaults.fps, defaults.resolution);

            if timeline_key != 0 {
                anyhow::bail!(EsotereelError::InternalInvariant(format!(
                    "main timeline should be first, got key {timeline_key}"
                )));
            }

            // 新規プロジェクトは仮フォルダ（data_dir/temp/<ID>）で開始し、
            // 標準形式で書き出してからチャンクストアを付けます。
            let folder = match save::project::make_temp_project_folder(state, new_project.id()) {
                Ok(folder) => {
                    new_project.attach_folder_chunk_stores(&folder);
                    if let Err(error) =
                        esotereel_lib::project::save::save_project(&new_project, &folder)
                    {
                        log::error!(
                            "failed to write new project into temp folder {}: {error:#}",
                            folder.display()
                        );
                    }
                    Some(folder)
                }
                Err(error) => {
                    log::error!("failed to create temp project folder: {error:#}");
                    None
                }
            };

            save::project::install_project(state, client_id, new_project, folder)?;
            state
                .project_dirty
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
        ArchivedRequest::ProjectAll => {
            // 読み取り専用なので write ではなく read ロックでよい。
            // 送信は Project ロック解放後に行う。
            let (project_arc, network) = (Arc::clone(&state.project), Arc::clone(&state.network));

            // プロジェクト未開始でも参加自体は成立させる（Remote が
            // ホストより先に繋いだ場合）。空メタを返して待たせる
            let (project_id, settings, timelines) = {
                let project_guard = project_arc.read_or_err()?;
                match project_guard.as_ref() {
                    Some(project) => (
                        Some(project.id().to_string()),
                        Some(project.settings()),
                        project.timelines_meta(),
                    ),
                    None => (None, None, Vec::new()),
                }
            };
            let has_project = project_id.is_some();

            // クライアントのビューを初期化：すべてのタイムラインを見ているとみなす
            for timeline in &timelines {
                network.update_client_view(client_id, timeline.id, i64::MIN..i64::MAX);
            }

            let cmd = Response::ProjectMeta {
                project_id,
                settings,
                timelines,
            };
            network.send(client_id, &cmd);
            if has_project {
                sync::send_kind_table_sync(state, client_id)?;
                assets::send_asset_table_sync(state, client_id)?;
            }
        }
        ArchivedRequest::InspectProject { path } => {
            save::project::handle_inspect_project(state, client_id, path);
        }
        ArchivedRequest::OpenProject { path, backup } => {
            save::project::handle_open_project(state, client_id, path, *backup);
        }
        ArchivedRequest::SaveProject { overwrite } => {
            save::project::handle_save_project(state, client_id, *overwrite);
        }
        ArchivedRequest::SaveProjectAs { path, overwrite } => {
            save::project::handle_save_project_as(state, client_id, path, *overwrite);
        }
        ArchivedRequest::ListAutosaveGenerations => {
            save::autosave::handle_list_autosave_generations(state, client_id);
        }
        ArchivedRequest::RestoreAutosaveGeneration { generation_id } => {
            save::autosave::handle_restore_autosave_generation(state, client_id, generation_id);
        }
        ArchivedRequest::RenameAsset { asset_id, name } => {
            assets::handle_rename_asset(state, client_id, AssetRef::from_bytes(*asset_id), name);
        }
        ArchivedRequest::RemoveAsset { asset_id } => {
            assets::handle_remove_asset(state, client_id, AssetRef::from_bytes(*asset_id));
        }
        ArchivedRequest::RelinkAsset { asset_id, path } => {
            assets::handle_relink_asset(state, client_id, AssetRef::from_bytes(*asset_id), path);
        }
        ArchivedRequest::ConvertAssetToManaged { asset_id } => {
            assets::handle_convert_asset_to_managed(
                state,
                client_id,
                AssetRef::from_bytes(*asset_id),
            );
        }
        ArchivedRequest::CreateAssetFolder { folder } => {
            assets::handle_create_asset_folder(state, client_id, folder);
        }
        ArchivedRequest::MoveAsset { asset_id, folder } => {
            assets::handle_move_asset(state, client_id, AssetRef::from_bytes(*asset_id), folder);
        }
        ArchivedRequest::SetAssetPosition { asset_id, x, y } => {
            assets::handle_set_asset_position(
                state,
                client_id,
                AssetRef::from_bytes(*asset_id),
                *x,
                *y,
            );
        }
        ArchivedRequest::RescanAssetTree => {
            assets::handle_rescan_asset_tree(state, client_id);
        }
        ArchivedRequest::RenameAssetFolder { folder, new_name } => {
            assets::handle_rename_asset_folder(state, client_id, folder, new_name);
        }
        ArchivedRequest::MoveAssetFolder {
            folder,
            dest_parent,
        } => {
            assets::handle_move_asset_folder(state, client_id, folder, dest_parent);
        }
        ArchivedRequest::DeleteAssetFolder { folder } => {
            assets::handle_delete_asset_folder(state, client_id, folder);
        }
        ArchivedRequest::SaveClipTemplate {
            timeline_id,
            clip_ids,
            name,
            folder,
            include_assets,
        } => {
            let clip_ids: Vec<u64> = deserialize_validated(clip_ids);
            templates::handle_save_clip_template(
                state,
                client_id,
                *timeline_id,
                &clip_ids,
                name,
                folder,
                *include_assets,
            );
        }
        ArchivedRequest::ExpandClipTemplate {
            asset_id,
            timeline_id,
            layer_id,
            position,
        } => {
            templates::handle_expand_clip_template(
                state,
                client_id,
                session.is_local,
                AssetRef::from_bytes(*asset_id),
                *timeline_id,
                *layer_id,
                *position,
            );
        }
        ArchivedRequest::ExpandClipTemplateData {
            template_json,
            timeline_id,
            layer_id,
            position,
        } => {
            templates::handle_expand_clip_template_data(
                state,
                client_id,
                session.is_local,
                template_json,
                *timeline_id,
                *layer_id,
                *position,
            );
        }
        ArchivedRequest::TransferClips {
            from_timeline_id,
            to_timeline_id,
            clip_ids,
            layer_id,
            position,
            move_clips,
        } => {
            let clip_ids: Vec<u64> = deserialize_validated(clip_ids);
            templates::handle_transfer_clips(
                state,
                client_id,
                *from_timeline_id,
                *to_timeline_id,
                &clip_ids,
                *layer_id,
                *position,
                *move_clips,
            );
        }
        ArchivedRequest::SearchMissingAssets { asset_id, folder } => {
            let asset_id = asset_id.as_ref().map(|bytes| AssetRef::from_bytes(*bytes));
            let folder: Option<String> = deserialize_validated(folder);
            asset_search::handle_search_missing_assets(
                state,
                client_id,
                asset_id,
                folder.as_deref(),
            );
        }
        ArchivedRequest::RegisterAssetReference {
            asset_id,
            path,
            folder,
            add_clip,
        } => {
            // 必要な Arc はフィールドから直接取り出す（lock-order.md）
            let (project_arc, network, loader_arc) = (
                Arc::clone(&state.project),
                Arc::clone(&state.network),
                Arc::clone(&state.common.plugin_loader),
            );
            let asset_uuid = AssetRef::from_bytes(*asset_id);
            let path_str: &str = path;
            let result = (|| -> anyhow::Result<bool> {
                let source_path = std::path::Path::new(path_str);
                if !source_path.is_file() {
                    anyhow::bail!(EsotereelError::AssetSourceNotFound(path_str.to_string()));
                }
                let add_clip = deserialize_add_clip(add_clip)?;
                let mut project_guard = project_arc.write_or_err()?;
                let project = project_guard
                    .as_mut()
                    .ok_or_else(|| anyhow::anyhow!(EsotereelError::ProjectNotFound))?;
                project.register_external_asset(asset_uuid, source_path)?;
                // 外部素材は参照ファイルとして assets/<folder>/ へ置く。
                // タイムラインへ直接入れた素材は folder 空＝imported。
                assets::place_external_reference(state, project, asset_uuid, source_path, folder)?;
                let mut clip_added = false;
                if let Some(add_clip) = add_clip {
                    add_clip_from_asset(
                        project,
                        &loader_arc,
                        asset_uuid,
                        &add_clip,
                        path_str,
                    )?;
                    clip_added = true;
                }
                Ok(clip_added)
            })();
            match result {
                Ok(clip_added) => {
                    log::info!("asset reference registered: {asset_uuid} -> {path_str}");
                    network.send(
                        client_id,
                        &Response::AssetImported {
                            asset_id: asset_uuid,
                        },
                    );
                    // External 登録時は fingerprint の hash を後埋めする。
                    assets::spawn_fingerprint_backfill_for(state, asset_uuid);
                    // 登録を他のクライアントへも増分配信する。
                    assets::broadcast_asset_updates(state);
                    if clip_added {
                        network.notify_dirty();
                    }
                }
                Err(error) => {
                    // kind 選択プロンプトの例外では、アセット登録自体は
                    // 成功している。登録を配信してから例外をそのまま返し、
                    // クライアントが選んだ kind で再送できるようにする。
                    if let Some(selection) = selection_required(&error) {
                        network.send(
                            client_id,
                            &Response::AssetImported {
                                asset_id: asset_uuid,
                            },
                        );
                        assets::spawn_fingerprint_backfill_for(state, asset_uuid);
                        assets::broadcast_asset_updates(state);
                        network.send(client_id, &Response::Failed { error: selection });
                    } else {
                        send_asset_import_failed(&network, client_id, asset_uuid, &error);
                    }
                }
            }
        }
        ArchivedRequest::BeginAssetUpload {
            asset_id,
            file_name,
            total_size,
            folder,
        } => {
            let (network, uploads) = (Arc::clone(&state.network), Arc::clone(&state.uploads));
            let asset_uuid = AssetRef::from_bytes(*asset_id);
            let file_name_str: &str = file_name;
            // 実体はプロジェクトの assets/<folder>/ へ直接書く。
            let dest = assets::current_project_folder(state).map(|project_folder| {
                let folder_name = if folder.is_empty() {
                    esotereel_lib::project::asset::DEFAULT_ASSET_FOLDER.to_string()
                } else {
                    folder.to_string()
                };
                (
                    esotereel_lib::project::asset_tree::assets_dir(&project_folder)
                        .join(&folder_name),
                    folder_name,
                )
            });
            let result = (|| -> anyhow::Result<()> {
                let mut uploads = uploads.lock_or_err()?;
                uploads.begin_in(asset_uuid, file_name_str, *total_size, client_id, dest)
            })();
            if let Err(error) = result {
                if let Some(violation) = upload_violation(&error) {
                    return Err(violation.into());
                }
                send_asset_import_failed(&network, client_id, asset_uuid, &error);
            }
        }
        ArchivedRequest::AssetUploadChunk {
            asset_id,
            offset,
            data,
        } => {
            let (network, uploads) = (Arc::clone(&state.network), Arc::clone(&state.uploads));
            let asset_uuid = AssetRef::from_bytes(*asset_id);
            let result = (|| -> anyhow::Result<()> {
                let mut uploads = uploads.lock_or_err()?;
                uploads.write_chunk(asset_uuid, client_id, *offset, data)
            })();
            if let Err(error) = result {
                if let Some(violation) = upload_violation(&error) {
                    return Err(violation.into());
                }
                send_asset_import_failed(&network, client_id, asset_uuid, &error);
            }
        }
        ArchivedRequest::FinishAssetUpload { asset_id, add_clip } => {
            // 必要な Arc はフィールドから直接取り出す（lock-order.md）
            let (project_arc, network, uploads, loader_arc) = (
                Arc::clone(&state.project),
                Arc::clone(&state.network),
                Arc::clone(&state.uploads),
                Arc::clone(&state.common.plugin_loader),
            );
            let asset_uuid = AssetRef::from_bytes(*asset_id);
            let result = (|| -> anyhow::Result<bool> {
                let add_clip = deserialize_add_clip(add_clip)?;
                // 先にアップロード側で完了を検証してセッションを閉じ、
                // その後でプロジェクトの台帳へ登録する（ロックの保持範囲を分ける）。
                let (name, path, hash, upload_folder) = {
                    let mut uploads = uploads.lock_or_err()?;
                    uploads.complete(asset_uuid, client_id)?
                };
                let mut project_guard = project_arc.write_or_err()?;
                let project = project_guard
                    .as_mut()
                    .ok_or_else(|| anyhow::anyhow!(EsotereelError::ProjectNotFound))?;
                project.register_managed_asset(asset_uuid, name, path.clone())?;
                project
                    .assets_mut()
                    .set_fingerprint_hash(asset_uuid, hash)?;
                assets::place_uploaded_asset(state, project, asset_uuid, &path, &upload_folder)?;
                let mut clip_added = false;
                if let Some(add_clip) = add_clip {
                    let source = path.to_str().ok_or_else(|| {
                        anyhow::anyhow!(EsotereelError::InvalidInput(
                            "asset path is not valid UTF-8".to_string()
                        ))
                    })?;
                    add_clip_from_asset(
                        project,
                        &loader_arc,
                        asset_uuid,
                        &add_clip,
                        source,
                    )?;
                    clip_added = true;
                }
                Ok(clip_added)
            })();
            match result {
                Ok(clip_added) => {
                    network.send(
                        client_id,
                        &Response::AssetImported {
                            asset_id: asset_uuid,
                        },
                    );
                    // 登録を他のクライアントへも増分配信する。
                    assets::broadcast_asset_updates(state);
                    if clip_added {
                        network.notify_dirty();
                    }
                }
                Err(error) => {
                    if let Some(violation) = upload_violation(&error) {
                        return Err(violation.into());
                    }
                    if let Some(selection) = selection_required(&error) {
                        network.send(
                            client_id,
                            &Response::AssetImported {
                                asset_id: asset_uuid,
                            },
                        );
                        assets::broadcast_asset_updates(state);
                        network.send(client_id, &Response::Failed { error: selection });
                    } else {
                        send_asset_import_failed(&network, client_id, asset_uuid, &error);
                    }
                }
            }
        }
        ArchivedRequest::Command { commands } => {
            // コマンド実行は取り出した Arc だけで行う（lock-order.md）
            let (project_arc, network, histories_arc, loader_arc) = (
                Arc::clone(&state.project),
                Arc::clone(&state.network),
                Arc::clone(&state.histories),
                Arc::clone(&state.common.plugin_loader),
            );
            let mut project_guard = project_arc.write_or_err()?;
            let project = project_guard
                .as_mut()
                .ok_or(EsotereelError::ProjectNotFound)?;

            let loader = loader_arc.read_or_err()?;

            // 拒否レスポンスはその場で送らず、全ガード解放後にまとめて送る
            let mut pending_rejections: Vec<Response> = Vec::new();
            let mut pending_file_drop_failures: Vec<Response> = Vec::new();

            for (timeline_id, command) in commands.iter() {
                let command: CommandRequest = deserialize_validated(command);

                log::debug!(target:"core_packet_request","request: {:?}", command);

                match command_to_history(project, *timeline_id, command.clone()) {
                    Ok(command_history) => {
                        let mut histories = histories_arc.lock_or_err()?;
                        let history = histories
                            .entry((client_id, *timeline_id))
                            .or_insert_with(|| HistoryStack::default());
                        if let Err(e) = execute_command_with_history(
                            project,
                            *timeline_id,
                            command_history,
                            history,
                            &loader,
                        ) {
                            log::error!("Command execution error: {:?}", e);
                            pending_rejections.push(Response::Failed {
                                error: EsotereelError::operation_failed(
                                    FailedOperation::Command,
                                    &e,
                                ),
                            });
                        } else {
                            log::debug!(target:"core_packet_history","history: {:?}", history.last_undo());
                        }
                    }
                    Err(e) => {
                        log::error!("Command rejected: {:?}", e);
                        // クライアントに拒否を通知し、サーバー側の正しい状態で同期し直すよう促す
                        let rejections = build_command_rejected_responses(
                            project,
                            *timeline_id,
                            client_id,
                            &command,
                        );
                        if rejections.is_empty() {
                            // Move/Resize の陳腐化以外の拒否は、汎用の失敗として必ず通知する
                            pending_rejections.push(Response::Failed {
                                error: EsotereelError::operation_failed(
                                    FailedOperation::Command,
                                    &e,
                                ),
                            });
                        }
                        pending_rejections.extend(rejections);
                    }
                }
            }

            drop(loader);
            drop(project_guard);

            for resp in &pending_rejections {
                network.send(client_id, resp);
            }
            for resp in &pending_file_drop_failures {
                network.send(client_id, resp);
            }
            network.notify_dirty();
        }
        ArchivedRequest::InitStream { path } => {
            let path = path.as_ref();

            // 対象パスがアップロード中なら、未到着バイトで待つ入力で開き、
            // アップロード完了前にデコードを開始できるようにする。
            let uploads = Arc::clone(&state.uploads);
            let progress = {
                let uploads = uploads.lock_or_err()?;
                uploads.progress_for_path(Path::new(path))
            };

            let growing = progress.is_some();
            let streamer = match progress {
                Some(progress) => VideoStreamer::new_growing(path, progress),
                None => VideoStreamer::new(path),
            }
            .map_err(|e| {
                // アップロード中でなく、実ファイル自体が無い場合は
                // アセットの欠落として記録する（セッション中に消えた
                // ファイルを開く時の存在チェックでは拾えないため）。
                if !growing && !Path::new(path).is_file() {
                    assets::mark_asset_missing_by_path(state, Path::new(path));
                }
                EsotereelError::Unclassified(format!("Failed to open video stream: {:?}", e))
            })?;

            // 登録は各フィールドの内部同期（DashMap / Atomic）で行い、
            // 送信はその後に行う
            let (network, res, resource_id) = {
                let resource_id = state.get_or_create_resource_id(path);

                let res = streamer.get_init_packet(path, resource_id);

                state.streams.insert(resource_id, streamer);
                state
                    .stream_state_map
                    .insert(path.to_owned(), StreamState::Loaded(resource_id));

                (Arc::clone(&state.network), res, resource_id)
            };

            network.send(client_id, &res);

            log::debug!(target: "core_stream_packet_handler",
                "Sent StreamMetadata for resource_id: {} ({})",
                resource_id,
                path
            );
        }
        ArchivedRequest::FetchStreamData {
            resource_id,
            ranges,
        } => {
            log::debug!(target: "core_stream_packet_handler",
                "Received FetchStreamData request for resource_id: {} ranges: {:?}",
                resource_id,
                ranges
            );

            let ranges: Vec<Range<f64>> = deserialize_validated(ranges);

            let (network, to_send) = {
                let mut streamer = state
                    .streams
                    .get_mut(resource_id)
                    .ok_or_else(|| EsotereelError::StreamNotFound(*resource_id))?;

                let generation = streamer.next_generation();

                let to_send = streamer.fetch_stream_data_batch(*resource_id, ranges, generation)?;
                (Arc::clone(&state.network), to_send)
            };

            for res in &to_send {
                network.send(client_id, res);
            }
        }
        ArchivedRequest::FetchClipsInRange {
            timeline_id: timeline_key,
            range,
        } => {
            log::debug!(target: "core_stream_packet_handler",
                "Received FetchClipsInRange request for timeline_key: {} in:{:?}",
                timeline_key,
                range
            );
            let range: Range<i64> = deserialize_validated(range);

            // アンロード済みチャンクは範囲を読み込んでから引くため
            // Project は write ロックを取る。送信は全ガード解放後に行う。
            let (project_arc, network) = (Arc::clone(&state.project), Arc::clone(&state.network));

            // クライアントの表示範囲をサーバーに記憶させる
            network.update_client_view(client_id, *timeline_key, range.clone());

            let clips = (|| -> anyhow::Result<Vec<_>> {
                let mut project_guard = project_arc.write_or_err()?;
                let project = project_guard
                    .as_mut()
                    .ok_or(EsotereelError::ProjectNotFound)?;

                let timeline = project
                    .timeline_mut(*timeline_key)
                    .ok_or(EsotereelError::TimelineNotFound(*timeline_key))?;

                timeline.ensure_range_loaded(range.clone())?;

                Ok(timeline
                    .query_range(range)
                    .into_iter()
                    .map(|(layer, clip)| (layer.id, clip.clone()))
                    .collect::<Vec<_>>())
            })();

            match clips {
                Ok(clips) => {
                    network.send(
                        client_id,
                        &Response::UpdateClip {
                            timeline_id: *timeline_key,
                            clips,
                        },
                    );
                    // チャンクが読み込まれたことでアセット in_use の近似が
                    // 精緻化しうるため、差分があれば配信する。
                    assets::broadcast_asset_updates(state);
                }
                Err(error) => {
                    // チャンク読み込み失敗をログだけに留めず、クライアントへ
                    // 返してステータスバー表示と再試行を可能にする。
                    send_failed(state, client_id, FailedOperation::FetchClipsInRange, &error);
                }
            }
        }
        ArchivedRequest::DebugFetchProjectStruct => {
            // リリースからは外す。プロジェクト全量の文字列化は重く、
            // 中身もそのまま漏れる
            if cfg!(not(debug_assertions)) {
                state.network.send(
                    client_id,
                    &Response::Failed {
                        error: EsotereelError::InvalidInput(
                            "debug request is disabled in release builds".to_string(),
                        ),
                    },
                );
                return Ok(());
            }
            // 読み取り専用なので read ロックでよい。送信は解放後に行う。
            let (project_arc, network) = (Arc::clone(&state.project), Arc::clone(&state.network));

            let str = {
                let project_guard = project_arc.read_or_err()?;
                let project = project_guard
                    .as_ref()
                    .ok_or(EsotereelError::ProjectNotFound)?;
                format!("{:#?}", project)
            };

            network.send(client_id, &Response::DebugProjectStruct(None));
            network.send(client_id, &&Response::DebugProjectStruct(Some(str)));
        }
        ArchivedRequest::Undo { timeline_id } => {
            // 実行は取り出した Arc だけで行う。
            let (project_arc, network, histories_arc, loader_arc) = (
                Arc::clone(&state.project),
                Arc::clone(&state.network),
                Arc::clone(&state.histories),
                Arc::clone(&state.common.plugin_loader),
            );
            let mut project_guard = project_arc.write_or_err()?;
            let project = project_guard
                .as_mut()
                .ok_or(EsotereelError::ProjectNotFound)?;

            let loader = loader_arc.read_or_err()?;

            // 所有権検査。履歴は (接続, タイムライン) キーで、自分の
            // エントリだけを引く。無ければ戻すものは無い（他人の履歴は
            // キーが違うので触れない）
            let mut histories = histories_arc.lock_or_err()?;
            if let Some(history) = histories.get_mut(&(client_id, *timeline_id)) {
                undo_command(project, *timeline_id, history, &loader)?;
            }
            drop(project_guard);
            // must send to client
            network.notify_dirty();
        }
        ArchivedRequest::Redo { timeline_id } => {
            // 実行は取り出した Arc だけで行う。
            let (project_arc, network, histories_arc, loader_arc) = (
                Arc::clone(&state.project),
                Arc::clone(&state.network),
                Arc::clone(&state.histories),
                Arc::clone(&state.common.plugin_loader),
            );
            let mut project_guard = project_arc.write_or_err()?;
            let project = project_guard
                .as_mut()
                .ok_or(EsotereelError::ProjectNotFound)?;

            let loader = loader_arc.read_or_err()?;

            let mut histories = histories_arc.lock_or_err()?;
            if let Some(history) = histories.get_mut(&(client_id, *timeline_id)) {
                redo_command(project, *timeline_id, history, &loader)?;
            }
            drop(project_guard);
            // must send to client
            network.notify_dirty();
        }
    }
    Ok(())
}

/// コマンドが拒否された場合にクライアントへ送信する `CommandRejected` レスポンスを構築する。
/// クライアントはこれを受け取り、サーバー側の正しいクリップ状態に同期し直す。
/// 現在値は配置から取るため、実体未読みのクリップでも構築できる。
pub(crate) fn build_command_rejected_responses(
    project: &Project,
    timeline_id: TimelineId,
    client_id: ClientId,
    command: &CommandRequest,
) -> Vec<Response> {
    let Some(timeline) = project.timeline_ref(timeline_id) else {
        return vec![];
    };

    let rejected = |kind: &str, clip_id, base_position, base_duration| {
        let placement = timeline.get_placement(clip_id)?;
        if placement.position == base_position && placement.duration == base_duration {
            return None;
        }
        log::warn!(
            "stale {kind} request: client ({}) base ({}, {}) != server current ({}, {})",
            client_id,
            base_position,
            base_duration,
            placement.position,
            placement.duration
        );
        Some(Response::CommandRejected {
            timeline_id,
            clip_id,
            current_position: placement.position,
            current_duration: placement.duration,
            current_layer_id: placement.layer_id,
        })
    };

    match command {
        CommandRequest::ClipsMove { clips } => clips
            .iter()
            .filter_map(|ctx| rejected("move", ctx.clip_id, ctx.base_position, ctx.base_duration))
            .collect(),
        CommandRequest::ClipsResize { clips } => clips
            .iter()
            .filter_map(|ctx| rejected("resize", ctx.clip_id, ctx.base_position, ctx.base_duration))
            .collect(),
        CommandRequest::ClipsSplit { clips } => clips
            .iter()
            .filter_map(|ctx| rejected("split", ctx.clip_id, ctx.base_position, ctx.base_duration))
            .collect(),
        _ => vec![],
    }
}

fn deserialize_add_clip(
    add_clip: &rkyv::option::ArchivedOption<ArchivedAddClipFromAsset>,
) -> anyhow::Result<Option<AddClipFromAsset>> {
    match add_clip.as_ref() {
        None => Ok(None),
        Some(archived) => Ok(Some(deserialize_validated(archived))),
    }
}

/// FileDropHandler で初期プロパティ生成、アセット参照クリップ追加
/// kind 未明示なら素材プローブ＋`asset_candidate` ルールで判別（ドロップ／アセットパネル両経路共通、判別は1箇所）
/// 判別はデフォルトに過ぎず、不一致時は失敗でなく `ClipKindSelectionRequired`（プロンプト分類）でクライアントに
/// kind 選択させる。黙って別 kind にしない
fn add_clip_from_asset(
    project: &mut Project,
    loader_arc: &Arc<RwLock<PluginLoader>>,
    asset_id: AssetRef,
    add_clip: &AddClipFromAsset,
    source_path: &str,
) -> anyhow::Result<()> {
    const FALLBACK_CLIP_DURA_SEC: f64 = 10.0;

    let loader_guard = loader_arc.read_or_err()?;
    // 判別とハンドラで同じプローブ結果を使う（二重プローブ回避）。
    let media = probe_media(Path::new(source_path));
    let kind_id = match &add_clip.kind_id {
        Some(kind_id) => kind_id.clone(),
        None => {
            let facts = asset_facts(Path::new(source_path), media.as_ref());
            let selection = loader_guard.select_clip_kind(
                &facts,
                &add_clip.kind_overrides,
                &add_clip.kind_order,
            )?;
            let Some(selection) = selection else {
                return Err(EsotereelError::ClipKindSelectionRequired {
                    asset_id,
                    path: source_path.to_string(),
                    add_clip: add_clip.clone(),
                    candidates: loader_guard.clip_kind_ids(),
                }
                .into());
            };
            log::info!(
                "clip kind for `{source_path}`: {} ({})",
                selection.kind_id.full(),
                selection.reason
            );
            selection.kind_id
        }
    };
    // ドロップ先タイムラインの解像度をキャンバスとして渡す。
    let canvas = project
        .timeline_ref(add_clip.timeline_id)
        .map(|timeline| timeline.resolution())
        .unwrap_or_default();
    let outcome = Scheduler::new().file_drop_properties(
        &loader_guard,
        &kind_id,
        source_path,
        asset_id,
        media,
        add_clip.fit_to_screen,
        canvas,
    )?;
    let duration = {
        let timeline = project
            .timeline_ref(add_clip.timeline_id)
            .ok_or(EsotereelError::TimelineNotFound(add_clip.timeline_id))?;
        timeline.sec_to_tick_round(
            outcome
                .clip_duration_seconds
                .unwrap_or(FALLBACK_CLIP_DURA_SEC),
        )
    };

    clip_add_core(
        project,
        add_clip.timeline_id,
        add_clip.layer_id,
        add_clip.position,
        duration,
        kind_id,
        outcome.properties,
        Vec::new(),
        None,
    )?;
    Ok(())
}

/// エラーが kind 選択プロンプトの例外なら、その例外を取り出します。
/// 文字列へ潰さず型のままクライアントへ返すための判定です。
fn selection_required(error: &anyhow::Error) -> Option<EsotereelError> {
    match error.downcast_ref::<EsotereelError>() {
        Some(selection @ EsotereelError::ClipKindSelectionRequired { .. }) => {
            Some(selection.clone())
        }
        _ => None,
    }
}

fn send_asset_import_failed(
    network: &ServerNetworkHandler,
    client_id: ClientId,
    asset_id: AssetRef,
    error: &anyhow::Error,
) {
    log::error!("asset import failed for `{asset_id}`: {error:#}");
    network.send(
        client_id,
        &Response::Failed {
            error: EsotereelError::AssetImportFailed {
                asset_id,
                reason: Box::new(EsotereelError::from_anyhow(error)),
            },
        },
    );
}

/// 失敗をクライアントへ `Response::Failed` で返します。
pub fn send_failed(
    state: &ServerState,
    client_id: ClientId,
    operation: FailedOperation,
    error: &anyhow::Error,
) {
    log::error!("{} failed: {error:#}", operation.label());
    state.network.send(
        client_id,
        &Response::Failed {
            error: EsotereelError::operation_failed(operation, error),
        },
    );
}

/// 昇格・降格の実処理。Host 化と Local 接続の降格は不可。
fn set_client_level(
    state: &ServerState,
    target_id: ClientId,
    level: PermissionLevel,
) -> Result<(), EsotereelError> {
    if level == PermissionLevel::Host {
        return Err(EsotereelError::InvalidInput(
            "host level is local-only".to_string(),
        ));
    }
    let mut sessions = state
        .sessions
        .write_or_err()
        .map_err(|_| EsotereelError::LockPoisoned("sessions".to_string()))?;
    let session = sessions
        .get_mut(&target_id)
        .filter(|session| session.greeted)
        .ok_or_else(|| {
            EsotereelError::InvalidInput(format!("client {target_id} is not connected"))
        })?;
    if session.is_local {
        return Err(EsotereelError::InvalidInput(
            "local client level cannot be changed".to_string(),
        ));
    }
    session.level = level;
    log::info!("client {target_id} level set to {level}");
    Ok(())
}

/// アップロード規約違反なら型を取り出す。切断（EndSession）用。
fn upload_violation(error: &anyhow::Error) -> Option<EsotereelError> {
    match error.downcast_ref::<EsotereelError>() {
        Some(violation @ EsotereelError::UploadViolation(_)) => Some(violation.clone()),
        _ => None,
    }
}

#[cfg(test)]
#[path = "../tests/unit/requests_tests.rs"]
mod tests;
