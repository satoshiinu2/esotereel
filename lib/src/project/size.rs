//! 幅・高さの整数ピクセル寸法です。
//!
//! タイムラインの解像度と、ファイルドロップでプラグインへ渡す素材・
//! キャンバスの寸法で共用します。シェーダ側の `f32` ベクトル
//! （`CoreParamValue::Vec2F32`）とは別物で、そちらと混同しないよう
//! `Vec2` とは名付けていません。

use rkyv::{Archive, Deserialize as RkyvDeserialize, Serialize as RkyvSerialize, bytecheck,
    CheckBytes};
use serde::{Deserialize, Serialize};

/// 幅・高さ（ピクセル）。0 は無効な寸法として扱います。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Archive, RkyvSerialize,
    RkyvDeserialize,
)]
#[archive_attr(derive(CheckBytes))]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

impl Size {
    /// 新規タイムラインの既定解像度（フル HD）です。
    pub const DEFAULT_RESOLUTION: Size = Size {
        width: 1920,
        height: 1080,
    };

    pub fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }

    /// 幅・高さが両方とも 0 でないかどうかを返します。
    pub fn is_valid(&self) -> bool {
        self.width != 0 && self.height != 0
    }

    /// 無効な寸法なら既定解像度に置き換えたものを返します。
    pub fn or_default(self) -> Self {
        if self.is_valid() {
            self
        } else {
            Self::DEFAULT_RESOLUTION
        }
    }
}

impl Default for Size {
    fn default() -> Self {
        Self::DEFAULT_RESOLUTION
    }
}
