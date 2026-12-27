use std::{
    collections::{HashMap, hash_map},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};

use rkyv::{
    Archive, CheckBytes, Deserialize as RkyvDeserialize, Serialize as RkyvSerialize, bytecheck,
    with::Map,
};

use crate::{
    project::ids::AssetRef,
    util::{
        result::EsotereelError,
        rkyv_with::{HashAsBytes, PathAsString},
    },
};
pub use crate::util::hash::hash_file_blake3;
use uuid::Uuid;

#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    Archive,
    RkyvDeserialize,
    RkyvSerialize,
)]
#[archive_attr(derive(CheckBytes))]
pub struct AssetFingerprint {
    pub size: u64,
    #[with(Map<HashAsBytes>)]
    pub hash: Option<blake3::Hash>,
}

#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    Archive,
    RkyvDeserialize,
    RkyvSerialize,
)]
#[archive_attr(derive(CheckBytes))]
pub enum AssetLocation {
    External {
        #[with(PathAsString)]
        path: PathBuf,
    },
    Managed {
        #[with(PathAsString)]
        path: PathBuf,
    },
}

#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    Archive,
    RkyvDeserialize,
    RkyvSerialize,
)]
#[archive_attr(derive(CheckBytes))]
pub enum AssetAvailability {
    Available(AssetLocation),
    Missing {
        #[with(PathAsString)]
        previous_path: PathBuf,
    },
}

/// 既定のアセットフォルダです。タイムラインへ直接入れた素材と、
/// フォルダ指定なしのインポートはここへ入ります。実ディレクトリでは
/// プロジェクトフォルダ直下 `assets/imported/` に対応します。
pub const DEFAULT_ASSET_FOLDER: &str = "imported";

fn default_asset_folder() -> String {
    DEFAULT_ASSET_FOLDER.to_string()
}

/// 2Dビュー自由配置座標。プロジェクト保存の一箇所で全クライアント共有
/// （フォルダごとの隠しファイルに置かない）。未配置は `None` で自動整列
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    serde::Serialize,
    serde::Deserialize,
    Archive,
    RkyvDeserialize,
    RkyvSerialize,
)]
#[archive_attr(derive(CheckBytes))]
pub struct AssetPosition {
    pub x: f64,
    pub y: f64,
}

#[derive(
    Debug,
    Clone,
    PartialEq,
    serde::Serialize,
    serde::Deserialize,
    Archive,
    RkyvDeserialize,
    RkyvSerialize,
)]
#[archive_attr(derive(CheckBytes))]
pub struct AssetEntry {
    pub id: AssetRef,
    pub name: String,

    /// 実ファイルの現在の参照先
    pub source: AssetAvailability,

    /// ファイルの同一性確認用
    pub fingerprint: Option<AssetFingerprint>,

    /// 所属フォルダです。`assets/` からの相対パスで、区切りは `/`
    /// です（例: `imported`、`撮影/1日目`）。ルート直下は空文字列。
    /// 実ディレクトリ構造が整理の正で、スキャン時に実配置へ合わせます。
    #[serde(default = "default_asset_folder")]
    pub folder: String,

    /// `assets/` 以下での実配置への相対パス（区切り `/`）。
    /// 実配置なし（旧形式変換直後等）は `None`、実体化で `imported` へ
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree_path: Option<String>,

    /// 2Dビューの配置座標です（未配置は `None`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<AssetPosition>,

    /// 存在チェックで導出した欠落状態。永続化しない（開くたび導出）
    ///
    /// 保存されるのは `source` パスのみのため、Missing のまま保存しても
    /// パスは失われず、ファイル復帰で自動的に Available へ戻る
    #[serde(skip)]
    pub derived_missing: bool,

    /// サイズ食い違い状態（その場編集・差し替えの可能性）。
    /// 永続化しない導出状態、警告表示のみ
    #[serde(skip)]
    pub size_mismatch: bool,
}

impl AssetEntry {
    /// 実ファイルが使えない状態かどうかを返します。永続化された
    /// `Missing` と、存在チェックで導出した欠落の両方を含みます。
    pub fn is_missing(&self) -> bool {
        matches!(self.source, AssetAvailability::Missing { .. }) || self.derived_missing
    }

