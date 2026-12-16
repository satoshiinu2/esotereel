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
pub struct AssetEntry {
    pub id: AssetRef,
    pub name: String,

    /// 実ファイルの現在の参照先
    pub source: AssetAvailability,

    /// ファイルの同一性確認用
    pub fingerprint: Option<AssetFingerprint>,

    /// 存在チェックで導出した欠落状態です。`source` が `Available`
    /// でも実ファイルが無ければ真になります。
    ///
    /// 永続化しません（開くたびに存在チェックで導出し直します）。
    /// 保存されるのは `source` のパスだけなので、導出 Missing のまま
    /// 保存しても以前のパスは失われず、ファイルが戻れば次回チェックで
    /// 自動的に Available へ復帰します。
    #[serde(skip)]
    pub derived_missing: bool,

    /// 実ファイルはあるが、サイズが fingerprint と食い違っている
    /// 状態です（その場で編集・差し替えされた可能性）。
    ///
    /// こちらも永続化しない導出状態で、警告表示にだけ使います。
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

/// プロジェクト全体で共有するアセットレジストリです。
///
/// チャンク実体の遅延読み込み時に、レガシー変換フック（core 側）が
/// プロジェクトの借用を介さずに登録できるよう、kind 表と同じく
/// 共有ハンドルで持ちます。ロック順序は Project → PluginLoader →
/// AssetRegistry です（docs/architecture/lock-order.md）。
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

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct AssetRegistry {
    entries: HashMap<AssetRef, AssetEntry>,

    /// UI 表示順
    order: Vec<AssetRef>,
}

impl AssetRegistry {
    pub fn get(&self, id: AssetRef) -> Option<&AssetEntry> {
        self.entries.get(&id)
    }

    /// 構築済みのエントリをそのまま登録します。
    ///
    /// 公開の登録経路（`add_external` / `add_managed`）では作れない
    /// エントリ（例: `Missing`）の復元・取り込み用です。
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
            fingerprint: fingerprint_for(path),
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
        let fingerprint = fingerprint_for(&path);
        self.add(AssetEntry {
            id,
            name,
            source: AssetAvailability::Available(AssetLocation::Managed { path }),
            fingerprint,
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

    /// 再発見で見つかった外部ファイルへ付け替えます。
    ///
    /// size と hash の完全一致で同一ファイルと証明済みのため、
    /// fingerprint は保持します（証明を捨てて再計算し直しません）。
    /// 表示名も変えません。
    pub fn relink_found(&mut self, id: AssetRef, path: &Path) -> anyhow::Result<()> {
        self.relink(
            id,
            AssetLocation::External {
                path: path.to_path_buf(),
            },
        )
    }

    /// 存在チェックの結果を導出状態へ反映します。
    ///
    /// 状態が変わった場合だけ `true` を返します（配信の要否判定用）。
    /// 永続化される `source` は触りません。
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
            return Err(
                EsotereelError::InvalidString("asset name must not be empty".to_string()).into(),
            );
        }
        let entry = self
            .entries
            .get_mut(&id)
            .ok_or_else(|| EsotereelError::AssetNotFound(id))?;
        entry.name = name;
        Ok(())
    }

    /// 参照先を外部ファイルへ付け替えます。
    ///
    /// 付け替え先は別のファイルかもしれないため、fingerprint は
    /// サイズを取り直して hash は未計算に戻します（hash は登録時と
    /// 同じ後埋め経路で再計算されます）。
    pub fn relink_external(&mut self, id: AssetRef, path: &Path) -> anyhow::Result<()> {
        let entry = self
            .entries
            .get_mut(&id)
            .ok_or_else(|| EsotereelError::AssetNotFound(id))?;
        entry.source = AssetAvailability::Available(AssetLocation::External {
            path: path.to_path_buf(),
        });
        entry.fingerprint = fingerprint_for(path);
        entry.derived_missing = false;
        entry.size_mismatch = false;
        Ok(())
    }

