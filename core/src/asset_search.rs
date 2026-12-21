//! 欠落アセットの再発見検索リクエスト処理です。
//!
//! 検索はサーバーのファイルシステムに対して行います（リモート
//! クライアントからでも、フォルダ指定はサーバー側のパスです）。
//! size と hash が完全一致したものだけ自動で付け替え、それ以外は
//! 候補として要求元クライアントへ返し、ユーザーの確認を待ちます。

use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{Arc, atomic::Ordering},
};

use esotereel_lib::{
    project::{
        asset::{AssetAvailability, AssetEntry, AssetLocation},
        asset_search::{
            AssetSearchMatches, CandidateKind, FoundCandidate, SearchLimits,
            prefix_remap_candidate, search_missing_assets, verify_candidate,
        },
        asset_tree::{assets_dir, folder_of_tree_path, tree_rel_string, update_reference_target},
        ids::{AssetRef, ClientId},
    },
    responces::{AssetSearchOutcome, AssetSearchStatus, Response},
    util::result::{EsotereelError, FailedOperation, LockExt},
};

use crate::assets::broadcast_asset_updates;
use crate::{requests::send_failed, state::ServerState};

/// 欠落アセットを検索し、完全一致は自動 relink、弱い候補は
/// 結果として返します。
pub fn handle_search_missing_assets(
    state: &Arc<ServerState>,
    client_id: ClientId,
    asset_id: Option<AssetRef>,
    folder: Option<&str>,
) {
    if state.asset_search_running.swap(true, Ordering::SeqCst) {
        send_failed(
            state,
            client_id,
            FailedOperation::SearchMissingAssets,
            &anyhow::anyhow!(EsotereelError::InvalidInput("an asset search is already running".to_string())),
        );
        return;
    }
    let state = Arc::clone(state);
    let folder = folder.map(PathBuf::from);
    tokio::spawn(async move {
        let result = run_search(&state, asset_id, folder).await;
        state.asset_search_running.store(false, Ordering::SeqCst);
        match result {
            Ok(outcomes) => {
                state
                    .network
                    .send(client_id, &Response::AssetSearchResult { outcomes });
            }
            Err(error) => send_failed(&state, client_id, FailedOperation::SearchMissingAssets, &error),
        }
    });
}

async fn run_search(
    state: &Arc<ServerState>,
    asset_id: Option<AssetRef>,
    folder: Option<PathBuf>,
) -> anyhow::Result<Vec<AssetSearchOutcome>> {
    let (project_id, targets) = {
        let project_guard = state.project.read_or_err()?;
        let project = project_guard
            .as_ref()
            .ok_or(EsotereelError::ProjectNotFound)?;
        let assets = project.assets();
        let targets: Vec<AssetEntry> = match asset_id {
            Some(id) => {
                let entry = assets.get(id).ok_or(EsotereelError::AssetNotFound(id))?;
                if !entry.is_missing() {
                    anyhow::bail!(EsotereelError::InvalidInput(format!("asset {id} is not missing")));
                }
                vec![entry.clone()]
            }
            None => assets
                .iter()
                .filter(|entry| entry.is_missing())
                .cloned()
                .collect(),
        };
        (project.id(), targets)
    };
    if targets.is_empty() {
        return Ok(Vec::new());
    }

    let project_folder = state.project_folder.read_or_err()?.clone();
    let data_dir = state.dir.data_dir().ok();
    let limits = SearchLimits::default();
    let search_targets = targets.clone();
    let search_data_dir = data_dir.clone();
    let search_project_folder = project_folder.clone();
    let matches = tokio::task::spawn_blocking(move || {
        search_with_managed_and_remap(
            &search_targets,
            search_project_folder.as_deref(),
            folder.as_deref(),
            search_data_dir.as_deref(),
            limits,
        )
    })
    .await?;

    // 完全一致を適用する。検索中に付け替えられたものは触らない。
    let mut outcomes = Vec::new();
    let mut relinked_any = false;
    {
        let mut project_guard = state.project.write_or_err()?;
        let project = project_guard
            .as_mut()
            .ok_or(EsotereelError::ProjectNotFound)?;
        if project.id() != project_id {
            anyhow::bail!(EsotereelError::StaleRequest("project changed while searching".to_string()));
        }
        for (target, found) in targets.iter().zip(matches.iter()) {
            let exact = found.exact();
            let weak = found.weak();
            let still_missing = project
                .assets()
                .get(target.id)
                .is_some_and(|current| current.source == target.source && current.is_missing());
            if !exact.is_empty() && still_missing {
                let chosen = exact[0].to_path_buf();
                // プロジェクトの assets/ 配下や Managed の期待パスで
                // 見つかったものは Managed、それ以外は External。
                let in_tree = project_folder
                    .as_ref()
                    .and_then(|folder| tree_rel_string(&assets_dir(folder), &chosen));
                let location = match &target.source {
                    _ if in_tree.is_some() => AssetLocation::Managed {
                        path: chosen.clone(),
                    },
                    AssetAvailability::Available(AssetLocation::Managed { .. })
                        if data_dir
                            .as_ref()
                            .is_some_and(|dir| chosen.starts_with(dir.join("assets"))) =>
                    {
                        AssetLocation::Managed {
                            path: chosen.clone(),
                        }
                    }
                    _ => AssetLocation::External {
                        path: chosen.clone(),
                    },
                };
                let is_external = matches!(location, AssetLocation::External { .. });
                project.assets_mut().relink(target.id, location)?;
                if let Some(tree_path) = in_tree {
                    let folder = folder_of_tree_path(&tree_path).to_string();
                    project
                        .assets_mut()
                        .set_entry_placement(target.id, folder, Some(tree_path))?;
                } else if is_external {
                    // 参照ファイルがあれば参照先も書き換える。
                    if let (Some(folder), Some(entry)) = (
                        project_folder.as_ref(),
                        project.assets().get(target.id).cloned(),
                    ) {
                        update_reference_target(
                            folder,
                            &entry,
                            &chosen,
                            entry.fingerprint.as_ref(),
                        )?;
                    }
                }
                relinked_any = true;
                log::info!(
                    "asset {} ({}) rediscovered at {}",
                    target.id,
                    target.name,
                    chosen.display()
                );
                if exact.len() > 1 {
                    log::info!(
                        "asset {} also matched {} other identical cop{}",
                        target.id,
                        exact.len() - 1,
                        if exact.len() == 2 { "y" } else { "ies" }
                    );
                }
                outcomes.push(AssetSearchOutcome {
                    asset_id: target.id,
                    status: AssetSearchStatus::Relinked {
                        path: chosen.to_string_lossy().into_owned(),
                        also_found: exact[1..]
                            .iter()
                            .map(|path| path.to_string_lossy().into_owned())
                            .collect(),
                    },
                });
            } else if !exact.is_empty() || !weak.is_empty() {
                // 完全一致でも検索中に状態が変わっていたら、自動では
                // 付け替えず候補として確認に回す。
                let paths = exact
                    .iter()
                    .chain(weak.iter())
                    .map(|path| path.to_string_lossy().into_owned())
                    .collect();
                outcomes.push(AssetSearchOutcome {
                    asset_id: target.id,
                    status: AssetSearchStatus::Candidates { paths },
                });
            } else {
                outcomes.push(AssetSearchOutcome {
                    asset_id: target.id,
                    status: AssetSearchStatus::NotFound,
                });
            }
        }
    }
    if relinked_any {
        state.project_dirty.store(true, Ordering::SeqCst);
        broadcast_asset_updates(state);
    }
    Ok(outcomes)
}

