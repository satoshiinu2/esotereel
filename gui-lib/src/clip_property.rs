//! クリッププロパティとシェーダスタックの型付き API です。
//!
//! スキーマ解決・共通フィールド抽出・値検証・コマンド構築はここに置き、
//! C ABI 側は戻り値を C 構造体へ詰めるだけにします。

use std::collections::HashSet;

use esotereel_lib::{
    plugin::{
        NamespacedID, PluginLoader,
        property::{
            PropertyKey, PropertyPath, PropertySchema,
            value::{FieldTypeKind, FieldValue},
        },
        shader::{ShaderKind, ShaderProperty},
    },
    project::{
        Clip,
        clip::{ClipBindingValue, ShaderStackEntry},
        command::CommandRequest,
        ids::{ClipId, TimelineId},
    },
    util::result::{EsotereelError, LockExt},
};

use crate::{commands::CommandQueue, error::TypedResult, state::ClientState};

/// リーフフィールド1件分の定義です。`key` はプロパティパス文字列です。
pub struct LeafField {
    pub key: String,
    pub schema: PropertySchema,
}

/// シェーダスタックエントリの固有プロパティ1件分の編集用情報です。
pub struct ShaderStackField {
    pub schema: PropertySchema,
    pub stack_index: u32,
    pub local_key: String,
}

/// 共通フィールド1件分の定義と、選択先頭クリップの現在値です。
/// `value` が `None` の場合は未設定で、表示側はスキーマの既定値を使います。
pub struct ClipPropertyField {
    pub field: LeafField,
    pub value: Option<FieldValue>,
}

/// シェーダスタック固有プロパティ1件分の定義と現在値です。
pub struct ShaderStackFieldSnapshot {
    pub field: ShaderStackField,
    pub value: Option<FieldValue>,
}

/// 追加可能な compute シェーダの固有プロパティ1件分です。
/// `local_key` はシェーダ内のローカル名です。
pub struct ComputeShaderProperty {
    pub local_key: String,
    pub schema: PropertySchema,
}

/// 追加可能な compute シェーダ1件分です。
pub struct ComputeShaderInfo {
    pub shader_id: NamespacedID,
    pub name: String,
    pub properties: Vec<ComputeShaderProperty>,
}

/// クリッププロパティパネル1回分の表示に必要な所有値スナップショットです。
pub struct ClipPropertiesSnapshot {
    pub fields: Vec<ClipPropertyField>,
    pub shader_fields: Vec<ShaderStackFieldSnapshot>,
    pub shader_stack: Vec<ShaderStackEntry>,
    pub compute_shaders: Vec<ComputeShaderInfo>,
}

/// クリップのプロパティ値を返します。未設定なら `None` です。
pub fn clip_property_value(clip: &Clip, key: &str) -> Result<Option<FieldValue>, EsotereelError> {
    let key = PropertyPath::parse(key).typed()?;
    Ok(clip.get_property_path(&key).cloned())
}

/// クリップのシェーダスタックを返します。
pub fn clip_shader_stack(clip: &Clip) -> &[ShaderStackEntry] {
    clip.shader_stack()
}

/// シェーダスタック固有プロパティの現在値を返します。
pub fn clip_shader_stack_property_value(
    clip: &Clip,
    stack_index: u32,
    key: &str,
) -> Result<Option<FieldValue>, EsotereelError> {
    let entry = clip
        .shader_stack
        .get(stack_index as usize)
        .ok_or_else(|| {
            anyhow::anyhow!(EsotereelError::InvalidInput(format!(
                "shader stack index {stack_index} out of range"
            )))
        })
        .typed()?;
    Ok(entry.properties.get(key).cloned())
}

impl CommandQueue {
    /// クリッププロパティ値の設定コマンドを積みます。
    pub fn req_cmd_set_clip_property_value(
        &mut self,
        timeline_id: TimelineId,
        clip_id: ClipId,
        key: &str,
        value: ClipBindingValue,
    ) -> Result<(), EsotereelError> {
        let key = PropertyPath::parse(key).typed()?;
        self.enqueue(
            timeline_id,
            CommandRequest::SetClipPropertyValue {
                clip_id,
                key,
                value,
            },
        );
        Ok(())
    }

