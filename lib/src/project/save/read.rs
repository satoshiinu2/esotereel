//! プロジェクトの読み込み（遅延読み込みと overview 復旧）です。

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


use super::format::{
    CURRENT_PROJECT_VERSION, ChunkManifestEntry, LoadedProject, OverviewFile, Placement,
    ProjectFile, PROJECT_FILE, SaveError, TIMELINES_DIR, TIMELINE_CHUNKS_DIR, TIMELINE_FILE,
    TIMELINE_OVERVIEW_FILE, TimelineFile, format_chunk_save_file, overview_fingerprint,
};
use super::format::ChunkFile;
use super::fsutil::{existing_chunk_sizes, parse_chunk_file_index};

/// `dir` からプロジェクトを読み込みます。
///
/// 配置は overview から復元し、クリップ実体は遅延読み込みします
/// （実体はチャンクストア経由でオンデマンドに読み込まれます）。
/// overview が欠落・破損・古い場合は、全実体を読むフォールバックに
/// なります。`IdGenerator` は保存されないためリセットし、読み込んだ
/// 全 ID を `observe_*` で引き上げます（`Project::from_loaded` を参照）。
pub fn load_project(dir: &Path) -> Result<LoadedProject, SaveError> {
    let text = fs::read_to_string(dir.join(PROJECT_FILE))?;
    let file: ProjectFile = serde_json::from_str(&text)?;

    // 1.1.0 より古い形式はメディア source が文字列で、現行の
    // AssetRef 表現とは互換が無いため明示的に拒否する。major が
    // 新しいファイルは拒否せず `NewerMajor` として読み込み、強い
    // 警告は呼び出し側（開く前の確認・バックアップ）に任せる。
    if file.version.major < CURRENT_PROJECT_VERSION.major
        || (file.version.major == 1 && file.version.minor < 1)
    {
        return Err(SaveError::UnsupportedVersion {
            found: file.version,
            supported: super::format::ProjectVersion {
                major: 1,
                minor: 1,
                revision: 0,
            },
        });
    }
    let status = file.version.status_against(CURRENT_PROJECT_VERSION);
    let assets: AssetRegistry = serde_json::from_value(file.assets)?;

    let mut seen_timelines = HashSet::new();
    let mut timelines = BTreeMap::new();

    for timeline_id in &file.timelines {
        if !seen_timelines.insert(*timeline_id) {
            return Err(SaveError::Invalid(format!(
                "duplicate timeline {timeline_id} in manifest"
            )));
        }
        let timeline = load_timeline(dir, *timeline_id)?;
        timelines.insert(*timeline_id, timeline);
    }

    let mut project = Project::from_loaded(file.id, timelines, assets);
    // 遅延読み込みした実体の取得元として、開いたフォルダの
    // チャンクストアを付けておく（保存先が変わったら付け直す）。
    project.attach_folder_chunk_stores(dir);
    Ok(LoadedProject {
        project,
        version: file.version,
        status,
    })
}

/// 1タイムライン分のファイルを読み込み、`Timeline` を組み立てます。
///
/// まず遅延読み込み（配置だけ復元し、実体は未読み）を試み、overview が
/// 欠落・破損・古い場合は全実体を読むフォールバックで組み立てます。
fn load_timeline(dir: &Path, timeline_id: TimelineId) -> Result<Timeline, SaveError> {
    let timeline_dir = dir.join(TIMELINES_DIR).join(timeline_id.to_string());
    let timeline_file: TimelineFile =
        serde_json::from_str(&fs::read_to_string(timeline_dir.join(TIMELINE_FILE))?)?;
    if timeline_file.id != timeline_id {
        return Err(SaveError::Invalid(format!(
            "timeline file id {} does not match manifest id {timeline_id}",
            timeline_file.id
        )));
    }

    let mut timeline = Timeline::new_empty(timeline_id, timeline_file.tps);
    timeline.resolution = timeline_file
        .resolution
        .valid_or(Timeline::DEFAULT_RESOLUTION);
    timeline.outline = timeline_file.outline.clone();

    let mut seen_layers = HashSet::new();
    for layer_meta in &timeline_file.layers {
        if !seen_layers.insert(layer_meta.id) {
            return Err(SaveError::Invalid(format!(
                "duplicate layer {} in timeline {timeline_id}",
                layer_meta.id
            )));
        }
        timeline.apply_layer_meta(layer_meta.clone());
    }
    for layer_id in timeline.outline.iter_execution_order() {
        if timeline.get_layer(layer_id).is_none() {
            return Err(SaveError::Invalid(format!(
                "outline references missing layer {layer_id}"
            )));
        }
    }

    if try_lazy_load(&timeline_dir, &timeline_file, &mut timeline) {
        return Ok(timeline);
    }
    load_timeline_bodies(&timeline_dir, &timeline_file, &mut timeline)?;
    Ok(timeline)
}

