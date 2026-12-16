//! プロジェクトフォルダの開閉・保存、オートセーブ復旧、kind 表の配信、
//! fingerprint の後埋めなど、プロジェクト単位のリクエスト処理です。
//!
//! フォルダモデル（設計決定）:
//! - 新規プロジェクトは `data_dir/temp/<プロジェクト ID>` の仮フォルダで
//!   開始し、名前付き保存で実フォルダへ移ります。
//! - 空でないフォルダへの保存は、リクエストの `overwrite` フラグが
//!   無ければ失敗します（黙って上書きしない）。
//! - 開くときはバージョン判定をクライアントへ返し、段階表示は GUI 側が
//!   行います。バックアップ指定時は開く前にフォルダを複製します。

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering},
};

use esotereel_lib::{
    plugin::settings::SettingsStore,
    plugin::{
        NamespacedID, PluginLoader,
        clip::component::ComponentCapability,
        property::{PropertyPath, value::FieldValue},
    },
    project::{
        Project,
        asset::{
            AssetAvailability, AssetEntry, AssetExistence, AssetLocation, check_asset_existence,
            hash_file_blake3,
        },
        autosave::{AutosaveGeneration, list_autosave_generations, restore_autosave_generation},
        chunk::ChunkBodyLoadHook,
        clip::get_property_path_from_map,
        ids::{AssetRef, ClientId, ClipId, TimelineId},
        save::{backup_project_folder, inspect_project, load_project, save_project},
    },
    responces::Response,
    util::result::{EsotereelError, LockExt, MutexExt},
};

use crate::{save::legacy::legacy_conversion_hook, state::ServerState};

pub mod asset_search;
pub mod autosave;
mod legacy;

/// 失敗をクライアントへ `Response::Failed` で返します。
pub fn send_failed(state: &ServerState, client_id: ClientId, context: &str, error: &anyhow::Error) {
    log::error!("{context} failed: {error:#}");
    state.network.send(
        client_id,
        &Response::Failed {
            error: EsotereelError::CommandFailed(format!("{context}: {error:#}")),
        },
    );
}

/// プロジェクトを差し替え、開始バンドル（`ProjectMeta` ＋ kind 表の
/// 全量配信）をクライアントへ送ります。
///
/// ロック保持中に送信しないよう、差し替えと履歴クリアを済ませてから
/// 送信します（lock-order.md）。
pub fn install_project(
    state: &ServerState,
    client_id: ClientId,
    project: Project,
    folder: Option<PathBuf>,
) -> anyhow::Result<()> {
    let mut project = project;
    // 遅延読み込みしたチャンクの旧形式 source は、読み込んだ時点で
    // その分だけ変換する（未読みチャンクは旧形式のまま残る）。
    let hook = legacy_conversion_hook(state.common.plugin_loader.clone(), &project);
    project.set_chunk_body_load_hook(Some(hook));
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
        .send(client_id, &Response::ProjectMeta { timelines });
    state.network.send(
        client_id,
        &Response::KindTableSync {
            entries: kind_entries,
        },
    );
    send_asset_table_sync(state, client_id)?;
    Ok(())
}

/// 現在の kind 表の全量をクライアントへ送り、配信済み長さを記録します。
pub fn send_kind_table_sync(state: &ServerState, client_id: ClientId) -> anyhow::Result<()> {
    let entries: Vec<String> = {
        let project_guard = state.project.read_or_err()?;
        let Some(project) = project_guard.as_ref() else {
            return Ok(());
        };
        project
            .kind_table()
            .entries()
            .iter()
            .map(|kind| kind.full().to_string())
            .collect()
    };
    *state.kind_sync_len.lock_or_err()? = entries.len();
    state
        .network
        .send(client_id, &Response::KindTableSync { entries });
    Ok(())
}

