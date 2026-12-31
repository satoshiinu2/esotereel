//! アセット処理: アップロード受付（`UploadManager`）、アセット表同期配信、
//! 操作リクエスト（名前変更・削除・付け替え・Managed 化）、実ファイル存在チェック、fingerprint 後埋め
//! 再発見検索は `asset_search`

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
    project::{
        Project,
        asset::{
            AssetAvailability, AssetEntry, AssetExistence, AssetLocation, AssetPosition,
            DEFAULT_ASSET_FOLDER, validate_asset_folder,
        },
        asset_tree::{
            AssetTreeReport, assets_dir, create_asset_folder, create_reference_file,
            delete_asset_folder, delete_tree_file, ensure_asset_tree, materialize_asset_tree,
            move_asset_folder, move_asset_in_tree, rename_asset_folder, scan_asset_tree,
            tree_rel_string, unique_file_name, update_reference_target,
        },
        ids::{AssetRef, ClientId},
    },
    responses::Response,
    util::{
        hash::hash_file_blake3,
        result::{EsotereelError, FailedOperation, LockExt, MutexExt},
    },
};

use crate::{requests::send_failed, state::ServerState};

/// 進行中のアップロード1件分の転送状態。
struct UploadSession {
    file_name: String,
    path: PathBuf,
    /// 実体を置くアセットフォルダ（`assets/` からの相対パス）。
    folder: String,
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

/// アップロード受付。アセット台帳は持たず、置き場所と転送進捗のみ管理
/// 完了ファイルの登録は呼び出し側（`Project::register_managed_asset`）、参照登録は
/// `Project::register_external_asset` が台帳へ
pub struct UploadManager {
    /// プロジェクトフォルダが無い場合の退避先です。
    root_dir: PathBuf,
    sessions: HashMap<AssetRef, UploadSession>,
    /// 接続単位クォータ（累計バイト）。宣言サイズで課金する。
    quota_bytes: u64,
    /// 接続ごとの課金済み累計。接続単位で、切断・再接続でリセット。
    /// 認証が無い現状では集計先が無いため、この形を明示する
    charged: HashMap<ClientId, u64>,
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
            quota_bytes: crate::permissions::DEFAULT_UPLOAD_QUOTA_BYTES,
            charged: HashMap::new(),
        }
    }

    /// クォータ設定。セッション設定の適用時に呼ぶ。
    pub fn set_quota_bytes(&mut self, quota_bytes: u64) {
        self.quota_bytes = quota_bytes;
    }

    /// アップロード開始、保存先に空ファイル用意
    /// 保存先はプロジェクト `assets/<folder>/`（実ファイルとして可視）、プロジェクトフォルダなしの場合のみ
    /// `data_dir/assets/<AssetRef>/` へ退避
    /// ファイル名はそのまま使用、パス区切り入りは拒否。同名は番号付けで衝突回避
    pub fn begin_in(
        &mut self,
        asset_id: AssetRef,
        file_name: &str,
        total_size: u64,
        client_id: ClientId,
        dest: Option<(PathBuf, String)>,
    ) -> anyhow::Result<()> {
        if self.sessions.contains_key(&asset_id) {
            anyhow::bail!(EsotereelError::InvalidInput(format!(
                "asset `{asset_id}` already has an active upload"
            )));
        }
        // クォータ検査。宣言サイズで課金するので、巨大宣言だけで弾ける
        let charged = self.charged.get(&client_id).copied().unwrap_or(0);
        if charged.saturating_add(total_size) > self.quota_bytes {
            anyhow::bail!(EsotereelError::UploadViolation(format!(
                "upload quota exceeded for client {client_id}: {charged} + {total_size} > {}",
                self.quota_bytes
            )));
        }
        let file_name = validate_file_name(file_name)?;
        let (path, file_name, folder) = match dest {
            Some((dir, folder)) => {
                let folder = validate_asset_folder(&folder)?;
                let folder = if folder.is_empty() {
                    DEFAULT_ASSET_FOLDER.to_string()
                } else {
                    folder
                };
                fs::create_dir_all(&dir)?;
                let file_name = unique_file_name(&dir, &file_name);
                (dir.join(&file_name), file_name, folder)
            }
            None => {
                let dir = self.root_dir.join(asset_id.to_string());
                fs::create_dir_all(&dir)?;
                let path = dir.join(&file_name);
                if path.exists() {
                    fs::remove_file(&path)?;
                }
                (path, file_name, DEFAULT_ASSET_FOLDER.to_string())
            }
        };
        fs::File::create(&path)?;
        *self.charged.entry(client_id).or_insert(0) += total_size;

        self.sessions.insert(
            asset_id,
            UploadSession {
                file_name,
                path,
                folder,
                total_size,
                client_id,
                progress: Arc::new(UploadProgress::new(total_size)),
                hasher: Some(blake3::Hasher::new()),
                hashed_len: 0,
            },
        );
        Ok(())
    }

    /// プロジェクトフォルダが無い場合の従来配置で開始します。
    pub fn begin(
        &mut self,
        asset_id: AssetRef,
        file_name: &str,
        total_size: u64,
        client_id: ClientId,
    ) -> anyhow::Result<()> {
        self.begin_in(asset_id, file_name, total_size, client_id, None)
    }

    /// 外部ファイルを管理ストレージへコピー、保存先パス返却
    /// 保存先は `dest_dir`（プロジェクト `assets/<folder>/`）配下、無ければ従来 data_dir 配置。
    /// 同名は番号付け、コピー元＝保存先ならコピーなし
    pub fn copy_to_managed_storage(
        &self,
        asset_id: AssetRef,
        source: &Path,
        dest_dir: Option<&Path>,
    ) -> anyhow::Result<PathBuf> {
        let file_name = source
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| {
                anyhow::anyhow!(EsotereelError::InvalidInput(format!(
                    "asset source `{}` has no file name",
                    source.display()
                )))
            })?;
        let file_name = validate_file_name(file_name)?;
        let dir = match dest_dir {
            Some(dir) => dir.to_path_buf(),
            None => self.root_dir.join(asset_id.to_string()),
        };
        fs::create_dir_all(&dir)?;
        let file_name = if dest_dir.is_some() {
            unique_file_name(&dir, &file_name)
        } else {
            file_name
        };
        let path = dir.join(&file_name);
        let already_in_place =
            path.exists() && fs::canonicalize(&path).ok() == fs::canonicalize(source).ok();
        if !already_in_place {
            fs::copy(source, &path)?;
        }
        Ok(path)
    }

    /// 指定クライアントの未完了セッション全破棄（切断時、残留防止）
    /// 破棄で読み側は中断として目覚め、部分ファイルも削除
    pub fn abort_client_sessions(&mut self, client_id: ClientId) {
        self.charged.remove(&client_id);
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

    /// 指定パスへアップロード中セッションの進捗返却（ストリーム初期化時の判定用）
    /// 該当なしは `None`
    pub fn progress_for_path(&self, path: &Path) -> Option<Arc<UploadProgress>> {
        self.sessions
            .values()
            .find(|session| session.path == path)
            .map(|session| Arc::clone(&session.progress))
    }

    /// アップロードの一部を書き込む。所有者だけ、offset は受信済み
    /// 接頭辞の続きだけ（連鎖検査）。違反は `UploadViolation` で、
    /// ディスパッチャが切断する。
    pub fn write_chunk(
        &mut self,
        asset_id: AssetRef,
        client_id: ClientId,
        offset: u64,
        data: &[u8],
    ) -> anyhow::Result<()> {
        let session = self.sessions.get_mut(&asset_id).ok_or_else(|| {
            anyhow::anyhow!(EsotereelError::InvalidInput(format!(
                "asset `{asset_id}` has no active upload"
            )))
        })?;
        if session.client_id != client_id {
            anyhow::bail!(EsotereelError::UploadViolation(format!(
                "client {client_id} does not own the upload for asset `{asset_id}`"
            )));
        }
        // offset 連鎖検査。飛び・再送・逆行は全部違反
        let expected = session.progress.prefix_len();
        if offset != expected {
            anyhow::bail!(EsotereelError::UploadViolation(format!(
                "upload offset chain broken for asset `{asset_id}`: got {offset}, expected {expected}"
            )));
        }

        let end = offset.checked_add(data.len() as u64).ok_or_else(|| {
            anyhow::anyhow!(EsotereelError::UploadViolation(format!(
                "upload offset overflow for asset `{asset_id}`"
            )))
        })?;

        if end > session.total_size {
            anyhow::bail!(EsotereelError::UploadViolation(format!(
                "chunk for asset `{asset_id}` exceeds the declared total size ({} > {})",
                end, session.total_size
            )));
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

    /// アップロード完了検証、（ファイル名, 保存先パス, BLAKE3 ハッシュ, フォルダ）返却
    /// ハッシュは受信中計算分、順不同で接頭辞が途切れた場合のみ完了時に読み直し（順序通りなら追加 I/O なし）
    /// 総サイズと受信量・実ファイルサイズ不一致はエラー、セッション保持（不足チャンク再送で再試行可能）
    pub fn complete(
        &mut self,
        asset_id: AssetRef,
        client_id: ClientId,
    ) -> anyhow::Result<(String, PathBuf, blake3::Hash, String)> {
        let session = self.sessions.get(&asset_id).ok_or_else(|| {
            anyhow::anyhow!(EsotereelError::InvalidInput(format!(
                "asset `{asset_id}` has no active upload"
            )))
        })?;
        if session.client_id != client_id {
            anyhow::bail!(EsotereelError::UploadViolation(format!(
                "client {client_id} does not own the upload for asset `{asset_id}`"
            )));
        }

        // 受信済み範囲の末尾ではなく、先頭から連続して届いた長さで判定する。
        // 末尾だけ届いた場合、ファイル長は total_size と一致しても
        // 途中がゼロ埋めのまま完了扱いになってしまう。
        let received = session.progress.prefix_len();
        if received != session.total_size {
            anyhow::bail!(EsotereelError::InvalidInput(format!(
                "upload for asset `{asset_id}` is incomplete: {} of {} bytes received",
                received, session.total_size
            )));
        }

        let actual_size = fs::metadata(&session.path)?.len();
        if actual_size != session.total_size {
            anyhow::bail!(EsotereelError::InvalidInput(format!(
                "upload for asset `{asset_id}` is incomplete: file holds {} of {} bytes",
                actual_size, session.total_size
            )));
        }

        session.progress.finish();

        let hash = match &session.hasher {
            Some(hasher) if session.hashed_len == session.total_size => hasher.finalize(),
            _ => hash_file_blake3(&session.path)?,
        };

        let session = self.sessions.remove(&asset_id).ok_or_else(|| {
            anyhow::anyhow!(EsotereelError::InvalidInput(format!(
                "asset `{asset_id}` has no active upload"
            )))
        })?;

        Ok((
            session.file_name.clone(),
            session.path.clone(),
            hash,
            session.folder.clone(),
        ))
    }
}

/// ファイル名として受け付けられるのは、パス区切りや親ディレクトリ参照を
/// 含まない単一の名前だけとする。
fn validate_file_name(file_name: &str) -> anyhow::Result<String> {
    let name = Path::new(file_name)
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| {
            anyhow::anyhow!(EsotereelError::InvalidPath(format!(
                "invalid file name `{file_name}`"
            )))
        })?;

    if name != file_name {
        anyhow::bail!(EsotereelError::InvalidPath(format!(
            "invalid file name `{file_name}`"
        )));
    }

    Ok(name.to_string())
}

/// 現在のアセット表を、エントリと使用中フラグの組で組み立てます。
fn current_asset_entries(state: &ServerState) -> Vec<(AssetEntry, bool)> {
    let Ok(project_guard) = state.project.read_or_err() else {
        return Vec::new();
    };
    let Some(project) = project_guard.as_ref() else {
        return Vec::new();
    };
    project.asset_entries_with_in_use()
}

fn current_asset_folders(state: &ServerState) -> Vec<String> {
    let Ok(project_guard) = state.project.read_or_err() else {
        return Vec::new();
    };
    let Some(project) = project_guard.as_ref() else {
        return Vec::new();
    };
    project.assets().folders().to_vec()
}

/// 現在のプロジェクトフォルダを返します。
pub fn current_project_folder(state: &ServerState) -> Option<PathBuf> {
    state.project_folder.read_or_err().ok()?.clone()
}

/// スキャン・移行の通知を全クライアントへ配り、ログにも残します。
pub fn broadcast_asset_tree_notices(state: &ServerState, notices: &[String]) {
    if notices.is_empty() {
        return;
    }
    for notice in notices {
        log::info!("asset tree: {notice}");
    }
    state.network.send_all(&Response::AssetTreeNotices {
        notices: notices.to_vec(),
    });
}

/// プロジェクトを開いたときの実体化＋スキャンです。旧形式の
/// エントリを `assets/` へ移し、ファイルマネージャー側の変更を
/// 取り込みます。通知と変更有無を返します。
pub fn materialize_and_scan(project_dir: &Path, project: &mut Project) -> AssetTreeReport {
    let mut notices = Vec::new();
    let mut changed = false;
    {
        let mut registry = project.assets_mut();
        match materialize_asset_tree(project_dir, &mut registry) {
            Ok(report) => {
                notices.extend(report.notices);
                changed |= report.changed;
            }
            Err(error) => notices.push(format!("could not prepare the assets folder: {error:#}")),
        }
        match scan_asset_tree(project_dir, &mut registry) {
            Ok(report) => {
                notices.extend(report.notices);
                changed |= report.changed;
            }
            Err(error) => notices.push(format!("could not scan the assets folder: {error:#}")),
        }
    }
    AssetTreeReport { notices, changed }
}

/// アセット表全量をクライアントへ送信、配信済みスナップショット再作成（開始バンドル用）
/// `in_use` は近似（`Project::asset_entries_with_in_use` 参照）、全チャンク読み込みでの正確化なし
pub fn send_asset_table_sync(state: &ServerState, client_id: ClientId) -> anyhow::Result<()> {
    let (entries, folders): (Vec<(AssetEntry, bool)>, Vec<String>) = {
        let project_guard = state.project.read_or_err()?;
        let project = project_guard
            .as_ref()
            .ok_or(EsotereelError::ProjectNotFound)?;
        (
            project.asset_entries_with_in_use(),
            project.assets().folders().to_vec(),
        )
    };

    *state.asset_sync_snapshot.lock_or_err()? = (
        entries
            .iter()
            .map(|(entry, in_use)| (entry.id, (entry.clone(), *in_use)))
            .collect(),
        folders.clone(),
    );

    let in_use: Vec<AssetRef> = entries
        .iter()
        .filter(|(_, in_use)| *in_use)
        .map(|(entry, _)| entry.id)
        .collect();

    let entries: Vec<AssetEntry> = entries.into_iter().map(|(entry, _)| entry).collect();

    state.network.send(
        client_id,
        &Response::AssetTableSync {
            entries,
            in_use,
            folders,
        },
    );
    Ok(())
}

/// アセット表が配信済みスナップショットから変化していれば差分のみ全クライアントへ配信
/// 変更イベント時＋アセット直接操作リクエスト成功後に呼ばれる。エントリと使用中フラグの組比較のため、登録・名前変更・
/// fingerprint 後埋め等どの経路の変更も検出可能
pub fn broadcast_asset_updates(state: &ServerState) {
    let entries = current_asset_entries(state);
    let folders = current_asset_folders(state);

    let Ok(mut snapshot_guard) = state.asset_sync_snapshot.lock_or_err() else {
        return;
    };

    let mut upserts: Vec<AssetEntry> = Vec::new();
    let mut upsert_in_use: Vec<AssetRef> = Vec::new();
    let mut current_ids: HashSet<AssetRef> = HashSet::new();

    let (snapshot, snapshot_folders) = &mut *snapshot_guard;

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

    let folders_changed = *snapshot_folders != folders;

    *snapshot = entries
        .into_iter()
        .map(|(entry, in_use)| (entry.id, (entry, in_use)))
        .collect();

    *snapshot_folders = folders.clone();

    drop(snapshot_guard);

    if !upserts.is_empty() || !removed.is_empty() || folders_changed {
        state.network.send_all(&Response::AssetTableUpdated {
            upserts,
            in_use: upsert_in_use,
            removed,
            folders,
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
        Err(error) => send_failed(state, client_id, FailedOperation::RenameAsset, &error),
    }
}

/// アセットをレジストリから削除
/// クリップ参照中は黙って消さず失敗返却（参照判定は全チャンク読み込みで正確に）
pub fn handle_remove_asset(state: &ServerState, client_id: ClientId, id: AssetRef) {
    let result = (|| -> anyhow::Result<()> {
        let mut project_guard = state.project.write_or_err()?;
        let project = project_guard
            .as_mut()
            .ok_or(EsotereelError::ProjectNotFound)?;

        project.ensure_all_chunks_loaded()?;

        if project.used_asset_refs().contains(&id) {
            anyhow::bail!(EsotereelError::InvalidInput(format!(
                "asset {id} is still referenced by one or more clips"
            )));
        }

        let entry = project.assets_mut().remove(id)?;

        // 実配置（実体または参照ファイル）を残すと再スキャンで
        // 復活してしまうため、ツリー側のファイルも消します。外部
        // 素材の参照先そのものは消しません。
        if let Some(folder) = current_project_folder(state) {
            delete_tree_file(&folder, &entry)?;
        }
        Ok(())
    })();

    match result {
        Ok(()) => {
            state.project_dirty.store(true, Ordering::SeqCst);
            broadcast_asset_updates(state);
        }
        Err(error) => send_failed(state, client_id, FailedOperation::RemoveAsset, &error),
    }
}

/// アセット参照先を別外部ファイルへ付け替え
/// fingerprint はサイズ再取得、hash は未計算へ戻し `spawn_fingerprint_backfill` で再計算
pub fn handle_relink_asset(
    state: &Arc<ServerState>,
    client_id: ClientId,
    id: AssetRef,
    path: &str,
) {
    let result = (|| -> anyhow::Result<()> {
        let new_path = Path::new(path);
        if !new_path.is_file() {
            anyhow::bail!(EsotereelError::AssetSourceNotFound(path.to_string()));
        }

        let mut project_guard = state.project.write_or_err()?;
        let project = project_guard
            .as_mut()
            .ok_or(EsotereelError::ProjectNotFound)?;

        project.assets_mut().relink_external(id, new_path)?;

        // 参照ファイルがあれば参照先も書き換え、開き直しても
        // 付け替えが残るようにします。実体ファイルだった場合は
        // ツリーに残るため、再スキャンで別アセットとして取り込まれます。
        if let Some(folder) = current_project_folder(state) {
            let entry = project
                .assets()
                .get(id)
                .cloned()
                .ok_or(EsotereelError::AssetNotFound(id))?;
            update_reference_target(&folder, &entry, new_path, entry.fingerprint.as_ref())?;
        }
        Ok(())
    })();

    match result {
        Ok(()) => {
            state.project_dirty.store(true, Ordering::SeqCst);
            broadcast_asset_updates(state);
            // 付け替え先の1ファイルだけを後埋めすれば十分（全走査は不要）。
            spawn_fingerprint_backfill_for(state, id);
        }
        Err(error) => send_failed(state, client_id, FailedOperation::RelinkAsset, &error),
    }
}

/// 外部アセット実ファイルを管理ストレージへコピー、所在を Managed へ切替
/// クリップは `AssetRef` 参照のため付け替え不要、内容同一で fingerprint も有効
/// 既に Managed／Missing は黙って成功扱いにせず失敗返却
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
                    anyhow::bail!(EsotereelError::InvalidInput(format!(
                        "asset {id} is already managed"
                    )))
                }
                AssetAvailability::Missing { previous_path } => {
                    anyhow::bail!(EsotereelError::InvalidInput(format!(
                        "asset {id} is missing (previous path: {previous_path:?})"
                    )))
                }
            }
        };

        if !source_path.is_file() {
            anyhow::bail!(EsotereelError::InvalidInput(format!(
                "asset source `{}` is not an existing file",
                source_path.display()
            )));
        }

        let project_folder = current_project_folder(state);

        let entry_folder = {
            let project_guard = state.project.read_or_err()?;
            let project = project_guard
                .as_ref()
                .ok_or(EsotereelError::ProjectNotFound)?;
            project
                .assets()
                .get(id)
                .map(|entry| entry.folder.clone())
                .ok_or(EsotereelError::AssetNotFound(id))?
        };

        let dest_dir = project_folder.as_ref().map(|folder| {
            let root = assets_dir(folder);
            if entry_folder.is_empty() {
                root
            } else {
                root.join(&entry_folder)
            }
        });

        let managed_path = {
            let uploads = state.uploads.lock_or_err()?;
            uploads.copy_to_managed_storage(id, &source_path, dest_dir.as_deref())?
        };

        let mut project_guard = state.project.write_or_err()?;

        let project = project_guard
            .as_mut()
            .ok_or(EsotereelError::ProjectNotFound)?;

        let old_entry = {
            let assets = project.assets();
            let entry = assets.get(id).ok_or(EsotereelError::AssetNotFound(id))?;

            match &entry.source {
                AssetAvailability::Available(AssetLocation::External { path })
                    if *path == source_path => {}
                _ => anyhow::bail!(EsotereelError::StaleRequest(format!(
                    "asset {id} changed while it was being converted"
                ))),
            }
            entry.clone()
        };

        project.assets_mut().relink(
            id,
            AssetLocation::Managed {
                path: managed_path.clone(),
            },
        )?;

        if let Some(folder) = &project_folder {
            // 参照ファイルは実体に置き換わったので消し、実配置を
            // 実体ファイルへ付け替えます。
            delete_tree_file(folder, &old_entry)?;
            if let Some(tree_path) = tree_rel_string(&assets_dir(folder), &managed_path) {
                project.assets_mut().set_entry_placement(
                    id,
                    entry_folder.clone(),
                    Some(tree_path),
                )?;
            }
        }

        Ok(())
    })();

    match result {
        Ok(()) => {
            state.project_dirty.store(true, Ordering::SeqCst);
            broadcast_asset_updates(state);
        }
        Err(error) => send_failed(
            state,
            client_id,
            FailedOperation::ConvertAssetToManaged,
            &error,
        ),
    }
}

