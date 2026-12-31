//! プロジェクトフォルダ開閉・保存、差し替え（開始バンドル配信）
//! 新規は `data_dir/temp/<プロジェクト ID>` 仮フォルダ、名前付き保存で実フォルダへ移動
//! 空でないフォルダへの保存は `overwrite` なしなら失敗（黙って上書きしないため）
//! 開くときバージョン判定をクライアントへ返却、段階表示は GUI 側。バックアップ指定時は開く前に複製

use std::{
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering},
};

use esotereel_lib::{
    project::{
        Project,
        ids::ClientId,
        save::{backup_project_folder, inspect_project, load_project, save_project},
    },
    responses::{ProjectMeta, Response},
    util::result::{EsotereelError, FailedOperation, LockExt, MutexExt},
};

use crate::{
    assets::{
        broadcast_asset_tree_notices, materialize_and_scan, send_asset_table_sync,
        spawn_asset_existence_check, spawn_fingerprint_backfill,
    },
    requests::send_failed,
    state::ServerState,
};

/// プロジェクト差し替え、開始バンドル（`ProjectState`＋kind 表全量）送信
/// ロック保持中送信を避けるため差し替え・履歴クリア後に送信（lock-order.md）
pub fn install_project(
    state: &ServerState,
    client_id: ClientId,
    project: Project,
    folder: Option<PathBuf>,
) -> anyhow::Result<()> {
    let mut project = project;
    // 開くとき（新規・復元含む）に assets/ を実体化＋スキャンし、
    // ファイルマネージャー側の整理を取り込む。実行中の監視はしない。
    let tree_report = folder
        .as_ref()
        .map(|folder| materialize_and_scan(folder, &mut project));
    let project_id = project.id().to_string();
    let settings = project.settings();
    let timelines = project.timelines_meta();
    let kind_entries: Vec<String> = project
        .kind_table()
        .entries()
        .iter()
        .map(|kind| kind.full().to_string())
        .collect();
    {
        let mut project_guard = state.project.write_or_err()?;
        state.histories.lock_or_err()?.clear();
        *project_guard = Some(project);
        let mut folder_guard = state.project_folder.write_or_err()?;
        *folder_guard = folder;
    }
    *state.kind_sync_len.lock_or_err()? = kind_entries.len();

    for timeline in &timelines {
        state
            .network
            .update_client_view(client_id, timeline.id, i64::MIN..i64::MAX);
    }
    state
        .network
        .send(
            client_id,
            &Response::ProjectState(Some(ProjectMeta {
                project_id,
                settings,
                timelines,
            })),
        );
    state.network.send(
        client_id,
        &Response::KindTableSync {
            entries: kind_entries,
        },
    );
    send_asset_table_sync(state, client_id)?;
    if let Some(report) = tree_report {
        if report.changed {
            state.project_dirty.store(true, Ordering::SeqCst);
        }
        broadcast_asset_tree_notices(state, &report.notices);
    }
    Ok(())
}

