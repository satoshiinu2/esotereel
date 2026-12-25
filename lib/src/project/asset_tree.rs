//! アセットフォルダの実ディレクトリ表現です。
//!
//! プロジェクトフォルダ直下 `assets/` 以下が、ファイルマネージャーで
//! 見える整理の正です。管理下の実体は普通のファイルとして、外部素材は
//! 小さな参照ファイル（`名前.mp4.esoref`、中身は TOML）として置きます。
//! フォルダは入れ子の実ディレクトリで、空フォルダもそのまま残ります。
//!
//! 実ディレクトリはサーバー機にのみ存在します。他クライアントは
//! プロトコル経由でツリー（フォルダ所属・配置・座標）を見ます。
//! ファイルマネージャー側の変更の取り込みは、プロジェクトを開いた
//! ときと明示的な再スキャン時だけです（実行中の監視はしません）。

use crate::util::{hash::hash_file_blake3, result::EsotereelError};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

use uuid::Uuid;

use crate::project::asset::{
    AssetAvailability, AssetEntry, AssetFingerprint, AssetLocation, AssetRegistry,
    DEFAULT_ASSET_FOLDER, asset_folder_parent, validate_asset_folder,
};
use crate::project::ids::AssetRef;
use crate::project::template::{
    is_template_assets_dir_name, is_template_file_name, template_assets_dir_name,
};

/// プロジェクトフォルダ直下のアセット実ディレクトリ名です。
pub const ASSETS_DIR: &str = "assets";

/// 外部素材の参照ファイルの拡張子です。元の種類が見えるよう
/// `名前.mp4.esoref` の二重拡張子にします。
pub const REFERENCE_EXTENSION: &str = "esoref";

/// プロジェクトフォルダから `assets/` へのパスを返します。
pub fn assets_dir(project_dir: &Path) -> PathBuf {
    project_dir.join(ASSETS_DIR)
}

/// `assets/` と既定フォルダ `imported` を用意します。
pub fn ensure_asset_tree(project_dir: &Path) -> anyhow::Result<PathBuf> {
    let dir = assets_dir(project_dir).join(DEFAULT_ASSET_FOLDER);
    fs::create_dir_all(&dir)?;
    Ok(assets_dir(project_dir))
}

/// 参照ファイル名かどうかを返します。
pub fn is_reference_file_name(file_name: &str) -> bool {
    file_name
        .rsplit_once('.')
        .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case(REFERENCE_EXTENSION))
}

/// 素材名から参照ファイル名を作ります（`撮影1.mp4` → `撮影1.mp4.esoref`）。
pub fn reference_file_name(asset_name: &str) -> String {
    format!("{asset_name}.{REFERENCE_EXTENSION}")
}

/// 参照ファイル名から素材名を取り出します。
pub fn asset_name_from_reference(file_name: &str) -> &str {
    match file_name.rsplit_once('.') {
        Some((name, extension)) if extension.eq_ignore_ascii_case(REFERENCE_EXTENSION) => name,
        _ => file_name,
    }
}

/// ファイルマネージャーが撒くゴミファイルかどうかを返します。
/// スキャンではアセットとして取り込まず、黙って除外します。
pub fn is_junk_file_name(file_name: &str) -> bool {
    matches!(
        file_name,
        ".DS_Store" | "Thumbs.db" | "ehthumbs.db" | "desktop.ini" | ".localized"
    ) || file_name.starts_with("._")
}

/// 外部素材の参照ファイル（`.esoref`）の中身です。TOML で書きます。
///
/// UUID の文字列化はこのファイル形式の中だけです。プロトコルと FFI
/// では `AssetRef` のまま受け渡します。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AssetReferenceFile {
    pub id: AssetRef,
    /// 参照先の絶対パスです。
    pub target: String,
    /// プロジェクトフォルダからの相対パスです。プロジェクトと素材を
    /// 一緒に移動した場合に効くため、開くときはこちらを先に試します。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relative: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// BLAKE3 ハッシュの hex です。後埋め可（無ければ登録後に計算）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
}

impl AssetReferenceFile {
    /// 参照先パスと fingerprint から参照ファイルの中身を作ります。
    pub fn for_target(
        project_dir: &Path,
        id: AssetRef,
        target: &Path,
        fingerprint: Option<&AssetFingerprint>,
    ) -> Self {
        Self {
            id,
            target: target.to_string_lossy().into_owned(),
            relative: relative_path_string(project_dir, target),
            size: fingerprint.map(|fingerprint| fingerprint.size),
            hash: fingerprint
                .and_then(|fingerprint| fingerprint.hash)
                .map(|hash| hash.to_hex().to_string()),
        }
    }

    pub fn write_to(&self, path: &Path) -> anyhow::Result<()> {
        let text = toml::to_string(self)?;
        fs::write(path, text)?;
        Ok(())
    }

