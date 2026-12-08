use std::{
    collections::HashSet,
    panic::{catch_unwind, AssertUnwindSafe},
};

use esotereel_lib::{
    plugin::{
        PluginLoader,
        property::{
            PropertyKey, PropertyPath, PropertySchema,
            value::{FieldTypeKind, FieldValue},
        },
        shader::ShaderKind,
    },
    project::{
        clip::ClipBindingValue,
        command::CommandRequest,
        ids::{ClipId, TimelineId},
        Clip,
    },
    util::result::{EsotereelError, LockExt},
};

use crate::{
    commands::CommandQueue,
    ffi::{
        array::FfiArray,
        field_value::CFieldValue,
        option::FfiOption,
        result::{FfiResult, FfiResultVoid},
        state::ClientStateHandle,
        stringview::{FfiOwnedString, FfiStringView},
    },
    settings::FfiPropertySchema,
};

use super::shader_stack::{CComputeShaderInfo, CShaderStackEntry, compute_shader_infos};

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

    pub fn unwrap_ffi(&self) -> anyhow::Result<ClipBindingValue> {
        unsafe {
            match self.tag {
                CClipBindingValueTag::Static => Ok(ClipBindingValue::Static(
                    self.data.static_value.unwrap_ffi()?,
                )),
            }
        }
    }
}

