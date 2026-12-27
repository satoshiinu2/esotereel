//! 整数ピクセル寸法。タイムライン解像度とドロップ時の素材・キャンバス寸法で
//! 共用。シェーダ側 `f32` ベクトルとは別物（混同回避で `Vec2` と名付けない）

use rkyv::{
    Archive, CheckBytes, Deserialize as RkyvDeserialize, Serialize as RkyvSerialize, bytecheck,
};
use serde::{Deserialize, Serialize};

/// 幅・高さ（ピクセル）。0 は無効な寸法として扱います。
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    Archive,
    RkyvSerialize,
    RkyvDeserialize,
)]
#[archive_attr(derive(CheckBytes))]
pub struct Resolution {
    pub width: u32,
    pub height: u32,
}

impl Resolution {
    pub fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }

    /// 幅・高さが両方とも 0 でないかどうかを返します。
    pub fn is_valid(&self) -> bool {
        self.width != 0 && self.height != 0
    }

    pub fn valid_or(&self, def: Resolution) -> Resolution {
        if self.is_valid() { *self } else { def }
    }
}

impl Default for Resolution {
    fn default() -> Self {
        Self {
            width: 0,
            height: 0,
        }
    }
}
