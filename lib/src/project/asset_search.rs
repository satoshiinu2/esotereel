//! 欠落アセットの再発見検索です。
//!
//! 検索ルート配下を走査し、fingerprint（size + BLAKE3 hash）と
//! 照合します。size が事前フィルタで、size が一致した候補だけ
//! ハッシュします。size と hash の両方が一致した候補は同一
//! ファイルの証明になるため自動 relink でき、それ以外（名前だけ
//! 一致、hash 不一致など）は弱い候補としてユーザー確認に回します。

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

use crate::{
    project::{asset::AssetEntry, ids::AssetRef},
    util::hash::hash_file_blake3,
};

/// 検索の上限です。巨大なツリーで無限に走査・ハッシュしないための
/// 安全弁で、上限に達したらそこまでの結果で打ち切ります。
#[derive(Debug, Clone, Copy)]
pub struct SearchLimits {
    /// ルートからの最大深さ（ルート直下が 1）。
    pub max_depth: usize,
    /// 走査するファイル数の上限（全ルート合計）。
    pub max_files: usize,
    /// 1アセットあたりハッシュする候補数の上限。
    pub max_hash_candidates: usize,
    /// 1アセットあたり返す弱い候補数の上限。
    pub max_weak_candidates: usize,
}

impl Default for SearchLimits {
    fn default() -> Self {
        Self {
            max_depth: 8,
            max_files: 200_000,
            max_hash_candidates: 64,
            max_weak_candidates: 20,
        }
    }
}

/// 候補の確からしさです。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CandidateKind {
    /// size と hash が完全一致した同一ファイルです。
    Exact,
    /// 名前などが一致するが、同一ファイルとは証明できていません。
    Weak,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundCandidate {
    pub path: PathBuf,
    pub kind: CandidateKind,
}

/// 1アセット分の検索結果です。`candidates` は Exact を先に、
/// 決定的な順序（パスの短さ、次に辞書順）で並びます。
#[derive(Debug, Clone)]
pub struct AssetSearchMatches {
    pub asset_id: AssetRef,
    pub candidates: Vec<FoundCandidate>,
}

impl AssetSearchMatches {
    pub fn exact(&self) -> Vec<&Path> {
        self.candidates
            .iter()
            .filter(|candidate| candidate.kind == CandidateKind::Exact)
            .map(|candidate| candidate.path.as_path())
            .collect()
    }

    pub fn weak(&self) -> Vec<&Path> {
        self.candidates
            .iter()
            .filter(|candidate| candidate.kind == CandidateKind::Weak)
            .map(|candidate| candidate.path.as_path())
            .collect()
    }
}

/// 欠落アセット群を検索ルート配下から探します。
///
/// ルートは重複・包含を許し、同じファイルは1回だけ数えます。
/// シンボリックリンクは辿りません（循環回避）。読めない
/// ディレクトリは黙って飛ばします。
pub fn search_missing_assets(
    targets: &[AssetEntry],
    roots: &[PathBuf],
    limits: SearchLimits,
) -> Vec<AssetSearchMatches> {
    let files = collect_files(roots, limits);
    targets
        .iter()
        .map(|target| AssetSearchMatches {
            asset_id: target.id,
            candidates: match_target(target, &files, limits),
        })
        .collect()
}

/// 候補パス1件を fingerprint と照合します。
///
/// 接頭辞リマップで得た候補の検証にも使います。証明できない
/// ものは `Weak`、無関係なものは `None` です。
pub fn verify_candidate(
    path: &Path,
    target: &AssetEntry,
) -> Option<CandidateKind> {
    let metadata = std::fs::metadata(path).ok()?;
    if !metadata.is_file() {
        return None;
    }
    classify(path, metadata.len(), target, true)
}

/// 接頭辞リマップの候補パスを計算します。
///
/// フォルダごと移動した場合、1件見つかれば残りの欠落アセットも
/// 同じ接頭辞置換で見つかるはずです。`found_previous` と
/// `other_previous` の共通祖先を基準に、`found_new` 側の対応する
/// 祖先へ置き換えたパスを返します。共通祖先がルートだけの場合は
/// 推測が効かないため `None` です。
pub fn prefix_remap_candidate(
    found_previous: &Path,
    found_new: &Path,
    other_previous: &Path,
) -> Option<PathBuf> {
    let found_dir = found_previous.parent()?;
    let other_dir = other_previous.parent()?;
    let new_dir = found_new.parent()?;
    let file_name = other_previous.file_name()?;

    let found_components: Vec<_> = found_dir.components().collect();
    let other_components: Vec<_> = other_dir.components().collect();
    let common = found_components
        .iter()
        .zip(&other_components)
        .take_while(|(a, b)| a == b)
        .count();
    // ルート（"/" 等）だけの共通では置換の根拠にならない。
    if common <= 1 {
        return None;
    }
    let found_suffix_len = found_components.len() - common;
    let new_components: Vec<_> = new_dir.components().collect();
    if new_components.len() < found_suffix_len {
        return None;
    }
    let mut candidate = PathBuf::new();
    for component in &new_components[..new_components.len() - found_suffix_len] {
        candidate.push(component.as_os_str());
    }
    for component in &other_components[common..] {
        candidate.push(component.as_os_str());
    }
    candidate.push(file_name);
    Some(candidate)
}