/// アセットフォルダを実ディレクトリとして作ります。
pub fn handle_create_asset_folder(state: &ServerState, client_id: ClientId, folder: &str) {
    let result = (|| -> anyhow::Result<()> {
        let project_folder = current_project_folder(state)
            .ok_or_else(|| anyhow::anyhow!(EsotereelError::ProjectFolderNotSet))?;

        let mut project_guard = state.project.write_or_err()?;
        let project = project_guard
            .as_mut()
            .ok_or(EsotereelError::ProjectNotFound)?;

        create_asset_folder(&project_folder, &mut project.assets_mut(), folder)
    })();

    match result {
        Ok(()) => {
            state.project_dirty.store(true, Ordering::SeqCst);
            broadcast_asset_updates(state);
        }
        Err(error) => send_failed(state, client_id, FailedOperation::CreateAssetFolder, &error),
    }
}

/// アセットの実ファイル／参照ファイルを別フォルダへ移動します。
pub fn handle_move_asset(state: &ServerState, client_id: ClientId, id: AssetRef, folder: &str) {
    let result = (|| -> anyhow::Result<Vec<String>> {
        let project_folder = current_project_folder(state)
            .ok_or_else(|| anyhow::anyhow!(EsotereelError::ProjectFolderNotSet))?;

        let mut project_guard = state.project.write_or_err()?;
        let project = project_guard
            .as_mut()
            .ok_or(EsotereelError::ProjectNotFound)?;

        // 実配置がまだ無いエントリは先に実体化してから動かします。
        let report = materialize_and_scan(&project_folder, project);

        move_asset_in_tree(&project_folder, &mut project.assets_mut(), id, folder)?;
        Ok(report.notices)
    })();

    match result {
        Ok(notices) => {
            state.project_dirty.store(true, Ordering::SeqCst);
            broadcast_asset_updates(state);
            broadcast_asset_tree_notices(state, &notices);
        }
        Err(error) => send_failed(state, client_id, FailedOperation::MoveAsset, &error),
    }
}