/// 遅延読み込みを試みます。配置だけを overview から復元し、実体は
/// 未読みのままにします。
///
/// 実体なしで検証できる範囲（指紋・チャンクサイズの照合、配置の
/// 重複、レイヤー存在、マニフェスト整合）を通った場合だけ `true` を
/// 返します。通らなければ警告ログを残して `false` を返し、呼び出し側が
/// 全実体を読むフォールバックで組み立て直します（overview は再生成
/// 可能なキャッシュで、正はチャンク実体という関係のため）。配置と
/// 実体の最終照合は、チャンク読み込み時の検証で行われます。
fn try_lazy_load(
    timeline_dir: &Path,
    timeline_file: &TimelineFile,
    timeline: &mut Timeline,
) -> bool {
    let overview_path = timeline_dir.join(TIMELINE_OVERVIEW_FILE);
    let reject = |reason: String| -> bool {
        log::warn!(
            "save: lazy load rejected for {} ({reason}); reading all chunk bodies",
            overview_path.display()
        );
        false
    };

    if timeline_file.chunk_ticks != CHUNK_TICKS {
        return reject(format!(
            "chunk_ticks {} differs from runtime {CHUNK_TICKS}",
            timeline_file.chunk_ticks
        ));
    }
    let Some(fingerprint) = &timeline_file.overview_fingerprint else {
        return reject("no overview fingerprint recorded".to_string());
    };
    let overview = match fs::read_to_string(&overview_path)
        .map_err(SaveError::from)
        .and_then(|text| serde_json::from_str::<OverviewFile>(&text).map_err(SaveError::from))
    {
        Ok(overview) => overview,
        Err(error) => return reject(format!("overview is unreadable: {error}")),
    };
    if overview_fingerprint(&overview.placements) != *fingerprint {
        return reject("overview fingerprint mismatch".to_string());
    }

    // マニフェストの整合と、チャンクファイルが同じ保存世代かを確認する。
    let mut manifest: HashMap<ChunkId, &ChunkManifestEntry> = HashMap::new();
    for entry in &timeline_file.chunks {
        if entry.start != entry.index * CHUNK_TICKS {
            return reject(format!(
                "chunk {} start {} does not match chunk_ticks {CHUNK_TICKS}",
                entry.index, entry.start
            ));
        }
        let Some(file_size) = entry.file_size else {
            return reject(format!("chunk {} has no file size recorded", entry.index));
        };
        let chunk_path = timeline_dir
            .join(TIMELINE_CHUNKS_DIR)
            .join(format_chunk_save_file(entry.index));
        match fs::metadata(&chunk_path) {
            Ok(metadata) if metadata.len() == file_size => {}
            Ok(metadata) => {
                return reject(format!(
                    "chunk {} file size {} differs from manifest {file_size}",
                    entry.index,
                    metadata.len()
                ));
            }
            Err(error) => {
                return reject(format!(
                    "chunk {} file is unreadable: {error}",
                    entry.index
                ));
            }
        }
        if manifest.insert(entry.index, entry).is_some() {
            return reject(format!("duplicate chunk {} in manifest", entry.index));
        }
    }

    // 配置の整合を確認し、kind をパースしておく。
    let mut seen_clips = HashSet::new();
    let mut occupied = HashSet::new();
    let mut chunk_max_end: HashMap<ChunkId, i64> = HashMap::new();
    let mut placements: Vec<(&Placement, crate::plugin::NamespacedID)> = Vec::new();
    for placement in &overview.placements {
        if !seen_clips.insert(placement.clip)
            || !occupied.insert((placement.layer, placement.position))
        {
            return reject(format!("duplicate placement for clip {}", placement.clip));
        }
        if timeline.get_layer(placement.layer).is_none() {
            return reject(format!(
                "placement references missing layer {}",
                placement.layer
            ));
        }
        let owner = chunk_of(placement.position);
        if !manifest.contains_key(&owner) {
            return reject(format!(
                "placement of clip {} references chunk {owner} absent from manifest",
                placement.clip
            ));
        }
        let kind_id = match crate::plugin::NamespacedID::parse(&placement.kind_id) {
            Ok(kind_id) => kind_id,
            Err(error) => {
                return reject(format!(
                    "placement of clip {} has invalid kind_id: {error:#}",
                    placement.clip
                ));
            }
        };
        let end = placement.position + placement.duration;
        let max_end = chunk_max_end.entry(owner).or_insert(i64::MIN);
        *max_end = (*max_end).max(end);
        placements.push((placement, kind_id));
    }
    for (chunk_id, max_end) in &chunk_max_end {
        if manifest[chunk_id].max_end < *max_end {
            return reject(format!(
                "chunk {chunk_id} manifest max_end {} is before placement end {max_end}",
                manifest[chunk_id].max_end
            ));
        }
    }

    // 検証を通ったので、未読みチャンクと配置だけを構築する。
    for entry in &timeline_file.chunks {
        timeline.add_unloaded_chunk(entry.index, entry.deleted_clips.clone());
    }
    for (placement, kind_id) in &placements {
        timeline.insert_placement_only(
            placement.layer,
            placement.clip,
            placement.position,
            placement.duration,
            kind_id,
        );
    }
    true
}

