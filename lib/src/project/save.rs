//! プロジェクトの保存・読み込みです（フォルダ形式）。
//!
//! ```text
//! <folder>/
//!   project.json                  — version、プロジェクト ID、timeline 一覧、assets レジストリ
//!   assets/                       — アセットの実ディレクトリ（実体と `.esoref` 参照ファイル）
//!   timelines/<id>/timeline.json  — tps、outline、レイヤー定義、チャンクマニフェスト
//!   timelines/<id>/overview.json  — 全クリップの配置（所属レイヤー・position・duration・kind_id）
//!   timelines/<id>/chunks/<n>.json — 開始位置がその時間範囲に入るクリップ実体
//! ```
//!
//! - チャンク幅は実行時の `CHUNK_TICKS`（30_000 tick）に合わせます。
//!   クリップの所有は開始位置が属するチャンクです。
//! - 書き込みは実ファイル（chunks / overview / timeline）を先に書き、
//!   最後に project.json を差し替えるのがコミットポイントです。
//!   各ファイルは一時ファイル＋リネームの原子書き込みです。
//! - ロードは遅延読み込みです。配置は overview から復元し、クリップ
//!   実体はチャンクストア経由でオンデマンドに読み込みます。overview は
//!   配置のキャッシュで、正はチャンク実体です。overview が欠落・破損・
//!   古い（指紋／チャンクサイズの不一致）場合は、全実体を読んで
//!   overview を作り直すフォールバックで復旧します。設計は
//!   `docs/architecture/lazy-chunk-loading.md` を参照。
//! - `IdGenerator` は保存せず、ロード時にリセットして読み込んだ全 ID を
//!   `observe_*` で引き上げます。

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

/// プロジェクトファイル形式の現行バージョンです。
///
/// 1.1.0: メディア source の値が文字列から `AssetRef` 型の値になった。
/// 旧リーダー（1.0.x）は新しい値表現を読めないため minor を上げています。
/// 旧形式の文字列 source は、開く側（core）が読み込み時に変換します。
/// 1.1.1: タイムラインごとに解像度を持った（`timeline.json` に
/// `resolution` を追加）。旧ファイルは既定解像度で補完し、旧リーダーは
/// 未知フィールドを無視して読めるため revision の上げに留めています。
/// 1.2.0: チャンクマニフェストに `deleted_clips`（引き継ぐチャンク
/// ファイルに残る削除済みクリップの ID 一覧）を追加。旧リーダーは
/// このフィールドを無視すると削除済み実体を孤立として拒否してしまう
/// ため minor を上げています。
/// 1.2.1: 遅延読み込みの古い overview 検出用に、`timeline.json` へ
/// overview の指紋（`overview_fingerprint`）とチャンクごとのファイル
/// サイズ（`file_size`）を追加。旧リーダーは無視して全実体を読むため
/// 誤動作せず、revision の上げに留めています。
///
/// バージョンを上げるかの判断基準:
/// 1. 旧リーダーが変更を無視しても安全か。安全なら revision、
///    壊れるなら minor を上げる。フィールド追加は原則ここで終わる。
/// 2. 既に書かれたデータの表現・意味が変わるか。変わるときだけ
///    レガシー変換が要る（1.1.0 の文字列 source が該当）。変換は
///    バージョン番号ではなくデータの形で判定し、チャンク読み込み時に
///    その分だけ行う。バージョン番号は警告表示（`VersionStatus`）の
///    判定にのみ使う。
/// 詳細は `docs/architecture/lazy-chunk-loading.md` を参照。
pub const CURRENT_PROJECT_VERSION: ProjectVersion = ProjectVersion {
    major: 1,
    minor: 2,
    revision: 1,
};

const PROJECT_FILE: &str = "project.json";
const TIMELINE_FILE: &str = "timeline.json";
const TIMELINES_DIR: &str = "timelines";
const TIMELINE_CHUNKS_DIR: &str = "chunks";
const TIMELINE_OVERVIEW_FILE: &str = "overview.json";