/// アセットフォルダを改名します。配下アセットの参照は変わりません。
pub fn handle_rename_asset_folder(
    state: &ServerState,
    client_id: ClientId,
    folder: &str,
    new_name: &str,
) {
    let result = (|| -> anyhow::Result<Vec<String>> {
        let project_folder = current_project_folder(state)
            .ok_or_else(|| anyhow::anyhow!(EsotereelError::ProjectFolderNotSet))?;

        let mut project_guard = state.project.write_or_err()?;
        let project = project_guard
            .as_mut()
            .ok_or(EsotereelError::ProjectNotFound)?;

        let report = materialize_and_scan(&project_folder, project);

        rename_asset_folder(&project_folder, &mut project.assets_mut(), folder, new_name)?;
        Ok(report.notices)
    })();

    match result {
        Ok(notices) => {
            state.project_dirty.store(true, Ordering::SeqCst);
            broadcast_asset_updates(state);
            broadcast_asset_tree_notices(state, &notices);
        }
        Err(error) => send_failed(state, client_id, FailedOperation::RenameAssetFolder, &error),
    }
}

/// アセットフォルダを別の親フォルダ配下へ移動します。
pub fn handle_move_asset_folder(
    state: &ServerState,
    client_id: ClientId,
    folder: &str,
    dest_parent: &str,
) {
    let result = (|| -> anyhow::Result<Vec<String>> {
        let project_folder = current_project_folder(state)
            .ok_or_else(|| anyhow::anyhow!(EsotereelError::ProjectFolderNotSet))?;

        let mut project_guard = state.project.write_or_err()?;
        let project = project_guard
            .as_mut()
            .ok_or(EsotereelError::ProjectNotFound)?;

        let report = materialize_and_scan(&project_folder, project);

        move_asset_folder(
            &project_folder,
            &mut project.assets_mut(),
            folder,
            dest_parent,
        )?;
        Ok(report.notices)
    })();

    match result {
        Ok(notices) => {
            state.project_dirty.store(true, Ordering::SeqCst);
            broadcast_asset_updates(state);
            broadcast_asset_tree_notices(state, &notices);
        }
        Err(error) => send_failed(state, client_id, FailedOperation::MoveAssetFolder, &error),
    }
}

