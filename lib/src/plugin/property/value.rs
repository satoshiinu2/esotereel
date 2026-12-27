use std::{
    collections::{BTreeMap, HashSet},
    path::PathBuf,
};

use rkyv::{Archive, CheckBytes, bytecheck, with::Map};

use crate::project::ids::{AssetRef, parse_asset_ref};
use crate::util::color::RgbaColor;
use crate::util::rkyv_with::{PathAsString, UuidAsBytes};

/// プロパティ値の変換・検証で発生しうるエラーです。
///
/// TOML 値を `FieldValue` に変換する際の型不一致・範囲外・無効な色・
/// 無効な列挙型値などを表現します。
#[derive(Debug, thiserror::Error)]
pub enum ConvertError {
    #[error("型が一致しません: 期待値 {expected}, 実際値 {got}")]
    TypeMismatch { expected: &'static str, got: String },
    #[error("数値が範囲外です: {0}")]
    OutOfRange(String),
    #[error("無効な色フォーマットです: {0}")]
    InvalidColor(String),
    #[error("無効な列挙型(Enum)の値です: {0}")]
    InvalidOption(String),
}

/// プロパティフィールドの種類（スキーマ）を表します。
///
/// 各バリアントは対応する TOML 表現と `FieldValue` への変換規則を持ち、
/// `parse_toml_to` で変換・検証されます。
#[derive(Debug, Clone, PartialEq, serde::Deserialize, serde::Serialize)]
pub enum FieldTypeKind {
    Bool,
    Int {
        min: Option<i64>,
        max: Option<i64>,
    },
    Float {
        min: Option<f64>,
        max: Option<f64>,
        step: f64,
    },
    Enum {
        options: Vec<String>,
    },
    String,
    FilePath {
        extensions: Option<Vec<String>>,
    },
    /// アセットレジストリへの参照。値は `AssetRef` 型で保持し、
    /// 未設定は nil UUID で表します。
    AssetRef,
    Color,
    Array {
        item_kind: Box<FieldTypeKind>,
    },
    Group {
        fields: Vec<super::PropertySchema>,
    },
    Map {
        value_kind: Box<FieldTypeKind>,
        known_keys: Option<Vec<String>>,
    },
    /// 任意の TOML 値。構造の検証は利用側が行う設定
    /// （例: placements 上書きの文字列／テーブル混合配列）用です。
    Any,
}

/// プロパティ値の実体を表す列挙体です。
///
/// `rkyv` によるアーカイブ化（シリアライゼーション）と `serde` による
/// シリアライゼーションの両方に対応し、ネットワーク転送や保存に使用されます。
#[derive(
    Archive,
    rkyv::Deserialize,
    rkyv::Serialize,
    serde::Serialize,
    serde::Deserialize,
    Debug,
    Clone,
    PartialEq,
)]
#[archive_attr(
    derive(CheckBytes),
    check_bytes(
        bound = "__C: rkyv::validation::ArchiveContext, <__C as rkyv::Fallible>::Error: std::error::Error"
    )
)]
#[archive(bound(
    serialize = "__S: rkyv::ser::Serializer + rkyv::ser::ScratchSpace",
    deserialize = "__D: rkyv::Fallible"
))]
pub enum FieldValue {
    Bool(bool),
    Int(i64),
    Float(f64),
    Enum(String),
    String(String),
    Path(#[with(Map<PathAsString>)] Vec<PathBuf>),
    Color(RgbaColor),
    Array(
        #[omit_bounds]
        #[archive_attr(omit_bounds)]
        Vec<FieldValue>,
    ),

    Map(
        #[omit_bounds]
        #[archive_attr(omit_bounds)]
        BTreeMap<String, FieldValue>,
    ),

    /// アセットレジストリへの参照です。文字列化して解釈する受け渡しは
    /// せず、`AssetRef`（UUID）そのものを保持します。未設定は nil UUID
    /// で表します。serde では UUID の文字列として保存されますが、
    /// `String` バリアントとはタグで区別されます。
    AssetRef(#[with(UuidAsBytes)] AssetRef),
}

impl ToString for FieldValue {
    fn to_string(&self) -> String {
        match self {
            Self::Bool(value) => value.to_string(),
            Self::Int(value) => value.to_string(),
            Self::Float(value) => value.to_string(),
            Self::Enum(value) | Self::String(value) => value.clone(),
            Self::Path(paths) => paths
                .iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join(", "),
            Self::Color(color) => {
                format!(
                    "#{:02X}{:02X}{:02X}{:02X}",
                    (color.r * 255.0) as u8,
                    (color.g * 255.0) as u8,
                    (color.b * 255.0) as u8,
                    (color.a * 255.0) as u8
                )
            }
            Self::Array(values) => values
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", "),
            Self::Map(values) => values
                .iter()
                .map(|(key, value)| format!("{key}: {}", value.to_string()))
                .collect::<Vec<_>>()
                .join(", "),
            Self::AssetRef(asset_ref) => asset_ref.to_string(),
        }
    }
}

impl FieldValue {
    /// 値の種類名です（エラーメッセージ用）。
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::Bool(_) => "bool",
            Self::Int(_) => "int",
            Self::Float(_) => "float",
            Self::Enum(_) => "enum",
            Self::String(_) => "string",
            Self::Path(_) => "path",
            Self::Color(_) => "color",
            Self::Array(_) => "array",
            Self::Map(_) => "map",
            Self::AssetRef(_) => "asset-ref",
        }
    }

    /// 値の中に含まれるアセット参照を全部集める（map / array の中も）。
    /// 未設定（nil UUID）は含めない。アセット参照かどうかは型が語るので、
    /// capability 等の目印は要らない。
    pub fn collect_asset_refs(&self, out: &mut HashSet<AssetRef>) {
        match self {
            Self::AssetRef(asset_ref) => {
                if !asset_ref.is_nil() {
                    out.insert(*asset_ref);
                }
            }
            Self::Array(values) => {
                for value in values {
                    value.collect_asset_refs(out);
                }
            }
            Self::Map(values) => {
                for value in values.values() {
                    value.collect_asset_refs(out);
                }
            }
            _ => {}
        }
    }

    /// 値の中のアセット参照を対応表で置き換える（map / array の中も）。
    /// 別プロジェクトへのドロップで UUID を新規採番するときに使う。
    pub fn remap_asset_refs(&mut self, map: &std::collections::HashMap<AssetRef, AssetRef>) {
        match self {
            Self::AssetRef(asset_ref) => {
                if let Some(new_ref) = map.get(asset_ref) {
                    *asset_ref = *new_ref;
                }
            }
            Self::Array(values) => {
                for value in values {
                    value.remap_asset_refs(map);
                }
            }
            Self::Map(values) => {
                for value in values.values_mut() {
                    value.remap_asset_refs(map);
                }
            }
            _ => {}
        }
    }
}