struct ScannedFile {
    path: PathBuf,
    size: u64,
}

fn collect_files(roots: &[PathBuf], limits: SearchLimits) -> Vec<ScannedFile> {
    let mut files = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    for root in roots {
        collect_from(root, 1, limits, &mut seen, &mut files);
        if files.len() >= limits.max_files {
            break;
        }
    }
    files
}

fn collect_from(
    dir: &Path,
    depth: usize,
    limits: SearchLimits,
    seen: &mut HashSet<PathBuf>,
    files: &mut Vec<ScannedFile>,
) {
    if depth > limits.max_depth || files.len() >= limits.max_files {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if files.len() >= limits.max_files {
            return;
        }
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            collect_from(&path, depth + 1, limits, seen, files);
        } else if file_type.is_file() && seen.insert(path.clone()) {
            if let Ok(metadata) = entry.metadata() {
                files.push(ScannedFile {
                    path,
                    size: metadata.len(),
                });
            }
        }
    }
}

fn match_target(
    target: &AssetEntry,
    files: &[ScannedFile],
    limits: SearchLimits,
) -> Vec<FoundCandidate> {
    let previous_name = target.path().file_name().map(|name| name.to_os_string());
    let name_matches = |file: &ScannedFile| {
        previous_name.is_some()
            && file.path.file_name().map(|name| name.to_os_string()) == previous_name
    };

    // ハッシュ対象は size 一致候補だけ。名前一致を優先して上限まで。
    let mut hash_candidates: Vec<&ScannedFile> = files
        .iter()
        .filter(|file| {
            target
                .fingerprint
                .as_ref()
                .is_some_and(|fingerprint| fingerprint.size == file.size)
        })
        .collect();
    hash_candidates.sort_by_key(|file| !name_matches(file));
    hash_candidates.truncate(limits.max_hash_candidates);
    let hash_candidate_paths: HashSet<&Path> = hash_candidates
        .iter()
        .map(|file| file.path.as_path())
        .collect();

    let mut exact = Vec::new();
    let mut weak = Vec::new();
    for file in files {
        let may_hash = hash_candidate_paths.contains(file.path.as_path());
        match classify(&file.path, file.size, target, may_hash) {
            Some(CandidateKind::Exact) => exact.push(file.path.clone()),
            Some(CandidateKind::Weak) => weak.push(file.path.clone()),
            None => {}
        }
    }
    // 決定的な順序: パスの短さ、次に辞書順。
    let deterministic = |a: &PathBuf, b: &PathBuf| {
        a.as_os_str()
            .len()
            .cmp(&b.as_os_str().len())
            .then_with(|| a.cmp(b))
    };
    exact.sort_by(deterministic);
    weak.sort_by(deterministic);
    weak.truncate(limits.max_weak_candidates);

    exact
        .into_iter()
        .map(|path| FoundCandidate {
            path,
            kind: CandidateKind::Exact,
        })
        .chain(weak.into_iter().map(|path| FoundCandidate {
            path,
            kind: CandidateKind::Weak,
        }))
        .collect()
}

/// 候補1件の分類です。`may_hash` が偽の場合はハッシュせず、
/// size 一致だけでは証明にならないため名前一致の弱い候補に
/// 落とします。
fn classify(
    path: &Path,
    size: u64,
    target: &AssetEntry,
    may_hash: bool,
) -> Option<CandidateKind> {
    let name_match = path.file_name() == target.path().file_name()
        && target.path().file_name().is_some();
    let Some(fingerprint) = &target.fingerprint else {
        // fingerprint が無ければ名前だけが手がかり。
        return name_match.then_some(CandidateKind::Weak);
    };
    if fingerprint.size != size {
        // サイズが違えば同一ファイルではない。名前が合えば
        // 差し替え候補として確認に回す。
        return name_match.then_some(CandidateKind::Weak);
    }
    match fingerprint.hash {
        Some(expected) if may_hash => match hash_file_blake3(path) {
            Ok(actual) if actual == expected => Some(CandidateKind::Exact),
            // hash 不一致は別ファイル。名前が合えば確認候補。
            _ => name_match.then_some(CandidateKind::Weak),
        },
        // hash 未計算、またはハッシュ上限で証明できていない。
        _ => name_match.then_some(CandidateKind::Weak),
    }
}

#[cfg(test)]
#[path = "../../tests/unit/project/asset_search_tests.rs"]
mod tests;