fn format_chunk_save_file(index: i64) -> String {
    format!("{}.json", index)
}

/// プロジェクトファイル形式のバージョン（major.minor.revision の3要素）。
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
    Archive,
    rkyv::Deserialize,
    rkyv::Serialize,
)]
#[archive_attr(derive(CheckBytes))]
pub struct ProjectVersion {
    pub major: u32,
    pub minor: u32,
    pub revision: u32,
}

impl std::fmt::Display for ProjectVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.revision)
    }
}

/// ファイルのバージョンが読み取り側に対してどういう位置にあるか。
///
/// 判定だけを lib で行い、ダイアログの表示は呼び出し側（GUI）の責務です。
/// 永続化はされないため serde の derive は付けず、プロトコル転送用に
/// rkyv:: の derive だけを付けます。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Archive, rkyv::Deserialize, rkyv::Serialize)]
#[archive_attr(derive(CheckBytes))]
pub enum VersionStatus {
    /// ファイルが読み取り側と同じか古い。通常通り開けます。
    Compatible,
    /// revision だけ新しい。そのまま開けます。
    NewerRevision,
    /// minor が新しい。警告を出します。
    NewerMinor,
    /// major が新しい。強い警告（確認を取るまで進めない形）を出します。
    NewerMajor,
}

impl ProjectVersion {
    /// 読み取り側のバージョンに対するこのバージョンの位置を判定します。
    pub fn status_against(&self, reader: ProjectVersion) -> VersionStatus {
        if self.major > reader.major {
            VersionStatus::NewerMajor
        } else if self.major < reader.major {
            VersionStatus::Compatible
        } else if self.minor > reader.minor {
            VersionStatus::NewerMinor
        } else if self.minor < reader.minor {
            VersionStatus::Compatible
        } else if self.revision > reader.revision {
            VersionStatus::NewerRevision
        } else {
            VersionStatus::Compatible
        }
    }
}