    /// シェーダスタック全体の差し替えコマンドを積みます。
    pub fn req_cmd_set_clip_shader_stack(
        &mut self,
        timeline_id: TimelineId,
        clip_id: ClipId,
        stack: Vec<ShaderStackEntry>,
    ) {
        self.enqueue(
            timeline_id,
            CommandRequest::SetClipShaderStack { clip_id, stack },
        );
    }
}

impl ClientState {
    /// クリップ種別の全リーフフィールド定義を返します。
    pub fn clip_all_fields(&self, clip: &Clip) -> Result<Vec<LeafField>, EsotereelError> {
        let plugin_loader = self.plugin_loader.read_or_err().typed()?;
        let schema = plugin_loader
            .get_clip_properties(&clip.kind_id)
            .ok_or(EsotereelError::ClipKindNotFound(clip.kind_id.clone()))?;
        Ok(PropertySchema::leaf_fields(&schema)
            .typed()?
            .into_iter()
            .map(|(path, schema)| LeafField {
                key: path.to_string(),
                schema,
            })
            .collect())
    }

    /// 複数クリップに共通するリーフフィールド定義を返します。
    pub fn clip_common_fields(&self, clips: &[&Clip]) -> Result<Vec<LeafField>, EsotereelError> {
        let plugin_loader = self.plugin_loader.read_or_err().typed()?;
        Ok(common_leaf_fields(&plugin_loader, clips)
            .typed()?
            .into_iter()
            .map(|(path, schema)| LeafField {
                key: path.to_string(),
                schema,
            })
            .collect())
    }

    /// クリップ種別のカテゴリ一覧をソートして返します。
    pub fn clip_categories(&self, clip: &Clip) -> Result<Vec<String>, EsotereelError> {
        let plugin_loader = self.plugin_loader.read_or_err().typed()?;
        let schema = plugin_loader
            .get_clip_properties(&clip.kind_id)
            .ok_or(EsotereelError::ClipKindNotFound(clip.kind_id.clone()))?;

        let mut categories = HashSet::new();
        for (_, field) in PropertySchema::leaf_fields(&schema).typed()? {
            for cat in &field.category {
                categories.insert(cat.clone());
            }
        }
        let mut cats: Vec<_> = categories.into_iter().collect();
        cats.sort();
        Ok(cats)
    }

    /// 先頭から全エントリ分のシェーダスタック固有プロパティ定義を返します。
    pub fn clip_shader_stack_fields(
        &self,
        clip: &Clip,
    ) -> Result<Vec<ShaderStackField>, EsotereelError> {
        let plugin_loader = self.plugin_loader.read_or_err().typed()?;
        let mut fields = Vec::new();
        for index in 0..clip.shader_stack.len() {
            fields.extend(shader_fields_for_entry(&plugin_loader, clip, index).typed()?);
        }
        Ok(fields)
    }

    /// シェーダスタック固有プロパティの値を検証し、コマンドキューへ積みます。
    #[allow(clippy::too_many_arguments)]
    pub fn clip_set_shader_stack_property_value(
        &self,
        clip: &Clip,
        queue: &mut CommandQueue,
        timeline_id: TimelineId,
        clip_id: ClipId,
        stack_index: u32,
        key: &str,
        value: FieldValue,
    ) -> Result<(), EsotereelError> {
        let plugin_loader = self.plugin_loader.read_or_err().typed()?;
        enqueue_shader_stack_value(
            &plugin_loader,
            clip,
            queue,
            timeline_id,
            clip_id,
            stack_index,
            key,
            value,
        )
        .typed()
    }

