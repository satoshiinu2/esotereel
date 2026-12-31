//! 保存ファイル形式の定義（バージョン・エラー・各 JSON の形）です。

use std::collections::HashSet;
use std::collections::{BTreeMap, HashMap};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use rkyv::{Archive, CheckBytes, bytecheck};
use thiserror::Error;
use uuid::Uuid;

use crate::permissions::PermissionLevel;
use crate::project::asset::AssetRegistry;
use crate::project::chunk::{CHUNK_TICKS, ChunkId, ChunkState, chunk_of};
use crate::project::clip::Clip;
use crate::project::ids::{ClipId, LayerId, TimelineId};
use crate::project::layer::LayerMeta;
use crate::project::layer_outline::LayerOutline;
use crate::project::project::Project;
use crate::project::settings::ProjectSettings;
use crate::project::size::Resolution;
use crate::project::timeline::Timeline;

/// 形式バージョン履歴。リリース前のため 0 系、旧 1.x は互換対象外で拒否
///
/// - 0.1.0: メディア source が文字列 → `AssetRef` 型。旧リーダー（0.0.x）は
///   読めないため minor 上げ。0.0.x は `UnsupportedVersion` で拒否
/// - 0.1.1: タイムライン解像度追加（`timeline.json` の `resolution`）。
///   旧ファイルは既定で補完、旧リーダーは未知フィールド無視で読めるため revision
/// - 0.2.0: マニフェストに `deleted_clips` 追加。旧リーダーは無視すると
///   削除済み実体を孤立として拒否するため minor
/// - 0.2.1: `overview_fingerprint` とチャンク `file_size` 追加。旧リーダーは
///   無視して全実体を読むため revision
/// - 0.2.2: `desired_default_level`（参加時デフォルトの希望）追加。
///   旧リーダーは無視しても安全なため revision
/// - 0.2.3: `settings`（サーバー権威のプロジェクト設定）追加。
///   旧リーダーは無視しても安全なため revision
///
/// 上げ方の基準: 旧リーダーが無視しても安全なら revision、壊れるなら minor。
/// 既存データの表現・意味が変わる場合はリリース前は互換対象外として明示拒否。
/// 番号は警告表示（`VersionStatus`）判定にも使う。
/// 詳細は `docs/architecture/lazy-chunk-loading.md`
pub const CURRENT_PROJECT_VERSION: ProjectVersion = ProjectVersion {
    major: 0,
    minor: 2,
    revision: 3,
};

/// 読み込みを受け付ける最古の形式バージョンです。これより古い形式と、
/// 旧 1.x 系（major が現行と異なる形式）は `UnsupportedVersion` で
/// 拒否します。
pub const MIN_SUPPORTED_PROJECT_VERSION: ProjectVersion = ProjectVersion {
    major: 0,
    minor: 1,
    revision: 0,
};

pub(super) const PROJECT_FILE: &str = "project.json";
pub(super) const TIMELINE_FILE: &str = "timeline.json";
pub(super) const TIMELINES_DIR: &str = "timelines";
pub(super) const TIMELINE_CHUNKS_DIR: &str = "chunks";
pub(super) const TIMELINE_OVERVIEW_FILE: &str = "overview.json";

pub(super) fn format_chunk_save_file(index: i64) -> String {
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

/// バージョンの位置づけ。判定のみ lib、ダイアログは GUI 責務。
/// 永続化なしのため serde derive なし、転送用に rkyv のみ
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

/// `project.json` 内容。`assets` はレジストリの JSON 値そのもの
/// （借用でしか渡せないため値保持）
#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct ProjectFile {
    pub(super) version: ProjectVersion,
    pub(super) id: Uuid,
    pub(super) timelines: Vec<TimelineId>,
    pub(super) assets: serde_json::Value,
    /// 参加時デフォルトレベルの「希望」。0.2.2 で追加。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) desired_default_level: Option<PermissionLevel>,
    /// サーバー権威のプロジェクト設定。0.2.3 で追加。
    #[serde(default)]
    pub(super) settings: ProjectSettings,
}

/// `timelines/<id>/timeline.json` の内容です。
#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct TimelineFile {
    pub(super) id: TimelineId,
    pub(super) tps: f64,
    /// タイムラインの解像度。0.1.1 で追加。旧ファイルには無いため
    /// 既定解像度で補完します。
    #[serde(default)]
    pub(super) resolution: Resolution,
    pub(super) layers: Vec<LayerMeta>,
    pub(super) outline: LayerOutline,
    pub(super) chunk_ticks: i64,
    pub(super) chunks: Vec<ChunkManifestEntry>,
    /// overview 配置の指紋（BLAKE3 hex）。同じ保存世代かの照合用。
    /// 0.2.1 追加、無い旧ファイルは全実体読みフォールバック
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) overview_fingerprint: Option<String>,
}

/// チャンクマニフェストの1件です。`max_end` はそのチャンク内のクリップの
/// 終了 tick の最大値で、範囲読み込みがどこまで遡るかの判定に使います。
#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct ChunkManifestEntry {
    pub(super) index: i64,
    pub(super) start: i64,
    pub(super) max_end: i64,
    /// チャンクファイルに実体が残っている削除済みクリップの ID 一覧。
    /// ファイルを引き継ぐチャンクでのみ現れ、読み込み側はこれらの実体を
    /// スキップします。0.2.0 で追加。旧ファイルには無いため空で補完します。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) deleted_clips: Vec<ClipId>,
    /// チャンクファイルのバイト数。同じ保存世代かの照合用
    /// （mtime はコピーで変わるため不使用）。0.2.1 追加、無い旧ファイルは
    /// 全実体読みフォールバック
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) file_size: Option<u64>,
}

/// overview の配置の指紋を計算します（配置順に依存しないよう、
/// レイヤー・位置・ID 順に並べてからハッシュします）。
pub(super) fn overview_fingerprint(placements: &[Placement]) -> String {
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
pub(super) struct OverviewFile {
    pub(super) placements: Vec<Placement>,
}

/// クリップ1件分の配置です。実体はチャンク側が正で、こちらは配置の
/// キャッシュ（所属レイヤー・position・duration・kind 参照）です。
#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct Placement {
    pub(super) clip: ClipId,
    pub(super) layer: LayerId,
    pub(super) position: i64,
    pub(super) duration: i64,
    pub(super) kind_id: String,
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