/// 全チャンク実体を読んで `Timeline` を組み立てます（遅延読み込みの
/// フォールバック）。overview が実体と一致すれば配置は overview から、
/// 欠落・破損・不整合なら実体から再生成します。
fn load_timeline_bodies(
    timeline_dir: &Path,
    timeline_file: &TimelineFile,
    timeline: &mut Timeline,
) -> Result<(), SaveError> {
    let mut bodies: HashMap<ClipId, (LayerId, Clip)> = HashMap::new();
    // 削除済み実体をスキップしたチャンク（実行時チャンク番号）。
    // 次回保存でファイルを書き直して掃除させるため、後で dirty を立てる。
    let mut skipped_chunks: Vec<ChunkId> = Vec::new();
    for entry in &timeline_file.chunks {
        let chunk_path = timeline_dir
            .join(TIMELINE_CHUNKS_DIR)
            .join(format_chunk_save_file(entry.index));

        let chunk: ChunkFile = serde_json::from_str(&fs::read_to_string(&chunk_path)?)?;
        if chunk.index != entry.index || chunk.start != entry.start {
            return Err(SaveError::Invalid(format!(
                "chunk file {} does not match manifest (index {}, start {})",
                chunk_path.display(),
                entry.index,
                entry.start
            )));
        }

        if chunk.start != entry.index * timeline_file.chunk_ticks {
            return Err(SaveError::Invalid(format!(
                "chunk {} start {} does not match chunk_ticks {}",
                entry.index, chunk.start, timeline_file.chunk_ticks
            )));
        }

        for chunk_clip in chunk.clips {
            let clip = chunk_clip.clip;
            if clip.position < chunk.start
                || clip.position >= chunk.start + timeline_file.chunk_ticks
            {
                return Err(SaveError::Invalid(format!(
                    "clip {} at {} does not belong to chunk {}",
                    clip.id, clip.position, entry.index
                )));
            }
            // マニフェストで削除済みと記録された実体は、配置解決より前に
            // 除く。残すと overview の整合チェックが不整合と判定して
            // 実体から配置を再生成し、削除したクリップが復活してしまう。
            if entry.deleted_clips.contains(&clip.id) {
                let owner = chunk_of(clip.position);
                if !skipped_chunks.contains(&owner) {
                    skipped_chunks.push(owner);
                }
                continue;
            }
            let clip_id = clip.id;
            if bodies.insert(clip_id, (chunk_clip.layer, clip)).is_some() {
                return Err(SaveError::Invalid(format!(
                    "duplicate clip {clip_id} across chunks"
                )));
            }
        }
    }

    // 配置は overview（キャッシュ）から取るのが基本ですが、正はチャンク
    // 実体なので、overview が欠落・破損・不整合なら実体から再生成します。
    let placements = resolve_placements(timeline_dir, &bodies, timeline);
    for placement in &placements {
        let Some((_, clip)) = bodies.remove(&placement.clip) else {
            return Err(SaveError::Invalid(format!(
                "placement references clip {} with no body in chunks",
                placement.clip
            )));
        };
        if timeline.get_layer(placement.layer).is_none() {
            return Err(SaveError::Invalid(format!(
                "placement references missing layer {}",
                placement.layer
            )));
        }
        timeline
            .place_clip(placement.layer, clip)
            .map_err(|e| SaveError::Invalid(format!("failed to place clip: {e:#}")))?;
    }
    if let Some((orphan_id, _)) = bodies.iter().next() {
        return Err(SaveError::Invalid(format!(
            "chunk body for clip {orphan_id} has no placement"
        )));
    }

    // 読み込んだ実体はファイル側と一致しているので clean で始める
    // （無編集の初回保存で全チャンクを書き直さないため）。ただし
    // 削除済み実体をスキップしたチャンクは、ファイルに実体が残ったまま
    // 引き継がれてフラグだけ消えることがないよう、次回保存で書き直す。
    let chunk_ids: Vec<ChunkId> = timeline
        .iter_placements()
        .map(|(_, placement)| chunk_of(placement.position))
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    for chunk_id in chunk_ids {
        timeline.mark_chunk_clean(chunk_id);
    }
    for chunk_id in skipped_chunks {
        timeline.mark_chunk_dirty(chunk_id);
    }

    // 読み込み時の place_clip が付けた変更マークを捨てる。
    timeline.drain_changes();
    Ok(())
}

