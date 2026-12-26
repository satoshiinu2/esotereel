use std::panic::{AssertUnwindSafe, catch_unwind};

use esotereel_gui_lib::{
    Clip, ClipBindingValue, ClipId, EsotereelError, TimelineId,
    clip_property::{
        LeafField, ShaderStackField, clip_property_value, clip_shader_stack_property_value,
    },
    commands::CommandQueue,
};

use crate::ffi::{
    array::FfiArray,
    field_value::CFieldValue,
    option::FfiOption,
    result::{FfiResult, FfiResultVoid},
    settings::FfiPropertySchema,
    state::ClientStateHandle,
    stringview::{FfiOwnedString, FfiStringView},
};

use super::shader_stack::{CComputeShaderInfo, CShaderStackEntry};

// ClipBindingValueのC表現
// 今はStaticのみ。将来Keyframesが増えたらタグを1つ足すだけで拡張できる形。

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CClipBindingValueTag {
    Static,
    // 将来: Keyframes,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union CClipBindingValueData {
    pub static_value: CFieldValue,
    // 将来: pub keyframes: CClipKeyframeArray,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CClipBindingValue {
    pub tag: CClipBindingValueTag,
    pub data: CClipBindingValueData,
}

impl CClipBindingValue {
    pub fn wrap_ffi(value: &ClipBindingValue) -> Self {
        match value {
            ClipBindingValue::Static(fv) => CClipBindingValue {
                tag: CClipBindingValueTag::Static,
                data: CClipBindingValueData {
                    static_value: CFieldValue::wrap_ffi(fv),
                },
            },
        }
    }

    pub fn unwrap_ffi(&self) -> Result<ClipBindingValue, EsotereelError> {
        unsafe {
            match self.tag {
                CClipBindingValueTag::Static => Ok(ClipBindingValue::Static(
                    self.data.static_value.unwrap_ffi()?,
                )),
            }
        }
    }
}

fn pack_leaf_field(field: &LeafField) -> FfiPropertySchema {
    FfiPropertySchema::from_schema_with_key(&field.schema, &field.key)
}

