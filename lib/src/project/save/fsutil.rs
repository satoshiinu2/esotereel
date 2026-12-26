//! 事前確認・バックアップ・チャンクファイルの後片付けです。

use std::collections::{BTreeMap, HashMap};
use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use rkyv::{Archive, CheckBytes, bytecheck};
use thiserror::Error;
use uuid::Uuid;

use crate::project::asset::AssetRegistry;
use crate::project::chunk::{CHUNK_TICKS, ChunkId, ChunkState, chunk_of};
use crate::project::clip::Clip;
use crate::project::ids::{ClipId, LayerId, TimelineId};
use crate::project::layer::LayerMeta;
use crate::project::layer_outline::LayerOutline;
use crate::project::project::Project;
use crate::project::size::Resolution;
use crate::project::timeline::Timeline;


use super::format::{CURRENT_PROJECT_VERSION, ProjectFile, ProjectVersion, SaveError, VersionStatus};

/// `project.json` だけを読んで、バージョンとプロジェクト ID を返します。
///
/// プロジェクトを開く前の事前確認（バージョン警告の段階判定）用です。
/// 本体は読み込みません。
pub fn inspect_project(dir: &Path) -> Result<(ProjectVersion, VersionStatus, Uuid), SaveError> {
    let text = fs::read_to_string(dir.join("project.json"))?;
    let file: ProjectFile = serde_json::from_str(&text)?;
    let status = file.version.status_against(CURRENT_PROJECT_VERSION);
    Ok((file.version, status, file.id))
}

/// プロジェクトフォルダのバックアップを、同じ親フォルダ内に
/// `<フォルダ名>.backup-<UNIX ミリ秒>` として複製し、そのパスを返します。
///
/// 新しいバージョンのプロジェクトを古い読み取り側で開く前の保険です。
pub fn backup_project_folder(dir: &Path) -> Result<PathBuf, SaveError> {
    let name = dir
        .file_name()
        .ok_or_else(|| SaveError::Invalid(format!("invalid project folder {}", dir.display())))?
        .to_string_lossy();
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let parent = dir.parent().unwrap_or_else(|| Path::new("."));
    let mut candidate = parent.join(format!("{name}.backup-{millis}"));
    let mut sequence = 0u32;
    while candidate.exists() {
        sequence += 1;
        candidate = parent.join(format!("{name}.backup-{millis}-{sequence}"));
    }
    copy_dir_recursive(dir, &candidate)?;
    Ok(candidate)
}

/// ディレクトリを再帰的に複製します。
pub fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), SaveError> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let target = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_recursive(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// `path` へ一時ファイル＋リネームで原子書き込みします。
pub(crate) fn write_atomic(path: &Path, text: &str) -> Result<(), SaveError> {
    let tmp_path = tmp_path_for(path);
    fs::write(&tmp_path, text)?;
    fs::rename(&tmp_path, path)?;
    Ok(())
}

/// `<n>.json` 形式のチャンクファイル名から連番を取り出します。
pub(super) fn parse_chunk_file_index(name: &OsStr) -> Option<ChunkId> {
    name.to_str()
        .and_then(|n| n.strip_suffix(".json"))
        .and_then(|stem| stem.parse::<ChunkId>().ok())
}

/// 保存先のチャンクフォルダに既にあるチャンクファイルの連番と
/// バイト数を集めます。フォルダが無い場合は空です。
pub(super) fn existing_chunk_sizes(chunks_dir: &Path) -> HashMap<ChunkId, u64> {
    let mut out = HashMap::new();
    let Ok(entries) = fs::read_dir(chunks_dir) else {
        return out;
    };
    for entry in entries.flatten() {
        if let Some(index) = parse_chunk_file_index(&entry.file_name()) {
            if let Ok(metadata) = entry.metadata() {
                out.insert(index, metadata.len());
            }
        }
    }
    out
}

/// マニフェストに無い古いチャンクファイルを消します。
///
/// 保存後に残った古いチャンクはロードでは読まれませんが、フォルダ内に
/// 溜まり続けるため掃除します。削除に失敗しても保存自体は成功しているので、
/// 警告ログに留めます。
pub(super) fn remove_stale_chunks(chunks_dir: &Path, live: HashSet<i64>) {
    let Ok(entries) = fs::read_dir(chunks_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Some(index) = parse_chunk_file_index(&entry.file_name()) else {
            continue;
        };
        if live.contains(&index) {
            continue;
        }
        if let Err(e) = fs::remove_file(entry.path()) {
            log::warn!(
                "save: failed to remove stale chunk file {}: {e}",
                entry.path().display()
            );
        }
    }
}

/// 保存用の一時ファイルパス（対象と同一ディレクトリ、`*.tmp` 付け替え）です。
pub(super) fn tmp_path_for(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(".tmp");
    path.with_file_name(name)
}