    pub fn read_from(path: &Path) -> anyhow::Result<Self> {
        let text = fs::read_to_string(path)?;
        let parsed: Self = toml::from_str(&text)?;
        Ok(parsed)
    }

    /// 参照先を解決します。相対パスが実在すればそちらを、無ければ
    /// 絶対パスを返します（実在しなくても絶対パスを返し、欠落として
    /// 見せるのは呼び出し側です）。
    pub fn resolve_target(&self, project_dir: &Path) -> PathBuf {
        if let Some(relative) = &self.relative {
            let candidate = normalize_lexically(&project_dir.join(relative));
            if candidate.is_file() {
                return candidate;
            }
        }
        PathBuf::from(&self.target)
    }

    /// 記録された size / hash から fingerprint を復元します。
    pub fn fingerprint(&self) -> Option<AssetFingerprint> {
        let size = self.size?;
        let hash = self
            .hash
            .as_deref()
            .and_then(|hex| blake3::Hash::from_hex(hex).ok());
        Some(AssetFingerprint { size, hash })
    }
}

/// `from_dir` から `to` への相対パスを `/` 区切りで返します。
/// ルートが違うなど相対化できない場合は `None` です。
pub fn relative_path_string(from_dir: &Path, to: &Path) -> Option<String> {
    let from: Vec<Component<'_>> = from_dir.components().collect();
    let target: Vec<Component<'_>> = to.components().collect();
    if from.first() != target.first() {
        return None;
    }
    let mut common = 0;
    while common < from.len() && common < target.len() && from[common] == target[common] {
        common += 1;
    }
    let mut parts: Vec<String> = Vec::new();
    for _ in common..from.len() {
        parts.push("..".to_string());
    }
    for component in &target[common..] {
        parts.push(component.as_os_str().to_string_lossy().into_owned());
    }
    if parts.is_empty() {
        return None;
    }
    Some(parts.join("/"))
}

/// `.` / `..` を字句的に畳みます（実在確認はしません）。
fn normalize_lexically(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

/// `assets/` からの相対パスを `/` 区切りの文字列で返します。
pub fn tree_rel_string(assets_root: &Path, path: &Path) -> Option<String> {
    let relative = path.strip_prefix(assets_root).ok()?;
    let parts: Vec<String> = relative
        .components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect();
    if parts.is_empty() {
        return None;
    }
    Some(parts.join("/"))
}

/// 実配置の相対パスから所属フォルダを取り出します。
pub fn folder_of_tree_path(tree_path: &str) -> &str {
    asset_folder_parent(tree_path)
}

/// ディレクトリ内で衝突しないファイル名を返します。
/// 衝突したら `名前 (2).mp4` のように番号を付けます。参照ファイルは
/// 二重拡張子を保ち、`名前 (2).mp4.esoref` になります。
pub fn unique_file_name(dir: &Path, file_name: &str) -> String {
    if !dir.join(file_name).exists() {
        return file_name.to_string();
    }
    let (stem, suffix) = split_name_suffix(file_name);
    for number in 2.. {
        let candidate = format!("{stem} ({number}){suffix}");
        if !dir.join(&candidate).exists() {
            return candidate;
        }
    }
    unreachable!("unique_file_name always finds a free name")
}

fn split_name_suffix(file_name: &str) -> (String, String) {
    if is_reference_file_name(file_name) {
        let base = asset_name_from_reference(file_name);
        let (stem, extension) = split_extension(base);
        return (stem, format!("{extension}.{REFERENCE_EXTENSION}"));
    }
    split_extension(file_name)
}

fn split_extension(file_name: &str) -> (String, String) {
    match file_name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => {
            (stem.to_string(), format!(".{extension}"))
        }
        _ => (file_name.to_string(), String::new()),
    }
}

/// スキャン・実体化の結果です。`notices` はユーザーへ見せるべき
/// 出来事（UUID 重複の振り直し、読めない参照ファイル、再発見での
/// 付け替え、欠落化など）で、黙ってフォールバックしません。
#[derive(Debug, Default)]
pub struct AssetTreeReport {
    pub notices: Vec<String>,
    pub changed: bool,
}

/// フォルダを実ディレクトリとして作り、ツリーへ加えます。
pub fn create_asset_folder(
    project_dir: &Path,
    registry: &mut AssetRegistry,
    folder: &str,
) -> anyhow::Result<()> {
    let folder = validate_asset_folder(folder)?;
    if folder.is_empty() {
        anyhow::bail!(EsotereelError::InvalidInput("asset folder must not be empty".to_string()));
    }
    let root = ensure_asset_tree(project_dir)?;
    fs::create_dir_all(root.join(&folder))?;
    registry.ensure_folder(&folder)
}