/// アセットフォルダを中身ごと削除
/// 未登録ファイル把握のため先に再スキャン取り込み、クリップ参照判定は全チャンク読み込みで正確に（単体 Remove と同作法）
pub fn handle_delete_asset_folder(state: &ServerState, client_id: ClientId, folder: &str) {
    let result = (|| -> anyhow::Result<Vec<String>> {
        let project_folder = current_project_folder(state)
            .ok_or_else(|| anyhow::anyhow!(EsotereelError::ProjectFolderNotSet))?;

        let mut project_guard = state.project.write_or_err()?;
        let project = project_guard
            .as_mut()
            .ok_or(EsotereelError::ProjectNotFound)?;

        let report = materialize_and_scan(&project_folder, project);

        project.ensure_all_chunks_loaded()?;

        let used = project.used_asset_refs();
        delete_asset_folder(&project_folder, &mut project.assets_mut(), folder, &used)?;
        Ok(report.notices)
    })();

    match result {
        Ok(notices) => {
            state.project_dirty.store(true, Ordering::SeqCst);
            broadcast_asset_updates(state);
            broadcast_asset_tree_notices(state, &notices);
        }
        Err(error) => send_failed(state, client_id, FailedOperation::DeleteAssetFolder, &error),
    }
}

/// アセットの2D配置座標を更新し、全クライアントへ同期します。
/// 履歴（undo）には載せません。座標はタイムライン編集ではなく
/// 整理のための配置で、既存の履歴機構はタイムライン単位のためです。
pub fn handle_set_asset_position(
    state: &ServerState,
    client_id: ClientId,
    id: AssetRef,
    x: f64,
    y: f64,
) {
    let result = (|| -> anyhow::Result<()> {
        let mut project_guard = state.project.write_or_err()?;

        let project = project_guard
            .as_mut()
            .ok_or(EsotereelError::ProjectNotFound)?;
        project
            .assets_mut()
            .set_position(id, AssetPosition { x, y })
    })();

    match result {
        Ok(()) => {
            state.project_dirty.store(true, Ordering::SeqCst);
            broadcast_asset_updates(state);
        }
        Err(error) => send_failed(state, client_id, FailedOperation::SetAssetPosition, &error),
    }
}

