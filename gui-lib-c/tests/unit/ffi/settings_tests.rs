use esotereel_gui_lib::{NamespacedID, PropertyKey};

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