impl FieldTypeKind {
    /// TOML 値をこのフィールド種類に従って `FieldValue` に変換します。
    ///
    /// 型不一致や範囲外、無効な列挙型値・色文字列の場合は `ConvertError` を返します。
    /// `Float` に `Integer` が渡された場合はエラー救済として `Float` に変換します。
    pub fn parse_toml_to(&self, value: &toml::Value) -> Result<FieldValue, ConvertError> {
        match (self, value) {
            // Bool
            (FieldTypeKind::Bool, toml::Value::Boolean(b)) => Ok(FieldValue::Bool(*b)),

            // Int
            (FieldTypeKind::Int { min, max }, toml::Value::Integer(i)) => {
                if let Some(min_val) = min {
                    if i < min_val {
                        return Err(ConvertError::OutOfRange(format!(
                            "値 {i} は最小値 {min_val} 未満です"
                        )));
                    }
                }
                if let Some(max_val) = max {
                    if i > max_val {
                        return Err(ConvertError::OutOfRange(format!(
                            "値 {i} は最大値 {max_val} を超えています"
                        )));
                    }
                }
                Ok(FieldValue::Int(*i))
            }

            // Float
            (FieldTypeKind::Float { min, max, .. }, toml::Value::Float(f)) => {
                if let Some(min_val) = min {
                    if f < min_val {
                        return Err(ConvertError::OutOfRange(format!(
                            "値 {f} は最小値 {min_val} 未満です"
                        )));
                    }
                }
                if let Some(max_val) = max {
                    if f > max_val {
                        return Err(ConvertError::OutOfRange(format!(
                            "値 {f} は最大値 {max_val} を超えています"
                        )));
                    }
                }
                Ok(FieldValue::Float(*f))
            }
            // TOMLで 1.0 が Integer(1) と解釈された場合のエラー救済
            (FieldTypeKind::Float { min, max, .. }, toml::Value::Integer(i)) => {
                let f = *i as f64;
                if let Some(min_val) = min {
                    if f < *min_val {
                        return Err(ConvertError::OutOfRange(format!(
                            "値 {f} は最小値 {min_val} 未満です"
                        )));
                    }
                }
                if let Some(max_val) = max {
                    if f > *max_val {
                        return Err(ConvertError::OutOfRange(format!(
                            "値 {f} は最大値 {max_val} を超えています"
                        )));
                    }
                }
                Ok(FieldValue::Float(f))
            }

            // Enum
            (FieldTypeKind::Enum { options }, toml::Value::String(s)) => {
                if options.contains(s) {
                    Ok(FieldValue::Enum(s.clone()))
                } else {
                    Err(ConvertError::InvalidOption(format!(
                        "\"{s}\" は許可された選択肢 {options:?} に含まれません"
                    )))
                }
            }

            // String
            (FieldTypeKind::String, toml::Value::String(s)) => Ok(FieldValue::String(s.clone())),

            // AssetRef
            // TOML では UUID 文字列で書き、空文字列は未設定（nil UUID）として扱う。
            (FieldTypeKind::AssetRef, toml::Value::String(s)) => {
                if s.is_empty() {
                    Ok(FieldValue::AssetRef(AssetRef::nil()))
                } else {
                    parse_asset_ref(s)
                        .map(FieldValue::AssetRef)
                        .map_err(|_| ConvertError::TypeMismatch {
                            expected: "AssetRef (UUID string)",
                            got: format!("String({s:?})"),
                        })
                }
            }

            // FilePath
            // 単一文字列、または配列形式のどちらの TOML 表現にも対応
            (FieldTypeKind::FilePath { .. }, toml::Value::String(s)) => {
                Ok(FieldValue::Path(vec![PathBuf::from(s)]))
            }
            (FieldTypeKind::FilePath { .. }, toml::Value::Array(arr)) => {
                let mut paths = Vec::new();
                for item in arr {
                    if let toml::Value::String(s) = item {
                        paths.push(PathBuf::from(s));
                    } else {
                        return Err(ConvertError::TypeMismatch {
                            expected: "String (Path)",
                            got: item.type_str().to_string(),
                        });
                    }
                }
                Ok(FieldValue::Path(paths))
            }

            // Color
            (FieldTypeKind::Color, toml::Value::String(s)) => {
                let color = Self::parse_rgba_color(s)?;
                Ok(FieldValue::Color(color))
            }

            // Array
            (FieldTypeKind::Array { item_kind }, toml::Value::Array(arr)) => {
                let mut result = Vec::with_capacity(arr.len());
                for item in arr {
                    let parsed_item = FieldTypeKind::parse_toml_to(&item_kind, item)?;
                    result.push(parsed_item);
                }
                Ok(FieldValue::Array(result))
            }

            // Map
            (
                FieldTypeKind::Map {
                    value_kind,
                    known_keys,
                },
                toml::Value::Table(table),
            ) => {
                let mut result = BTreeMap::new();
                for (key, val) in table {
                    if let Some(keys) = known_keys {
                        if !keys.contains(key) {
                            continue; // 登録外のキーをスキップするか、エラーにするかを選択
                        }
                    }
                    let parsed_val = FieldTypeKind::parse_toml_to(&value_kind, val)?;
                    result.insert(key.clone(), parsed_val);
                }
                Ok(FieldValue::Map(result))
            }

            (FieldTypeKind::Group { fields, .. }, toml::Value::Table(table)) => {
                for key in table.keys() {
                    if !fields.iter().any(|field| field.key.local_name() == key) {
                        return Err(ConvertError::InvalidOption(format!(
                            "unknown group member `{key}`"
                        )));
                    }
                }
                let mut values = BTreeMap::new();
                for field in fields {
                    let value = match table.get(field.key.local_name()) {
                        Some(value) => field.kind.parse_toml_to(value)?,
                        None => field.default.clone(),
                    };
                    values.insert(field.key.local_name().to_owned(), value);
                }
                Ok(FieldValue::Map(values))
            }

            // Any: 構造検証は利用側に任せ、汎用変換だけ行う
            (FieldTypeKind::Any, value) => Self::any_from_toml(value),

            // 型不一致
            (expected_kind, actual_val) => Err(ConvertError::TypeMismatch {
                expected: match expected_kind {
                    FieldTypeKind::Bool => "Boolean",
                    FieldTypeKind::Int { .. } => "Integer",
                    FieldTypeKind::Float { .. } => "Float",
                    FieldTypeKind::Enum { .. } => "String (Enum)",
                    FieldTypeKind::String => "String",
                    FieldTypeKind::FilePath { .. } => "String or Array of Strings",
                    FieldTypeKind::AssetRef => "String (UUID)",
                    FieldTypeKind::Color => "String (Hex/Color)",
                    FieldTypeKind::Array { .. } => "Array",
                    FieldTypeKind::Map { .. } | FieldTypeKind::Group { .. } => "Table",
                    FieldTypeKind::Any => "Any",
                },
                got: actual_val.type_str().to_string(),
            }),
        }
    }

