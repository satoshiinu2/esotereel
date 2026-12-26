use std::{
    collections::{BTreeMap, HashMap},
    panic::{AssertUnwindSafe, catch_unwind},
};

use esotereel_gui_lib::{
    Clip, ClipId, EsotereelError, FieldValue, NamespacedID, ShaderStackEntry, TimelineId,
    clip_property::{ComputeShaderInfo, clip_shader_stack},
    commands::CommandQueue,
};

use crate::ffi::{
    array::FfiArray,
    field_value::CFieldValue,
    result::{FfiResult, FfiResultVoid, TypedResult},
    settings::FfiPropertySchema,
    state::ClientStateHandle,
    stringview::FfiOwnedString,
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

    fn unwrap_ffi(&self) -> Result<NamespacedID, EsotereelError> {
        NamespacedID::new(self.plugin_id.as_str()?, self.local_id.as_str()?).typed()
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

    fn unwrap_ffi(&self) -> Result<ShaderStackEntry, EsotereelError> {
        let properties = match self.properties.unwrap_ffi()? {
            FieldValue::Map(values) => values.into_iter().collect::<HashMap<_, _>>(),
            _ => {
                return Err(EsotereelError::InvalidInput(
                    "shader stack entry properties must be a map".to_string(),
                ));
            }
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

impl CComputeShaderInfo {
    pub(crate) fn pack(info: &ComputeShaderInfo) -> Self {
        Self {
            shader_id: CNamespacedId::wrap_ffi(&info.shader_id),
            name: FfiOwnedString::from_string(info.name.clone()),
            properties: FfiArray::from_vec(
                info.properties
                    .iter()
                    .map(|property| {
                        FfiPropertySchema::from_schema_with_key(
                            &property.schema,
                            &property.local_key,
                        )
                    })
                    .collect(),
            ),
        }
    }
}

pub type CShaderStackArrayResult = FfiResult<FfiArray<CShaderStackEntry>>;
pub type CComputeShaderArrayResult = FfiResult<FfiArray<CComputeShaderInfo>>;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn clip_get_shader_stack(ptr: *const Clip) -> CShaderStackArrayResult {
    fn inner(ptr: *const Clip) -> Result<FfiArray<CShaderStackEntry>, EsotereelError> {
        if ptr.is_null() {
            return Err(EsotereelError::NullPointer("ptr".to_string()).into());
        }
        let clip = unsafe { &*ptr };
        Ok(FfiArray::from_vec(
            clip_shader_stack(clip)
                .iter()
                .map(CShaderStackEntry::wrap_ffi)
                .collect(),
        ))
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
    ) -> Result<(), EsotereelError> {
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
        let stack: Vec<ShaderStackEntry> = raw
            .iter()
            .map(CShaderStackEntry::unwrap_ffi)
            .collect::<Result<_, EsotereelError>>()?;
        let queue = unsafe { &mut *ptr_queue };
        queue.req_cmd_set_clip_shader_stack(timeline_id, clip_id, stack);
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
    fn inner(
        ptr_state: *const ClientStateHandle,
    ) -> Result<FfiArray<CComputeShaderInfo>, EsotereelError> {
        if ptr_state.is_null() {
            return Err(EsotereelError::NullPointer("ptr_state".to_string()).into());
        }
        let infos = ClientStateHandle::from_ptr(ptr_state).available_compute_shaders()?;
        Ok(FfiArray::from_vec(
            infos.iter().map(CComputeShaderInfo::pack).collect(),
        ))
    }

    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state))) {
        Ok(r) => FfiResult::from_result(r),
        Err(panic) => FfiResult::err_panic(panic),
    }
}
