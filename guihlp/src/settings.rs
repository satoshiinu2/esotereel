use esotereel_lib::plugin::property::{PropertySchema, value::FieldTypeKind};

use crate::ffi::{field_value::CFieldValue, option::FfiOption, stringview::FfiOwnedString};

#[repr(C)]
#[derive(Clone, Copy)]
pub enum SettingsFieldType {
    Bool,
    Int,
    Float,
    Enum,
    String,
    FilePath,
    Color,
    Array,
    Map,
    AssetRef,
}

/// Int/Float kind が宣言する min/max（FFI へ渡す直前の形）。
///
/// kind が Int/Float でない場合や bound が未宣言の場合は None になる。
/// FFI 構造体へはこのまま展開する。文字列化して渡すことはしない。
#[derive(Clone, Copy, Default)]
pub struct NumericRange {
    pub min_int: FfiOption<i64>,
    pub max_int: FfiOption<i64>,
    pub min_float: FfiOption<f64>,
    pub max_float: FfiOption<f64>,
}

impl NumericRange {
    pub fn from_kind(kind: &FieldTypeKind) -> Self {
        match kind {
            FieldTypeKind::Int { min, max } => Self {
                min_int: FfiOption::from(*min),
                max_int: FfiOption::from(*max),
                ..Self::default()
            },
            FieldTypeKind::Float { min, max, .. } => Self {
                min_float: FfiOption::from(*min),
                max_float: FfiOption::from(*max),
                ..Self::default()
            },
            _ => Self::default(),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct FfiPropertySchema {
    pub key: FfiOwnedString,
    pub category: FfiOwnedString,
    pub label: FfiOwnedString,
    pub kind_type: SettingsFieldType,
    pub default_value: CFieldValue,
    /// Int kind の min（未宣言なら None）。
    pub min_int: FfiOption<i64>,
    /// Int kind の max（未宣言なら None）。
    pub max_int: FfiOption<i64>,
    /// Float kind の min（未宣言なら None）。
    pub min_float: FfiOption<f64>,
    /// Float kind の max（未宣言なら None）。
    pub max_float: FfiOption<f64>,
}

impl FfiPropertySchema {
    pub fn from_clip_fields(fields: &[PropertySchema]) -> anyhow::Result<Vec<Self>> {
        Ok(PropertySchema::leaf_fields(fields)?
            .into_iter()
            .map(|(path, field)| Self::from_clip_leaf(&path, &field))
            .collect())
    }

    pub fn from_clip_leaf(
        path: &esotereel_lib::plugin::property::PropertyPath,
        field: &PropertySchema,
    ) -> Self {
        let mut schema = Self::from_schema(field);
        // Transfer ownership of the replacement key; all other ABI fields are unchanged.
        unsafe {
            schema.key.free();
        }
        schema.key = FfiOwnedString::from_string(path.to_string());
        schema
    }

    pub fn from_schema(schema: &PropertySchema) -> Self {
        let kind_type = match &schema.kind {
            FieldTypeKind::Bool => SettingsFieldType::Bool,
            FieldTypeKind::Int { .. } => SettingsFieldType::Int,
            FieldTypeKind::Float { .. } => SettingsFieldType::Float,
            FieldTypeKind::Enum { .. } => SettingsFieldType::Enum,
            FieldTypeKind::String => SettingsFieldType::String,
            FieldTypeKind::AssetRef => SettingsFieldType::AssetRef,
            FieldTypeKind::FilePath { .. } => SettingsFieldType::FilePath,
            FieldTypeKind::Color => SettingsFieldType::Color,
            FieldTypeKind::Array { .. } => SettingsFieldType::Array,
            FieldTypeKind::Map { .. } | FieldTypeKind::Group { .. } => SettingsFieldType::Map,
        };

        let category_str = schema.category.join(" > ");
        let default_value = CFieldValue::wrap_ffi(&schema.default);
        let range = NumericRange::from_kind(&schema.kind);

        Self {
            key: FfiOwnedString::from_string(schema.key.address()),
            category: FfiOwnedString::from_string(category_str),
            label: FfiOwnedString::from_string(schema.label.clone()),
            kind_type,
            default_value,
            min_int: range.min_int,
            max_int: range.max_int,
            min_float: range.min_float,
            max_float: range.max_float,
        }
    }
}

#[cfg(test)]
mod tests {
    use esotereel_lib::plugin::{
        NamespacedID,
        property::{PropertyKey, value::FieldValue},
    };

    use super::*;

    fn schema(kind: FieldTypeKind) -> PropertySchema {
        PropertySchema {
            key: PropertyKey::new(NamespacedID::new("test", "field").unwrap(), "field").unwrap(),
            category: Vec::new(),
            label: "Field".to_string(),
            kind,
            default: FieldValue::Int(0),
            capability: None,
            settings_scope: None,
        }
    }

    #[test]
    fn numeric_range_int_with_bounds() {
        let range = NumericRange::from_kind(&FieldTypeKind::Int {
            min: Some(0),
            max: Some(100),
        });
        assert_eq!(range.min_int.as_option(), Some(0));
        assert_eq!(range.max_int.as_option(), Some(100));
        assert!(!range.min_float.has_value);
        assert!(!range.max_float.has_value);
    }

    #[test]
    fn numeric_range_int_without_bounds_is_none() {
        let range = NumericRange::from_kind(&FieldTypeKind::Int {
            min: None,
            max: None,
        });
        assert!(!range.min_int.has_value);
        assert!(!range.max_int.has_value);
        assert!(!range.min_float.has_value);
        assert!(!range.max_float.has_value);
    }

    #[test]
    fn numeric_range_float_with_bounds() {
        let range = NumericRange::from_kind(&FieldTypeKind::Float {
            min: Some(0.0),
            max: Some(1.0),
            step: 0.01,
        });
        assert!(!range.min_int.has_value);
        assert!(!range.max_int.has_value);
        assert_eq!(range.min_float.as_option(), Some(0.0));
        assert_eq!(range.max_float.as_option(), Some(1.0));
    }

    #[test]
    fn numeric_range_non_numeric_kind_is_none() {
        let range = NumericRange::from_kind(&FieldTypeKind::Bool);
        assert!(!range.min_int.has_value);
        assert!(!range.max_int.has_value);
        assert!(!range.min_float.has_value);
        assert!(!range.max_float.has_value);
    }

    #[test]
    fn from_schema_exposes_int_min_max() {
        let ffi = FfiPropertySchema::from_schema(&schema(FieldTypeKind::Int {
            min: Some(0),
            max: Some(100),
        }));
        assert!(matches!(ffi.kind_type, SettingsFieldType::Int));
        assert_eq!(ffi.min_int.as_option(), Some(0));
        assert_eq!(ffi.max_int.as_option(), Some(100));
        assert!(!ffi.min_float.has_value);
        assert!(!ffi.max_float.has_value);
    }

    #[test]
    fn from_schema_without_bounds_exposes_none() {
        let ffi = FfiPropertySchema::from_schema(&schema(FieldTypeKind::Int {
            min: None,
            max: None,
        }));
        assert!(!ffi.min_int.has_value);
        assert!(!ffi.max_int.has_value);
    }
}