/// 配置を決めます。`overview.json` がチャンク実体と完全に一致すれば
/// それを使い、欠落・破損・不整合なら警告ログを残してチャンク実体から
/// 再生成します（overview は再生成可能なキャッシュという設計のため）。
fn resolve_placements(
    timeline_dir: &Path,
    bodies: &HashMap<ClipId, (LayerId, Clip)>,
    timeline: &Timeline,
) -> Vec<Placement> {
    let overview_path = timeline_dir.join(TIMELINE_OVERVIEW_FILE);
    let overview = fs::read_to_string(&overview_path)
        .map_err(SaveError::from)
        .and_then(|text| serde_json::from_str::<OverviewFile>(&text).map_err(SaveError::from));
    match overview {
        Ok(overview) if overview_matches(&overview, bodies, timeline) => overview.placements,
        Ok(_) => {
            log::warn!(
                "save: {} does not match chunk bodies; regenerating placements from chunks",
                overview_path.display()
            );
            regenerate_placements(bodies)
        }
        Err(error) => {
            log::warn!(
                "save: {} is unreadable ({error}); regenerating placements from chunks",
                overview_path.display()
            );
            regenerate_placements(bodies)
        }
    }
}

/// overview の配置がチャンク実体と完全に一致するか検証します。
fn overview_matches(
    overview: &OverviewFile,
    bodies: &HashMap<ClipId, (LayerId, Clip)>,
    timeline: &Timeline,
) -> bool {
    if overview.placements.len() != bodies.len() {
        return false;
    }
    let mut seen = HashSet::new();
    let mut occupied = HashSet::new();
    for placement in &overview.placements {
        if !seen.insert(placement.clip) || !occupied.insert((placement.layer, placement.position)) {
            return false;
        }
        let Some((layer, clip)) = bodies.get(&placement.clip) else {
            return false;
        };
        if *layer != placement.layer
            || clip.position != placement.position
            || clip.duration != placement.duration
            || clip.kind_id.full() != placement.kind_id
        {
            return false;
        }
        if timeline.get_layer(placement.layer).is_none() {
            return false;
        }
    }
    true
}

/// チャンク実体から配置を再生成します（レイヤー・位置・ID 順で決定的に）。
fn regenerate_placements(bodies: &HashMap<ClipId, (LayerId, Clip)>) -> Vec<Placement> {
    let mut placements: Vec<Placement> = bodies
        .values()
        .map(|(layer, clip)| Placement {
            clip: clip.id,
            layer: *layer,
            position: clip.position,
            duration: clip.duration,
            kind_id: clip.kind_id.full().to_string(),
        })
        .collect();
    placements.sort_by_key(|p| (p.layer, p.position, p.clip));
    placements
}
