//! アセットまわりの処理です。
//!
//! アップロード受付（`UploadManager`）に加え、アセット表の同期配信、
//! アセット操作リクエスト（名前変更・削除・付け替え・Managed 化）、
//! 実ファイル存在チェックと fingerprint の後埋めをここに置きます。
//! 欠落アセットの再発見検索は `asset_search` 側です。

use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering},
};

use esotereel_lib::{
    decode::growing::UploadProgress,
    dirs::Directories,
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
        clip::get_property_path_from_map,
        ids::{AssetRef, ClientId},
    },
    responces::Response,
    util::result::{EsotereelError, LockExt, MutexExt},
};

use crate::{requests::send_failed, state::ServerState};

/// 進行中のアップロード1件分の転送状態。
struct UploadSession {
    file_name: String,
    path: PathBuf,
    total_size: u64,
    /// アップロードを開始したクライアント。切断時の後片付けに使う。
    client_id: ClientId,
    /// 到着済み接頭辞と完了/中断を読み側と共有する進捗。
    progress: Arc<UploadProgress>,
    /// 受信しながら回す BLAKE3 ハッシュ。先頭から連続して届いた
    /// 接頭辞だけを対象にし、接頭辞が途切れた場合は `None` になり
    /// 完了時にファイルを読み直して計算します。
    hasher: Option<blake3::Hasher>,
    /// ハッシュ済みの先頭からの連続バイト数。
    hashed_len: u64,
}

impl Drop for UploadSession {
    /// 完了せずに破棄されたセッションは中断として扱い、
    /// 部分ファイルを読んでいる側をエラーで目覚めさせます。
    fn drop(&mut self) {
        self.progress.abort();
    }
}

/// クライアントからのアップロードを受け付ける処理器。
///
/// アセットの台帳は持たない。受け取ったファイルの置き場所と転送の進捗だけを
/// 管理し、完了したファイルは呼び出し側がプロジェクトの `AssetRegistry`
/// （`Project::register_managed_asset`）へ登録する。参照登録についても同様で、
/// 実体は `Project::register_external_asset` が台帳に載せる。
pub struct UploadManager {
    root_dir: PathBuf,
    sessions: HashMap<AssetRef, UploadSession>,
}

impl UploadManager {
    pub fn new(dirs_def: &Directories) -> Self {
        let root_dir = dirs_def
            .data_dir()
            .unwrap_or_else(|_| std::env::temp_dir().join("esotereel-assets"))
            .join("assets");

        Self {
            root_dir,
            sessions: HashMap::new(),
        }
    }

    /// アップロードを開始し、保存先の空ファイルを用意する。
    ///
    /// 保存先はアセット ID ごとのディレクトリ配下に固定する。ファイル名は
    /// そのまま使うため、パス区切りを含む名前は受け付けない。
    pub fn begin(
        &mut self,
        asset_id: AssetRef,
        file_name: &str,
        total_size: u64,
        client_id: ClientId,
    ) -> anyhow::Result<()> {
        let file_name = validate_file_name(file_name)?;
        let dir = self.root_dir.join(asset_id.to_string());
        fs::create_dir_all(&dir)?;
        let path = dir.join(&file_name);
        if path.exists() {
            fs::remove_file(&path)?;
        }
        fs::File::create(&path)?;

        self.sessions.insert(
            asset_id,
            UploadSession {
                file_name,
                path,
                total_size,
                client_id,
                progress: Arc::new(UploadProgress::new(total_size)),
                hasher: Some(blake3::Hasher::new()),
                hashed_len: 0,
            },
        );
        Ok(())
    }