/// `assets/` を再スキャンし、ファイルマネージャー側の変更を
/// 取り込んで全クライアントへ配信します。
pub fn handle_rescan_asset_tree(state: &Arc<ServerState>, client_id: ClientId) {
    let result = (|| -> anyhow::Result<AssetTreeReport> {
        let project_folder = current_project_folder(state)
            .ok_or_else(|| anyhow::anyhow!(EsotereelError::ProjectFolderNotSet))?;

        let mut project_guard = state.project.write_or_err()?;
        let project = project_guard
            .as_mut()
            .ok_or(EsotereelError::ProjectNotFound)?;
        Ok(materialize_and_scan(&project_folder, project))
    })();

    match result {
        Ok(report) => {
            if report.changed {
                state.project_dirty.store(true, Ordering::SeqCst);
            }
            broadcast_asset_updates(state);
            broadcast_asset_tree_notices(state, &report.notices);
            spawn_fingerprint_backfill(state);
        }
        Err(error) => send_failed(state, client_id, FailedOperation::RescanAssetTree, &error),
    }
}

/// 外部素材の参照ファイルをプロジェクトの `assets/<folder>/` へ
/// 作り、エントリへ実配置を付けます。既に登録済みのエントリ
/// （クリップ追加時の再登録など）では何もしません。
pub fn place_external_reference(
    state: &ServerState,
    project: &mut Project,
    id: AssetRef,
    target: &Path,
    folder: &str,
) -> anyhow::Result<()> {
    let Some(project_folder) = current_project_folder(state) else {
        return Ok(());
    };

    let entry = project
        .assets()
        .get(id)
        .cloned()
        .ok_or(EsotereelError::AssetNotFound(id))?;
    if entry.tree_path.is_some() {
        return Ok(());
    }

    let folder = validate_asset_folder(folder)?;
    let folder = if folder.is_empty() {
        DEFAULT_ASSET_FOLDER.to_string()
    } else {
        folder
    };

    ensure_asset_tree(&project_folder)?;

    let tree_path = create_reference_file(
        &project_folder,
        &folder,
        id,
        target,
        entry.fingerprint.as_ref(),
    )?;

    project
        .assets_mut()
        .set_entry_placement(id, folder, Some(tree_path))
}