    fn any_from_toml(value: &toml::Value) -> Result<FieldValue, ConvertError> {
        Ok(match value {
            toml::Value::Boolean(b) => FieldValue::Bool(*b),
            toml::Value::Integer(i) => FieldValue::Int(*i),
            toml::Value::Float(f) => FieldValue::Float(*f),
            toml::Value::String(s) => FieldValue::String(s.clone()),
            toml::Value::Array(items) => FieldValue::Array(
                items
                    .iter()
                    .map(Self::any_from_toml)
                    .collect::<Result<Vec<_>, _>>()?,
            ),
            toml::Value::Table(table) => FieldValue::Map(
                table
                    .iter()
                    .map(|(key, value)| Ok((key.clone(), Self::any_from_toml(value)?)))
                    .collect::<Result<BTreeMap<_, _>, ConvertError>>()?,
            ),
            toml::Value::Datetime(datetime) => {
                return Err(ConvertError::TypeMismatch {
                    expected: "Any (without datetime)",
                    got: format!("Datetime({datetime})"),
                });
            }
        })
    }

    // 補助関数: `#RRGGBBAA` または `#RRGGBB` の文字列から RgbaColor へ変換
    fn parse_rgba_color(hex_str: &str) -> Result<RgbaColor, ConvertError> {
        let hex = hex_str.trim_start_matches('#');
        let (r8, g8, b8, a8) = match hex.len() {
            6 => (
                u8::from_str_radix(&hex[0..2], 16),
                u8::from_str_radix(&hex[2..4], 16),
                u8::from_str_radix(&hex[4..6], 16),
                Ok(255),
            ),
            8 => (
                u8::from_str_radix(&hex[0..2], 16),
                u8::from_str_radix(&hex[2..4], 16),
                u8::from_str_radix(&hex[4..6], 16),
                u8::from_str_radix(&hex[6..8], 16),
            ),
            _ => return Err(ConvertError::InvalidColor(hex_str.to_string())),
        };

        match (r8, g8, b8, a8) {
            (Ok(r8), Ok(g8), Ok(b8), Ok(a8)) => Ok(RgbaColor {
                r: r8 as f32 / 255.0,
                g: g8 as f32 / 255.0,
                b: b8 as f32 / 255.0,
                a: a8 as f32 / 255.0,
            }),
            _ => Err(ConvertError::InvalidColor(hex_str.to_string())),
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/plugin/property/value_tests.rs"]
mod tests;