pub type CClipBindingValueResult = FfiResult<FfiOption<CClipBindingValue>>;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn clip_get_property_value(
    ptr: *const Clip,
    key: FfiStringView,
) -> CClipBindingValueResult {
    fn inner(
        ptr: *const Clip,
        key: FfiStringView,
    ) -> Result<Option<CClipBindingValue>, EsotereelError> {
        if ptr.is_null() {
            return Err(EsotereelError::NullPointer("ptr".to_string()).into());
        }
        let clip = unsafe { &*ptr };
        let value = clip_property_value(clip, key.as_str()?)?;
        Ok(value
            .map(ClipBindingValue::Static)
            .as_ref()
            .map(CClipBindingValue::wrap_ffi))
    }

    match catch_unwind(AssertUnwindSafe(|| inner(ptr, key))) {
        Ok(r) => FfiResult::from_result(r.map(FfiOption::from)),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

pub type FfiPropertySchemaArrayResult = FfiResult<FfiArray<FfiPropertySchema>>;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn clip_get_all_fields(
    ptr_state: *const ClientStateHandle,
    ptr_clip: *const Clip,
) -> FfiPropertySchemaArrayResult {
    fn inner(
        ptr_state: *const ClientStateHandle,
        ptr_clip: *const Clip,
    ) -> Result<FfiArray<FfiPropertySchema>, EsotereelError> {
        if ptr_state.is_null() || ptr_clip.is_null() {
            return Err(EsotereelError::NullPointer("ptr_clip".to_string()).into());
        }
        let clip = unsafe { &*ptr_clip };
        let fields = ClientStateHandle::from_ptr(ptr_state).clip_all_fields(clip)?;
        Ok(FfiArray::from_vec(
            fields.iter().map(pack_leaf_field).collect(),
        ))
    }

    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, ptr_clip))) {
        Ok(Ok(v)) => FfiResult::ok(v),
        Ok(Err(e)) => FfiResult::err(e),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn clip_get_common_fields(
    ptr_state: *const ClientStateHandle,
    ptr_clips: *const *const Clip,
    num_clips: usize,
) -> FfiPropertySchemaArrayResult {
    fn inner(
        ptr_state: *const ClientStateHandle,
        ptr_clips: *const *const Clip,
        num_clips: usize,
    ) -> Result<FfiArray<FfiPropertySchema>, EsotereelError> {
        if ptr_state.is_null() || ptr_clips.is_null() || num_clips == 0 {
            return Err(EsotereelError::NullPointer("ptr_clips".to_string()).into());
        }
        let clips = unsafe { std::slice::from_raw_parts(ptr_clips, num_clips) };
        let clip_refs: Vec<&Clip> = clips.iter().map(|&ptr| unsafe { &*ptr }).collect();
        let fields = ClientStateHandle::from_ptr(ptr_state).clip_common_fields(&clip_refs)?;
        Ok(FfiArray::from_vec(
            fields.iter().map(pack_leaf_field).collect(),
        ))
    }

    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, ptr_clips, num_clips))) {
        Ok(Ok(v)) => FfiResult::ok(v),
        Ok(Err(e)) => FfiResult::err(e),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

pub type FfiStringArrayResult = FfiResult<FfiArray<FfiOwnedString>>;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn clip_get_categories(
    ptr_state: *const ClientStateHandle,
    ptr: *const Clip,
) -> FfiStringArrayResult {
    fn inner(
        ptr_state: *const ClientStateHandle,
        ptr: *const Clip,
    ) -> Result<FfiArray<FfiOwnedString>, EsotereelError> {
        if ptr_state.is_null() || ptr.is_null() {
            return Err(EsotereelError::NullPointer("ptr".to_string()).into());
        }
        let clip = unsafe { &*ptr };
        let cats = ClientStateHandle::from_ptr(ptr_state).clip_categories(clip)?;
        Ok(FfiArray::from_vec(
            cats.into_iter().map(FfiOwnedString::from_string).collect(),
        ))
    }

    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, ptr))) {
        Ok(Ok(v)) => FfiResult::ok(v),
        Ok(Err(e)) => FfiResult::err(e),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn clip_set_property_value(
    ptr_queue: *mut CommandQueue,
    timeline_id: TimelineId,
    clip_id: ClipId,
    key: FfiStringView,
    value: CClipBindingValue,
) -> FfiResultVoid {
    fn inner(
        ptr_queue: *mut CommandQueue,
        timeline_id: TimelineId,
        clip_id: ClipId,
        key: FfiStringView,
        value: CClipBindingValue,
    ) -> Result<(), EsotereelError> {
        if ptr_queue.is_null() {
            return Err(EsotereelError::NullPointer("ptr_queue".to_string()).into());
        }
        let key = key.as_str()?;
        let value = value.unwrap_ffi()?;
        let queue = unsafe { &mut *ptr_queue };
        queue.req_cmd_set_clip_property_value(timeline_id, clip_id, key, value)
    }

    match catch_unwind(AssertUnwindSafe(|| {
        inner(ptr_queue, timeline_id, clip_id, key, value)
    })) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

/// シェーダスタックエントリの固有プロパティ 1 件分の編集用情報です。
/// スキーマはコンポーネントのプロパティと共通の `FfiPropertySchema` で、
/// 対象エントリは `stack_index`、値のキーは `local_key` で構造的に渡します。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FfiShaderStackField {
    pub schema: FfiPropertySchema,
    pub stack_index: u32,
    pub local_key: FfiOwnedString,
}

impl FfiShaderStackField {
    fn pack(field: &ShaderStackField) -> Self {
        Self {
            schema: FfiPropertySchema::from_schema(&field.schema),
            stack_index: field.stack_index,
            local_key: FfiOwnedString::from_string(field.local_key.clone()),
        }
    }
}

pub type FfiShaderStackFieldArrayResult = FfiResult<FfiArray<FfiShaderStackField>>;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn clip_get_shader_stack_fields(
    ptr_state: *const ClientStateHandle,
    ptr_clip: *const Clip,
) -> FfiShaderStackFieldArrayResult {
    fn inner(
        ptr_state: *const ClientStateHandle,
        ptr_clip: *const Clip,
    ) -> Result<FfiArray<FfiShaderStackField>, EsotereelError> {
        if ptr_state.is_null() || ptr_clip.is_null() {
            return Err(EsotereelError::NullPointer("ptr_clip".to_string()).into());
        }
        let clip = unsafe { &*ptr_clip };
        let fields = ClientStateHandle::from_ptr(ptr_state).clip_shader_stack_fields(clip)?;
        Ok(FfiArray::from_vec(
            fields.iter().map(FfiShaderStackField::pack).collect(),
        ))
    }

    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, ptr_clip))) {
        Ok(Ok(v)) => FfiResult::ok(v),
        Ok(Err(e)) => FfiResult::err(e),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

pub type CFieldValueOptionResult = FfiResult<FfiOption<CFieldValue>>;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn clip_get_shader_stack_property_value(
    ptr: *const Clip,
    stack_index: u32,
    key: FfiStringView,
) -> CFieldValueOptionResult {
    fn inner(
        ptr: *const Clip,
        stack_index: u32,
        key: FfiStringView,
    ) -> Result<Option<CFieldValue>, EsotereelError> {
        if ptr.is_null() {
            return Err(EsotereelError::NullPointer("ptr".to_string()).into());
        }
        let clip = unsafe { &*ptr };
        let value = clip_shader_stack_property_value(clip, stack_index, key.as_str()?)?;
        Ok(value.as_ref().map(CFieldValue::wrap_ffi))
    }

    match catch_unwind(AssertUnwindSafe(|| inner(ptr, stack_index, key))) {
        Ok(r) => FfiResult::from_result(r.map(FfiOption::from)),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn clip_set_shader_stack_property_value(
    ptr_state: *const ClientStateHandle,
    ptr_clip: *const Clip,
    ptr_queue: *mut CommandQueue,
    timeline_id: TimelineId,
    clip_id: ClipId,
    stack_index: u32,
    key: FfiStringView,
    value: CFieldValue,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        ptr_clip: *const Clip,
        ptr_queue: *mut CommandQueue,
        timeline_id: TimelineId,
        clip_id: ClipId,
        stack_index: u32,
        key: FfiStringView,
        value: CFieldValue,
    ) -> Result<(), EsotereelError> {
        if ptr_state.is_null() || ptr_clip.is_null() || ptr_queue.is_null() {
            return Err(EsotereelError::NullPointer("ptr_queue".to_string()).into());
        }
        let key = key.as_str()?;
        let value = value.unwrap_ffi()?;
        let clip = unsafe { &*ptr_clip };
        let queue = unsafe { &mut *ptr_queue };
        ClientStateHandle::from_ptr(ptr_state).clip_set_shader_stack_property_value(
            clip,
            queue,
            timeline_id,
            clip_id,
            stack_index,
            key,
            value,
        )
    }

    match catch_unwind(AssertUnwindSafe(|| {
        inner(
            ptr_state,
            ptr_clip,
            ptr_queue,
            timeline_id,
            clip_id,
            stack_index,
            key,
            value,
        )
    })) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

/// 共通フィールド 1 件分の定義と、選択先頭クリップの現在値です。
/// `value` が None の場合は未設定で、表示側はスキーマの既定値を使います。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FfiClipPropertyField {
    pub schema: FfiPropertySchema,
    pub value: FfiOption<CClipBindingValue>,
}

/// シェーダスタック固有プロパティ 1 件分の定義と現在値です。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FfiShaderStackFieldSnapshot {
    pub field: FfiShaderStackField,
    pub value: FfiOption<CFieldValue>,
}

/// クリッププロパティパネル 1 回分の表示に必要な所有値スナップショットです。
/// GUI は Project の read ガードを保持せず、これだけでパネルを再構築できます。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FfiClipPropertiesSnapshot {
    pub fields: FfiArray<FfiClipPropertyField>,
    pub shader_fields: FfiArray<FfiShaderStackFieldSnapshot>,
    pub shader_stack: FfiArray<CShaderStackEntry>,
    pub compute_shaders: FfiArray<CComputeShaderInfo>,
}