/// アップロード完了した実体の実配置をエントリへ付けます。
pub fn place_uploaded_asset(
    state: &ServerState,
    project: &mut Project,
    id: AssetRef,
    path: &Path,
    folder: &str,
) -> anyhow::Result<()> {
    let Some(project_folder) = current_project_folder(state) else {
        return Ok(());
    };
    if let Some(tree_path) = tree_rel_string(&assets_dir(&project_folder), path) {
        project
            .assets_mut()
            .set_entry_placement(id, folder.to_string(), Some(tree_path))?;
    }
    Ok(())
}

/// 全アセット実ファイル存在をバックグラウンド確認、導出 Missing・サイズ不一致を反映
/// Missing は導出状態: 開いただけでは dirty 化・永続化なし（保存は元のパスだけ）、ファイル復帰で次回
/// Available へ自動復帰
/// 例外（所在訂正で `source` 修正＋dirty 化）: Managed 実体がプロジェクト `assets/<tree_path>`、
/// または `data_dir/assets/<ID>/<ファイル名>` にある場合
/// 永続化 Missing の以前のパスに実体が戻った場合も同様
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
        let project_folder = current_project_folder(&state);

        let checked = tokio::task::spawn_blocking(move || {
            entries
                .into_iter()
                .map(|entry| {
                    let existence = entry.check_existence();
                    // Managed の保存先は決定的なので、data_dir ごと
                    // 移動した場合は現在の data_dir で期待パスを
                    // 再計算して確認する。
                    let managed_correction = if existence == AssetExistence::Missing {
                        match &entry.source {
                            AssetAvailability::Available(AssetLocation::Managed { path }) => {
                                // 実配置が分かっていればプロジェクトの
                                // assets/ 配下を、無ければ従来の
                                // data_dir 配置を確認します。
                                let in_tree = project_folder.as_ref().and_then(|folder| {
                                    let tree_path = entry.tree_path.as_ref()?;
                                    let expected = assets_dir(folder).join(tree_path);
                                    (expected != *path && expected.is_file()).then_some(expected)
                                });
                                in_tree.or_else(|| {
                                    data_dir.as_ref().and_then(|dir| {
                                        let file_name = path.file_name()?;
                                        let expected = dir
                                            .join("assets")
                                            .join(entry.id.to_string())
                                            .join(file_name);
                                        (expected != *path && expected.is_file())
                                            .then_some(expected)
                                    })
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
                let Some(current_source) = project
                    .assets()
                    .get(snapshot.id)
                    .map(|entry| entry.source.clone())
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
                    let in_managed_storage = current_project_folder(&state)
                        .is_some_and(|folder| previous_path.starts_with(assets_dir(&folder)))
                        || state.dir.data_dir().is_ok_and(|dir| {
                            previous_path
                                .starts_with(dir.join("assets").join(snapshot.id.to_string()))
                        });

                    let location = if in_managed_storage {
                        AssetLocation::Managed {
                            path: previous_path,
                        }
                    } else {
                        AssetLocation::External {
                            path: previous_path,
                        }
                    };

                    log::info!(
                        "asset {} is available again at {}",
                        snapshot.id,
                        snapshot.path().display()
                    );

                    if project.assets_mut().relink(snapshot.id, location).is_ok() {
                        changed = true;
                        corrected = true;
                    }
                    continue;
                }

                let derived_missing = existence == AssetExistence::Missing;
                let size_mismatch = matches!(existence, AssetExistence::SizeMismatch { .. });

                if project.assets_mut().set_derived_state(
                    snapshot.id,
                    derived_missing,
                    size_mismatch,
                ) {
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

/// パス対応アセットを導出 Missing 化
/// ストリーム初期化が死んだパスで失敗したときに呼び、開く時の存在チェックをすり抜けた（セッション中に消えた）欠落を拾う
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

/// fingerprint hash 未計算アセットを低並行（最大2件）でバックグラウンド後埋め
/// 呼び出しはプロジェクトオープン時＋External 登録時。再生・エクスポート中の後回しは判定信号が
/// core に無いため未実施（信号ができたらここで間引き）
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
            // ガードを1つだけ持ち、走査中に assets() を取り直さない
            // （Mutex の再ロックで自分自身とデッドロックする）。
            let assets = project.assets();
            assets
                .iter()
                .filter(|entry| {
                    entry
                        .fingerprint
                        .as_ref()
                        .is_some_and(|fp| fp.hash.is_none())
                })
                .filter_map(|entry| {
                    assets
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
                            } else if let (Some(folder), Some(entry)) = (
                                current_project_folder(&state),
                                project.assets().get(asset_id).cloned(),
                            ) {
                                // 参照ファイルの hash も後埋めする。
                                let target = entry.path().to_path_buf();
                                if let Err(error) = update_reference_target(
                                    &folder,
                                    &entry,
                                    &target,
                                    entry.fingerprint.as_ref(),
                                ) {
                                    log::warn!(
                                        "could not update asset reference for {asset_id}: {error:#}"
                                    );
                                }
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

/// 登録直後の1アセット（`asset_id`）だけ指紋ハッシュ後埋め
/// 全走査版（`spawn_fingerprint_backfill`）を `RegisterAssetReference` の
/// たびに走らせると一括インポートで重複計算になるため
/// ハッシュ済みには触れない。一括処理（オープン時・オートセーブ復旧時）は `spawn_fingerprint_backfill`
pub fn spawn_fingerprint_backfill_for(state: &Arc<ServerState>, asset_id: AssetRef) {
    let state = Arc::clone(state);
    tokio::spawn(async move {
        let path = {
            let Ok(project_guard) = state.project.read_or_err() else {
                return;
            };
            let Some(project) = project_guard.as_ref() else {
                return;
            };
            project
                .assets()
                .resolve(asset_id)
                .ok()
                .map(|path| path.to_path_buf())
        };

        let Some(path) = path else {
            return;
        };

        let hashed = tokio::task::spawn_blocking(move || hash_file_blake3(&path)).await;
        let Ok(Ok(hash)) = hashed else {
            return;
        };

        if let Ok(mut project_guard) = state.project.write_or_err() {
            if let Some(project) = project_guard.as_mut() {
                // 既に埋まっていたら上書きしない（重複登録や競合での保険）。
                let missing = project
                    .assets()
                    .get(asset_id)
                    .and_then(|entry| entry.fingerprint.as_ref())
                    .is_some_and(|fp| fp.hash.is_none());
                if missing {
                    if let Err(error) = project.assets_mut().set_fingerprint_hash(asset_id, hash) {
                        log::warn!("fingerprint backfill failed for {asset_id}: {error:#}");
                    } else if let (Some(folder), Some(entry)) = (
                        current_project_folder(&state),
                        project.assets().get(asset_id).cloned(),
                    ) {
                        // 参照ファイルの hash も後埋めする。
                        let target = entry.path().to_path_buf();
                        if let Err(error) = update_reference_target(
                            &folder,
                            &entry,
                            &target,
                            entry.fingerprint.as_ref(),
                        ) {
                            log::warn!(
                                "could not update asset reference for {asset_id}: {error:#}"
                            );
                        }
                    }
                }
            }
        }
    });
}

#[cfg(test)]
#[path = "../tests/unit/assets_tests.rs"]
mod tests;