/// kind 表が伸びていたら、増分だけを全クライアントへ配信します。
///
/// 変更イベントのたびに呼ばれます。プロジェクトが差し替わって表が
/// 縮んでいたら、配信済み長さを戻すだけにします（全量配信は開始
/// バンドル側の役目）。
pub fn broadcast_kind_appends(state: &ServerState) {
    let entries: Vec<String> = {
        let Ok(project_guard) = state.project.read_or_err() else {
            return;
        };
        let Some(project) = project_guard.as_ref() else {
            return;
        };
        project
            .kind_table()
            .entries()
            .iter()
            .map(|kind| kind.full().to_string())
            .collect()
    };
    let Ok(mut synced) = state.kind_sync_len.lock_or_err() else {
        return;
    };
    if entries.len() > *synced {
        let start = *synced as u32;
        let appended = entries[*synced..].to_vec();
        *synced = entries.len();
        drop(synced);
        state.network.send_all(&Response::KindTableAppended {
            start,
            entries: appended,
        });
    } else if entries.len() < *synced {
        *synced = entries.len();
    }
}

/// 全タイムラインの全クリップがメディア source として参照している
/// アセットの集合を返します。
///
/// source はクリップ種別の能力宣言（`FrameProvider` の `media-source`
/// メンバー）から解決し、プロパティ ID をハードコードしません
/// （AGENTS.md 第9条）。`AssetRef` 型の値だけを参照として数え、未設定
/// （nil UUID）は対象外です。旧形式の文字列 source は、チャンクを
/// 読み込んだ時点の変換で型付き値になるため、ここでは扱いません。
/// 実体が未読みのチャンクのクリップは走査に含まれないため、正確な
/// 判定が要る呼び出し側は事前に `ensure_all_chunks_loaded` で
/// 読み込んでおくこと（表示用の近似は `asset_entries_with_in_use`）。
pub fn used_asset_refs(project: &Project, loader: &PluginLoader) -> HashSet<AssetRef> {
    let mut used = HashSet::new();
    let mut source_paths: HashMap<NamespacedID, Option<PropertyPath>> = HashMap::new();
    for (_, timeline) in project.iter_timelines() {
        for (_, clip) in timeline.iter_clips() {
            let source_path = source_paths
                .entry(clip.kind_id.clone())
                .or_insert_with(|| resolve_source_path(loader, &clip.kind_id));
            let Some(source_path) = source_path else {
                continue;
            };
            if let Some(FieldValue::AssetRef(asset_ref)) =
                get_property_path_from_map(&clip.properties, source_path)
            {
                if !asset_ref.is_nil() {
                    used.insert(*asset_ref);
                }
            }
        }
    }
    used
}

/// クリップ種別の能力宣言からメディア source へのパスを解決します。
fn resolve_source_path(loader: &PluginLoader, kind_id: &NamespacedID) -> Option<PropertyPath> {
    loader
        .resolve_component_definition(kind_id)
        .ok()
        .and_then(|definition| {
            definition.member_path(
                &ComponentCapability::FrameProvider,
                &ComponentCapability::MediaSource,
            )
        })
}