    /// `clip_set_shader_stack_property_value` の ID 指定版です。クリップ実体への
    /// ポインタではなく timeline_id + clip_id で対象を指し、検証に必要な
    /// ロックはこの関数内で取得します。
    #[allow(clippy::too_many_arguments)]
    pub fn clip_set_shader_stack_property_value_by_id(
        &self,
        queue: &mut CommandQueue,
        timeline_id: TimelineId,
        clip_id: ClipId,
        stack_index: u32,
        key: &str,
        value: FieldValue,
    ) -> Result<(), EsotereelError> {
        let project_arc = self.project_arc();
        let project = project_arc.read_or_err().typed()?;
        let plugin_loader = self.plugin_loader.read_or_err().typed()?;

        let clip = project
            .as_ref()
            .and_then(|project| project.timeline_ref(timeline_id))
            .and_then(|timeline| timeline.get_clip(clip_id))
            .ok_or_else(|| EsotereelError::InvalidInput(format!("clip {clip_id} not found")))?;

        enqueue_shader_stack_value(
            &plugin_loader,
            clip,
            queue,
            timeline_id,
            clip_id,
            stack_index,
            key,
            value,
        )
        .typed()
    }

    /// 追加可能な compute シェーダの一覧を所有値で返します。
    pub fn available_compute_shaders(&self) -> Result<Vec<ComputeShaderInfo>, EsotereelError> {
        let plugin_loader = self.plugin_loader.read_or_err().typed()?;
        Ok(compute_shader_infos(&plugin_loader))
    }

    /// `timeline_id` 上の `clip_ids` について、共通フィールド定義＋現在値、
    /// 先頭クリップのシェーダスタック（定義・現在値・エントリ）と追加可能な
    /// compute シェーダ一覧を、所有値スナップショットとして一度に返します。
    ///
    /// Project と PluginLoader の read ロックはこの関数内でのみ取得し
    /// （docs/architecture/lock-order.md の順序どおり Project → PluginLoader）、
    /// 呼び出し側がガードを保持したまま他の FFI を呼ぶ連鎖を断ちます。
    /// 定義が見つからないシェーダの固有プロパティは警告ログを出して省きます
    /// （エントリ自体は `shader_stack` に残るため、表示側で未ロードと示せます）。
    pub fn clip_properties_snapshot(
        &self,
        timeline_id: TimelineId,
        clip_ids: &[ClipId],
    ) -> Result<ClipPropertiesSnapshot, EsotereelError> {
        let project_arc = self.project_arc();
        let project = project_arc.read_or_err().typed()?;
        let plugin_loader = self.plugin_loader.read_or_err().typed()?;

        let project = project
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!(EsotereelError::ProjectNotFound))
            .typed()?;
        let timeline = project
            .timeline_ref(timeline_id)
            .ok_or_else(|| {
                anyhow::anyhow!(EsotereelError::InvalidInput(format!(
                    "timeline {timeline_id} not found"
                )))
            })
            .typed()?;
        let clips: Vec<&Clip> = clip_ids
            .iter()
            .map(|&clip_id| {
                timeline.get_clip(clip_id).ok_or_else(|| {
                    EsotereelError::InvalidInput(format!("clip {clip_id} not found"))
                })
            })
            .collect::<Result<_, EsotereelError>>()?;
        let first_clip = clips[0];

        let fields = common_leaf_fields(&plugin_loader, &clips)
            .typed()?
            .into_iter()
            .map(|(path, schema)| ClipPropertyField {
                value: first_clip.get_property_path(&path).cloned(),
                field: LeafField {
                    key: path.to_string(),
                    schema,
                },
            })
            .collect();

        let mut shader_fields = Vec::new();
        for (index, entry) in first_clip.shader_stack.iter().enumerate() {
            match shader_fields_for_entry(&plugin_loader, first_clip, index) {
                Ok(entry_fields) => {
                    for field in entry_fields {
                        let value = entry.properties.get(&field.local_key).cloned();
                        shader_fields.push(ShaderStackFieldSnapshot { field, value });
                    }
                }
                Err(e) => {
                    log::warn!(
                        "clip properties snapshot: skipping shader fields of stack entry {index}: {e}"
                    );
                }
            }
        }