pub type FfiClipPropertiesSnapshotResult = FfiResult<FfiClipPropertiesSnapshot>;

/// `timeline_id` 上の `clip_ids` について、共通フィールド定義＋現在値、
/// 先頭クリップのシェーダスタック（定義・現在値・エントリ）と追加可能な
/// compute シェーダ一覧を、所有値スナップショットとして一度に返します。
///
/// Project と PluginLoader の read ロックはこの関数内でのみ取得し
/// （docs/architecture/lock-order.md の順序どおり Project → PluginLoader）、
/// 呼び出し側がガードを保持したまま他の FFI を呼ぶ連鎖を断ちます。
/// 定義が見つからないシェーダの固有プロパティは警告ログを出して省きます
/// （エントリ自体は `shader_stack` に残るため、表示側で未ロードと示せます）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn clip_get_properties_snapshot(
    ptr_state: *const ClientStateHandle,
    timeline_id: TimelineId,
    ptr_clip_ids: *const ClipId,
    num_clips: usize,
) -> FfiClipPropertiesSnapshotResult {
    fn inner(
        ptr_state: *const ClientStateHandle,
        timeline_id: TimelineId,
        ptr_clip_ids: *const ClipId,
        num_clips: usize,
    ) -> Result<FfiClipPropertiesSnapshot, EsotereelError> {
        if ptr_state.is_null() || ptr_clip_ids.is_null() || num_clips == 0 {
            return Err(EsotereelError::NullPointer("ptr_clip_ids".to_string()).into());
        }
        let clip_ids = unsafe { std::slice::from_raw_parts(ptr_clip_ids, num_clips) };
        let snapshot = ClientStateHandle::from_ptr(ptr_state)
            .clip_properties_snapshot(timeline_id, clip_ids)?;

        Ok(FfiClipPropertiesSnapshot {
            fields: FfiArray::from_vec(
                snapshot
                    .fields
                    .iter()
                    .map(|field| FfiClipPropertyField {
                        schema: pack_leaf_field(&field.field),
                        value: FfiOption::from(
                            field
                                .value
                                .clone()
                                .map(ClipBindingValue::Static)
                                .as_ref()
                                .map(CClipBindingValue::wrap_ffi),
                        ),
                    })
                    .collect(),
            ),
            shader_fields: FfiArray::from_vec(
                snapshot
                    .shader_fields
                    .iter()
                    .map(|field| FfiShaderStackFieldSnapshot {
                        field: FfiShaderStackField::pack(&field.field),
                        value: FfiOption::from(field.value.as_ref().map(CFieldValue::wrap_ffi)),
                    })
                    .collect(),
            ),
            shader_stack: FfiArray::from_vec(
                snapshot
                    .shader_stack
                    .iter()
                    .map(CShaderStackEntry::wrap_ffi)
                    .collect(),
            ),
            compute_shaders: FfiArray::from_vec(
                snapshot
                    .compute_shaders
                    .iter()
                    .map(CComputeShaderInfo::pack)
                    .collect(),
            ),
        })
    }

    match catch_unwind(AssertUnwindSafe(|| {
        inner(ptr_state, timeline_id, ptr_clip_ids, num_clips)
    })) {
        Ok(r) => FfiResult::from_result(r),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

/// `clip_set_shader_stack_property_value` の ID 指定版です。クリップ実体への
/// ポインタ（Project ガード保持が前提）ではなく timeline_id + clip_id で
/// 対象を指し、検証に必要なロックはこの関数内で取得します。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn clip_set_shader_stack_property_value_by_id(
    ptr_state: *const ClientStateHandle,
    ptr_queue: *mut CommandQueue,
    timeline_id: TimelineId,
    clip_id: ClipId,
    stack_index: u32,
    key: FfiStringView,
    value: CFieldValue,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        ptr_queue: *mut CommandQueue,
        timeline_id: TimelineId,
        clip_id: ClipId,
        stack_index: u32,
        key: FfiStringView,
        value: CFieldValue,
    ) -> Result<(), EsotereelError> {
        if ptr_state.is_null() || ptr_queue.is_null() {
            return Err(EsotereelError::NullPointer("ptr_queue".to_string()).into());
        }
        let key = key.as_str()?;
        let value = value.unwrap_ffi()?;
        let queue = unsafe { &mut *ptr_queue };
        ClientStateHandle::from_ptr(ptr_state).clip_set_shader_stack_property_value_by_id(
            queue,
            timeline_id,
            clip_id,
            stack_index,
            key,
            value,
        )
    }

    match catch_unwind(AssertUnwindSafe(|| {
        inner(
            ptr_state,
            ptr_queue,
            timeline_id,
            clip_id,
            stack_index,
            key,
            value,
        )
    })) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}
