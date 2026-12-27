//! 欠落アセットの再発見検索リクエスト処理です。
//!
//! 検索はサーバーのファイルシステムに対して行います（リモート
//! クライアントからでも、フォルダ指定はサーバー側のパスです）。
//! size と hash が完全一致したものだけ自動で付け替え、それ以外は
//! 候補として要求元クライアントへ返し、ユーザーの確認を待ちます。

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering},
};

use esotereel_lib::{
    project::{
        Project,
        asset::{AssetAvailability, AssetEntry, AssetLocation},
        asset_search::{
            AssetSearchMatches, CandidateKind, FoundCandidate, SearchLimits,
            prefix_remap_candidate, search_missing_assets, verify_candidate,
        },
        asset_tree::{assets_dir, folder_of_tree_path, tree_rel_string, update_reference_target},
        ids::{AssetRef, ClientId},
    },
    responses::{AssetSearchOutcome, AssetSearchStatus, Response},
    util::result::{EsotereelError, FailedOperation, LockExt},
};

use crate::assets::broadcast_asset_updates;
use crate::{requests::send_failed, state::ServerState};

/// 検索の同時実行を防ぐガードです。drop 時に実行中フラグを戻します。
struct SearchRunningGuard(Arc<ServerState>);

impl SearchRunningGuard {
    /// すでに検索が実行中なら `None` を返します。
    fn acquire(state: &Arc<ServerState>) -> Option<Self> {
        // `then_some` だと失敗時にもガードが作られて drop されるので、
        // 必ず `then` を使う。
        (!state.asset_search_running.swap(true, Ordering::SeqCst)).then(|| Self(Arc::clone(state)))
    }
}

impl Drop for SearchRunningGuard {
    fn drop(&mut self) {
        self.0.asset_search_running.store(false, Ordering::SeqCst);
    }
}

