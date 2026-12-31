//! プロジェクトの保存（書き込み）です。

use std::collections::HashSet;
use std::collections::{BTreeMap, HashMap};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use rkyv::{Archive, CheckBytes, bytecheck};
use thiserror::Error;
use uuid::Uuid;

use crate::project::asset::AssetRegistry;
use crate::project::chunk::{ChunkId, ChunkState, chunk_start};
use crate::project::clip::Clip;
use crate::project::ids::{ClipId, LayerId, TimelineId};
use crate::project::layer::LayerMeta;
use crate::project::layer_outline::LayerOutline;
use crate::project::project::Project;
use crate::project::size::Resolution;
use crate::project::timeline::Timeline;

use super::format::{
    CURRENT_PROJECT_VERSION, ChunkClip, ChunkFile, ChunkManifestEntry, OverviewFile, PROJECT_FILE,
    Placement, ProjectFile, SaveError, TIMELINE_CHUNKS_DIR, TIMELINE_FILE, TIMELINE_OVERVIEW_FILE,
    TIMELINES_DIR, TimelineFile, format_chunk_save_file, overview_fingerprint,
};
use super::fsutil::{existing_chunk_sizes, remove_stale_chunks, write_atomic};

/// フォルダ形式で保存。無ければディレクトリ作成。実ファイル先行、
/// 最後の `project.json` 差し替えがコミットポイント。各ファイルは
/// 一時ファイル経由の原子書き込み
pub fn save_project(project: &Project, dir: &Path) -> Result<(), SaveError> {
    // 先に全ファイルの内容を直列化する。直列化に失敗しても
    // ディスクには何も書かれていない状態を保つ。
    let timeline_files = project
        .iter_timelines()
        .map(|(&id, timeline)| {
            let chunks_dir = dir
                .join(TIMELINES_DIR)
                .join(id.to_string())
                .join(TIMELINE_CHUNKS_DIR);
            let existing = existing_chunk_sizes(&chunks_dir);
            build_timeline_files(id, timeline, &existing)
        })
        .collect::<Result<Vec<BuiltTimelineFiles>, SaveError>>()?;
    let project_file = ProjectFile {
        version: CURRENT_PROJECT_VERSION,
        id: project.id(),
        timelines: project.iter_timelines().map(|(&id, _)| id).collect(),
        assets: serde_json::to_value(&*project.assets())?,
        desired_default_level: project.desired_default_level(),
        settings: project.settings(),
    };

    fs::create_dir_all(dir)?;
    // アセットの実ディレクトリ（assets/imported）も用意する。
    fs::create_dir_all(
        dir.join(crate::project::asset_tree::ASSETS_DIR)
            .join(crate::project::asset::DEFAULT_ASSET_FOLDER),
    )?;
    for built in &timeline_files {
        let (timeline_file, overview, chunks, preserved) = (
            &built.timeline_file,
            &built.overview,
            &built.chunks,
            &built.preserved,
        );
        let timeline_dir = dir.join(TIMELINES_DIR).join(timeline_file.id.to_string());
        let chunks_dir = timeline_dir.join(TIMELINE_CHUNKS_DIR);
        fs::create_dir_all(&chunks_dir)?;

        for (index, text) in chunks {
            let path = chunks_dir.join(format_chunk_save_file(*index));
            write_atomic(&path, text)?;
        }
        // 保存先にファイルが無い未読みチャンクは、現在のストアから
        // 実体を読まずに複製する。複製サイズがマニフェストと食い違えば
        // コミットポイント（project.json 差し替え）前に失敗させる。
        for (index, expected_size) in &built.copies {
            let path = chunks_dir.join(format_chunk_save_file(*index));
            let copied = project
                .timeline_ref(timeline_file.id)
                .and_then(|timeline| timeline.chunk_store())
                .and_then(|store| store.copy_preserved_chunk(*index, &path))
                .ok_or_else(|| {
                    SaveError::Invalid(format!("chunk {index} cannot be copied from its store"))
                })?
                .map_err(|error| {
                    SaveError::Invalid(format!("failed to copy chunk {index}: {error:#}"))
                })?;
            if copied != *expected_size {
                return Err(SaveError::Invalid(format!(
                    "copied chunk {index} size {copied} differs from manifest {expected_size}"
                )));
            }
        }
        // 書き換えたチャンクと、ファイルを引き継ぐチャンクは残す。
        let mut live: HashSet<ChunkId> = chunks.iter().map(|(index, _)| *index).collect();
        live.extend(preserved.iter().copied());
        remove_stale_chunks(&chunks_dir, live);
        write_atomic(
            &timeline_dir.join(TIMELINE_OVERVIEW_FILE),
            &serde_json::to_string_pretty(overview)?,
        )?;
        write_atomic(
            &timeline_dir.join(TIMELINE_FILE),
            &serde_json::to_string_pretty(timeline_file)?,
        )?;
    }

    // コミットポイント: ここまで成功してから project.json を差し替える。
    write_atomic(
        &dir.join(PROJECT_FILE),
        &serde_json::to_string_pretty(&project_file)?,
    )?;
    Ok(())
}