/// プロジェクトの保存・読み込みで発生するエラーです。
#[derive(Debug, Error)]
pub enum SaveError {
    /// ファイルの読み書きに失敗した（ファイルが存在しない場合を含む）。
    #[error("project I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// JSON として壊れている、または必須フィールドが欠けている。
    #[error("project file format error: {0}")]
    Format(#[from] serde_json::Error),
    /// このビルドが対応していないファイルバージョンだった。
    #[error("unsupported project file version: {found} (supported: {supported})")]
    UnsupportedVersion {
        found: ProjectVersion,
        supported: ProjectVersion,
    },
    /// フォルダ内のファイル同士が整合していない。
    #[error("project folder is structurally invalid: {0}")]
    Invalid(String),
}

/// `load_project` の結果です。復元したプロジェクトと、開いたファイルの
/// バージョンが読み取り側に対してどういう位置にあったかを返します。
#[derive(Debug)]
pub struct LoadedProject {
    pub project: Project,
    pub version: ProjectVersion,
    pub status: VersionStatus,
}

/// `project.json` の内容です。
///
/// `assets` は `AssetRegistry` の JSON 値そのものです。`Project` は
/// レジストリを借用でしか渡せないため、値として保持します。
#[derive(serde::Serialize, serde::Deserialize)]
struct ProjectFile {
    version: ProjectVersion,
    id: Uuid,
    timelines: Vec<TimelineId>,
    assets: serde_json::Value,
}

/// `timelines/<id>/timeline.json` の内容です。
#[derive(serde::Serialize, serde::Deserialize)]
struct TimelineFile {
    id: TimelineId,
    tps: f64,
    /// タイムラインの解像度。1.1.1 で追加。旧ファイルには無いため
    /// 既定解像度で補完します。
    #[serde(default)]
    resolution: Resolution,
    layers: Vec<LayerMeta>,
    outline: LayerOutline,
    chunk_ticks: i64,
    chunks: Vec<ChunkManifestEntry>,
    /// overview の配置の指紋（BLAKE3 hex）。遅延読み込みで、overview が
    /// この timeline.json と同じ保存世代のものか照合するために使います。
    /// 1.2.1 で追加。旧ファイルには無いため、無い場合は全実体を読む
    /// フォールバックになります。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    overview_fingerprint: Option<String>,
}

/// チャンクマニフェストの1件です。`max_end` はそのチャンク内のクリップの
/// 終了 tick の最大値で、範囲読み込みがどこまで遡るかの判定に使います。
#[derive(serde::Serialize, serde::Deserialize)]
struct ChunkManifestEntry {
    index: i64,
    start: i64,
    max_end: i64,
    /// チャンクファイルに実体が残っている削除済みクリップの ID 一覧。
    /// ファイルを引き継ぐチャンクでのみ現れ、読み込み側はこれらの実体を
    /// スキップします。1.2.0 で追加。旧ファイルには無いため空で補完します。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    deleted_clips: Vec<ClipId>,
    /// チャンクファイルのバイト数。遅延読み込みで、チャンクファイルが
    /// このマニフェストと同じ保存世代のものか照合するために使います
    /// （mtime はフォルダコピーで変わるため使いません）。1.2.1 で追加。
    /// 旧ファイルには無いため、無い場合は全実体を読むフォールバックに
    /// なります。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    file_size: Option<u64>,
}

/// overview の配置の指紋を計算します（配置順に依存しないよう、
/// レイヤー・位置・ID 順に並べてからハッシュします）。
fn overview_fingerprint(placements: &[Placement]) -> String {
    let mut sorted: Vec<&Placement> = placements.iter().collect();
    sorted.sort_by_key(|p| (p.layer, p.position, p.clip));
    let mut hasher = blake3::Hasher::new();
    for placement in sorted {
        hasher.update(&placement.clip.to_le_bytes());
        hasher.update(&placement.layer.to_le_bytes());
        hasher.update(&placement.position.to_le_bytes());
        hasher.update(&placement.duration.to_le_bytes());
        hasher.update(placement.kind_id.as_bytes());
        hasher.update(&[0]);
    }
    hasher.finalize().to_hex().to_string()
}

/// `timelines/<id>/overview.json` の内容です。
#[derive(serde::Serialize, serde::Deserialize)]
struct OverviewFile {
    placements: Vec<Placement>,
}

/// クリップ1件分の配置です。実体はチャンク側が正で、こちらは配置の
/// キャッシュ（所属レイヤー・position・duration・kind 参照）です。
#[derive(serde::Serialize, serde::Deserialize)]
struct Placement {
    clip: ClipId,
    layer: LayerId,
    position: i64,
    duration: i64,
    kind_id: String,
}

/// `timelines/<id>/chunks/<n>.json` の内容です。
#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct ChunkFile {
    pub index: i64,
    pub start: i64,
    pub clips: Vec<ChunkClip>,
}

/// チャンクファイル内のクリップ1件です。所属レイヤーは overview にも
/// 持ちますが、overview が再生成可能なキャッシュであるためには正である
/// チャンク側にも必要です（overview 欠落時に配置を再生成するため）。
#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct ChunkClip {
    pub layer: LayerId,
    pub clip: Clip,
}

/// プロジェクトを `dir` へフォルダ形式で保存します。
///
/// 存在しないディレクトリは作成します。書き込みは実ファイルを先に行い、
/// 最後に `project.json` を差し替えるのがコミットポイントです。
/// 各ファイルは同一ディレクトリ内の一時ファイル経由で原子書き込みします。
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
                    SaveError::Invalid(format!(
                        "chunk {index} cannot be copied from its store"
                    ))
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

// TODO: refactor: should be separated for each role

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