    /// 参照先パスを返します。Missing の場合は以前のパスです。
    pub fn path(&self) -> &Path {
        match &self.source {
            AssetAvailability::Available(AssetLocation::External { path })
            | AssetAvailability::Available(AssetLocation::Managed { path }) => path,
            AssetAvailability::Missing { previous_path } => previous_path,
        }
    }
}

/// 共有アセットレジストリ。借用なしで登録できるよう共有ハンドル保持。
/// ロック順序は Project → PluginLoader → AssetRegistry
/// （docs/architecture/lock-order.md）
#[derive(Debug, Default, Clone)]
pub struct SharedAssetRegistry(Arc<Mutex<AssetRegistry>>);

impl SharedAssetRegistry {
    pub fn new(reg: AssetRegistry) -> Self {
        Self(Arc::new(Mutex::new(reg)))
    }

    pub fn with<R>(&self, f: impl FnOnce(&mut AssetRegistry) -> R) -> R {
        let mut guard = self.0.lock().unwrap();
        f(&mut guard)
    }

    /// ポイズンされていても中身を取り出してロックする。
    pub fn lock(&self) -> MutexGuard<'_, AssetRegistry> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct AssetRegistry {
    entries: HashMap<AssetRef, AssetEntry>,

    /// UI 表示順
    order: Vec<AssetRef>,

    /// フォルダツリー（相対パス集合、空フォルダも残る）。実ディレクトリが
    /// 正でスキャンで収束。座標はエントリ側
    #[serde(default)]
    folders: Vec<String>,
}

impl Default for AssetRegistry {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            order: Vec::new(),
            folders: vec![DEFAULT_ASSET_FOLDER.to_string()],
        }
    }
}

/// フォルダ相対パス検証＋正規化。空（ルート）は可。絶対パス・`..` / `.`・
/// 空要素・バックスラッシュは拒否（実ディレクトリ操作へ直行するため）
pub fn validate_asset_folder(folder: &str) -> anyhow::Result<String> {
    if folder.is_empty() {
        return Ok(String::new());
    }
    if folder.contains('\\') || folder.starts_with('/') {
        anyhow::bail!(EsotereelError::InvalidPath(format!(
            "invalid asset folder `{folder}`"
        )));
    }
    for component in folder.split('/') {
        if component.is_empty() || component == "." || component == ".." {
            anyhow::bail!(EsotereelError::InvalidPath(format!(
                "invalid asset folder `{folder}`"
            )));
        }
    }
    Ok(folder.to_string())
}

/// フォルダ相対パスの親を返します（ルート直下は空文字列）。
pub fn asset_folder_parent(folder: &str) -> &str {
    match folder.rfind('/') {
        Some(index) => &folder[..index],
        None => "",
    }
}

impl AssetRegistry {
    pub fn get(&self, id: AssetRef) -> Option<&AssetEntry> {
        self.entries.get(&id)
    }

    pub(crate) fn entry_mut(&mut self, id: AssetRef) -> Option<&mut AssetEntry> {
        self.entries.get_mut(&id)
    }

    /// 構築済みエントリ登録。公開経路で作れないエントリ
    /// （`Missing` 等）の復元・取り込み用
    pub(crate) fn add(&mut self, entry: AssetEntry) -> anyhow::Result<AssetRef> {
        let id = entry.id;

        match self.entries.entry(id) {
            hash_map::Entry::Occupied(_) => Err(EsotereelError::AssetAlreadyExists(id).into()),
            hash_map::Entry::Vacant(vacant) => {
                vacant.insert(entry);
                self.order.push(id);
                Ok(id)
            }
        }
    }

    /// 指定 ID で外部ファイル参照を登録します。
    pub fn add_external(&mut self, id: AssetRef, path: &Path) -> anyhow::Result<AssetRef> {
        self.add(AssetEntry {
            id,
            name: path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default()
                .to_string(),
            source: AssetAvailability::Available(AssetLocation::External {
                path: path.to_path_buf(),
            }),
            fingerprint: AssetFingerprint::from_path(path),
            folder: default_asset_folder(),
            tree_path: None,
            position: None,
            derived_missing: false,
            size_mismatch: false,
        })
    }

