use rkyv::{Archive, CheckBytes, bytecheck};

/// RGBA カラー（各チャネル `0.0..=1.0` f32）。rkyv / serde /
/// bytemuck 転送対応
#[derive(
    Archive,
    rkyv::Deserialize,
    rkyv::Serialize,
    serde::Serialize,
    serde::Deserialize,
    Debug,
    Clone,
    Copy,
    PartialEq,
)]
#[archive_attr(derive(CheckBytes))]
#[repr(C)]
pub struct RgbaColor {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}