/// 1タイムライン分の保存ファイル内容を組み立てます。
///
/// チャンクファイルを書き直すのは、読み込み済みで変更が
/// あるチャンクと、保存先にファイルがまだ無い読み込み済みチャンク
/// だけです。アンロード中のチャンクは、保存先にファイルがあれば
/// それを引き継ぎ、無ければ現在のストアから実体を読まずに複製
/// します（別フォルダへの保存・オートセーブ用）。複製もできない
/// 場合は見える失敗にします。配置は
/// アンロード中でも常駐するため、引き継ぐチャンクのクリップも
/// overview とマニフェストには残ります。引き継ぐチャンクに削除済み
/// レイヤーの配置が残っている場合は、その実体がファイルに残るため、
/// マニフェストの `deleted_clips` に ID を記録し、読み込み側で
/// スキップさせます（そのまま引き継ぐと overview と食い違って
/// 開き直せなくなるため）。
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
                .entry(chunk_of(placement.position))
                .or_default()
                .push(clip_id);
            continue;
        }
        let owner = chunk_of(placement.position);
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
                .entry(chunk_of(clip.position))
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
        let max_end = clips
            .iter()
            .map(|c| c.clip.position + c.clip.duration)
            .max()
            .unwrap_or(index * CHUNK_TICKS);
        let text = serde_json::to_string_pretty(&ChunkFile {
            index,
            start: index * CHUNK_TICKS,
            clips,
        })?;
        manifest.insert(
            index,
            ChunkManifestEntry {
                index,
                start: index * CHUNK_TICKS,
                max_end,
                // 書き直したファイルに削除済み実体は含まれない。
                deleted_clips: Vec::new(),
                file_size: Some(text.len() as u64),
            },
        );
        chunk_files.push((index, text));
    }
    // 引き継ぐチャンクは、常駐情報から導いた max_end でマニフェストへ残す。
    // ファイルに残る削除済み実体は deleted_clips に記録し、読み込み側で
    // スキップさせる。記録は、今回の保存で削除済みレイヤーから控えた分と、
    // 遅延読み込みで常駐させている分（未読みのまま保存してもフラグが
    // 消えて削除済みクリップが復活しないよう再出力する）の和集合。
    // 実体が書き込まれたチャンク（配置と実体のチャンクが食い違う場合）が
    // あれば、そちらのエントリが優先される。
    for (index, (max_end, copy_size)) in &preserved {
        let mut deleted = deleted_clips.get(index).cloned().unwrap_or_default();
        deleted.extend(timeline.deleted_clips_in_chunk(*index).iter().copied());
        deleted.sort_unstable();
        deleted.dedup();
        manifest.entry(*index).or_insert(ChunkManifestEntry {
            index: *index,
            start: index * CHUNK_TICKS,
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
        tps: timeline.tps,
        resolution: timeline.resolution,
        layers,
        outline: timeline.outline.clone(),
        chunk_ticks: CHUNK_TICKS,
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

    // major が古いファイルだけ拒否する。major が新しいファイルは
    // 拒否せず `NewerMajor` として読み込み、強い警告は呼び出し側
    // （開く前の確認・バックアップ）に任せる。
    if file.version.major < CURRENT_PROJECT_VERSION.major {
        return Err(SaveError::UnsupportedVersion {
            found: file.version,
            supported: CURRENT_PROJECT_VERSION,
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
fn parse_chunk_file_index(name: &OsStr) -> Option<ChunkId> {
    name.to_str()
        .and_then(|n| n.strip_suffix(".json"))
        .and_then(|stem| stem.parse::<ChunkId>().ok())
}

/// 保存先のチャンクフォルダに既にあるチャンクファイルの連番と
/// バイト数を集めます。フォルダが無い場合は空です。
fn existing_chunk_sizes(chunks_dir: &Path) -> HashMap<ChunkId, u64> {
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
fn remove_stale_chunks(chunks_dir: &Path, live: HashSet<i64>) {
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
fn tmp_path_for(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(".tmp");
    path.with_file_name(name)
}

#[cfg(test)]
#[path = "../../tests/unit/project/save_tests.rs"]
mod tests;
