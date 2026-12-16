//! 統一された設定の FFI です。
//!
//! 組み込みキーとプラグインの設定キーを1つのレジストリ（`SettingsStore`）
//! で扱い、`settings.toml` ファイルを層ごとに読み書きします。
//! 層は 0=ユーザー、1=プロジェクトです。プロジェクト層のファイルは、
//! サーバーが現在開いているプロジェクトフォルダ内の `settings.toml` です。
//!
//! 値はクリッププロパティと同じ `CFieldValue` で受け渡しします。
//! `core:log.level`／`core:log.filters` は層ファイルではなく
//! PreBootstrapSettings で永続化します（`core_backed`）。
//!
//! 実装は `esotereel_gui_lib::settings`（`ClientState` のメソッド）に
//! あり、ここは C 構造体への詰め替えだけを行います。

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::Arc,
};

use esotereel_gui_lib::{
    EsotereelError, FieldTypeKind, FieldValue, PropertyPath, PropertySchema,
    settings::{Layer, NumericRange, SettingScope},
    state::ClientState,
};

use crate::ffi::{
    array::FfiArray,
    field_value::CFieldValue,
    option::FfiOption,
    result::{FfiResult, FfiResultVoid},
    state::ClientStateHandle,
    stringview::{FfiOwnedString, FfiStringView},
};

/// `SettingScope` の C 表現です。
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CSettingScope {
    UserOnly = 0,
    ProjectOnly = 1,
    Overridable = 2,
}

impl From<SettingScope> for CSettingScope {
    fn from(scope: SettingScope) -> Self {
        match scope {
            SettingScope::UserOnly => CSettingScope::UserOnly,
            SettingScope::ProjectOnly => CSettingScope::ProjectOnly,
            SettingScope::Overridable => CSettingScope::Overridable,
        }
    }
}

fn settings_field_type(kind: &FieldTypeKind) -> SettingsFieldType {
    match kind {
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
    }
}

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

    pub fn from_clip_leaf(path: &PropertyPath, field: &PropertySchema) -> Self {
        let mut schema = Self::from_schema(field);
        // Transfer ownership of the replacement key; all other ABI fields are unchanged.
        unsafe {
            schema.key.free();
        }
        schema.key = FfiOwnedString::from_string(path.to_string());
        schema
    }

    pub fn from_schema(schema: &PropertySchema) -> Self {
        let category_str = schema.category.join(" > ");
        let default_value = CFieldValue::wrap_ffi(&schema.default);
        let range = NumericRange::from_kind(&schema.kind);

        Self {
            key: FfiOwnedString::from_string(schema.key.address()),
            category: FfiOwnedString::from_string(category_str),
            label: FfiOwnedString::from_string(schema.label.clone()),
            kind_type: settings_field_type(&schema.kind),
            default_value,
            min_int: FfiOption::from(range.min_int),
            max_int: FfiOption::from(range.max_int),
            min_float: FfiOption::from(range.min_float),
            max_float: FfiOption::from(range.max_float),
        }
    }
}

/// 宣言済みキー1件の、ある層から見た状態です。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CSetting {
    pub key: FfiOwnedString,
    pub category: FfiOwnedString,
    pub label: FfiOwnedString,
    pub scope: CSettingScope,
    pub kind_type: SettingsFieldType,
    /// この層で編集できるかどうか（スコープ外なら false）。
    pub editable_here: bool,
    /// この層に値が設定されているかどうか。
    pub is_set: bool,
    /// この層の値（未設定なら None）。
    pub layer_value: FfiOption<CFieldValue>,
    /// 階層解決した実効値（未設定が実効値なら None）。
    pub effective_value: FfiOption<CFieldValue>,
    /// 既定値（「未設定」が既定のキーでは None）。
    pub default_value: FfiOption<CFieldValue>,
    /// Int kind の min（未宣言なら None）。
    pub min_int: FfiOption<i64>,
    /// Int kind の max（未宣言なら None）。
    pub max_int: FfiOption<i64>,
    /// Float kind の min（未宣言なら None）。
    pub min_float: FfiOption<f64>,
    /// Float kind の max（未宣言なら None）。
    pub max_float: FfiOption<f64>,
}