        Ok(ClipPropertiesSnapshot {
            fields,
            shader_fields,
            shader_stack: first_clip.shader_stack().to_vec(),
            compute_shaders: compute_shader_infos(&plugin_loader),
        })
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
        (
            FieldTypeKind::Float { .. }
            | FieldTypeKind::Int { .. }
            | FieldTypeKind::Bool
            | FieldTypeKind::Color,
            _,
        ) => {
            anyhow::bail!(EsotereelError::InvalidInput(
                "property value type does not match the declared kind".to_string()
            ))
        }
        _ => anyhow::bail!(EsotereelError::InvalidInput(
            "property kind cannot be packed into shader params".to_string()
        )),
    }
}

/// 複数クリップに共通するリーフフィールド（パスとスキーマ）を返します。
fn common_leaf_fields(
    plugin_loader: &PluginLoader,
    clips: &[&Clip],
) -> anyhow::Result<Vec<(PropertyPath, PropertySchema)>> {
    let first_clip = clips.first().ok_or_else(|| {
        anyhow::anyhow!(EsotereelError::InvalidInput("no clips given".to_string()))
    })?;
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

/// シェーダスタックの1エントリ分の固有プロパティ定義を返します。
fn shader_fields_for_entry(
    plugin_loader: &PluginLoader,
    clip: &Clip,
    index: usize,
) -> anyhow::Result<Vec<ShaderStackField>> {
    let entry = &clip.shader_stack[index];
    let definition = plugin_loader
        .get_shader(&entry.shader_id)
        .ok_or_else(|| EsotereelError::ShaderNotFound(entry.shader_id.clone()))?;
    if !matches!(definition.kind, ShaderKind::Compute { .. }) {
        anyhow::bail!(EsotereelError::InvalidInput(format!(
            "shader `{}` is not a compute shader",
            definition.id.full()
        )));
    }
    let mut fields = Vec::new();
    for schema in definition.own_properties() {
        let local_key = schema.key.local_name().to_string();
        let mut field_schema = schema.clone();
        field_schema.key = PropertyKey::new(definition.id.clone(), &local_key)?;
        field_schema.category = vec!["Shader".to_string(), definition.name.clone()];
        fields.push(ShaderStackField {
            schema: field_schema,
            stack_index: index as u32,
            local_key,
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
    let entry = clip.shader_stack.get(stack_index as usize).ok_or_else(|| {
        anyhow::anyhow!(EsotereelError::InvalidInput(format!(
            "shader stack index {stack_index} out of range"
        )))
    })?;

    let definition = plugin_loader
        .get_shader(&entry.shader_id)
        .ok_or_else(|| EsotereelError::ShaderNotFound(entry.shader_id.clone()))?;
    if !matches!(definition.kind, ShaderKind::Compute { .. }) {
        anyhow::bail!(EsotereelError::InvalidInput(format!(
            "shader `{}` is not a compute shader",
            definition.id.full()
        )));
    }
    let schema = definition.own_property(key).ok_or_else(|| {
        anyhow::anyhow!(EsotereelError::InvalidInput(format!(
            "property `{key}` is not declared by shader `{}`",
            definition.id.full()
        )))
    })?;
    validate_shader_property_value(&schema.kind, &value).map_err(|e| {
        anyhow::anyhow!(EsotereelError::InvalidInput(format!(
            "invalid value for property `{key}` of shader `{}`: {e}",
            definition.id.full()
        )))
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

/// 追加可能な compute シェーダの一覧を所有値で返します。
fn compute_shader_infos(plugin_loader: &PluginLoader) -> Vec<ComputeShaderInfo> {
    plugin_loader
        .get_compute_shaders()
        .iter()
        .map(|definition| {
            let properties = definition
                .properties
                .iter()
                .filter_map(|property| match property {
                    ShaderProperty::Own(schema) => Some(ComputeShaderProperty {
                        local_key: schema.key.local_name().to_string(),
                        schema: schema.clone(),
                    }),
                    ShaderProperty::Core { .. } => None,
                })
                .collect();
            ComputeShaderInfo {
                shader_id: definition.id.clone(),
                name: definition.name.clone(),
                properties,
            }
        })
        .collect()
}
