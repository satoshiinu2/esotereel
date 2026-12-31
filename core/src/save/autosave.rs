//! オートセーブ定期実行、世代一覧・復元、滞留チャンクのアンロード
//! `on_project_event` が `project_dirty` を立て、プロジェクト設定の間隔で
//! `data_dir/autosave/` へ世代書き込み（保存済み／未保存とも同扱い）。
//! 世代実処理は lib `autosave` API。同周期でアンロード判定も行う

use std::{
    path::PathBuf,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

use esotereel_lib::{
    project::{
        Project, ProjectSettings,
        autosave::{
            AutosaveGeneration, list_autosave_generations, restore_autosave_generation,
            write_autosave_generation,
        },
        chunk::ChunkResidencyConfig,
        ids::ClientId,
        save::save_project,
    },
    responses::Response,
    util::result::{EsotereelError, FailedOperation, LockExt},
};

use super::project::{install_project, make_temp_project_folder};
use crate::{
    assets::{spawn_asset_existence_check, spawn_fingerprint_backfill},
    requests::send_failed,
    state::ServerState,
};

/// オートセーブの定期ループです。サーバー起動時に spawn します。
pub async fn autosave_loop(state: Arc<ServerState>) {
    let mut elapsed_secs = 0;
    loop {
        tokio::time::sleep(Duration::from_secs(5)).await;
        elapsed_secs += 5;
        if elapsed_secs < current_project_settings(&state).autosave_interval_secs {
            continue;
        }
        elapsed_secs = 0;
        let tick_state = Arc::clone(&state);
        let _ = tokio::task::spawn_blocking(move || run_autosave_tick(&tick_state)).await;
    }
}

fn current_project_settings(state: &ServerState) -> ProjectSettings {
    state
        .project
        .read_or_err()
        .ok()
        .and_then(|guard| guard.as_ref().map(|project| project.settings()))
        .unwrap_or_default()
}

fn run_autosave_tick(state: &ServerState) {
    let settings = current_project_settings(state);
    unload_idle_chunks(state, settings);
    write_generation_if_dirty(state, settings);
}

/// プロジェクト設定の方針で、滞留チャンクをアンロードします。
/// 書き出しは各タイムラインのチャンクストア（プロジェクトフォルダ）
/// へ行われます。
fn unload_idle_chunks(state: &ServerState, settings: ProjectSettings) {
    let config = ChunkResidencyConfig {
        idle_timeout: Duration::from_secs(settings.chunk_unload_after_secs),
        frequent_access_threshold: if settings.chunk_keep_frequently_used {
            ChunkResidencyConfig::default().frequent_access_threshold
        } else {
            0
        },
    };

    let Ok(mut project_guard) = state.project.write_or_err() else {
        return;
    };
    let Some(project) = project_guard.as_mut() else {
        return;
    };

    let timeline_ids: Vec<_> = project.iter_timelines().map(|(id, _)| *id).collect();
    for timeline_id in timeline_ids {
        let Some(timeline) = project.timeline_mut(timeline_id) else {
            continue;
        };
        match timeline.unload_idle_chunks(&config) {
            Ok(0) => {}
            Ok(count) => {
                log::info!(
                    "autosave tick: unloaded {count} idle chunk(s) of timeline {timeline_id}"
                );
            }
            Err(error) => {
                log::error!(
                    "autosave tick: failed to unload idle chunks of timeline {timeline_id}: {error:#}"
                );
                state.network.send_all(&Response::Failed {
                    error: EsotereelError::operation_failed(FailedOperation::Autosave, &error),
                });
            }
        }
    }
}

/// 変更が溜まっていればオートセーブ世代を1つ書きます。
fn write_generation_if_dirty(state: &ServerState, settings: ProjectSettings) {
    // 先にフラグを下ろし、書き込み中に来た変更は次の周期で拾います。
    // 失敗したらフラグを戻して再試行させます。
    if !state.project_dirty.swap(false, Ordering::SeqCst) {
        return;
    }
    // ? 演算子による早期リターンの範囲を限定するためクロージャーを使用
    let result = (|| -> anyhow::Result<()> {
        let data_dir = state.dir.data_dir()?;
        let mut project_guard = state.project.write_or_err()?;
        let project = project_guard
            .as_mut()
            .ok_or(esotereel_lib::util::result::EsotereelError::ProjectNotFound)?;
        // 未読みチャンクは実体化せず、現在のフォルダからファイル複製で
        // 世代へ引き継ぐ（save 側がストア経由で行う）。
        let generation = write_autosave_generation(
            &data_dir,
            project,
            settings.autosave_generations,
            settings.autosave_max_total_bytes,
        )?;
        log::info!(
            "autosave: generation {} written for project {} ({} bytes)",
            generation.id,
            generation.project_id,
            generation.size_bytes
        );
        Ok(())
    })();
    if let Err(error) = result {
        log::error!("autosave failed: {error:#}");
        // 無言で失敗し続けると保存できていないことに気付けないため、
        // 全クライアントへ出す（同じ失敗の連打はクライアント側で抑制）。
        state.network.send_all(&Response::Failed {
            error: EsotereelError::operation_failed(FailedOperation::Autosave, &error),
        });
        state.project_dirty.store(true, Ordering::SeqCst);
    }
}

/// オートセーブ世代の一覧を返します。
pub fn handle_list_autosave_generations(state: &ServerState, client_id: ClientId) {
    let result = (|| -> anyhow::Result<Vec<AutosaveGeneration>> {
        let data_dir = state.dir.data_dir()?;
        let generations = list_autosave_generations(&data_dir, None)?;
        Ok(generations)
    })();
    match result {
        Ok(generations) => {
            state
                .network
                .send(client_id, &Response::AutosaveGenerations { generations });
        }
        Err(error) => send_failed(
            state,
            client_id,
            FailedOperation::ListAutosaveGenerations,
            &error,
        ),
    }
}

/// オートセーブ世代から復元して開く
/// 復元先は仮フォルダ、通常保存と同形に書き出してから開く（保存済み／未保存とも同扱いのため）
pub fn handle_restore_autosave_generation(
    state: &Arc<ServerState>,
    client_id: ClientId,
    generation_id: &str,
) {
    let result = (|| -> anyhow::Result<(Project, PathBuf)> {
        let data_dir = state.dir.data_dir()?;
        let loaded = restore_autosave_generation(&data_dir, generation_id)?;
        let mut project = loaded.project;
        let folder = make_temp_project_folder(state, project.id())?;
        save_project(&project, &folder)?;
        project.attach_folder_chunk_stores(&folder);
        Ok((project, folder))
    })();

    match result {
        Ok((project, folder)) => {
            if let Err(error) = install_project(state, client_id, project, Some(folder)) {
                send_failed(
                    state,
                    client_id,
                    FailedOperation::RestoreAutosaveGeneration,
                    &error,
                );
                return;
            }
            state.project_dirty.store(true, Ordering::SeqCst);
            state.network.send(
                client_id,
                &Response::AutosaveRestored {
                    generation_id: generation_id.to_string(),
                },
            );
            spawn_asset_existence_check(state);
            spawn_fingerprint_backfill(state);
        }
        Err(error) => send_failed(
            state,
            client_id,
            FailedOperation::RestoreAutosaveGeneration,
            &error,
        ),
    }
}