/// 新規・復元プロジェクト用の仮フォルダ（`data_dir/temp/<ID>`）を作ります。
pub fn make_temp_project_folder(
    state: &ServerState,
    project_id: uuid::Uuid,
) -> anyhow::Result<PathBuf> {
    let dir = state
        .dir
        .data_dir()?
        .join("temp")
        .join(project_id.to_string());
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// 仮フォルダかどうか（`data_dir/temp/` 配下か）を返します。
fn is_temp_folder(state: &ServerState, folder: &Path) -> bool {
    let Ok(temp_root) = state.dir.data_dir().map(|dir| dir.join("temp")) else {
        return false;
    };
    folder.starts_with(&temp_root)
}

/// プロジェクトフォルダを開かずにバージョンだけ確認します。
pub fn handle_inspect_project(state: &ServerState, client_id: ClientId, path: &str) {
    let dir = PathBuf::from(path);
    match inspect_project(&dir) {
        Ok((version, status, project_id)) => {
            state.network.send(
                client_id,
                &Response::ProjectInspected {
                    path: path.to_string(),
                    version,
                    status,
                    project_id: project_id.to_string(),
                },
            );
        }
        Err(error) => send_failed(
            state,
            client_id,
            FailedOperation::InspectProject,
            &error.into(),
        ),
    }
}

/// プロジェクトフォルダを開きます。
pub fn handle_open_project(
    state: &Arc<ServerState>,
    client_id: ClientId,
    path: &str,
    backup: bool,
) {
    let dir = PathBuf::from(path);
    let result = (|| {
        if backup {
            let backup_dir = backup_project_folder(&dir)?;
            log::info!("project backup created at {}", backup_dir.display());
        }
        let loaded = load_project(&dir)?;
        let version = loaded.version;
        let status = loaded.status;
        let mut project = loaded.project;
        project.attach_folder_chunk_stores(&dir);
        anyhow::Ok((project, dir.clone(), version, status))
    })();
    match result {
        Ok((project, dir, version, status)) => {
            if let Err(error) = install_project(state, client_id, project, Some(dir.clone())) {
                send_failed(state, client_id, FailedOperation::OpenProject, &error);
                return;
            }
            // 「希望」は現在のセッション設定と違う場合だけ知らせる。
            // 採用はホスト確認後、SetDefaultLevel で行う
            let desired_default_level = {
                let wish = state
                    .project
                    .read_or_err()
                    .ok()
                    .and_then(|guard| guard.as_ref().and_then(|p| p.desired_default_level()));
                let current = state
                    .session_config
                    .read_or_err()
                    .map(|config| config.default_level)
                    .unwrap_or(esotereel_lib::permissions::PermissionLevel::Visitor);
                wish.filter(|wish| *wish != current)
            };
            state.network.send(
                client_id,
                &Response::ProjectOpened {
                    path: dir.to_string_lossy().into_owned(),
                    version,
                    status,
                    desired_default_level,
                },
            );
            spawn_asset_existence_check(state);
            spawn_fingerprint_backfill(state);
        }
        Err(error) => send_failed(state, client_id, FailedOperation::OpenProject, &error),
    }
}

/// 現在のプロジェクトフォルダへ保存します。
pub fn handle_save_project(state: &ServerState, client_id: ClientId, overwrite: bool) {
    let result = (|| -> anyhow::Result<PathBuf> {
        let folder = state
            .project_folder
            .read_or_err()?
            .clone()
            .ok_or_else(|| anyhow::anyhow!(EsotereelError::ProjectFolderNotSet))?;
        let mut project_guard = state.project.write_or_err()?;
        let project = project_guard
            .as_mut()
            .ok_or(EsotereelError::ProjectNotFound)?;
        guard_foreign_project(&folder, project.id(), overwrite)?;
        save_project(project, &folder)?;
        Ok(folder)
    })();
    finish_save(state, client_id, result);
}

/// 指定フォルダへ名前を付けて保存し、そのフォルダへ移ります。
pub fn handle_save_project_as(
    state: &ServerState,
    client_id: ClientId,
    path: &str,
    overwrite: bool,
) {
    let target = PathBuf::from(path);
    let result = (|| -> anyhow::Result<PathBuf> {
        let mut project_guard = state.project.write_or_err()?;
        let project = project_guard
            .as_mut()
            .ok_or(EsotereelError::ProjectNotFound)?;
        let current = state.project_folder.read_or_err()?.clone();
        if current.as_deref() == Some(target.as_path()) {
            save_project(project, &target)?;
            return Ok(target);
        }
        prepare_save_target(&target, project.id(), overwrite)?;
        // 未読みチャンクは実体化せず、現在のフォルダからファイル複製で
        // 引き継ぐ（save 側がストア経由で行う）。
        // assets/ ツリーも一緒に移す。実体・参照ファイルが付いて
        // こないと、保存先で素材が欠落してしまう。
        let mut notices = Vec::new();
        if let Some(current_folder) = &current {
            notices.extend(esotereel_lib::project::asset_tree::copy_asset_tree(
                current_folder,
                &target,
            )?);
        }
        let report = materialize_and_scan(&target, project);
        notices.extend(report.notices);
        // 参照ファイルの相対パスは保存先基準で書き直す。
        let external_entries: Vec<_> = project
            .assets()
            .iter()
            .filter(|entry| {
                matches!(
                    entry.source,
                    esotereel_lib::project::asset::AssetAvailability::Available(
                        esotereel_lib::project::asset::AssetLocation::External { .. }
                    )
                )
            })
            .cloned()
            .collect();
        for entry in external_entries {
            esotereel_lib::project::asset_tree::update_reference_target(
                &target,
                &entry,
                entry.path(),
                entry.fingerprint.as_ref(),
            )?;
        }
        for notice in &notices {
            log::info!("asset tree: {notice}");
        }
        save_project(project, &target)?;
        project.attach_folder_chunk_stores(&target);
        let old_folder = {
            let mut folder_guard = state.project_folder.write_or_err()?;
            folder_guard.replace(target.clone())
        };
        // 仮フォルダから実フォルダへ移ったら、仮フォルダは片付けます。
        if let Some(old) = old_folder {
            if is_temp_folder(state, &old) && old != target {
                if let Err(error) = std::fs::remove_dir_all(&old) {
                    log::warn!(
                        "failed to remove temp project folder {}: {error}",
                        old.display()
                    );
                }
            }
        }
        Ok(target)
    })();
    finish_save(state, client_id, result);
}

fn finish_save(state: &ServerState, client_id: ClientId, result: anyhow::Result<PathBuf>) {
    match result {
        Ok(folder) => {
            state.project_dirty.store(false, Ordering::SeqCst);
            state.network.send(
                client_id,
                &Response::ProjectSaved {
                    path: folder.to_string_lossy().into_owned(),
                },
            );
        }
        Err(error) => send_failed(state, client_id, FailedOperation::SaveProject, &error),
    }
}

/// フォルダに別のプロジェクトの `project.json` がある場合、
/// `overwrite` が無ければ保存を拒否します。
fn guard_foreign_project(
    folder: &Path,
    project_id: uuid::Uuid,
    overwrite: bool,
) -> anyhow::Result<()> {
    if overwrite || !folder.join("project.json").exists() {
        return Ok(());
    }
    let (_, _, existing_id) = inspect_project(folder)?;
    if existing_id != project_id {
        anyhow::bail!(EsotereelError::InvalidInput(format!(
            "folder {} contains a different project ({existing_id}); refusing to overwrite without confirmation",
            folder.display()
        )));
    }
    Ok(())
}

/// 名前付き保存先を整えます。空でないフォルダは `overwrite` が無ければ
/// 拒否し、別プロジェクトのフォルダを上書きする場合は中身を消してから
/// 保存します（古いプロジェクトの残骸を混ぜないため）。
fn prepare_save_target(
    target: &Path,
    project_id: uuid::Uuid,
    overwrite: bool,
) -> anyhow::Result<()> {
    if !target.exists() {
        return Ok(());
    }
    let has_entries = std::fs::read_dir(target)?.next().is_some();
    if !has_entries {
        return Ok(());
    }
    if !overwrite {
        anyhow::bail!(EsotereelError::InvalidInput(format!(
            "folder {} is not empty; refusing to save without overwrite confirmation",
            target.display()
        )));
    }
    if target.join("project.json").exists() {
        let (_, _, existing_id) = inspect_project(target)?;
        if existing_id == project_id {
            // 自分のプロジェクトの再保存は、保存側の掃除に任せる。
            return Ok(());
        }
    }
    std::fs::remove_dir_all(target)?;
    std::fs::create_dir_all(target)?;
    Ok(())
}