/// 旧形式（文字列）のメディア source を `AssetRef` 値へ変換します。
///
/// 形式 1.0.0 では source が文字列（UUID 文字列または生パス）で保存されて
/// いました。変換にはプラグイン定義からのパス解決が要るため、lib の
/// 読み込みではなく core で行います。対象は常駐しているクリップだけで、
/// 遅延読み込みで未読みのチャンクは読み込んだ時点でフック
/// （`legacy_conversion_hook`）が変換します。変換は冪等で、変換した
/// 件数を返します。個々の変換はログに残します。
pub fn convert_legacy_media_sources(project: &mut Project, loader: &PluginLoader) -> usize {
    let mut source_paths: HashMap<NamespacedID, Option<PropertyPath>> = HashMap::new();
    let mut targets: Vec<(TimelineId, ClipId, PropertyPath)> = Vec::new();
    for (timeline_id, timeline) in project.iter_timelines() {
        for (clip_id, clip) in timeline.iter_clips() {
            let source_path = source_paths
                .entry(clip.kind_id.clone())
                .or_insert_with(|| resolve_source_path(loader, &clip.kind_id));
            let Some(source_path) = source_path else {
                continue;
            };
            if matches!(
                get_property_path_from_map(&clip.properties, source_path),
                Some(FieldValue::String(_))
            ) {
                targets.push((*timeline_id, *clip_id, source_path.clone()));
            }
        }
    }

    let mut converted = 0;
    for (timeline_id, clip_id, source_path) in targets {
        // 変換ではレジストリへの登録で project を借用するため、タイムラインの
        // 借用と重ねないようプロパティを取り出してから書き戻す。
        let mut properties = {
            let Some(timeline) = project.timeline_mut(timeline_id) else {
                continue;
            };
            let Some(clip) = timeline.get_clip_mut(clip_id) else {
                continue;
            };
            std::mem::take(&mut clip.properties)
        };
        if crate::project::resolve_source_to_asset_ref(
            &mut project.assets_mut(),
            &mut properties,
            &source_path,
        ) {
            converted += 1;
            log::info!(
                "converted legacy string media source of clip {clip_id} to an asset reference"
            );
        }
        let Some(timeline) = project.timeline_mut(timeline_id) else {
            continue;
        };
        if let Some(clip) = timeline.get_clip_mut(clip_id) {
            clip.properties = properties;
        }
    }
    converted
}

/// アセット表を、エントリと使用中フラグの組で組み立てます。
///
/// 使用中フラグは近似です。未読みのチャンクがある間は、その中の
/// クリップが何を参照しているか分からないため、全アセットを
/// 「使用中」として扱います。チャンクが読み込まれるにつれて精緻化し、
/// 全チャンク読み込み済みになれば正確な値になります。アセット削除の
/// チェックは全チャンクを読み込んで正確に行うため、この近似で
/// 使用中アセットを消してしまうことはありません。
fn asset_entries_with_in_use(project: &Project, loader: &PluginLoader) -> Vec<(AssetEntry, bool)> {
    let used = used_asset_refs(project, loader);
    let has_unloaded = project.has_unloaded_chunks();
    project
        .assets()
        .iter()
        .map(|entry| (entry.clone(), has_unloaded || used.contains(&entry.id)))
        .collect()
}

/// 現在のアセット表を、エントリと使用中フラグの組で組み立てます。
fn current_asset_entries(state: &ServerState) -> Vec<(AssetEntry, bool)> {
    let Ok(project_guard) = state.project.read_or_err() else {
        return Vec::new();
    };
    let Some(project) = project_guard.as_ref() else {
        return Vec::new();
    };
    let Ok(loader) = state.common.plugin_loader.read_or_err() else {
        return Vec::new();
    };
    asset_entries_with_in_use(project, &loader)
}

/// アセット表の全量をクライアントへ送り、配信済みスナップショットを
/// 作り直します（プロジェクト開始バンドル用）。
///
/// `in_use` は近似です（`asset_entries_with_in_use` を参照）。
/// 全チャンクを読み込んで正確化はしません。
pub fn send_asset_table_sync(state: &ServerState, client_id: ClientId) -> anyhow::Result<()> {
    let entries: Vec<(AssetEntry, bool)> = {
        let project_guard = state.project.read_or_err()?;
        let project = project_guard
            .as_ref()
            .ok_or(EsotereelError::ProjectNotFound)?;
        let loader = state.common.plugin_loader.read_or_err()?;
        asset_entries_with_in_use(project, &loader)
    };
    *state.asset_sync_snapshot.lock_or_err()? = entries
        .iter()
        .map(|(entry, in_use)| (entry.id, (entry.clone(), *in_use)))
        .collect();
    let in_use: Vec<AssetRef> = entries
        .iter()
        .filter(|(_, in_use)| *in_use)
        .map(|(entry, _)| entry.id)
        .collect();
    let entries: Vec<AssetEntry> = entries.into_iter().map(|(entry, _)| entry).collect();
    state
        .network
        .send(client_id, &Response::AssetTableSync { entries, in_use });
    Ok(())
}

