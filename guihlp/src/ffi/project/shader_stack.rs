use std::{
    collections::{BTreeMap, HashMap},
    panic::{catch_unwind, AssertUnwindSafe},
};

use esotereel_lib::{
    plugin::{
        NamespacedID, PluginLoader,
        property::value::FieldValue,
        shader::ShaderProperty,
    },
    project::{
        Clip,
        clip::ShaderStackEntry,
        command::CommandRequest,
        ids::{ClipId, TimelineId},
    },
    util::result::{EsotereelError, LockExt},
};

use crate::{
    commands::CommandQueue,
    ffi::{
        array::FfiArray,
        field_value::CFieldValue,
        result::{FfiResult, FfiResultVoid},
        state::ClientStateHandle,
        stringview::FfiOwnedString,
    },
    settings::FfiPropertySchema,
};

/// 名前空間付き ID の C 表現。`plugin_id` と `local_id` を分けて渡し、
/// 結合文字列のパースを境界で要求しません。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CNamespacedId {
    pub plugin_id: FfiOwnedString,
    pub local_id: FfiOwnedString,
}

impl CNamespacedId {
    fn wrap_ffi(id: &NamespacedID) -> Self {
        Self {
            plugin_id: FfiOwnedString::from_string(id.plugin_id().to_string()),
            local_id: FfiOwnedString::from_string(id.local_id().to_string()),
        }
    }

    fn unwrap_ffi(&self) -> anyhow::Result<NamespacedID> {
        NamespacedID::new(self.plugin_id.as_str()?, self.local_id.as_str()?)
    }
}

/// シェーダスタック 1 件の C 表現。`properties` はキー→値の Map 型
/// `CFieldValue` で、宣言されたローカルキーをそのまま保持します。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CShaderStackEntry {
    pub shader_id: CNamespacedId,
    pub properties: CFieldValue,
}

impl CShaderStackEntry {
    pub(crate) fn wrap_ffi(entry: &ShaderStackEntry) -> Self {
        let properties: BTreeMap<String, FieldValue> = entry
            .properties
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        Self {
            shader_id: CNamespacedId::wrap_ffi(&entry.shader_id),
            properties: CFieldValue::wrap_ffi(&FieldValue::Map(properties)),
        }
    }

    fn unwrap_ffi(&self) -> anyhow::Result<ShaderStackEntry> {
        let properties = match self.properties.unwrap_ffi()? {
            FieldValue::Map(values) => values.into_iter().collect::<HashMap<_, _>>(),
            _ => anyhow::bail!("shader stack entry properties must be a map"),
        };
        Ok(ShaderStackEntry {
            shader_id: self.shader_id.unwrap_ffi()?,
            properties,
        })
    }
}

/// 追加可能な compute シェーダ 1 件の C 表現。固有プロパティの宣言は
/// 既存の `FfiPropertySchema` 形式で渡し、キーはシェーダ内のローカル名です。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CComputeShaderInfo {
    pub shader_id: CNamespacedId,
    pub name: FfiOwnedString,
    pub properties: FfiArray<FfiPropertySchema>,
}

pub type CShaderStackArrayResult = FfiResult<FfiArray<CShaderStackEntry>>;
pub type CComputeShaderArrayResult = FfiResult<FfiArray<CComputeShaderInfo>>;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn clip_get_shader_stack(ptr: *const Clip) -> CShaderStackArrayResult {
    fn inner(ptr: *const Clip) -> anyhow::Result<FfiArray<CShaderStackEntry>> {
        if ptr.is_null() {
            return Err(EsotereelError::NullPointer("ptr".to_string()).into());
        }
        let clip = unsafe { &*ptr };
        let entries = clip
            .shader_stack()
            .iter()
            .map(CShaderStackEntry::wrap_ffi)
            .collect();
        Ok(FfiArray::from_vec(entries))
    }

    match catch_unwind(AssertUnwindSafe(|| inner(ptr))) {
        Ok(r) => FfiResult::from_result(r),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn clip_set_shader_stack(
    ptr_queue: *mut CommandQueue,
    timeline_id: TimelineId,
    clip_id: ClipId,
    entries: *const CShaderStackEntry,
    len: usize,
) -> FfiResultVoid {
    fn inner(
        ptr_queue: *mut CommandQueue,
        timeline_id: TimelineId,
        clip_id: ClipId,
        entries: *const CShaderStackEntry,
        len: usize,
    ) -> anyhow::Result<()> {
        if ptr_queue.is_null() {
            return Err(EsotereelError::NullPointer("ptr_queue".to_string()).into());
        }
        if entries.is_null() && len != 0 {
            return Err(EsotereelError::NullPointer("entries".to_string()).into());
        }
        let raw = if len == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(entries, len) }
        };
        let stack: anyhow::Result<Vec<ShaderStackEntry>> =
            raw.iter().map(CShaderStackEntry::unwrap_ffi).collect();
        let queue = unsafe { &mut *ptr_queue };
        queue.enqueue(
            timeline_id,
            CommandRequest::SetClipShaderStack {
                clip_id,
                stack: stack?,
            },
        );
        Ok(())
    }

    match catch_unwind(AssertUnwindSafe(|| {
        inner(ptr_queue, timeline_id, clip_id, entries, len)
    })) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn clip_get_available_compute_shaders(
    ptr_state: *const ClientStateHandle,
) -> CComputeShaderArrayResult {
    fn inner(ptr_state: *const ClientStateHandle) -> anyhow::Result<FfiArray<CComputeShaderInfo>> {
        if ptr_state.is_null() {
            return Err(EsotereelError::NullPointer("ptr_state".to_string()).into());
        }
        let state = ClientStateHandle::from_ptr(ptr_state);
        let plugin_loader = state.plugin_loader.read_or_err()?;
        Ok(FfiArray::from_vec(compute_shader_infos(&plugin_loader)))
    }

    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state))) {
        Ok(r) => FfiResult::from_result(r),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

/// 追加可能な compute シェーダの一覧を所有値で返します。
/// スナップショット取得（`clip_get_properties_snapshot`）と共有します。
pub(crate) fn compute_shader_infos(plugin_loader: &PluginLoader) -> Vec<CComputeShaderInfo> {
    plugin_loader
        .get_compute_shaders()
        .iter()
        .map(|definition| {
            let properties = definition
                .properties
                .iter()
                .filter_map(|property| match property {
                    ShaderProperty::Own(schema) => {
                        let mut ffi_schema = FfiPropertySchema::from_schema(schema);
                        unsafe {
                            ffi_schema.key.free();
                        }
                        ffi_schema.key =
                            FfiOwnedString::from_string(schema.key.local_name().to_string());
                        Some(ffi_schema)
                    }
                    ShaderProperty::Core { .. } => None,
                })
                .collect();
            CComputeShaderInfo {
                shader_id: CNamespacedId::wrap_ffi(&definition.id),
                name: FfiOwnedString::from_string(definition.name.clone()),
                properties: FfiArray::from_vec(properties),
            }
        })
        .collect()
}