pub type CClipBindingValueResult = FfiResult<FfiOption<CClipBindingValue>>;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn clip_get_property_value(
    ptr: *const Clip,
    key: FfiStringView,
) -> CClipBindingValueResult {
    fn inner(ptr: *const Clip, key: FfiStringView) -> anyhow::Result<Option<CClipBindingValue>> {
        if ptr.is_null() {
            return Err(EsotereelError::NullPointer("ptr".to_string()).into());
        }

        let key_str = key.as_str()?;
        let key = PropertyPath::parse(key_str)?;

        let clip = unsafe { &*ptr };
        Ok(clip
            .get_property_path(&key)
            .cloned()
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
    ) -> anyhow::Result<FfiArray<FfiPropertySchema>> {
        if ptr_state.is_null() || ptr_clip.is_null() {
            return Err(EsotereelError::NullPointer("ptr_clip".to_string()).into());
        }

        let state = ClientStateHandle::from_ptr(ptr_state);
        let clip = unsafe { &*ptr_clip };

        let plugin_loader = state.plugin_loader.read_or_err()?;
        let schema = plugin_loader
            .get_clip_properties(&clip.kind_id)
            .ok_or(EsotereelError::ClipKindNotFound(clip.kind_id.clone()))?;

        let fields: Vec<FfiPropertySchema> = FfiPropertySchema::from_clip_fields(&schema)?;

        Ok(FfiArray::from_vec(fields))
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
    ) -> anyhow::Result<FfiArray<FfiPropertySchema>> {
        if ptr_state.is_null() || ptr_clips.is_null() || num_clips == 0 {
            return Err(EsotereelError::NullPointer("ptr_clips".to_string()).into());
        }

        let state = ClientStateHandle::from_ptr(ptr_state);

        let clips = unsafe { std::slice::from_raw_parts(ptr_clips, num_clips) };

        if clips.is_empty() {
            return Ok(FfiArray::from_vec(vec![]));
        }

        let plugin_loader = state.plugin_loader.read_or_err()?;
        let clip_refs: Vec<&Clip> = clips.iter().map(|&ptr| unsafe { &*ptr }).collect();
        let common_fields = common_leaf_fields(&plugin_loader, &clip_refs)?;

        let fields = common_fields
            .iter()
            .map(|(path, field)| FfiPropertySchema::from_clip_leaf(path, field))
            .collect();

        Ok(FfiArray::from_vec(fields))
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
    ) -> anyhow::Result<FfiArray<FfiOwnedString>> {
        if ptr_state.is_null() || ptr.is_null() {
            return Err(EsotereelError::NullPointer("ptr".to_string()).into());
        }

        let state = ClientStateHandle::from_ptr(ptr_state);
        let clip = unsafe { &*ptr };

        let plugin_loader = state.plugin_loader.read_or_err()?;
        let schema = plugin_loader
            .get_clip_properties(&clip.kind_id)
            .ok_or(EsotereelError::ClipKindNotFound(clip.kind_id.clone()))?;

        let mut categories = HashSet::new();
        for (_, field) in PropertySchema::leaf_fields(&schema)? {
            for cat in &field.category {
                categories.insert(cat.clone());
            }
        }
        let mut cats: Vec<_> = categories.into_iter().collect();
        cats.sort();

        let owned: Vec<FfiOwnedString> =
            cats.into_iter().map(FfiOwnedString::from_string).collect();
        Ok(FfiArray::from_vec(owned))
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
    ) -> anyhow::Result<()> {
        if ptr_queue.is_null() {
            return Err(EsotereelError::NullPointer("ptr_queue".to_string()).into());
        }

        let key_str = key.as_str()?;
        let key = PropertyPath::parse(key_str)?;
        let field_value = value.unwrap_ffi()?;

        let queue = unsafe { &mut *ptr_queue };
        let command = CommandRequest::SetClipPropertyValue {
            clip_id,
            key,
            value: field_value.clone(),
        };

        queue.enqueue(timeline_id, command);

        Ok(())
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

pub type FfiShaderStackFieldArrayResult = FfiResult<FfiArray<FfiShaderStackField>>;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn clip_get_shader_stack_fields(
    ptr_state: *const ClientStateHandle,
    ptr_clip: *const Clip,
) -> FfiShaderStackFieldArrayResult {
    fn inner(
        ptr_state: *const ClientStateHandle,
        ptr_clip: *const Clip,
    ) -> anyhow::Result<FfiArray<FfiShaderStackField>> {
        if ptr_state.is_null() || ptr_clip.is_null() {
            return Err(EsotereelError::NullPointer("ptr_clip".to_string()).into());
        }

        let state = ClientStateHandle::from_ptr(ptr_state);
        let clip = unsafe { &*ptr_clip };

        let plugin_loader = state.plugin_loader.read_or_err()?;
        let mut fields = Vec::new();
        for index in 0..clip.shader_stack.len() {
            fields.extend(shader_fields_for_entry(&plugin_loader, clip, index)?);
        }

        Ok(FfiArray::from_vec(fields))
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
    ) -> anyhow::Result<Option<CFieldValue>> {
        if ptr.is_null() {
            return Err(EsotereelError::NullPointer("ptr".to_string()).into());
        }

        let key_str = key.as_str()?;
        let clip = unsafe { &*ptr };
        let entry = clip
            .shader_stack
            .get(stack_index as usize)
            .ok_or_else(|| {
                anyhow::anyhow!("shader stack index {stack_index} out of range")
            })?;
        Ok(entry
            .properties
            .get(key_str)
            .map(CFieldValue::wrap_ffi))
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
    ) -> anyhow::Result<()> {
        if ptr_state.is_null() || ptr_clip.is_null() || ptr_queue.is_null() {
            return Err(EsotereelError::NullPointer("ptr_queue".to_string()).into());
        }

        let key_str = key.as_str()?;
        let field_value = value.unwrap_ffi()?;
        let clip = unsafe { &*ptr_clip };

        let state = ClientStateHandle::from_ptr(ptr_state);
        let plugin_loader = state.plugin_loader.read_or_err()?;
        let queue = unsafe { &mut *ptr_queue };
        enqueue_shader_stack_value(
            &plugin_loader,
            clip,
            queue,
            timeline_id,
            clip_id,
            stack_index,
            key_str,
            field_value,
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

/// `pack_params` が Params uniform へ詰められる値かどうかを、宣言された型で検証します。
fn validate_shader_property_value(kind: &FieldTypeKind, value: &FieldValue) -> anyhow::Result<()> {
    match (kind, value) {
        (FieldTypeKind::Float { .. }, FieldValue::Float(_))
        | (FieldTypeKind::Float { .. }, FieldValue::Int(_))
        | (FieldTypeKind::Int { .. }, FieldValue::Int(_))
        | (FieldTypeKind::Bool, FieldValue::Bool(_))
        | (FieldTypeKind::Color, FieldValue::Color(_)) => Ok(()),
        (FieldTypeKind::Float { .. }
        | FieldTypeKind::Int { .. }
        | FieldTypeKind::Bool
        | FieldTypeKind::Color, _) => {
            anyhow::bail!("property value type does not match the declared kind")
        }
        _ => anyhow::bail!("property kind cannot be packed into shader params"),
    }
}

/// 複数クリップに共通するリーフフィールド（パスとスキーマ）を返します。
fn common_leaf_fields(
    plugin_loader: &PluginLoader,
    clips: &[&Clip],
) -> anyhow::Result<Vec<(PropertyPath, PropertySchema)>> {
    let first_clip = clips
        .first()
        .ok_or_else(|| anyhow::anyhow!("no clips given"))?;
    let base_schema = plugin_loader
        .get_clip_properties(&first_clip.kind_id)
        .ok_or(EsotereelError::ClipKindNotFound(first_clip.kind_id.clone()))?;

    let mut common_fields = PropertySchema::leaf_fields(&base_schema)?;

    for clip in &clips[1..] {
        let clip_schema = plugin_loader
            .get_clip_properties(&clip.kind_id)
            .ok_or(EsotereelError::ClipKindNotFound(clip.kind_id.clone()))?;

        // Compare member paths, so compatible leaves survive even if sibling schemas differ.
        let other_fields = PropertySchema::leaf_fields(&clip_schema)?;
        common_fields.retain(|(path, field)| {
            other_fields
                .iter()
                .any(|(other_path, other)| path == other_path && field.kind == other.kind)
        });
    }

    Ok(common_fields)
}

/// シェーダスタックの 1 エントリ分の固有プロパティ定義を返します。
fn shader_fields_for_entry(
    plugin_loader: &PluginLoader,
    clip: &Clip,
    index: usize,
) -> anyhow::Result<Vec<FfiShaderStackField>> {
    let entry = &clip.shader_stack[index];
    let definition = plugin_loader.get_shader(&entry.shader_id).ok_or_else(|| {
        EsotereelError::AccessError(format!("shader `{}` not found", entry.shader_id.full()))
    })?;
    if !matches!(definition.kind, ShaderKind::Compute { .. }) {
        anyhow::bail!("shader `{}` is not a compute shader", definition.id.full());
    }
    let mut fields = Vec::new();
    for schema in definition.own_properties() {
        let local_key = schema.key.local_name().to_string();
        let mut field_schema = schema.clone();
        field_schema.key = PropertyKey::new(definition.id.clone(), &local_key)?;
        field_schema.category = vec!["Shader".to_string(), definition.name.clone()];
        fields.push(FfiShaderStackField {
            schema: FfiPropertySchema::from_schema(&field_schema),
            stack_index: index as u32,
            local_key: FfiOwnedString::from_string(local_key),
        });
    }
    Ok(fields)
}

/// シェーダスタック固有プロパティの値を検証し、コマンドキューへ積みます。
#[allow(clippy::too_many_arguments)]
fn enqueue_shader_stack_value(
    plugin_loader: &PluginLoader,
    clip: &Clip,
    queue: &mut CommandQueue,
    timeline_id: TimelineId,
    clip_id: ClipId,
    stack_index: u32,
    key: &str,
    value: FieldValue,
) -> anyhow::Result<()> {
    let entry = clip
        .shader_stack
        .get(stack_index as usize)
        .ok_or_else(|| anyhow::anyhow!("shader stack index {stack_index} out of range"))?;

    let definition = plugin_loader.get_shader(&entry.shader_id).ok_or_else(|| {
        EsotereelError::AccessError(format!("shader `{}` not found", entry.shader_id.full()))
    })?;
    if !matches!(definition.kind, ShaderKind::Compute { .. }) {
        anyhow::bail!("shader `{}` is not a compute shader", definition.id.full());
    }
    let schema = definition.own_property(key).ok_or_else(|| {
        anyhow::anyhow!(
            "property `{key}` is not declared by shader `{}`",
            definition.id.full()
        )
    })?;
    validate_shader_property_value(&schema.kind, &value).map_err(|e| {
        anyhow::anyhow!(
            "invalid value for property `{key}` of shader `{}`: {e}",
            definition.id.full()
        )
    })?;

    queue.enqueue(
        timeline_id,
        CommandRequest::SetShaderStackPropertyValue {
            clip_id,
            stack_index,
            key: key.to_string(),
            value,
        },
    );
    Ok(())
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
    ) -> anyhow::Result<FfiClipPropertiesSnapshot> {
        if ptr_state.is_null() || ptr_clip_ids.is_null() || num_clips == 0 {
            return Err(EsotereelError::NullPointer("ptr_clip_ids".to_string()).into());
        }
        let clip_ids = unsafe { std::slice::from_raw_parts(ptr_clip_ids, num_clips) };

        let state = ClientStateHandle::from_ptr(ptr_state);
        let project_arc = state.project_arc();
        let project = project_arc.read_or_err()?;
        let plugin_loader = state.plugin_loader.read_or_err()?;

        let project = project
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("no project loaded"))?;
        let timeline = project
            .timeline_ref(timeline_id)
            .ok_or_else(|| anyhow::anyhow!("timeline {timeline_id} not found"))?;
        let clips: Vec<&Clip> = clip_ids
            .iter()
            .map(|&clip_id| {
                timeline
                    .get_clip(clip_id)
                    .ok_or_else(|| anyhow::anyhow!("clip {clip_id} not found"))
            })
            .collect::<anyhow::Result<_>>()?;
        let first_clip = clips[0];

        let fields = common_leaf_fields(&plugin_loader, &clips)?
            .iter()
            .map(|(path, field)| FfiClipPropertyField {
                schema: FfiPropertySchema::from_clip_leaf(path, field),
                value: FfiOption::from(
                    first_clip
                        .get_property_path(path)
                        .cloned()
                        .map(ClipBindingValue::Static)
                        .as_ref()
                        .map(CClipBindingValue::wrap_ffi),
                ),
            })
            .collect();

        let mut shader_fields = Vec::new();
        for (index, entry) in first_clip.shader_stack.iter().enumerate() {
            match shader_fields_for_entry(&plugin_loader, first_clip, index) {
                Ok(entry_fields) => {
                    for field in entry_fields {
                        let value = field
                            .local_key
                            .as_str()
                            .ok()
                            .and_then(|key| entry.properties.get(key))
                            .map(CFieldValue::wrap_ffi);
                        shader_fields.push(FfiShaderStackFieldSnapshot {
                            field,
                            value: FfiOption::from(value),
                        });
                    }
                }
                Err(e) => {
                    log::warn!(
                        "clip properties snapshot: skipping shader fields of stack entry {index}: {e}"
                    );
                }
            }
        }

        Ok(FfiClipPropertiesSnapshot {
            fields: FfiArray::from_vec(fields),
            shader_fields: FfiArray::from_vec(shader_fields),
            shader_stack: FfiArray::from_vec(
                first_clip
                    .shader_stack()
                    .iter()
                    .map(CShaderStackEntry::wrap_ffi)
                    .collect(),
            ),
            compute_shaders: FfiArray::from_vec(compute_shader_infos(&plugin_loader)),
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
    ) -> anyhow::Result<()> {
        if ptr_state.is_null() || ptr_queue.is_null() {
            return Err(EsotereelError::NullPointer("ptr_queue".to_string()).into());
        }
        let key_str = key.as_str()?;
        let field_value = value.unwrap_ffi()?;

        let state = ClientStateHandle::from_ptr(ptr_state);
        let project_arc = state.project_arc();
        let project = project_arc.read_or_err()?;
        let plugin_loader = state.plugin_loader.read_or_err()?;

        let clip = project
            .as_ref()
            .and_then(|project| project.timeline_ref(timeline_id))
            .and_then(|timeline| timeline.get_clip(clip_id))
            .ok_or_else(|| anyhow::anyhow!("clip {clip_id} not found"))?;

        let queue = unsafe { &mut *ptr_queue };
        enqueue_shader_stack_value(
            &plugin_loader,
            clip,
            queue,
            timeline_id,
            clip_id,
            stack_index,
            key_str,
            field_value,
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