    /// 指定 ID でプロジェクト管理下のファイルを登録します。
    pub fn add_managed(
        &mut self,
        id: AssetRef,
        name: String,
        path: PathBuf,
    ) -> anyhow::Result<AssetRef> {
        let fingerprint = AssetFingerprint::from_path(&path);
        self.add(AssetEntry {
            id,
            name,
            source: AssetAvailability::Available(AssetLocation::Managed { path }),
            fingerprint,
            folder: default_asset_folder(),
            tree_path: None,
            position: None,
            derived_missing: false,
            size_mismatch: false,
        })
    }

    /// 指定 ID で欠落アセットを登録します（テンプレート展開で参照先が
    /// 無い場合等）。relink で復帰できます。
    pub fn add_missing(
        &mut self,
        id: AssetRef,
        name: String,
        previous_path: PathBuf,
        fingerprint: Option<AssetFingerprint>,
    ) -> anyhow::Result<AssetRef> {
        self.add(AssetEntry {
            id,
            name,
            source: AssetAvailability::Missing { previous_path },
            fingerprint,
            folder: default_asset_folder(),
            tree_path: None,
            position: None,
            derived_missing: false,
            size_mismatch: false,
        })
    }

    pub fn remove(&mut self, id: AssetRef) -> anyhow::Result<AssetEntry> {
        let entry = self
            .entries
            .remove(&id)
            .ok_or_else(|| EsotereelError::AssetNotFound(id))?;

        self.order.retain(|&ordered_id| ordered_id != id);

        Ok(entry)
    }

    pub fn relink(&mut self, id: AssetRef, new_location: AssetLocation) -> anyhow::Result<()> {
        let entry = self
            .entries
            .get_mut(&id)
            .ok_or_else(|| EsotereelError::AssetNotFound(id))?;
        entry.source = AssetAvailability::Available(new_location);
        entry.derived_missing = false;
        entry.size_mismatch = false;
        Ok(())
    }

    /// 再発見ファイルへ付け替え。完全一致で証明済みのため fingerprint 保持
    /// （再計算しない）。表示名も不変
    pub fn relink_found(&mut self, id: AssetRef, path: &Path) -> anyhow::Result<()> {
        self.relink(
            id,
            AssetLocation::External {
                path: path.to_path_buf(),
            },
        )
    }

    /// 存在チェック結果を導出状態へ反映。変化時のみ `true`
    /// （配信要否判定用）。`source` は触らない
    pub fn set_derived_state(
        &mut self,
        id: AssetRef,
        derived_missing: bool,
        size_mismatch: bool,
    ) -> bool {
        let Some(entry) = self.entries.get_mut(&id) else {
            return false;
        };
        if entry.derived_missing == derived_missing && entry.size_mismatch == size_mismatch {
            return false;
        }
        entry.derived_missing = derived_missing;
        entry.size_mismatch = size_mismatch;
        true
    }

    /// 表示名を変更します。
    ///
    /// 空の名前と空白のみの名前はエラーとして拒否します。
    pub fn rename(&mut self, id: AssetRef, name: String) -> anyhow::Result<()> {
        if name.trim().is_empty() {
            return Err(EsotereelError::InvalidAssetName.into());
        }
        let entry = self
            .entries
            .get_mut(&id)
            .ok_or_else(|| EsotereelError::AssetNotFound(id))?;
        entry.name = name;
        Ok(())
    }

    /// 外部ファイルへ付け替え。別ファイルの可能性があるため size 取り直し、
    /// hash は未計算へ戻す（後埋め経路で再計算）
    pub fn relink_external(&mut self, id: AssetRef, path: &Path) -> anyhow::Result<()> {
        let entry = self
            .entries
            .get_mut(&id)
            .ok_or_else(|| EsotereelError::AssetNotFound(id))?;
        entry.source = AssetAvailability::Available(AssetLocation::External {
            path: path.to_path_buf(),
        });
        entry.fingerprint = AssetFingerprint::from_path(path);
        entry.derived_missing = false;
        entry.size_mismatch = false;
        Ok(())
    }