/// フォルダ操作の対象として受け付けられるか検証します。
/// ルートと既定フォルダ `imported` は、インポート先としての意味が
/// 固定されているため改名・移動・削除できません。
fn validate_operable_folder(folder: &str) -> anyhow::Result<String> {
    let folder = validate_asset_folder(folder)?;
    if folder.is_empty() {
        anyhow::bail!(EsotereelError::InvalidInput(format!("the assets root cannot be renamed, moved, or deleted")));
    }
    if folder == DEFAULT_ASSET_FOLDER {
        anyhow::bail!(EsotereelError::InvalidInput(format!("the default asset folder `{DEFAULT_ASSET_FOLDER}` cannot be renamed, moved, or deleted")));
    }
    Ok(folder)
}

fn validate_folder_leaf_name(name: &str) -> anyhow::Result<String> {
    let name = name.trim();
    if name.is_empty() || name.contains('/') || name.contains('\\') || name == "." || name == ".." {
        anyhow::bail!(EsotereelError::InvalidPath(format!("invalid asset folder name `{name}`")));
    }
    Ok(name.to_string())
}

fn is_in_folder_subtree(folder: &str, candidate: &str) -> bool {
    candidate == folder
        || candidate
            .strip_prefix(folder)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// フォルダの実ディレクトリを移動し、レジストリ側の接頭辞も
/// 追随させます。移動先に同名があれば失敗します（黙って混ぜません）。
fn relocate_asset_folder(
    project_dir: &Path,
    registry: &mut AssetRegistry,
    folder: &str,
    new_folder: &str,
) -> anyhow::Result<String> {
    let root = ensure_asset_tree(project_dir)?;
    let source = root.join(folder);
    if !source.is_dir() {
        anyhow::bail!(EsotereelError::InvalidInput(format!("asset folder `{folder}` does not exist")));
    }
    let dest = root.join(new_folder);
    if dest.exists() {
        anyhow::bail!(EsotereelError::InvalidInput(format!("asset folder `{new_folder}` already exists")));
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::rename(&source, &dest)?;
    registry.rename_folder_prefix(&root, folder, new_folder);
    registry.ensure_folder(new_folder)?;
    Ok(new_folder.to_string())
}

/// アセットフォルダを改名します。新しい相対パスを返します。
/// 配下アセットの参照（AssetRef）は変わりません。
pub fn rename_asset_folder(
    project_dir: &Path,
    registry: &mut AssetRegistry,
    folder: &str,
    new_name: &str,
) -> anyhow::Result<String> {
    let folder = validate_operable_folder(folder)?;
    let new_name = validate_folder_leaf_name(new_name)?;
    let parent = asset_folder_parent(&folder);
    let new_folder = join_tree_path(parent, &new_name);
    if new_folder == folder {
        return Ok(folder);
    }
    relocate_asset_folder(project_dir, registry, &folder, &new_folder)
}

/// アセットフォルダを別の親フォルダ配下へ移動します。
/// `dest_parent` が空ならルート直下です。新しい相対パスを返します。
pub fn move_asset_folder(
    project_dir: &Path,
    registry: &mut AssetRegistry,
    folder: &str,
    dest_parent: &str,
) -> anyhow::Result<String> {
    let folder = validate_operable_folder(folder)?;
    let dest_parent = validate_asset_folder(dest_parent)?;
    if is_in_folder_subtree(&folder, &dest_parent) {
        anyhow::bail!(EsotereelError::InvalidInput(format!("asset folder `{folder}` cannot be moved into itself")));
    }
    let leaf = folder
        .rsplit('/')
        .next()
        .ok_or_else(|| anyhow::anyhow!(EsotereelError::InvalidPath(format!("invalid asset folder `{folder}`"))))?;
    let new_folder = join_tree_path(&dest_parent, leaf);
    if new_folder == folder {
        return Ok(folder);
    }
    relocate_asset_folder(project_dir, registry, &folder, &new_folder)
}

/// アセットフォルダを中身ごと削除します。
///
/// 配下アセットの実配置（実体・参照ファイル）と実ディレクトリを
/// 消します。外部素材の参照先そのものは消しません。クリップが
/// 参照しているアセットが配下にあれば、黙って消さず失敗します
/// （単体 Remove と同じ作法）。取り除いたエントリを返します。
pub fn delete_asset_folder(
    project_dir: &Path,
    registry: &mut AssetRegistry,
    folder: &str,
    used: &HashSet<AssetRef>,
) -> anyhow::Result<Vec<AssetEntry>> {
    let folder = validate_operable_folder(folder)?;
    let root = ensure_asset_tree(project_dir)?;
    let dir = root.join(&folder);
    if !dir.is_dir() {
        anyhow::bail!(EsotereelError::InvalidInput(format!("asset folder `{folder}` does not exist")));
    }
    let in_use: Vec<String> = registry
        .iter()
        .filter(|entry| is_in_folder_subtree(&folder, &entry.folder))
        .filter(|entry| used.contains(&entry.id))
        .map(|entry| entry.name.clone())
        .collect();
    if !in_use.is_empty() {
        anyhow::bail!(EsotereelError::InvalidInput(format!("asset folder `{folder}` contains assets still referenced by clips: {}",
            in_use.join(", "))));
    }
    let removed = registry.remove_folder_subtree(&folder);
    fs::remove_dir_all(&dir)?;
    Ok(removed)
}

/// 外部素材の参照ファイルをフォルダ内へ作り、実配置の相対パスを
/// 返します。同じ外部ファイルを複数フォルダへ入れると、参照ファイル
/// ごとに別アセットになります。
pub fn create_reference_file(
    project_dir: &Path,
    folder: &str,
    id: AssetRef,
    target: &Path,
    fingerprint: Option<&AssetFingerprint>,
) -> anyhow::Result<String> {
    let folder = validate_asset_folder(folder)?;
    let root = ensure_asset_tree(project_dir)?;
    let dir = if folder.is_empty() {
        root.clone()
    } else {
        root.join(&folder)
    };
    fs::create_dir_all(&dir)?;
    let asset_name = target
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("asset");
    let file_name = unique_file_name(&dir, &reference_file_name(asset_name));
    let reference = AssetReferenceFile::for_target(project_dir, id, target, fingerprint);
    reference.write_to(&dir.join(&file_name))?;
    Ok(join_tree_path(&folder, &file_name))
}

fn join_tree_path(folder: &str, file_name: &str) -> String {
    if folder.is_empty() {
        file_name.to_string()
    } else {
        format!("{folder}/{file_name}")
    }
}

/// 参照ファイルの参照先を書き換えます（Relink 用）。実配置が参照
/// ファイルでない場合は何もせず `false` を返します。
pub fn update_reference_target(
    project_dir: &Path,
    entry: &AssetEntry,
    target: &Path,
    fingerprint: Option<&AssetFingerprint>,
) -> anyhow::Result<bool> {
    let Some(tree_path) = &entry.tree_path else {
        return Ok(false);
    };
    if !is_reference_file_name(tree_path) {
        return Ok(false);
    }
    let path = assets_dir(project_dir).join(tree_path);
    let reference = AssetReferenceFile::for_target(project_dir, entry.id, target, fingerprint);
    reference.write_to(&path)?;
    Ok(true)
}

/// アセットの実ファイル／参照ファイルを別フォルダへ移動します。
pub fn move_asset_in_tree(
    project_dir: &Path,
    registry: &mut AssetRegistry,
    id: AssetRef,
    dest_folder: &str,
) -> anyhow::Result<()> {
    let dest_folder = validate_asset_folder(dest_folder)?;
    let entry = registry
        .get(id)
        .cloned()
        .ok_or_else(|| anyhow::anyhow!(EsotereelError::InvalidInput(format!("asset {id} not found"))))?;
    let tree_path = entry
        .tree_path
        .clone()
        .ok_or_else(|| anyhow::anyhow!(EsotereelError::InvalidInput(format!("asset {id} has no file in the assets tree"))))?;
    if entry.folder == dest_folder {
        return Ok(());
    }
    let root = ensure_asset_tree(project_dir)?;
    let source = root.join(&tree_path);
    if !source.is_file() {
        anyhow::bail!(EsotereelError::InvalidInput(format!("asset file {} is missing", source.display())));
    }
    let dest_dir = if dest_folder.is_empty() {
        root.clone()
    } else {
        root.join(&dest_folder)
    };
    fs::create_dir_all(&dest_dir)?;
    let file_name = source
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| anyhow::anyhow!(EsotereelError::InvalidInput(format!("asset file {} has no name", source.display()))))?;
    let dest_name = unique_file_name(&dest_dir, file_name);
    let dest = dest_dir.join(&dest_name);
    // テンプレートは付属素材ディレクトリも一緒に移動する。
    let companion = if is_template_file_name(file_name) {
        let source_companion = source.with_file_name(template_assets_dir_name(file_name));
        if source_companion.is_dir() {
            let dest_companion =
                dest_dir.join(template_assets_dir_name(&dest_name));
            if dest_companion.exists() {
                anyhow::bail!(EsotereelError::InvalidInput(format!("template assets folder {} already exists",
                    dest_companion.display())));
            }
            Some((source_companion, dest_companion))
        } else {
            None
        }
    } else {
        None
    };
    fs::rename(&source, &dest)?;
    if let Some((source_companion, dest_companion)) = companion {
        fs::rename(&source_companion, &dest_companion)?;
    }
    let new_tree_path = join_tree_path(&dest_folder, &dest_name);
    if matches!(
        entry.source,
        AssetAvailability::Available(AssetLocation::Managed { .. })
    ) {
        registry.relink(id, AssetLocation::Managed { path: dest })?;
    }
    registry.set_entry_placement(id, dest_folder, Some(new_tree_path))
}

/// アセットの実配置ファイル（実体または参照ファイル）を消します。
/// 外部素材の参照先そのものは消しません。実配置が無ければ何も
/// しません。
pub fn delete_tree_file(project_dir: &Path, entry: &AssetEntry) -> anyhow::Result<()> {
    let Some(tree_path) = &entry.tree_path else {
        return Ok(());
    };
    let path = assets_dir(project_dir).join(tree_path);
    if path.is_file() {
        fs::remove_file(&path)?;
    }
    // テンプレートの付属素材も一緒に消す。
    if let Some(file_name) = path.file_name().and_then(|name| name.to_str()) {
        if is_template_file_name(file_name) {
            let companion = path.with_file_name(template_assets_dir_name(file_name));
            if companion.is_dir() {
                fs::remove_dir_all(&companion)?;
            }
        }
    }
    Ok(())
}

/// `assets/` ツリーを別プロジェクトフォルダへ複製します
/// （名前付き保存用）。既存ファイルは上書きしません。
pub fn copy_asset_tree(from_project: &Path, to_project: &Path) -> anyhow::Result<Vec<String>> {
    let mut notices = Vec::new();
    let source_root = assets_dir(from_project);
    if !source_root.is_dir() {
        return Ok(notices);
    }
    let dest_root = ensure_asset_tree(to_project)?;
    let mut stack = vec![source_root.clone()];
    while let Some(dir) = stack.pop() {
        for item in fs::read_dir(&dir)? {
            let item = item?;
            let path = item.path();
            let Some(relative) = tree_rel_string(&source_root, &path) else {
                continue;
            };
            let dest = dest_root.join(&relative);
            if path.is_dir() {
                fs::create_dir_all(&dest)?;
                stack.push(path);
            } else if path.is_file() {
                if dest.exists() {
                    notices.push(format!(
                        "asset file {relative} already exists at the save destination; kept the existing file"
                    ));
                } else {
                    if let Some(parent) = dest.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    fs::copy(&path, &dest)?;
                }
            }
        }
    }
    Ok(notices)
}

/// 実配置を持たないエントリを `assets/` へ実体化します。
///
/// 旧形式（Managed がサーバーの data_dir 配下、External がレジストリ
/// のみの参照）から開いたときの移行です。素材は失わせません:
/// Managed の実体はコピーし（元の場所のファイルは消しません）、
/// External は参照ファイルを作ります。実体が見つからない Managed は
/// 通知してそのまま残します。
/// ツリー相対パスがテンプレート付属素材ディレクトリ配下かどうかです。
fn tree_path_in_template_assets(tree_path: &str) -> bool {
    tree_path
        .split('/')
        .any(|component| is_template_assets_dir_name(component))
}

/// 付属素材ディレクトリ配下のツリー相対パスから、テンプレートが
/// 置かれているフォルダ（付属ディレクトリの親）を取り出します。
fn template_folder_of_tree_path(tree_path: &str) -> String {
    let mut folder = String::new();
    for component in tree_path.split('/') {
        if is_template_assets_dir_name(component) {
            break;
        }
        if !folder.is_empty() {
            folder.push('/');
        }
        folder.push_str(component);
    }
    folder
}

pub fn materialize_asset_tree(
    project_dir: &Path,
    registry: &mut AssetRegistry,
) -> anyhow::Result<AssetTreeReport> {
    let before = registry.snapshot();
    let root = ensure_asset_tree(project_dir)?;
    let mut notices = Vec::new();
    // 過去の実体化で付属素材ディレクトリ配下が tree_path に入った
    // エントリを治癒します。付属素材はスキャン対象外なので、
    // tree_path を持たせると毎回 Missing 扱いになります。
    let contaminated: Vec<AssetEntry> = registry
        .iter()
        .filter(|entry| {
            entry
                .tree_path
                .as_deref()
                .is_some_and(tree_path_in_template_assets)
        })
        .cloned()
        .collect();
    for entry in contaminated {
        let tree_path = entry.tree_path.clone().unwrap_or_default();
        let folder = template_folder_of_tree_path(&tree_path);
        if matches!(
            entry.source,
            AssetAvailability::Available(AssetLocation::Managed { .. })
        ) {
            registry.relink(
                entry.id,
                AssetLocation::Managed {
                    path: root.join(&tree_path),
                },
            )?;
        }
        registry.set_entry_placement(entry.id, folder, None)?;
        registry.set_derived_state(entry.id, false, entry.size_mismatch);
    }
    let pending: Vec<AssetEntry> = registry
        .iter()
        .filter(|entry| entry.tree_path.is_none())
        .cloned()
        .collect();
    for entry in pending {
        let folder = validate_asset_folder(&entry.folder)
            .unwrap_or_else(|_| DEFAULT_ASSET_FOLDER.to_string());
        let dir = if folder.is_empty() {
            root.clone()
        } else {
            root.join(&folder)
        };
        fs::create_dir_all(&dir)?;
        match &entry.source {
            AssetAvailability::Available(AssetLocation::Managed { path }) => {
                // 素材込みテンプレート展開で登録されたエントリは、実体が
                // 付属素材ディレクトリ配下にありスキャン対象外です。
                // tree_path を持たせず、そのままにします。
                let companion_candidate = path.parent().and_then(|parent| {
                    let dir_name = parent.file_name()?.to_str()?;
                    if !is_template_assets_dir_name(dir_name) {
                        return None;
                    }
                    let file_name = path.file_name()?;
                    Some(dir.join(dir_name).join(file_name))
                });
                if let Some(relative) = tree_rel_string(&root, path) {
                    if !tree_path_in_template_assets(&relative) {
                        let folder = folder_of_tree_path(&relative).to_string();
                        registry.set_entry_placement(entry.id, folder, Some(relative))?;
                    }
                } else if let Some(candidate) =
                    companion_candidate.filter(|candidate| candidate.is_file())
                {
                    // Save As・複製・移動で絶対パスが古くなった場合は、
                    // 現在のプロジェクト側の付属素材へ付け替えます
                    // （通常アセットとしてコピーしません）。
                    registry.relink(
                        entry.id,
                        AssetLocation::Managed { path: candidate },
                    )?;
                } else if path.is_file() {
                    let file_name = path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or(&entry.name);
                    let dest_name = unique_file_name(&dir, file_name);
                    let dest = dir.join(&dest_name);
                    fs::copy(path, &dest)?;
                    notices.push(format!(
                        "moved managed asset {} into the project assets folder",
                        entry.name
                    ));
                    registry.relink(entry.id, AssetLocation::Managed { path: dest })?;
                    registry.set_entry_placement(
                        entry.id,
                        folder,
                        Some(join_tree_path(
                            &registry
                                .get(entry.id)
                                .map(|current| current.folder.clone())
                                .unwrap_or_default(),
                            &dest_name,
                        )),
                    )?;
                } else {
                    notices.push(format!(
                        "managed asset {} was not found at {}; left as missing",
                        entry.name,
                        path.display()
                    ));
                }
            }
            AssetAvailability::Available(AssetLocation::External { path }) => {
                let tree_path = create_reference_file(
                    project_dir,
                    &folder,
                    entry.id,
                    path,
                    entry.fingerprint.as_ref(),
                )?;
                registry.set_entry_placement(entry.id, folder, Some(tree_path))?;
            }
            AssetAvailability::Missing { previous_path } => {
                let tree_path = create_reference_file(
                    project_dir,
                    &folder,
                    entry.id,
                    previous_path,
                    entry.fingerprint.as_ref(),
                )?;
                registry.set_entry_placement(entry.id, folder, Some(tree_path))?;
            }
        }
    }
    let changed = registry.snapshot() != before;
    Ok(AssetTreeReport { notices, changed })
}

/// `assets/` を走査し、実体・参照ファイル・未知ファイル・空フォルダを
/// レジストリへ取り込みます。
///
/// - 実体ファイルの同一性はパスです。リネーム／移動は「消えた＋
///   新しい素材」として扱い、size＋BLAKE3 の完全一致で証明できた
///   場合だけ欠落エントリへ付け替えます（それ以外は手動 Relink）。
/// - 参照ファイルの UUID が重複していたら（コピーされた場合）、
///   片方へ新 UUID を振って別アセットにし、通知します。
/// - 未知ファイルは自動でアセットとして取り込みます。ゴミファイルは
///   除外リストで弾きます。
/// - ツリーから消えた実配置のエントリは導出 Missing にします。
pub fn scan_asset_tree(
    project_dir: &Path,
    registry: &mut AssetRegistry,
) -> anyhow::Result<AssetTreeReport> {
    let before = registry.snapshot();
    let root = ensure_asset_tree(project_dir)?;
    let mut notices = Vec::new();

    let mut folders: Vec<String> = Vec::new();
    let mut files: Vec<PathBuf> = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        let items = match fs::read_dir(&dir) {
            Ok(items) => items,
            Err(error) => {
                notices.push(format!("could not read folder {}: {error}", dir.display()));
                continue;
            }
        };
        for item in items {
            let item = match item {
                Ok(item) => item,
                Err(error) => {
                    notices.push(format!("could not read an entry in {}: {error}", dir.display()));
                    continue;
                }
            };
            let path = item.path();
            let file_type = match item.file_type() {
                Ok(file_type) => file_type,
                Err(error) => {
                    notices.push(format!("could not stat {}: {error}", path.display()));
                    continue;
                }
            };
            if file_type.is_symlink() {
                notices.push(format!("skipped symlinked path {}", path.display()));
                continue;
            }
            if file_type.is_dir() {
                // テンプレートの付属素材ディレクトリはテンプレートの
                // 一部であり、フォルダ・アセットとして取り込まない。
                let dir_name = item.file_name().to_string_lossy().into_owned();
                if is_template_assets_dir_name(&dir_name) {
                    continue;
                }
                if let Some(relative) = tree_rel_string(&root, &path) {
                    folders.push(relative);
                }
                stack.push(path);
            } else if file_type.is_file() {
                let file_name = item.file_name().to_string_lossy().into_owned();
                if !is_junk_file_name(&file_name) {
                    files.push(path);
                }
            }
        }
    }
    files.sort();

    let mut claimed: HashMap<AssetRef, String> = HashMap::new();
    let seen_tree_paths: HashSet<String> = files
        .iter()
        .filter_map(|path| tree_rel_string(&root, path))
        .collect();

    for path in &files {
        let Some(tree_path) = tree_rel_string(&root, path) else {
            continue;
        };
        let folder = folder_of_tree_path(&tree_path).to_string();
        let file_name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();

        if is_reference_file_name(&file_name) {
            scan_reference_file(
                project_dir,
                registry,
                path,
                &tree_path,
                &folder,
                &file_name,
                &mut claimed,
                &mut notices,
            );
        } else {
            scan_managed_file(
                &seen_tree_paths,
                registry,
                path,
                &tree_path,
                &folder,
                &file_name,
                &mut claimed,
                &mut notices,
            );
        }
    }

    // ツリーから消えた実配置は導出 Missing にする。参照ファイルが
    // 戻れば次のスキャンで復帰する。
    let vanished: Vec<AssetEntry> = registry
        .iter()
        .filter(|entry| {
            entry.tree_path.as_ref().is_some_and(|tree_path| {
                !seen_tree_paths.contains(tree_path)
                    && !tree_path_in_template_assets(tree_path)
            })
        })
        .cloned()
        .collect();
    for entry in vanished {
        if !entry.derived_missing {
            notices.push(format!(
                "asset {} is no longer in the assets folder ({})",
                entry.name,
                entry.tree_path.as_deref().unwrap_or_default()
            ));
        }
        registry.set_derived_state(entry.id, true, entry.size_mismatch);
    }

    registry.set_folders(folders);
    let changed = registry.snapshot() != before;
    Ok(AssetTreeReport { notices, changed })
}