/// ルート走査に、Managed 期待パスの直接確認と接頭辞リマップを
/// 組み合わせた検索です（ブロッキング実行前提）。
fn search_with_managed_and_remap(
    targets: &[AssetEntry],
    project_folder: Option<&std::path::Path>,
    folder: Option<&std::path::Path>,
    data_dir: Option<&std::path::Path>,
    limits: SearchLimits,
) -> Vec<AssetSearchMatches> {
    let mut roots: Vec<PathBuf> = Vec::new();
    let mut seen_roots: HashSet<PathBuf> = HashSet::new();
    let mut push_root = |root: PathBuf, roots: &mut Vec<PathBuf>| {
        if seen_roots.insert(root.clone()) {
            roots.push(root);
        }
    };
    for target in targets {
        if let Some(parent) = target.path().parent() {
            push_root(parent.to_path_buf(), &mut roots);
        }
    }
    if let Some(project_folder) = project_folder {
        push_root(project_folder.to_path_buf(), &mut roots);
    }
    if let Some(folder) = folder {
        push_root(folder.to_path_buf(), &mut roots);
    }

    let mut matches = search_missing_assets(targets, &roots, limits);

    // Managed の期待パスは走査範囲外でも直接確認する。
    if let Some(data_dir) = data_dir {
        for (target, found) in targets.iter().zip(matches.iter_mut()) {
            if !matches!(
                target.source,
                AssetAvailability::Available(AssetLocation::Managed { .. })
            ) {
                continue;
            }
            let Some(file_name) = target.path().file_name() else {
                continue;
            };
            let expected = data_dir
                .join("assets")
                .join(target.id.to_string())
                .join(file_name);
            if expected == target.path()
                || found
                    .candidates
                    .iter()
                    .any(|candidate| candidate.path == expected)
            {
                continue;
            }
            if let Some(kind) = verify_candidate(&expected, target) {
                found.candidates.insert(
                    0,
                    FoundCandidate {
                        path: expected,
                        kind,
                    },
                );
            }
        }
    }

    // 接頭辞リマップ: 完全一致で見つかったものから、残りの欠落
    // アセットの候補を推測して検証する。新しい完全一致が出る限り
    // 繰り返す（フォルダごと移動の典型ケースを一括で拾う）。
    loop {
        let exact_finds: Vec<(PathBuf, PathBuf)> = targets
            .iter()
            .zip(matches.iter())
            .filter_map(|(target, found)| {
                found
                    .exact()
                    .first()
                    .map(|path| (target.path().to_path_buf(), path.to_path_buf()))
            })
            .collect();
        let mut progressed = false;
        for (target, found) in targets.iter().zip(matches.iter_mut()) {
            if !found.exact().is_empty() {
                continue;
            }
            for (found_previous, found_new) in &exact_finds {
                let Some(candidate) =
                    prefix_remap_candidate(found_previous, found_new, target.path())
                else {
                    continue;
                };
                if found
                    .candidates
                    .iter()
                    .any(|existing| existing.path == candidate)
                {
                    continue;
                }
                if let Some(kind) = verify_candidate(&candidate, target) {
                    if kind == CandidateKind::Exact {
                        progressed = true;
                    }
                    found.candidates.push(FoundCandidate {
                        path: candidate,
                        kind,
                    });
                }
            }
        }
        if !progressed {
            break;
        }
    }

    matches
}