    /// 登録または置換（クライアントミラーが増分配信を適用する用）。
    /// 既存 ID は表示順維持で中身差し替え、新規は末尾追加
    pub fn upsert_entry(&mut self, entry: AssetEntry) {
        let id = entry.id;
        match self.entries.entry(id) {
            hash_map::Entry::Occupied(mut occupied) => {
                *occupied.get_mut() = entry;
            }
            hash_map::Entry::Vacant(vacant) => {
                vacant.insert(entry);
                self.order.push(id);
            }
        }
    }

    /// 全エントリを、渡された一覧の内容と順序で置き換えます
    /// （クライアント側ミラーが権威側からの全量配信へ収束するための
    /// ものです）。
    pub fn replace_all(&mut self, entries: Vec<AssetEntry>) {
        self.replace_all_with_folders(entries, self.folders.clone());
    }

    /// 全エントリとフォルダツリーを置き換えます（全量配信の収束用）。
    pub fn replace_all_with_folders(&mut self, entries: Vec<AssetEntry>, folders: Vec<String>) {
        self.entries.clear();
        self.order.clear();
        for entry in entries {
            let id = entry.id;
            if self.entries.insert(id, entry).is_none() {
                self.order.push(id);
            }
        }
        self.set_folders(folders);
    }

    /// hash 未計算エントリの BLAKE3 を計算して埋める（External の後埋め用）
    ///
    /// 同期で1ファイル分のみ。同時実行数・優先度は呼び出し側制御。
    /// 計算済みは何もせず `false`、Missing はエラー
    pub fn fill_fingerprint_hash(&mut self, id: AssetRef) -> anyhow::Result<bool> {
        let entry = self
            .entries
            .get(&id)
            .ok_or_else(|| EsotereelError::AssetNotFound(id))?;
        if entry.fingerprint.as_ref().and_then(|f| f.hash).is_some() {
            return Ok(false);
        }
        if entry.is_missing() {
            anyhow::bail!(EsotereelError::InvalidInput(format!(
                "asset `{id}` is missing (previous path: {:?})",
                entry.path()
            )));
        }
        let path = entry.path().to_path_buf();
        let hash = hash_file_blake3(&path)?;
        self.set_fingerprint_hash(id, hash)?;
        Ok(true)
    }

    /// hash を埋める。size は記録済み値を残し、fingerprint 自体が無ければ
    /// stat で size 補完
    pub fn set_fingerprint_hash(&mut self, id: AssetRef, hash: blake3::Hash) -> anyhow::Result<()> {
        let entry = self
            .entries
            .get_mut(&id)
            .ok_or_else(|| EsotereelError::AssetNotFound(id))?;
        match &mut entry.fingerprint {
            Some(fingerprint) => fingerprint.hash = Some(hash),
            None => {
                let size = match &entry.source {
                    AssetAvailability::Available(AssetLocation::External { path })
                    | AssetAvailability::Available(AssetLocation::Managed { path }) => {
                        std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
                    }
                    AssetAvailability::Missing { .. } => 0,
                };
                entry.fingerprint = Some(AssetFingerprint {
                    size,
                    hash: Some(hash),
                });
            }
        }
        Ok(())
    }

    pub fn resolve(&self, id: AssetRef) -> anyhow::Result<&Path> {
        let entry = self
            .entries
            .get(&id)
            .ok_or_else(|| EsotereelError::AssetNotFound(id))?;
        if entry.is_missing() {
            return Err(anyhow::anyhow!(EsotereelError::InvalidInput(format!(
                "Asset is missing, previous path: {:?}",
                entry.path()
            ))));
        }
        Ok(entry.path())
    }