/// アセット表が配信済みスナップショットから変わっていたら、差分だけを
/// 全クライアントへ配信します。
///
/// 変更イベントのたびと、アセットを直接触るリクエストの成功後に
/// 呼ばれます。差分の検出はエントリと使用中フラグの組の比較なので、
/// 登録・名前変更・fingerprint の後埋めなど、どの経路の変更でも
/// 拾えます。
pub fn broadcast_asset_updates(state: &ServerState) {
    let entries = current_asset_entries(state);
    let Ok(mut snapshot) = state.asset_sync_snapshot.lock_or_err() else {
        return;
    };
    let mut upserts: Vec<AssetEntry> = Vec::new();
    let mut upsert_in_use: Vec<AssetRef> = Vec::new();
    let mut current_ids: HashSet<AssetRef> = HashSet::new();
    for (entry, in_use) in &entries {
        current_ids.insert(entry.id);
        match snapshot.get(&entry.id) {
            Some((previous_entry, previous_in_use))
                if previous_entry == entry && previous_in_use == in_use => {}
            _ => {
                upserts.push(entry.clone());
                if *in_use {
                    upsert_in_use.push(entry.id);
                }
            }
        }
    }
    let removed: Vec<AssetRef> = snapshot
        .keys()
        .filter(|id| !current_ids.contains(id))
        .copied()
        .collect();
    *snapshot = entries
        .into_iter()
        .map(|(entry, in_use)| (entry.id, (entry, in_use)))
        .collect();
    drop(snapshot);
    if !upserts.is_empty() || !removed.is_empty() {
        state.network.send_all(&Response::AssetTableUpdated {
            upserts,
            in_use: upsert_in_use,
            removed,
        });
    }
}

/// アセットの表示名を変更します。
pub fn handle_rename_asset(state: &ServerState, client_id: ClientId, asset_id: &str, name: &str) {
    let result = (|| -> anyhow::Result<()> {
        let id = parse_asset_id(asset_id)?;
        let mut project_guard = state.project.write_or_err()?;
        let project = project_guard
            .as_mut()
            .ok_or(EsotereelError::ProjectNotFound)?;
        project.assets_mut().rename(id, name.to_string())?;
        Ok(())
    })();
    match result {
        Ok(()) => {
            state.project_dirty.store(true, Ordering::SeqCst);
            broadcast_asset_updates(state);
        }
        Err(error) => send_failed(state, client_id, "rename asset", &error),
    }
}

/// アセットをレジストリから削除します。
///
/// クリップが参照しているアセットは黙って消さず、失敗として返します
/// （参照の判定は全チャンクを読み込んでから正確に行います）。
pub fn handle_remove_asset(state: &ServerState, client_id: ClientId, asset_id: &str) {
    let result = (|| -> anyhow::Result<()> {
        let id = parse_asset_id(asset_id)?;
        let mut project_guard = state.project.write_or_err()?;
        let project = project_guard
            .as_mut()
            .ok_or(EsotereelError::ProjectNotFound)?;
        project.ensure_all_chunks_loaded()?;
        let loader = state.common.plugin_loader.read_or_err()?;
        if used_asset_refs(project, &loader).contains(&id) {
            anyhow::bail!("asset {id} is still referenced by one or more clips");
        }
        drop(loader);
        project.assets_mut().remove(id)?;
        Ok(())
    })();
    match result {
        Ok(()) => {
            state.project_dirty.store(true, Ordering::SeqCst);
            broadcast_asset_updates(state);
        }
        Err(error) => send_failed(state, client_id, "remove asset", &error),
    }
}

