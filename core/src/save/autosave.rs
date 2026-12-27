//! オートセーブの定期実行、世代の一覧・復元リクエスト処理と、
//! 滞留チャンクのアンロードパスです。
//!
//! 変更は `on_project_event` が `project_dirty` を立てることで伝わり、
//! このループが設定の間隔ごとに世代を `data_dir/autosave/` へ書きます
//! （保存済み・未保存の区別なく同じ扱い）。世代の実処理は lib の
//! `autosave` API に委ねます。
//!
//! 同じ周期で、滞留チャンクのアンロード判定も回します。閾値は設定
//! （`chunk.unload_after_secs` / `chunk.keep_frequently_used`）から
//! `ChunkResidencyConfig` へ供給します。

use std::{
    path::PathBuf,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

use esotereel_lib::{
    plugin::settings::{SettingsStore, declared},
    project::{
        Project,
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

use super::{
    legacy,
    project::{install_project, make_temp_project_folder},
};
use crate::{
    assets::{spawn_asset_existence_check, spawn_fingerprint_backfill},
    requests::send_failed,
    settings,
    state::ServerState,
};

/// オートセーブの定期ループです。サーバー起動時に spawn します。
pub async fn autosave_loop(state: Arc<ServerState>) {
    loop {
        let interval = settings::load_settings_store(&state)
            .effective_int(&declared::AUTOSAVE_INTERVAL_SECS, 300)
            .max(5) as u64;
        tokio::time::sleep(Duration::from_secs(interval)).await;
        let tick_state = Arc::clone(&state);
        let _ = tokio::task::spawn_blocking(move || run_autosave_tick(&tick_state)).await;
    }
}

fn run_autosave_tick(state: &ServerState) {
    let store = settings::load_settings_store(state);
    unload_idle_chunks(state, &store);
    write_generation_if_dirty(state, &store);
}

/// 設定から供給した方針で、滞留チャンクをアンロードします。
/// 書き出しは各タイムラインのチャンクストア（プロジェクトフォルダ）
/// へ行われます。
fn unload_idle_chunks(state: &ServerState, store: &SettingsStore) {
    let config = ChunkResidencyConfig {
        idle_timeout: Duration::from_secs(
            store
                .effective_int(&declared::CHUNK_UNLOAD_AFTER_SECS, 600)
                .max(0) as u64,
        ),
        frequent_access_threshold: if store
            .effective_bool(&declared::CHUNK_KEEP_FREQUENTLY_USED, true)
        {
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
fn write_generation_if_dirty(state: &ServerState, store: &SettingsStore) {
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
            store
                .effective_int(&declared::AUTOSAVE_GENERATIONS, 5)
                .max(0) as u32,
            store
                .effective_int(&declared::AUTOSAVE_MAX_TOTAL_BYTES, 1024 * 1024 * 1024)
                .max(0) as u64,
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

/// オートセーブ世代から復元して開きます。
///
/// 復元先は仮フォルダで、通常の保存と同じ形に書き出してから開きます
/// （保存済み・未保存の区別なく同じ扱いにするため）。
pub fn handle_restore_autosave_generation(
    state: &Arc<ServerState>,
    client_id: ClientId,
    generation_id: &str,
) {
    let result = (|| -> anyhow::Result<(Project, PathBuf)> {
        let data_dir = state.dir.data_dir()?;
        let loaded = restore_autosave_generation(&data_dir, generation_id)?;
        let mut project = loaded.project;
        // 旧形式の世代には文字列 source が残っていることがあるため、
        // 書き出し直す前に AssetRef 値へ変換する。
        {
            let loader = state.common.plugin_loader.read_or_err()?;
            legacy::convert_legacy_media_sources(&mut project, &loader);
        }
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