    /// 外部ファイル（プロジェクト外の実パス）をアセットとして登録し、その `AssetRef` を返す。
    ///
    /// 同一パスが既に登録済みなら既存の ID を返す（重複登録を避ける）。
    /// 登録は `External` として行い、ファイルの移動は `relink` で付け替える。
    pub fn get_or_add_external(&mut self, path: &Path) -> anyhow::Result<AssetRef> {
        let existing = self
            .iter()
            .find(|entry| {
                matches!(
                    &entry.source,
                    AssetAvailability::Available(AssetLocation::External { path: p })
                        | AssetAvailability::Available(AssetLocation::Managed { path: p })
                        if p == path
                )
            })
            .map(|entry| entry.id);
        if let Some(id) = existing {
            // 欠落扱いだったファイルが戻っていたら、導出状態を解く。
            if path.is_file() {
                self.set_derived_state(id, false, false);
            }
            return Ok(id);
        }

        let id = Uuid::new_v4();
        let entry = AssetEntry {
            id,
            name: path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_string(),
            source: AssetAvailability::Available(AssetLocation::External {
                path: path.to_path_buf(),
            }),
            fingerprint: AssetFingerprint::from_path(path),
            folder: default_asset_folder(),
            tree_path: None,
            position: None,
            derived_missing: false,
            size_mismatch: false,
        };
        self.add(entry)
    }

    /// パスからアセットIDを逆引きする。見つからなければ `None` を返す。
    pub fn resolve_by_path(&self, path: &Path) -> Option<AssetRef> {
        self.iter()
            .find(|entry| {
                matches!(
                    &entry.source,
                    AssetAvailability::Available(AssetLocation::External { path: p })
                        | AssetAvailability::Available(AssetLocation::Managed { path: p })
                        if p == path
                )
            })
            .map(|entry| entry.id)
    }

    /// フォルダツリー（相対パスの集合）を返します。
    /// フォルダ一覧と ID 順のエントリのスナップショットです（変更検出用）。
    pub(crate) fn snapshot(&self) -> (Vec<String>, Vec<AssetEntry>) {
        let mut entries: Vec<AssetEntry> = self.iter().cloned().collect();
        entries.sort_by_key(|entry| entry.id);
        (self.folders().to_vec(), entries)
    }

    pub fn folders(&self) -> &[String] {
        &self.folders
    }

    /// フォルダとその祖先をツリーへ加えます（既にあれば何もしません）。
    pub fn ensure_folder(&mut self, folder: &str) -> anyhow::Result<()> {
        let folder = validate_asset_folder(folder)?;
        if folder.is_empty() {
            return Ok(());
        }
        let mut current = String::new();
        for component in folder.split('/') {
            if !current.is_empty() {
                current.push('/');
            }
            current.push_str(component);
            if !self.folders.contains(&current) {
                self.folders.push(current.clone());
            }
        }
        self.folders.sort();
        Ok(())
    }

    /// フォルダツリーを実在するディレクトリの集合へ置き換えます
    /// （スキャンとクライアント側ミラーの収束用）。既定フォルダは
    /// 常に残します。
    pub fn set_folders(&mut self, mut folders: Vec<String>) {
        folders.retain(|folder| validate_asset_folder(folder).is_ok() && !folder.is_empty());
        if !folders.iter().any(|folder| folder == DEFAULT_ASSET_FOLDER) {
            folders.push(DEFAULT_ASSET_FOLDER.to_string());
        }
        folders.sort();
        folders.dedup();
        self.folders = folders;
    }

    /// エントリの所属フォルダと実配置を更新します。
    pub fn set_entry_placement(
        &mut self,
        id: AssetRef,
        folder: String,
        tree_path: Option<String>,
    ) -> anyhow::Result<()> {
        let folder = validate_asset_folder(&folder)?;
        self.ensure_folder(&folder)?;
        let entry = self
            .entries
            .get_mut(&id)
            .ok_or_else(|| EsotereelError::AssetNotFound(id))?;
        entry.folder = folder;
        entry.tree_path = tree_path;
        Ok(())
    }

    /// エントリの2D配置座標を更新します。
    pub fn set_position(&mut self, id: AssetRef, position: AssetPosition) -> anyhow::Result<()> {
        if !position.x.is_finite() || !position.y.is_finite() {
            anyhow::bail!(EsotereelError::InvalidInput(
                "asset position must be finite".to_string()
            ));
        }
        let entry = self
            .entries
            .get_mut(&id)
            .ok_or_else(|| EsotereelError::AssetNotFound(id))?;
        entry.position = Some(position);
        Ok(())
    }