/// アセットの参照先を別の外部ファイルへ付け替えます。
///
/// fingerprint はサイズを取り直して hash は未計算に戻り、登録時と
/// 同じ後埋め（`spawn_fingerprint_backfill`）で再計算されます。
pub fn handle_relink_asset(state: &Arc<ServerState>, client_id: ClientId, asset_id: &str, path: &str) {
    let result = (|| -> anyhow::Result<()> {
        let id = parse_asset_id(asset_id)?;
        let new_path = Path::new(path);
        if !new_path.is_file() {
            anyhow::bail!("asset source `{path}` is not an existing file");
        }
        let mut project_guard = state.project.write_or_err()?;
        let project = project_guard
            .as_mut()
            .ok_or(EsotereelError::ProjectNotFound)?;
        project.assets_mut().relink_external(id, new_path)?;
        Ok(())
    })();
    match result {
        Ok(()) => {
            state.project_dirty.store(true, Ordering::SeqCst);
            broadcast_asset_updates(state);
            spawn_fingerprint_backfill(state);
        }
        Err(error) => send_failed(state, client_id, "relink asset", &error),
    }
}

/// 外部アセットの実ファイルを管理ストレージへコピーし、所在を
/// Managed へ切り替えます。
///
/// クリップは `AssetRef` で参照するため付け替えは不要で、内容が
/// 同じなので fingerprint もそのまま有効です。既に Managed の
/// ものと Missing のものは黙って成功扱いにせず失敗として返します。
pub fn handle_convert_asset_to_managed(state: &ServerState, client_id: ClientId, asset_id: &str) {
    let result = (|| -> anyhow::Result<()> {
        let id = parse_asset_id(asset_id)?;
        let source_path = {
            let project_guard = state.project.read_or_err()?;
            let project = project_guard
                .as_ref()
                .ok_or(EsotereelError::ProjectNotFound)?;
            let assets = project.assets();
            let entry = assets.get(id).ok_or(EsotereelError::AssetNotFound(id))?;
            match &entry.source {
                AssetAvailability::Available(AssetLocation::External { path }) => path.clone(),
                AssetAvailability::Available(AssetLocation::Managed { .. }) => {
                    anyhow::bail!("asset {id} is already managed")
                }
                AssetAvailability::Missing { previous_path } => {
                    anyhow::bail!("asset {id} is missing (previous path: {previous_path:?})")
                }
            }
        };
        if !source_path.is_file() {
            anyhow::bail!(
                "asset source `{}` is not an existing file",
                source_path.display()
            );
        }
        let managed_path = {
            let uploads = state.uploads.lock_or_err()?;
            uploads.copy_to_managed_storage(id, &source_path)?
        };
        let mut project_guard = state.project.write_or_err()?;
        let project = project_guard
            .as_mut()
            .ok_or(EsotereelError::ProjectNotFound)?;
        let assets = project.assets();
        let entry = assets.get(id).ok_or(EsotereelError::AssetNotFound(id))?;
        match &entry.source {
            AssetAvailability::Available(AssetLocation::External { path })
                if *path == source_path => {}
            _ => anyhow::bail!("asset {id} changed while it was being converted"),
        }
        drop(assets);
        project
            .assets_mut()
            .relink(id, AssetLocation::Managed { path: managed_path })?;
        Ok(())
    })();
    match result {
        Ok(()) => {
            state.project_dirty.store(true, Ordering::SeqCst);
            broadcast_asset_updates(state);
        }
        Err(error) => send_failed(state, client_id, "convert asset to managed", &error),
    }
}

fn parse_asset_id(asset_id: &str) -> anyhow::Result<AssetRef> {
    asset_id
        .parse::<AssetRef>()
        .map_err(|error| anyhow::anyhow!("invalid asset id `{asset_id}`: {error}"))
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

/// 現在の階層設定を読みます（ユーザー設定＋プロジェクト設定）。
///
/// 読み込みに失敗したら警告を残して既定値で続けます（設定ファイルの
/// 不備でサーバー自体を止めないため。未知キーの無視と同じく、設定は
/// ベストエフォートで読む層です）。プラグインはサーバー側にないため、
/// レジストリは組み込みキーのみです。
pub fn load_settings_store(state: &ServerState) -> SettingsStore {
    let mut store = SettingsStore::new();
    if let Ok(path) = state.dir.client_settings_path() {
        if let Err(error) = store.load_user_layer(&path) {
            log::warn!("failed to load user settings, using defaults: {error:#}");
        }
    }
    let project_dir = state
        .project_folder
        .read_or_err()
        .ok()
        .and_then(|guard| guard.clone());
    if let Err(error) = store.sync_project_layer(project_dir.as_deref()) {
        log::warn!("failed to load project settings, using defaults: {error:#}");
    }
    store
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
        Err(error) => send_failed(state, client_id, "inspect project", &error.into()),
    }
}

