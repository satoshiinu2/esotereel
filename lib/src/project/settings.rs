//! サーバー権威のプロジェクト設定。
//!
//! クライアント側 project 層設定とは別物。プロジェクトファイルへ保存し、
//! サーバーが保持して全クライアントへ同期する。

use rkyv::{Archive, CheckBytes, bytecheck};

use crate::project::{Resolution, chunk::DEFAULT_CHUNK_TICKS};

/// プロジェクト単位の運用設定。
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    Archive,
    rkyv::Deserialize,
    rkyv::Serialize,
)]
#[archive_attr(derive(CheckBytes))]
#[serde(default)]
pub struct ProjectSettings {
    /// オートセーブ間隔（秒）。
    pub autosave_interval_secs: u64,
    /// 保持するオートセーブ世代数。
    pub autosave_generations: u32,
    /// オートセーブ総容量上限（バイト）。
    pub autosave_max_total_bytes: u64,
    /// 滞留チャンクをアンロードするまでの秒数。
    pub chunk_unload_after_secs: u64,
    /// 頻繁に使うチャンクを保持するか。
    pub chunk_keep_frequently_used: bool,
}

impl Default for ProjectSettings {
    fn default() -> Self {
        Self {
            autosave_interval_secs: 300,
            autosave_generations: 5,
            autosave_max_total_bytes: 1024 * 1024 * 1024,
            chunk_unload_after_secs: 600,
            chunk_keep_frequently_used: true,
        }
    }
}

impl ProjectSettings {
    /// サーバー側で許容範囲へ収める。
    pub fn normalized(self) -> Self {
        Self {
            autosave_interval_secs: self.autosave_interval_secs.clamp(5, 86_400),
            autosave_generations: self.autosave_generations.min(100),
            autosave_max_total_bytes: self
                .autosave_max_total_bytes
                .min(64 * 1024 * 1024 * 1024),
            chunk_unload_after_secs: self.chunk_unload_after_secs.min(86_400),
            chunk_keep_frequently_used: self.chunk_keep_frequently_used,
        }
    }
}

/// 新規タイムライン作成時の初期値。クライアント設定から組み立てて送る。
/// 新規プロジェクトでは最初のタイムラインに使う。
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    serde::Serialize,
    serde::Deserialize,
    Archive,
    rkyv::Deserialize,
    rkyv::Serialize,
)]
#[archive_attr(derive(CheckBytes))]
pub struct NewTimelineDefaults {
    /// タイムラインの fps（tps）。
    pub fps: f64,
    /// タイムライン解像度。
    pub resolution: Resolution,
    /// チャンク幅（tick）。作成時に決まり、以後変更不可。
    pub chunk_ticks: i64,
}

impl Default for NewTimelineDefaults {
    fn default() -> Self {
        Self {
            fps: 60.0,
            resolution: Resolution::new(1920, 1080),
            chunk_ticks: DEFAULT_CHUNK_TICKS,
        }
    }
}