    /// 外部ファイルを管理ストレージへコピーし、保存先パスを返します。
    ///
    /// 保存先はアップロードと同じ配置（アセット ID ごとのディレクトリ
    /// 配下にファイル名のまま）です。同名ファイルが既にあれば、
    /// アップロード開始時と同じく置き換えます。コピー元が保存先
    /// そのものだった場合はコピーしません。
    pub fn copy_to_managed_storage(
        &self,
        asset_id: AssetRef,
        source: &Path,
    ) -> anyhow::Result<PathBuf> {
        let file_name = source
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| anyhow::anyhow!("asset source `{}` has no file name", source.display()))?;
        let file_name = validate_file_name(file_name)?;
        let dir = self.root_dir.join(asset_id.to_string());
        fs::create_dir_all(&dir)?;
        let path = dir.join(&file_name);
        let already_in_place = path.exists()
            && fs::canonicalize(&path).ok() == fs::canonicalize(source).ok();
        if !already_in_place {
            fs::copy(source, &path)?;
        }
        Ok(path)
    }

    /// 指定クライアントの未完了セッションをすべて破棄します。
    ///
    /// セッションの破棄で読み側は中断として目覚め、部分ファイルも消します。
    /// クライアント切断時に呼び、セッションとファイルが残留しないようにします。
    pub fn abort_client_sessions(&mut self, client_id: ClientId) {
        let aborted: Vec<UploadSession> = self
            .sessions
            .extract_if(|_, session| session.client_id == client_id)
            .map(|(_, session)| session)
            .collect();
        for session in &aborted {
            if let Err(error) = fs::remove_file(&session.path) {
                log::warn!(
                    "Failed to remove partial upload {}: {error}",
                    session.path.display()
                );
            }
        }
    }

    /// 指定パスへアップロード中のセッションの進捗を返します。
    ///
    /// ストリーム初期化時に、対象ファイルがアップロード中かどうかを
    /// 判定するために使います。該当セッションが無ければ `None` です。
    pub fn progress_for_path(&self, path: &Path) -> Option<Arc<UploadProgress>> {
        self.sessions
            .values()
            .find(|session| session.path == path)
            .map(|session| Arc::clone(&session.progress))
    }

    /// アップロードの一部を、指定オフセットへ書き込む。
    pub fn write_chunk(
        &mut self,
        asset_id: AssetRef,
        offset: u64,
        data: &[u8],
    ) -> anyhow::Result<()> {
        let session = self
            .sessions
            .get_mut(&asset_id)
            .ok_or_else(|| anyhow::anyhow!("asset `{asset_id}` has no active upload"))?;

        let end = offset
            .checked_add(data.len() as u64)
            .ok_or_else(|| anyhow::anyhow!("upload offset overflow for asset `{asset_id}`"))?;
        if end > session.total_size {
            anyhow::bail!(
                "chunk for asset `{asset_id}` exceeds the declared total size ({} > {})",
                end,
                session.total_size
            );
        }

        let mut file = fs::OpenOptions::new().write(true).open(&session.path)?;
        if offset > 0 {
            file.seek(SeekFrom::Start(offset))?;
        }
        file.write_all(data)?;
        session.progress.record_range(offset, data.len() as u64);

        // 受信しながら BLAKE3 を回す。対象は先頭から連続した接頭辞だけ。
        // 順不同で後ろが先に届いた分はハッシュせず、完了時の読み直しに任せる。
        // ハッシュ済み範囲への書き込み（再送で内容が変わりうる）は
        // incremental な計算を無効化し、完了時の読み直しへ落とす。
        let mut invalidate = false;
        if let Some(hasher) = session.hasher.as_mut() {
            if offset == session.hashed_len {
                hasher.update(data);
                session.hashed_len += data.len() as u64;
            } else if offset < session.hashed_len {
                invalidate = true;
            }
        }
        if invalidate {
            session.hasher = None;
        }
        Ok(())
    }

    /// アップロードの完了を検証し、登録用に（ファイル名, 保存先パス, BLAKE3 ハッシュ）を返す。
    ///
    /// ハッシュは受信しながら計算したものを使い、順不同の受信で接頭辞が
    /// 途切れた場合だけ完了時にファイルを読み直して計算します
    /// （順序通りの受信では追加 I/O は発生しません）。
    ///
    /// 宣言された総サイズと受信量・実ファイルサイズが一致しない場合はエラーにし、
    /// セッションは残す（不足分のチャンクを送って再試行できる）。
    pub fn complete(
        &mut self,
        asset_id: AssetRef,
    ) -> anyhow::Result<(String, PathBuf, blake3::Hash)> {
        let session = self
            .sessions
            .get(&asset_id)
            .ok_or_else(|| anyhow::anyhow!("asset `{asset_id}` has no active upload"))?;

        // 受信済み範囲の末尾ではなく、先頭から連続して届いた長さで判定する。
        // 末尾だけ届いた場合、ファイル長は total_size と一致しても
        // 途中がゼロ埋めのまま完了扱いになってしまう。
        let received = session.progress.prefix_len();
        if received != session.total_size {
            anyhow::bail!(
                "upload for asset `{asset_id}` is incomplete: {} of {} bytes received",
                received,
                session.total_size
            );
        }
        let actual_size = fs::metadata(&session.path)?.len();
        if actual_size != session.total_size {
            anyhow::bail!(
                "upload for asset `{asset_id}` is incomplete: file holds {} of {} bytes",
                actual_size,
                session.total_size
            );
        }

        session.progress.finish();

        let hash = match &session.hasher {
            Some(hasher) if session.hashed_len == session.total_size => hasher.finalize(),
            _ => hash_file_blake3(&session.path)?,
        };

        let session = self
            .sessions
            .remove(&asset_id)
            .ok_or_else(|| anyhow::anyhow!("asset `{asset_id}` has no active upload"))?;
        Ok((session.file_name.clone(), session.path.clone(), hash))
    }
}

/// ファイル名として受け付けられるのは、パス区切りや親ディレクトリ参照を
/// 含まない単一の名前だけとする。
fn validate_file_name(file_name: &str) -> anyhow::Result<String> {
    let name = Path::new(file_name)
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| anyhow::anyhow!("invalid file name `{file_name}`"))?;
    if name != file_name {
        anyhow::bail!("invalid file name `{file_name}`");
    }
    Ok(name.to_string())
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
pub(crate) fn resolve_source_path(loader: &PluginLoader, kind_id: &NamespacedID) -> Option<PropertyPath> {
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

/// アセット表を、エントリと使用中フラグの組で組み立てます。
///
/// 使用中フラグは近似です。未読みのチャンクがある間は、その中の
/// クリップが何を参照しているか分からないため、全アセットを
/// 「使用中」として扱います。チャンクが読み込まれるにつれて精緻化し、
/// 全チャンク読み込み済みになれば正確な値になります。アセット削除の
/// チェックは全チャンクを読み込んで正確に行うため、この近似で
/// 使用中アセットを消してしまうことはありません。
pub(crate) fn asset_entries_with_in_use(project: &Project, loader: &PluginLoader) -> Vec<(AssetEntry, bool)> {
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
pub fn handle_rename_asset(state: &ServerState, client_id: ClientId, id: AssetRef, name: &str) {
    let result = (|| -> anyhow::Result<()> {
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
pub fn handle_remove_asset(state: &ServerState, client_id: ClientId, id: AssetRef) {
    let result = (|| -> anyhow::Result<()> {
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
pub fn handle_relink_asset(state: &Arc<ServerState>, client_id: ClientId, id: AssetRef, path: &str) {
    let result = (|| -> anyhow::Result<()> {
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
pub fn handle_convert_asset_to_managed(state: &ServerState, client_id: ClientId, id: AssetRef) {
    let result = (|| -> anyhow::Result<()> {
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
#[path = "../tests/unit/assets_tests.rs"]
mod tests;
