use esotereel_lib::plugin::property::{PropertySchema, value::FieldTypeKind};

use crate::ffi::{field_value::CFieldValue, stringview::FfiOwnedString};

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

#[repr(C)]
#[derive(Clone, Copy)]
pub struct FfiPropertySchema {
    pub key: FfiOwnedString,
    pub category: FfiOwnedString,
    pub label: FfiOwnedString,
    pub kind_type: SettingsFieldType,
    pub default_value: CFieldValue,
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

        Self {
            key: FfiOwnedString::from_string(schema.key.address()),
            category: FfiOwnedString::from_string(category_str),
            label: FfiOwnedString::from_string(schema.label.clone()),
            kind_type,
            default_value,
        }
    }
}