fn check_ptr(ptr_state: *const ClientStateHandle) -> anyhow::Result<()> {
    if ptr_state.is_null() {
        return Err(EsotereelError::NullPointer("ptr_state".to_string()).into());
    }
    Ok(())
}

fn state_of(ptr_state: *const ClientStateHandle) -> Arc<ClientState> {
    ClientStateHandle::from_ptr(ptr_state)
}

fn layer_of(layer: u8) -> anyhow::Result<Layer> {
    match layer {
        0 => Ok(Layer::User),
        1 => Ok(Layer::Project),
        _ => anyhow::bail!("invalid settings layer {layer}"),
    }
}

fn c_field_value_of(value: Option<FieldValue>) -> FfiOption<CFieldValue> {
    match value {
        Some(value) => FfiOption::some(CFieldValue::wrap_ffi(&value)),
        None => FfiOption::none(),
    }
}

pub type CSettingArrayResult = FfiResult<FfiArray<CSetting>>;

#[unsafe(no_mangle)]
pub extern "C" fn settings_list(
    ptr_state: *const ClientStateHandle,
    layer: u8,
) -> CSettingArrayResult {
    fn inner(
        ptr_state: *const ClientStateHandle,
        layer: u8,
    ) -> anyhow::Result<FfiArray<CSetting>> {
        check_ptr(ptr_state)?;
        let entries = state_of(ptr_state).settings_list(layer_of(layer)?)?;
        let entries: Vec<CSetting> = entries
            .into_iter()
            .map(|entry| {
                let range = NumericRange::from_kind(&entry.kind);
                CSetting {
                    key: FfiOwnedString::from_string(entry.key),
                    category: FfiOwnedString::from_string(entry.category.join(" > ")),
                    label: FfiOwnedString::from_string(entry.label),
                    scope: CSettingScope::from(entry.scope),
                    kind_type: settings_field_type(&entry.kind),
                    editable_here: entry.editable_here,
                    is_set: entry.is_set,
                    layer_value: c_field_value_of(entry.layer_value),
                    effective_value: c_field_value_of(entry.effective_value),
                    default_value: c_field_value_of(entry.default_value),
                    min_int: FfiOption::from(range.min_int),
                    max_int: FfiOption::from(range.max_int),
                    min_float: FfiOption::from(range.min_float),
                    max_float: FfiOption::from(range.max_float),
                }
            })
            .collect();
        Ok(FfiArray::from_vec(entries))
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, layer))) {
        Ok(Ok(v)) => FfiResult::ok(v),
        Ok(Err(e)) => FfiResult::err(e),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

pub type CFieldValueResult = FfiResult<FfiOption<CFieldValue>>;

/// 指定キーの実効値を返します。未宣言・未設定のキーは None です。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn settings_get_value(
    ptr_state: *const ClientStateHandle,
    key: FfiStringView,
) -> CFieldValueResult {
    fn inner(
        ptr_state: *const ClientStateHandle,
        key: FfiStringView,
    ) -> anyhow::Result<Option<CFieldValue>> {
        check_ptr(ptr_state)?;
        let value = state_of(ptr_state).settings_get_value(key.as_str()?)?;
        Ok(value.map(|value| CFieldValue::wrap_ffi(&value)))
    }

    FfiResult::from_panic_result_result_option(
        catch_unwind(AssertUnwindSafe(|| inner(ptr_state, key))),
        FfiOption::from,
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn settings_set(
    ptr_state: *const ClientStateHandle,
    layer: u8,
    key: FfiStringView,
    value: CFieldValue,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        layer: u8,
        key: FfiStringView,
        value: CFieldValue,
    ) -> anyhow::Result<()> {
        check_ptr(ptr_state)?;
        let layer = layer_of(layer)?;
        let key = key.as_str()?;
        let value = value.unwrap_ffi()?;
        state_of(ptr_state).settings_set(layer, key, value)
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, layer, key, value))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn settings_reset(
    ptr_state: *const ClientStateHandle,
    layer: u8,
    key: FfiStringView,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        layer: u8,
        key: FfiStringView,
    ) -> anyhow::Result<()> {
        check_ptr(ptr_state)?;
        let layer = layer_of(layer)?;
        let key = key.as_str()?;
        state_of(ptr_state).settings_reset(layer, key)
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, layer, key))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

#[cfg(test)]
mod tests {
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
}