#[allow(clippy::too_many_arguments)]
fn scan_reference_file(
    project_dir: &Path,
    registry: &mut AssetRegistry,
    path: &Path,
    tree_path: &str,
    folder: &str,
    file_name: &str,
    claimed: &mut HashMap<AssetRef, String>,
    notices: &mut Vec<String>,
) {
    let mut reference = match AssetReferenceFile::read_from(path) {
        Ok(reference) => reference,
        Err(error) => {
            notices.push(format!(
                "could not read asset reference {tree_path}: {error:#}"
            ));
            return;
        }
    };
    if let Some(other) = claimed.get(&reference.id) {
        if other != tree_path {
            // 参照ファイルのコピーで UUID が重複した。別アセットとして
            // 新 UUID を振り、ファイル側も書き換えて知らせる。
            let new_id = Uuid::new_v4();
            notices.push(format!(
                "asset reference {tree_path} duplicated the id of {other}; assigned a new id and treated it as a separate asset"
            ));
            reference.id = new_id;
            if let Err(error) = reference.write_to(path) {
                notices.push(format!(
                    "could not rewrite duplicated asset reference {tree_path}: {error:#}"
                ));
                return;
            }
        }
    }
    claimed.insert(reference.id, tree_path.to_string());

    let target = reference.resolve_target(project_dir);
    let source = if target.is_file() {
        AssetAvailability::Available(AssetLocation::External { path: target.clone() })
    } else {
        notices.push(format!(
            "asset reference {tree_path} points to a missing file: {}",
            target.display()
        ));
        AssetAvailability::Missing {
            previous_path: target.clone(),
        }
    };
    let fingerprint = reference.fingerprint().or_else(|| {
        fs::metadata(&target).ok().map(|metadata| AssetFingerprint {
            size: metadata.len(),
            hash: None,
        })
    });

    if registry.get(reference.id).is_some() {
        if let Some(entry) = registry.entry_mut(reference.id) {
            entry.source = source;
            entry.folder = folder.to_string();
            entry.tree_path = Some(tree_path.to_string());
            entry.derived_missing = false;
            if entry.fingerprint.is_none() {
                entry.fingerprint = fingerprint;
            }
        }
        let _ = registry.ensure_folder(folder);
    } else {
        let entry = AssetEntry {
            id: reference.id,
            name: asset_name_from_reference(file_name).to_string(),
            source,
            fingerprint,
            folder: folder.to_string(),
            tree_path: Some(tree_path.to_string()),
            position: None,
            derived_missing: false,
            size_mismatch: false,
        };
        if let Err(error) = registry.add(entry) {
            notices.push(format!(
                "could not register asset reference {tree_path}: {error:#}"
            ));
        }
        let _ = registry.ensure_folder(folder);
    }
}