    /// エントリを登録または置き換えます（クライアント側ミラーが
    /// 権威側からの増分配信を適用するためのものです）。
    ///
    /// 既存の ID なら表示順はそのままに中身だけ差し替え、新規の ID
    /// なら末尾へ追加します。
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
        self.entries.clear();
        self.order.clear();
        for entry in entries {
            let id = entry.id;
            if self.entries.insert(id, entry).is_none() {
                self.order.push(id);
            }
        }
    }

    /// fingerprint の hash がまだ無いエントリについて、ファイルを
    /// 読んで BLAKE3 ハッシュを計算し、埋めます。
    ///
    /// External アセットのバックグラウンドでの後埋め用です。呼び出し側
    /// が同時実行数・優先度・再生中の後回しを制御します（この関数は
    /// 同期的に1ファイル分だけ計算します）。
    /// hash が既に入っている場合は何もせず `false` を返します。
    /// Missing のエントリはファイルが無いためエラーになります。
    pub fn fill_fingerprint_hash(&mut self, id: AssetRef) -> anyhow::Result<bool> {
        let entry = self
            .entries
            .get(&id)
            .ok_or_else(|| EsotereelError::AssetNotFound(id))?;
        if entry.fingerprint.as_ref().and_then(|f| f.hash).is_some() {
            return Ok(false);
        }
        if entry.is_missing() {
            anyhow::bail!(
                "asset `{id}` is missing (previous path: {:?})",
                entry.path()
            );
        }
        let path = entry.path().to_path_buf();
        let hash = hash_file_blake3(&path)?;
        self.set_fingerprint_hash(id, hash)?;
        Ok(true)
    }

    /// fingerprint の hash を埋めます（アップロード完了時の BLAKE3 等）。
    ///
    /// size は登録時に記録済みの値を残します。fingerprint 自体が無い
    /// 場合は、エントリのパスを stat して size を補います。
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
            return Err(anyhow::anyhow!(
                "Asset is missing, previous path: {:?}",
                entry.path()
            ));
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
            fingerprint: fingerprint_for(path),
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

    pub fn iter(&self) -> impl Iterator<Item = &AssetEntry> {
        self.order.iter().filter_map(move |id| self.entries.get(id))
    }
}

/// ファイル全体の BLAKE3 ハッシュを計算します。
///
/// External アセットのバックグラウンドでの後埋めや、アップロード完了時の
/// フォールバック（順不同の受信で受信時の incremental 計算が使えなかった
/// 場合）で使います。
pub fn hash_file_blake3(path: &Path) -> std::io::Result<blake3::Hash> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = [0u8; 65536];
    loop {
        let read = file.read(&mut buf)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    Ok(hasher.finalize())
}

/// 登録時にファイルのサイズを記録します。
///
/// stat に失敗した場合は `None` を返し、登録自体は成功させます
/// （ファイルがまだ無い・移動済みの場合、fingerprint は後から埋める）。
/// hash はここでは計算せず、アップロード経路の incremental 計算や
/// バックグラウンドでの後埋めに任せます。
/// 存在チェックの結果です。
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

/// アセットの実ファイルの存在を stat で確認します。
///
/// hash の比較はしません（開くたびの再ハッシュは重いため）。
/// サイズの食い違いだけを、その場編集・差し替えの警告として拾います。
pub fn check_asset_existence(entry: &AssetEntry) -> AssetExistence {
    let metadata = match std::fs::metadata(entry.path()) {
        Ok(metadata) if metadata.is_file() => metadata,
        _ => return AssetExistence::Missing,
    };
    match &entry.fingerprint {
        Some(fingerprint) if fingerprint.size != metadata.len() => {
            AssetExistence::SizeMismatch {
                actual_size: metadata.len(),
            }
        }
        _ => AssetExistence::Present,
    }
}

fn fingerprint_for(path: &Path) -> Option<AssetFingerprint> {
    let size = std::fs::metadata(path).ok()?.len();
    Some(AssetFingerprint { size, hash: None })
}

#[cfg(test)]
#[path = "../../tests/unit/project/asset_tests.rs"]
mod tests;