/// 1タイムライン分の保存ファイル内容です。
struct BuiltTimelineFiles {
    timeline_file: TimelineFile,
    overview: OverviewFile,
    /// 書き直すチャンクの（連番、直列化済み JSON）。
    /// マニフェストの `file_size` と一致させるため、直列化はここで
    /// 1回だけ行います。
    chunks: Vec<(ChunkId, String)>,
    /// 保存先に既にあるファイルを引き継ぐチャンクの一覧。
    preserved: Vec<ChunkId>,
    /// 現在のストアから実体を読まずに複製するチャンクと、その
    /// バイト数（マニフェストの `file_size` と一致させる）。
    copies: Vec<(ChunkId, u64)>,
}

/// 1タイムライン分の保存ファイル内容を組み立てる
///
/// チャンク書き直しは変更あり／保存先に無い読み込み済みチャンクのみ。
/// アンロード中は保存先ファイルを引継ぎ、無ければ現ストアから実体を
/// 読まずに複製（別フォルダ保存・オートセーブ用）。複製不可は見える失敗。
/// 配置は常駐のため引継ぎ分も overview・マニフェストに残る。削除済み
/// レイヤーの配置が残る引継ぎチャンクは `deleted_clips` に記録して
/// 読み込み側でスキップ（overview と食い違って開き直せなくなるため）
fn build_timeline_files(
    id: TimelineId,
    timeline: &Timeline,
    existing_chunks: &HashMap<ChunkId, u64>,
) -> Result<BuiltTimelineFiles, SaveError> {
    let mut placements: Vec<Placement> = Vec::new();
    let mut chunks: BTreeMap<ChunkId, Vec<ChunkClip>> = BTreeMap::new();
    // ファイルを引き継ぐチャンクと、そのマニフェスト用の max_end。
    // 値は (max_end, ストアから複製する場合のバイト数)。
    let mut preserved: BTreeMap<ChunkId, (i64, Option<u64>)> = BTreeMap::new();
    // チャンクごとに書き直すかどうかの判定キャッシュ。
    let mut rewrite: BTreeMap<ChunkId, bool> = BTreeMap::new();
    // チャンクごとの削除済みレイヤーのクリップ ID。
    let mut deleted_clips: BTreeMap<ChunkId, Vec<ClipId>> = BTreeMap::new();
    let kind_table = timeline.kind_table();

    for (clip_id, placement) in timeline.iter_placements() {
        // 削除済みレイヤーに残った配置は、従来（レイヤー駆動の走査）と同じく
        // 保存対象から外れる。ただし、引き継ぐチャンクのファイルには実体が
        // 残るため、マニフェストへ記録できるよう ID を控えておく。
        if timeline.get_layer(placement.layer_id).is_none() {
            deleted_clips
                .entry(timeline.chunk_of(placement.position))
                .or_default()
                .push(clip_id);
            continue;
        }
        let owner = timeline.chunk_of(placement.position);
        let rewrite_chunk = match rewrite.get(&owner) {
            Some(&flag) => flag,
            None => {
                let Some(info) = timeline.chunk_save_info(owner) else {
                    return Err(SaveError::Invalid(format!(
                        "clip {clip_id} placement references missing chunk {owner}"
                    )));
                };
                let exists = existing_chunks.contains_key(&owner);
                // 未読みで保存先にもファイルが無いチャンクは、現在の
                // ストアから複製できる場合だけ引き継げる。
                let copy_size = if info.state != ChunkState::Loaded && !exists {
                    match timeline
                        .chunk_store()
                        .and_then(|store| store.preserved_chunk_size(owner))
                    {
                        Some(size) => Some(size),
                        None => {
                            return Err(SaveError::Invalid(format!(
                                "clip {clip_id} is in an unloaded chunk and neither the destination nor the current store has a file for chunk {owner}; load it before saving"
                            )));
                        }
                    }
                } else {
                    None
                };
                // 読み込み済みで変更があるか、保存先にファイルが無ければ
                // 実体から書き直す。それ以外はファイルを引き継ぐ。
                let flag = info.state == ChunkState::Loaded && (info.is_dirty || !exists);
                if !flag {
                    preserved.insert(owner, (info.max_end, copy_size));
                }
                rewrite.insert(owner, flag);
                flag
            }
        };
        if rewrite_chunk {
            let Some(clip) = timeline.get_clip(clip_id) else {
                return Err(SaveError::Invalid(format!(
                    "clip {clip_id} body is missing in a loaded chunk"
                )));
            };
            match kind_table.resolve(placement.kind) {
                Some(kind) if kind.full() == clip.kind_id.full() => {}
                _ => {
                    return Err(SaveError::Invalid(format!(
                        "clip {clip_id} kind mismatch between placement and body"
                    )));
                }
            }
            // 配置と実体の位置が食い違う場合は、実体を優先する。
            // Timeline の移動操作は配置と実体を同時に更新するため、公開
            // API 経由では食い違いは起きない想定の防御的な処理。
            placements.push(Placement {
                clip: clip_id,
                layer: placement.layer_id,
                position: clip.position,
                duration: clip.duration,
                kind_id: clip.kind_id.full().to_string(),
            });
            chunks
                .entry(timeline.chunk_of(clip.position))
                .or_default()
                .push(ChunkClip {
                    layer: placement.layer_id,
                    clip: clip.clone(),
                });
        } else {
            // 引き継ぐチャンクのクリップは、常駐する配置から overview へ残す。
            let Some(kind) = kind_table.resolve(placement.kind) else {
                return Err(SaveError::Invalid(format!(
                    "clip {clip_id} kind not found in the kind table"
                )));
            };
            placements.push(Placement {
                clip: clip_id,
                layer: placement.layer_id,
                position: placement.position,
                duration: placement.duration,
                kind_id: kind.full().to_string(),
            });
        }
    }
    // 決定性を保つため、配置はレイヤー・位置順、チャンク内は位置・ID 順に並べる。
    placements.sort_by_key(|p| (p.layer, p.position, p.clip));

    let mut chunk_files = Vec::new();
    let mut manifest: BTreeMap<ChunkId, ChunkManifestEntry> = BTreeMap::new();
    for (index, mut clips) in chunks {
        clips.sort_by_key(|c| (c.clip.position, c.clip.id));
        let start = chunk_start(index, timeline.chunk_ticks()).ok_or_else(|| {
            SaveError::Invalid(format!("chunk {index} start overflows"))
        })?;
        let max_end = clips
            .iter()
            .map(|c| c.clip.position + c.clip.duration)
            .max()
            .unwrap_or(start);
        let text = serde_json::to_string_pretty(&ChunkFile {
            index,
            start,
            clips,
        })?;
        manifest.insert(
            index,
            ChunkManifestEntry {
                index,
                start,
                max_end,
                // 書き直したファイルに削除済み実体は含まれない。
                deleted_clips: Vec::new(),
                file_size: Some(text.len() as u64),
            },
        );
        chunk_files.push((index, text));
    }
    // 引継ぎチャンクは常駐情報の max_end でマニフェストへ。削除済み実体は
    // deleted_clips に記録して読み込みでスキップ。記録は今回分と遅延常駐分の
    // 和集合（未読み保存でフラグが消えて復活しないため）。実体書き込み済み
    // チャンクのエントリが優先
    for (index, (max_end, copy_size)) in &preserved {
        let mut deleted = deleted_clips.get(index).cloned().unwrap_or_default();
        deleted.extend(timeline.deleted_clips_in_chunk(*index).iter().copied());
        deleted.sort_unstable();
        deleted.dedup();
        let start = chunk_start(*index, timeline.chunk_ticks()).ok_or_else(|| {
            SaveError::Invalid(format!("chunk {index} start overflows"))
        })?;
        manifest.entry(*index).or_insert(ChunkManifestEntry {
            index: *index,
            start,
            max_end: *max_end,
            deleted_clips: deleted,
            file_size: copy_size.or_else(|| existing_chunks.get(index).copied()),
        });
    }

    // 決定性を保つため、レイヤーは ID 順に並べる（`layers` は HashMap 由来で順序不定）。
    let mut layers = timeline.layers_meta();
    layers.sort_by_key(|layer| layer.id);

    let fingerprint = overview_fingerprint(&placements);
    let timeline_file = TimelineFile {
        id,
        tps: timeline.tps(),
        resolution: timeline.resolution(),
        layers,
        outline: timeline.outline.clone(),
        chunk_ticks: timeline.chunk_ticks(),
        chunks: manifest.into_values().collect(),
        overview_fingerprint: Some(fingerprint),
    };
    let overview = OverviewFile { placements };
    let preserved_ids: Vec<ChunkId> = preserved.keys().copied().collect();
    let copies: Vec<(ChunkId, u64)> = preserved
        .iter()
        .filter_map(|(index, (_, copy_size))| copy_size.map(|size| (*index, size)))
        .collect();
    Ok(BuiltTimelineFiles {
        timeline_file,
        overview,
        chunks: chunk_files,
        preserved: preserved_ids,
        copies,
    })
}
