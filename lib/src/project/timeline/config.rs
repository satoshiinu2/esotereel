//! タイムラインの構成（fps・解像度・チャンク幅）。
//!
//! 解像度は変更可（`Timeline::set_resolution` 経由で差分を立てる）。
//! チャンク幅は作成時固定。書き換えると分割済みチャンクと食い違うため
//! フィールドは private で、読み取りだけ公開する。

use rkyv::{Archive, CheckBytes, bytecheck};

use crate::project::chunk::DEFAULT_CHUNK_TICKS;
use crate::project::size::Resolution;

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
pub struct TimelineConfig {
    /// fps（tps）。
    pub fps: f64,
    /// 解像度。
    pub resolution: Resolution,
    /// チャンク幅（tick）。作成時に決まり、以後変更不可。
    chunk_ticks: i64,
}

impl Default for TimelineConfig {
    fn default() -> Self {
        Self {
            fps: 60.0,
            resolution: Resolution::new(1920, 1080),
            chunk_ticks: DEFAULT_CHUNK_TICKS,
        }
    }
}

impl TimelineConfig {
    pub fn new(fps: f64, resolution: Resolution) -> Self {
        Self {
            fps,
            resolution,
            chunk_ticks: DEFAULT_CHUNK_TICKS,
        }
    }

    pub fn with_chunk_ticks(mut self, chunk_ticks: i64) -> Self {
        self.chunk_ticks = chunk_ticks;
        self
    }

    /// チャンク幅（tick）を返します。
    pub fn chunk_ticks(&self) -> i64 {
        self.chunk_ticks
    }

    /// 境界（リクエスト・ファイル読み込み）での検証。
    /// 問題があれば理由を返します。
    pub fn validate(&self) -> Result<(), String> {
        if !self.fps.is_finite() || !(0.0 < self.fps && self.fps <= 1000.0) {
            return Err(format!("invalid fps: {}", self.fps));
        }
        if !self.resolution.is_valid() {
            return Err(format!(
                "invalid resolution: {}x{}",
                self.resolution.width, self.resolution.height
            ));
        }
        if self.chunk_ticks <= 0 {
            return Err(format!("invalid chunk width: {}", self.chunk_ticks));
        }
        Ok(())
    }

    /// 無効値を既定へ寄せる（内部構築用）。
    /// 境界では先に `validate` で明示エラーにすること。
    pub(crate) fn normalized(self) -> Self {
        Self {
            fps: self.fps,
            resolution: self.resolution.valid_or(TimelineConfig::default().resolution),
            chunk_ticks: if self.chunk_ticks > 0 {
                self.chunk_ticks
            } else {
                DEFAULT_CHUNK_TICKS
            },
        }
    }
}