    /// フォルダ改名・移動に合わせ接頭辞書き換え。前提: 実ディレクトリ移動は
    /// `asset_tree` 側で済み。`assets_root` は管理下パス判定用
    pub fn rename_folder_prefix(&mut self, assets_root: &Path, old: &str, new: &str) {
        fn rewrite_prefix(path: &str, old: &str, new: &str) -> Option<String> {
            if path == old {
                return Some(new.to_string());
            }
            path.strip_prefix(old)
                .and_then(|rest| rest.strip_prefix('/'))
                .map(|rest| format!("{new}/{rest}"))
        }
        for folder in &mut self.folders {
            if let Some(renamed) = rewrite_prefix(folder, old, new) {
                *folder = renamed;
            }
        }
        self.folders.sort();
        self.folders.dedup();
        let old_dir = assets_root.join(old);
        let new_dir = assets_root.join(new);
        for entry in self.entries.values_mut() {
            if let Some(renamed) = rewrite_prefix(&entry.folder, old, new) {
                entry.folder = renamed;
            }
            if let Some(tree_path) = &entry.tree_path {
                if let Some(renamed) = rewrite_prefix(tree_path, old, new) {
                    entry.tree_path = Some(renamed);
                }
            }
            if let AssetAvailability::Available(AssetLocation::Managed { path }) = &mut entry.source
            {
                if let Ok(rest) = path.strip_prefix(&old_dir) {
                    *path = new_dir.join(rest);
                }
            }
        }
    }

    /// フォルダ配下（自身を含む）のエントリを全部取り除き、フォルダ
    /// ツリーからも配下を消します。取り除いたエントリを返します。
    /// 実ファイルの削除は呼び出し側の責務です。
    pub fn remove_folder_subtree(&mut self, folder: &str) -> Vec<AssetEntry> {
        let in_subtree = |candidate: &str| {
            candidate == folder
                || candidate
                    .strip_prefix(folder)
                    .is_some_and(|rest| rest.starts_with('/'))
        };
        let removed_ids: Vec<AssetRef> = self
            .iter()
            .filter(|entry| in_subtree(&entry.folder))
            .map(|entry| entry.id)
            .collect();
        let mut removed = Vec::new();
        for id in removed_ids {
            if let Ok(entry) = self.remove(id) {
                removed.push(entry);
            }
        }
        self.folders.retain(|candidate| !in_subtree(candidate));
        removed
    }

    /// 実配置（`tree_path`）からエントリを逆引きします。
    pub fn get_by_tree_path(&self, tree_path: &str) -> Option<&AssetEntry> {
        self.iter()
            .find(|entry| entry.tree_path.as_deref() == Some(tree_path))
    }

    pub fn iter(&self) -> impl Iterator<Item = &AssetEntry> {
        self.order.iter().filter_map(move |id| self.entries.get(id))
    }
}

/// 存在チェックの結果
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetExistence {
    /// 実ファイルがあり、サイズも fingerprint と一致しています
    /// （fingerprint が無い場合も含みます）。
    Present,
    /// 実ファイルがありません（ディレクトリ等も含みます）。
    Missing,
    /// 実ファイルはあるが、サイズが fingerprint と食い違っています。
    SizeMismatch { actual_size: u64 },
}

/// 存在チェック（stat）。hash 比較なし（再ハッシュが重いため）、
/// サイズ食い違いだけ警告として拾う
impl AssetEntry {
    pub fn check_existence(&self) -> AssetExistence {
        let metadata = match std::fs::metadata(self.path()) {
            Ok(metadata) if metadata.is_file() => metadata,
            _ => return AssetExistence::Missing,
        };
        match &self.fingerprint {
            Some(fingerprint) if fingerprint.size != metadata.len() => {
                AssetExistence::SizeMismatch {
                    actual_size: metadata.len(),
                }
            }
            _ => AssetExistence::Present,
        }
    }
}

impl AssetFingerprint {
    pub fn hash_hex(&self) -> Option<String> {
        self.hash.map(|hash| hash.to_hex().to_string())
    }

    /// 登録時の size 記録。stat 失敗は `None`（登録自体は成功、fingerprint は
    /// 後埋め）。hash はここで計算しない
    fn from_path(path: &Path) -> Option<Self> {
        let size = std::fs::metadata(path).ok()?.len();
        Some(Self { size, hash: None })
    }
}

#[cfg(test)]
#[path = "../../tests/unit/project/asset_tests.rs"]
mod tests;
