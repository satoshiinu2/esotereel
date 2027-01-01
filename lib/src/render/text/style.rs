use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

use crate::{
    render::text::TextTextureId,
    util::{color::RgbaColor, serde_with::deserialize_f32},
};

/// テキストの水平揃え
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

/// テキスト描画スタイル。欠けたフィールドは `Default` から補完
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TextStyle {
    /// フォント名。空はシステム既定
    pub font: String,
    #[serde(deserialize_with = "deserialize_f32")]
    pub size: f32,
    /// `#RRGGBB` / `#RRGGBBAA` 文字列で受け渡し
    #[serde(
        deserialize_with = "deserialize_color",
        serialize_with = "serialize_color"
    )]
    pub color: RgbaColor,
    pub align: TextAlign,
    pub weight: u16,
    pub italic: bool,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            font: String::new(),
            size: 64.0,
            color: RgbaColor {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 1.0,
            },
            align: TextAlign::Left,
            weight: 400,
            italic: false,
        }
    }
}

impl TextStyle {
    /// 描画とハッシュで共通の正規化。異常値は既定へ寄せる
    pub fn normalized(&self) -> Self {
        let mut style = self.clone();
        style.font = style.font.trim().to_string();
        if !style.size.is_finite() || style.size <= 0.0 {
            style.size = Self::default().size;
        }
        style.weight = style.weight.clamp(1, 1000);
        for channel in [
            &mut style.color.r,
            &mut style.color.g,
            &mut style.color.b,
            &mut style.color.a,
        ] {
            *channel = if channel.is_finite() {
                channel.clamp(0.0, 1.0)
            } else {
                1.0
            };
        }
        style
    }

    /// 文字列＋正規化スタイルのキャッシュキー。同一内容は同一値
    pub fn cache_key(&self, text: &str) -> TextTextureId {
        let style = self.normalized();
        let mut hasher = blake3::Hasher::new();
        hasher.update(text.as_bytes());
        hasher.update(&[0]);
        hasher.update(style.font.as_bytes());
        hasher.update(&[0]);
        hasher.update(&style.size.to_bits().to_le_bytes());
        for channel in [style.color.r, style.color.g, style.color.b, style.color.a] {
            hasher.update(&channel.to_bits().to_le_bytes());
        }
        hasher.update(&[style.align as u8]);
        hasher.update(&style.weight.to_le_bytes());
        hasher.update(&[style.italic as u8]);
        let hash = hasher.finalize();
        let bytes = u64::from_le_bytes(hash.as_bytes()[..8].try_into().unwrap_or([0; 8]));
        TextTextureId(bytes)
    }
}

fn deserialize_color<'de, D>(deserializer: D) -> Result<RgbaColor, D::Error>
where
    D: Deserializer<'de>,
{
    let hex = String::deserialize(deserializer)?;
    parse_hex_color(&hex).ok_or_else(|| de::Error::custom(format!("invalid color: {hex}")))
}

fn serialize_color<S>(color: &RgbaColor, serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    let to_u8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    serializer.serialize_str(&format!(
        "#{:02X}{:02X}{:02X}{:02X}",
        to_u8(color.r),
        to_u8(color.g),
        to_u8(color.b),
        to_u8(color.a)
    ))
}

// `#RRGGBB` / `#RRGGBBAA` のみ。プロパティ側の色表現と統一
fn parse_hex_color(hex: &str) -> Option<RgbaColor> {
    let digits = hex.strip_prefix('#')?;
    if digits.len() != 6 && digits.len() != 8 {
        return None;
    }
    let channel = |i: usize| u8::from_str_radix(digits.get(i..i + 2)?, 16).ok();
    Some(RgbaColor {
        r: channel(0)? as f32 / 255.0,
        g: channel(2)? as f32 / 255.0,
        b: channel(4)? as f32 / 255.0,
        a: if digits.len() == 8 {
            channel(6)? as f32 / 255.0
        } else {
            1.0
        },
    })
}

#[cfg(test)]
#[path = "../../../tests/unit/render/text/style_tests.rs"]
mod tests;