/// プロジェクトフォルダを開きます。
pub fn handle_open_project(state: &Arc<ServerState>, client_id: ClientId, path: &str, backup: bool) {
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
        // 旧形式の文字列 source は、開くときに AssetRef 値へ変換する。
        let converted = {
            let loader = state.common.plugin_loader.read_or_err()?;
            convert_legacy_media_sources(&mut project, &loader)
        };
        if converted > 0 {
            log::info!("converted {converted} legacy media source(s) to asset references");
        }
        project.attach_folder_chunk_stores(&dir);
        anyhow::Ok((project, dir.clone(), version, status, converted))
    })();
    match result {
        Ok((project, dir, version, status, converted)) => {
            if let Err(error) = install_project(state, client_id, project, Some(dir.clone())) {
                send_failed(state, client_id, "open project", &error);
                return;
            }
            if converted > 0 {
                // 変換結果をオートセーブで永続化できるよう、変更ありにする。
                state.project_dirty.store(true, Ordering::SeqCst);
            }
            state.network.send(
                client_id,
                &Response::ProjectOpened {
                    path: dir.to_string_lossy().into_owned(),
                    version,
                    status,
                },
            );
            spawn_asset_existence_check(state);
            spawn_fingerprint_backfill(state);
        }
        Err(error) => send_failed(state, client_id, "open project", &error),
    }
}