fn scan_managed_file(
    seen_tree_paths: &HashSet<String>,
    registry: &mut AssetRegistry,
    path: &Path,
    tree_path: &str,
    folder: &str,
    file_name: &str,
    claimed: &mut HashMap<AssetRef, String>,
    notices: &mut Vec<String>,
) {
    let existing = registry
        .get_by_tree_path(tree_path)
        .map(|entry| entry.id)
        .or_else(|| {
            registry
                .iter()
                .find(|entry| {
                    matches!(
                        &entry.source,
                        AssetAvailability::Available(AssetLocation::Managed { path: managed })
                            if managed == path
                    )
                })
                .map(|entry| entry.id)
        });
    if let Some(id) = existing {
        claimed.insert(id, tree_path.to_string());
        if let Some(entry) = registry.entry_mut(id) {
            entry.source = AssetAvailability::Available(AssetLocation::Managed {
                path: path.to_path_buf(),
            });
            entry.folder = folder.to_string();
            entry.tree_path = Some(tree_path.to_string());
            entry.derived_missing = false;
        }
        let _ = registry.ensure_folder(folder);
        return;
    }

    // パスが同一性なので、リネーム／移動された実体はここへ来る。
    // size＋hash 完全一致で証明できた欠落エントリが1件だけなら
    // 付け替える（再発見）。曖昧なら新しい素材として取り込む。
    let size = fs::metadata(path).map(|metadata| metadata.len()).ok();
    let candidates: Vec<AssetEntry> = registry
        .iter()
        .filter(|entry| !claimed.contains_key(&entry.id))
        .filter(|entry| {
            entry.is_missing()
                || entry
                    .tree_path
                    .as_ref()
                    .is_some_and(|tree_path| !seen_tree_paths.contains(tree_path))
        })
        .filter(|entry| {
            entry.fingerprint.as_ref().is_some_and(|fingerprint| {
                Some(fingerprint.size) == size && fingerprint.hash.is_some()
            })
        })
        .cloned()
        .collect();
    if !candidates.is_empty() {
        match hash_file_blake3(path) {
            Ok(hash) => {
                let matches: Vec<&AssetEntry> = candidates
                    .iter()
                    .filter(|entry| {
                        entry
                            .fingerprint
                            .as_ref()
                            .and_then(|fingerprint| fingerprint.hash)
                            == Some(hash)
                    })
                    .collect();
                if matches.len() == 1 {
                    let id = matches[0].id;
                    notices.push(format!(
                        "asset {} was found again at {tree_path} and relinked",
                        matches[0].name
                    ));
                    claimed.insert(id, tree_path.to_string());
                    if let Some(entry) = registry.entry_mut(id) {
                        entry.source = AssetAvailability::Available(AssetLocation::Managed {
                            path: path.to_path_buf(),
                        });
                        entry.folder = folder.to_string();
                        entry.tree_path = Some(tree_path.to_string());
                        entry.derived_missing = false;
                        entry.size_mismatch = false;
                    }
                    let _ = registry.ensure_folder(folder);
                    return;
                }
                if matches.len() > 1 {
                    notices.push(format!(
                        "{tree_path} matches {} missing assets by size and hash; imported as a new asset instead of guessing",
                        matches.len()
                    ));
                }
            }
            Err(error) => {
                notices.push(format!("could not hash {tree_path}: {error}"));
            }
        }
    }

    let id = Uuid::new_v4();
    claimed.insert(id, tree_path.to_string());
    let entry = AssetEntry {
        id,
        name: file_name.to_string(),
        source: AssetAvailability::Available(AssetLocation::Managed {
            path: path.to_path_buf(),
        }),
        fingerprint: size.map(|size| AssetFingerprint { size, hash: None }),
        folder: folder.to_string(),
        tree_path: Some(tree_path.to_string()),
        position: None,
        derived_missing: false,
        size_mismatch: false,
    };
    if let Err(error) = registry.add(entry) {
        notices.push(format!("could not import {tree_path}: {error:#}"));
    }
    let _ = registry.ensure_folder(folder);
}

#[cfg(test)]
#[path = "../../tests/unit/project/asset_tree_tests.rs"]
mod tests;