/// 欠落アセットを検索し、完全一致は自動 relink、弱い候補は
/// 結果として返します。
pub fn handle_search_missing_assets(
    state: &Arc<ServerState>,
    client_id: ClientId,
    asset_id: Option<AssetRef>,
    folder: Option<&str>,
) {
    let Some(guard) = SearchRunningGuard::acquire(state) else {
        send_failed(
            state,
            client_id,
            FailedOperation::SearchMissingAssets,
            &anyhow::anyhow!(EsotereelError::InvalidInput(
                "an asset search is already running".to_string()
            )),
        );
        return;
    };
    let state = Arc::clone(state);
    let folder = folder.map(PathBuf::from);
    tokio::spawn(async move {
        let result = run_search(&state, asset_id, folder).await;
        // 応答を送る前に、次の検索を受け付けられるようにする。
        drop(guard);
        match result {
            Ok(outcomes) => {
                state
                    .network
                    .send(client_id, &Response::AssetSearchResult { outcomes });
            }
            Err(error) => send_failed(
                &state,
                client_id,
                FailedOperation::SearchMissingAssets,
                &error,
            ),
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
        (project.id(), missing_targets(project, asset_id)?)
    };
    if targets.is_empty() {
        return Ok(Vec::new());
    }

    let project_folder = state.project_folder.read_or_err()?.clone();
    let data_dir = state.dir.data_dir().ok();

    // 所有権をブロッキングタスクへ渡し、結果と一緒に返してもらう。
    let (targets, project_folder, data_dir, matches) = tokio::task::spawn_blocking(move || {
        let matches = search_with_managed_and_remap(
            &targets,
            project_folder.as_deref(),
            folder.as_deref(),
            data_dir.as_deref(),
            SearchLimits::default(),
        );
        (targets, project_folder, data_dir, matches)
    })
    .await?;

    let outcomes = {
        let mut project_guard = state.project.write_or_err()?;
        let project = project_guard
            .as_mut()
            .ok_or(EsotereelError::ProjectNotFound)?;
        if project.id() != project_id {
            anyhow::bail!(EsotereelError::StaleRequest(
                "project changed while searching".to_string()
            ));
        }
        apply_matches(
            project,
            project_folder.as_deref(),
            data_dir.as_deref(),
            &targets,
            &matches,
        )?
    };

    let relinked_any = outcomes
        .iter()
        .any(|outcome| matches!(outcome.status, AssetSearchStatus::Relinked { .. }));
    if relinked_any {
        state.project_dirty.store(true, Ordering::SeqCst);
        broadcast_asset_updates(state);
    }
    Ok(outcomes)
}

/// 検索対象を集めます。ID 指定があればその 1 件（欠落していなければ
/// エラー）、なければ欠落アセットすべてです。
fn missing_targets(
    project: &Project,
    asset_id: Option<AssetRef>,
) -> anyhow::Result<Vec<AssetEntry>> {
    let assets = project.assets();
    let Some(id) = asset_id else {
        return Ok(assets
            .iter()
            .filter(|entry| entry.is_missing())
            .cloned()
            .collect());
    };
    let entry = assets.get(id).ok_or(EsotereelError::AssetNotFound(id))?;
    if !entry.is_missing() {
        anyhow::bail!(EsotereelError::InvalidInput(format!(
            "asset {id} is not missing"
        )));
    }
    Ok(vec![entry.clone()])
}

/// 検索結果をプロジェクトに反映します。完全一致は付け替え、
/// それ以外は候補または未発見として返します。
fn apply_matches(
    project: &mut Project,
    project_folder: Option<&Path>,
    data_dir: Option<&Path>,
    targets: &[AssetEntry],
    matches: &[AssetSearchMatches],
) -> anyhow::Result<Vec<AssetSearchOutcome>> {
    let mut outcomes = Vec::with_capacity(targets.len());
    for (target, found) in targets.iter().zip(matches) {
        let exact = found.exact();
        let weak = found.weak();
        // 検索中に付け替えられたものは触らない。
        let still_missing = project
            .assets()
            .get(target.id)
            .is_some_and(|current| current.source == target.source && current.is_missing());

        let status = match exact.split_first() {
            Some((chosen, others)) if still_missing => {
                let chosen = chosen.to_path_buf();
                relink_asset(project, project_folder, data_dir, target, &chosen)?;
                log_rediscovered(target, &chosen, others.len());
                AssetSearchStatus::Relinked {
                    path: chosen.to_string_lossy().into_owned(),
                    also_found: others
                        .iter()
                        .map(|path| path.to_string_lossy().into_owned())
                        .collect(),
                }
            }
            // 完全一致でも検索中に状態が変わっていたら、自動では
            // 付け替えず候補として確認に回す。
            _ if !exact.is_empty() || !weak.is_empty() => AssetSearchStatus::Candidates {
                paths: exact
                    .iter()
                    .chain(weak.iter())
                    .map(|path| path.to_string_lossy().into_owned())
                    .collect(),
            },
            _ => AssetSearchStatus::NotFound,
        };
        outcomes.push(AssetSearchOutcome {
            asset_id: target.id,
            status,
        });
    }
    Ok(outcomes)
}

/// 1 件のアセットを `chosen` に付け替えます。
///
/// プロジェクトの assets/ 配下や Managed の期待パスで見つかった
/// ものは Managed、それ以外は External になります。
fn relink_asset(
    project: &mut Project,
    project_folder: Option<&Path>,
    data_dir: Option<&Path>,
    target: &AssetEntry,
    chosen: &Path,
) -> anyhow::Result<()> {
    let tree_path = project_folder.and_then(|folder| tree_rel_string(&assets_dir(folder), chosen));
    let was_managed = matches!(
        target.source,
        AssetAvailability::Available(AssetLocation::Managed { .. })
    );
    let in_managed_store =
        was_managed && data_dir.is_some_and(|dir| chosen.starts_with(dir.join("assets")));
    let is_managed = tree_path.is_some() || in_managed_store;

    let path = chosen.to_path_buf();
    let location = if is_managed {
        AssetLocation::Managed { path }
    } else {
        AssetLocation::External { path }
    };
    project.assets_mut().relink(target.id, location)?;

    if let Some(tree_path) = tree_path {
        let folder = folder_of_tree_path(&tree_path).to_string();
        project
            .assets_mut()
            .set_entry_placement(target.id, folder, Some(tree_path))?;
    } else if !is_managed {
        // 参照ファイルがあれば参照先も書き換える。
        if let (Some(folder), Some(entry)) =
            (project_folder, project.assets().get(target.id).cloned())
        {
            update_reference_target(folder, &entry, chosen, entry.fingerprint.as_ref())?;
        }
    }
    Ok(())
}

fn log_rediscovered(target: &AssetEntry, chosen: &Path, other_copies: usize) {
    log::info!(
        "asset {} ({}) rediscovered at {}",
        target.id,
        target.name,
        chosen.display()
    );
    if other_copies > 0 {
        log::info!(
            "asset {} also matched {} other identical cop{}",
            target.id,
            other_copies,
            if other_copies == 1 { "y" } else { "ies" }
        );
    }
}

/// ルート走査に、Managed 期待パスの直接確認と接頭辞リマップを
/// 組み合わせた検索です（ブロッキング実行前提）。
fn search_with_managed_and_remap(
    targets: &[AssetEntry],
    project_folder: Option<&Path>,
    folder: Option<&Path>,
    data_dir: Option<&Path>,
    limits: SearchLimits,
) -> Vec<AssetSearchMatches> {
    let roots = search_roots(targets, project_folder, folder);
    let mut matches = search_missing_assets(targets, &roots, limits);
    if let Some(data_dir) = data_dir {
        probe_managed_paths(targets, &mut matches, data_dir);
    }
    remap_by_prefix(targets, &mut matches);
    matches
}

/// 走査ルートを、重複を除きつつ順序を保って列挙します。
/// 順序は、各アセットの元の親フォルダ、プロジェクト、指定フォルダです。
fn search_roots(
    targets: &[AssetEntry],
    project_folder: Option<&Path>,
    folder: Option<&Path>,
) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    targets
        .iter()
        .filter_map(|target| target.path().parent())
        .chain(project_folder)
        .chain(folder)
        .filter(|root| seen.insert(*root))
        .map(Path::to_path_buf)
        .collect()
}

fn has_candidate(found: &AssetSearchMatches, path: &Path) -> bool {
    found
        .candidates
        .iter()
        .any(|candidate| candidate.path == path)
}

/// Managed の期待パスは走査範囲外でも直接確認します。
fn probe_managed_paths(
    targets: &[AssetEntry],
    matches: &mut [AssetSearchMatches],
    data_dir: &Path,
) {
    for (target, found) in targets.iter().zip(matches) {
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
        if expected == target.path() || has_candidate(found, &expected) {
            continue;
        }
        if let Some(kind) = verify_candidate(&expected, target) {
            // 期待パスは最優先の候補にする。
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

/// 完全一致で見つかったものから、残りの欠落アセットの候補を推測して
/// 検証します。新しい完全一致が出る限り繰り返します（フォルダごと
/// 移動の典型ケースを一括で拾う）。
fn remap_by_prefix(targets: &[AssetEntry], matches: &mut [AssetSearchMatches]) {
    loop {
        // (元のパス, 見つかったパス)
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
            for (previous, new) in &exact_finds {
                let Some(candidate) = prefix_remap_candidate(previous, new, target.path()) else {
                    continue;
                };
                if has_candidate(found, &candidate) {
                    continue;
                }
                let Some(kind) = verify_candidate(&candidate, target) else {
                    continue;
                };
                progressed |= kind == CandidateKind::Exact;
                found.candidates.push(FoundCandidate {
                    path: candidate,
                    kind,
                });
            }
        }
        if !progressed {
            break;
        }
    }
}