/// 現在のプロジェクトフォルダへ保存します。
pub fn handle_save_project(state: &ServerState, client_id: ClientId, overwrite: bool) {
    let result = (|| -> anyhow::Result<PathBuf> {
        let folder = state
            .project_folder
            .read_or_err()?
            .clone()
            .ok_or_else(|| anyhow::anyhow!("project has no folder yet; use save-as"))?;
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
pub fn handle_save_project_as(state: &ServerState, client_id: ClientId, path: &str, overwrite: bool) {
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
        project.ensure_all_chunks_loaded()?;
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
        Err(error) => send_failed(state, client_id, "save project", &error),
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
        anyhow::bail!(
            "folder {} contains a different project ({existing_id}); refusing to overwrite without confirmation",
            folder.display()
        );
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
        anyhow::bail!(
            "folder {} is not empty; refusing to save without overwrite confirmation",
            target.display()
        );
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
        Err(error) => send_failed(state, client_id, "list autosave generations", &error),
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
            convert_legacy_media_sources(&mut project, &loader);
        }
        let folder = make_temp_project_folder(state, project.id())?;
        save_project(&project, &folder)?;
        project.attach_folder_chunk_stores(&folder);
        Ok((project, folder))
    })();
    match result {
        Ok((project, folder)) => {
            if let Err(error) = install_project(state, client_id, project, Some(folder)) {
                send_failed(state, client_id, "restore autosave generation", &error);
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
        Err(error) => send_failed(state, client_id, "restore autosave generation", &error),
    }
}

/// 全アセットの実ファイル存在をバックグラウンドで確認し、導出
/// Missing・サイズ不一致の状態を反映します。
///
/// Missing は導出状態で、プロジェクトを開いただけでは dirty にも
/// 永続化もされません（保存されるのは元のパスだけです）。ファイルが
/// 戻っていれば次回チェックで自動的に Available へ復帰します。
/// 例外は所在そのものの訂正で、Managed の期待パス
/// （`data_dir/assets/<ID>/<ファイル名>`）に実体があった場合と、
/// 永続化された Missing の以前のパスに実体が戻っていた場合は、
/// `source` を直して dirty にします。
pub fn spawn_asset_existence_check(state: &Arc<ServerState>) {
    let state = Arc::clone(state);
    tokio::spawn(async move {
        let (project_id, entries) = {
            let Ok(project_guard) = state.project.read_or_err() else {
                return;
            };
            let Some(project) = project_guard.as_ref() else {
                return;
            };
            (
                project.id(),
                project.assets().iter().cloned().collect::<Vec<_>>(),
            )
        };
        if entries.is_empty() {
            return;
        }
        let data_dir = state.dir.data_dir().ok();
        let checked = tokio::task::spawn_blocking(move || {
            entries
                .into_iter()
                .map(|entry| {
                    let existence = check_asset_existence(&entry);
                    // Managed の保存先は決定的なので、data_dir ごと
                    // 移動した場合は現在の data_dir で期待パスを
                    // 再計算して確認する。
                    let managed_correction = if existence == AssetExistence::Missing {
                        match &entry.source {
                            AssetAvailability::Available(AssetLocation::Managed { path }) => {
                                data_dir.as_ref().and_then(|dir| {
                                    let file_name = path.file_name()?;
                                    let expected = dir
                                        .join("assets")
                                        .join(entry.id.to_string())
                                        .join(file_name);
                                    (expected != *path && expected.is_file()).then_some(expected)
                                })
                            }
                            _ => None,
                        }
                    } else {
                        None
                    };
                    (entry, existence, managed_correction)
                })
                .collect::<Vec<_>>()
        })
        .await;
        let Ok(checked) = checked else {
            return;
        };

        let mut changed = false;
        let mut corrected = false;
        {
            let Ok(mut project_guard) = state.project.write_or_err() else {
                return;
            };
            let Some(project) = project_guard.as_mut() else {
                return;
            };
            if project.id() != project_id {
                // チェック中にプロジェクトが差し替わったら捨てる。
                return;
            }
            for (snapshot, existence, managed_correction) in checked {
                let Some(current_source) =
                    project.assets().get(snapshot.id).map(|entry| entry.source.clone())
                else {
                    continue;
                };
                if current_source != snapshot.source {
                    // チェック中に付け替えられたものは触らない。
                    continue;
                }
                if let Some(expected) = managed_correction {
                    log::info!(
                        "asset {} found at managed storage path {}",
                        snapshot.id,
                        expected.display()
                    );
                    if project
                        .assets_mut()
                        .relink(snapshot.id, AssetLocation::Managed { path: expected })
                        .is_ok()
                    {
                        changed = true;
                        corrected = true;
                    }
                    continue;
                }
                if matches!(snapshot.source, AssetAvailability::Missing { .. })
                    && existence != AssetExistence::Missing
                {
                    // 永続化された Missing の以前のパスに実体が戻って
                    // いたら、所在を復元する。Managed 配置配下なら
                    // Managed、それ以外は External とみなす。
                    let previous_path = snapshot.path().to_path_buf();
                    let managed_root = state
                        .dir
                        .data_dir()
                        .ok()
                        .map(|dir| dir.join("assets").join(snapshot.id.to_string()));
                    let location = match &managed_root {
                        Some(root) if previous_path.starts_with(root) => {
                            AssetLocation::Managed {
                                path: previous_path,
                            }
                        }
                        _ => AssetLocation::External {
                            path: previous_path,
                        },
                    };
                    log::info!("asset {} is available again at {}", snapshot.id, snapshot.path().display());
                    if project.assets_mut().relink(snapshot.id, location).is_ok() {
                        changed = true;
                        corrected = true;
                    }
                    continue;
                }
                let derived_missing = existence == AssetExistence::Missing;
                let size_mismatch =
                    matches!(existence, AssetExistence::SizeMismatch { .. });
                if project
                    .assets_mut()
                    .set_derived_state(snapshot.id, derived_missing, size_mismatch)
                {
                    changed = true;
                    if derived_missing {
                        log::warn!(
                            "asset {} ({}) is missing: {}",
                            snapshot.id,
                            snapshot.name,
                            snapshot.path().display()
                        );
                    } else if let AssetExistence::SizeMismatch { actual_size } = existence {
                        log::warn!(
                            "asset {} ({}) size changed: {} (fingerprint {} bytes, actual {} bytes)",
                            snapshot.id,
                            snapshot.name,
                            snapshot.path().display(),
                            snapshot
                                .fingerprint
                                .as_ref()
                                .map(|fingerprint| fingerprint.size)
                                .unwrap_or(0),
                            actual_size
                        );
                    }
                }
            }
        }
        if corrected {
            state.project_dirty.store(true, Ordering::SeqCst);
        }
        if changed {
            broadcast_asset_updates(&state);
        }
    });
}

/// パスに対応するアセットを導出 Missing にします。
///
/// ストリーム初期化が死んだパスで失敗したときに呼び、開く時の
/// 存在チェックをすり抜けた（セッション中に消えた）欠落を拾います。
pub fn mark_asset_missing_by_path(state: &ServerState, path: &Path) {
    let changed = {
        let Ok(mut project_guard) = state.project.write_or_err() else {
            return;
        };
        let Some(project) = project_guard.as_mut() else {
            return;
        };
        let Some(id) = project.assets().resolve_by_path(path) else {
            return;
        };
        let changed = project.assets_mut().set_derived_state(id, true, false);
        if changed {
            log::warn!("asset {id} is missing: {}", path.display());
        }
        changed
    };
    if changed {
        broadcast_asset_updates(state);
    }
}

/// fingerprint の hash が未計算のアセットを、低並行（最大2件）で
/// バックグラウンド後埋めします。
///
/// 対象はプロジェクトを開いた時点と External 登録のたびに呼びます。
/// 再生・エクスポート中の後回しは、判定できる状態信号が現状の core に
/// 無いため行いません（信号ができたらここで間引きます）。
pub fn spawn_fingerprint_backfill(state: &Arc<ServerState>) {
    let state = Arc::clone(state);
    tokio::spawn(async move {
        let targets: Vec<(AssetRef, PathBuf)> = {
            let Ok(project_guard) = state.project.read_or_err() else {
                return;
            };
            let Some(project) = project_guard.as_ref() else {
                return;
            };
            project
                .assets()
                .iter()
                .filter(|entry| {
                    entry
                        .fingerprint
                        .as_ref()
                        .is_some_and(|fp| fp.hash.is_none())
                })
                .filter_map(|entry| {
                    project
                        .assets()
                        .resolve(entry.id)
                        .ok()
                        .map(|path| (entry.id, path.to_path_buf()))
                })
                .collect()
        };
        if targets.is_empty() {
            return;
        }
        log::info!(
            "fingerprint backfill: {} asset(s) missing hashes",
            targets.len()
        );
        let semaphore = Arc::new(tokio::sync::Semaphore::new(2));
        let mut handles = Vec::new();
        for (asset_id, path) in targets {
            let Ok(permit) = semaphore.clone().acquire_owned().await else {
                return;
            };
            let state = Arc::clone(&state);
            handles.push(tokio::spawn(async move {
                let _permit = permit;
                let hashed = tokio::task::spawn_blocking(move || hash_file_blake3(&path)).await;
                let Ok(Ok(hash)) = hashed else {
                    return;
                };
                if let Ok(mut project_guard) = state.project.write_or_err() {
                    if let Some(project) = project_guard.as_mut() {
                        // 既に埋まっていたら上書きしない。
                        let missing = project
                            .assets()
                            .get(asset_id)
                            .and_then(|entry| entry.fingerprint.as_ref())
                            .is_some_and(|fp| fp.hash.is_none());
                        if missing {
                            if let Err(error) =
                                project.assets_mut().set_fingerprint_hash(asset_id, hash)
                            {
                                log::warn!("fingerprint backfill failed for {asset_id}: {error:#}");
                            }
                        }
                    }
                }
            }));
        }
        for handle in handles {
            let _ = handle.await;
        }
    });
}

#[cfg(test)]
#[path = "../../tests/unit/project_files_tests.rs"]
mod tests;
