//! クリップのシェーダスタックを描画バッチへ適用するモジュールです。
//!
//! `build_vertices` が記録したクリップ単位のバッチ範囲について、スタックの
//! compute シェーダを順に `ComputeStackRunner` で実行し、変形済み頂点バッファを
//! `RenderBatch::gpu_vertices` に差し替えます。描画側（`pipeline`）はその
//! バッファを共有頂点バッファへコピーしてから通常のパイプラインで描くため、
//! バッチ構造や変換行列の適用（変形後に 1 回だけ）は従来と変わりません。
//!
//! シェーダが見つからない・compute でないエントリは警告を出して読み飛ばし、
//! 残りのエントリで変形を続行します。パラメータのパッキングに失敗した場合は
//! そのバッチの変形全体を中止し、変形なしで描画します。
//!
//! 変換スクリプト（`script`）を持つシェーダは、入力値をスクリプトの
//! `build_inputs` が組み立てます。スクリプトへ渡る props は、シェーダの
//! `[[requires]]` をクリップ種別の構成に対して capability で解決した値
//! （エイリアス名）、スタックエントリ自身のプロパティ、`core:` 供給値です。
//! スクリプトは WGSL のグローバル変数名をキーにした Map を返し、それを
//! naga パッカー（`plugin::shader::pack`）がバイト列へ詰めます。
//! 解決・スクリプト・パックのいずれかが失敗した場合は警告を出して
//! そのバッチを変形なしで描画します（見える失敗）。

use std::{collections::HashMap, sync::Arc};

use anyhow::{Context, bail};
use glam::Mat4;
use rhai::{Dynamic, Map};

use crate::{
    plugin::{
        NamespacedID,
        clip::component::RequirementResolution,
        property::value::FieldValue,
        script::{
            CompiledScript, bridge::{binding_value_to_dynamic, field_value_to_dynamic},
            new_script_engine,
        },
        shader::{
            ComputePass, CoreParamValue, ShaderDefinition, ShaderKind, ShaderProperty, pack_bindings,
            pack_params,
        },
    },
    project::clip::ShaderStackEntry,
    render::{RenderBatch, RenderContext, video::builder::ClipDeformation, wgpuutil::WGpuUtil},
    util::result::LockExt,
};

/// クリップのシェーダスタックを、そのクリップの全バッチへ適用します。
///
/// `core:` パラメータの供給値は、`core:time` がクリップのメディア時刻、
/// `core:transform` が対象バッチの変換行列、`core:view_projection` と
/// `core:screen_size` がフレーム共通の値です。宣言されていない値は渡しません
/// （`pack_params` が未知キーをエラーにするため、定義ごとに必要な値だけを渡します）。
pub fn apply_shader_stacks(
    util: &mut WGpuUtil,
    ctx: &RenderContext,
    batches: &mut [RenderBatch],
    deformations: &[ClipDeformation<'_>],
    screen_size: [f32; 2],
    view_projection: Mat4,
) {
    if deformations.is_empty() {
        return;
    }

    // 参照されるシェーダ定義と変換スクリプトへの参照を集め、
    // ロックを解放してから GPU 処理する。
    let (definitions, scripts): (
        HashMap<NamespacedID, Arc<ShaderDefinition>>,
        HashMap<NamespacedID, CompiledScript>,
    ) = {
        let Ok(loader) = ctx.plugin_loader.read_or_err() else {
            log::warn!("plugin_loader lock poisoned, skipping shader stacks");
            return;
        };
        let mut definitions: HashMap<NamespacedID, Arc<ShaderDefinition>> = HashMap::new();
        let mut scripts: HashMap<NamespacedID, CompiledScript> = HashMap::new();
        for deformation in deformations {
            for entry in deformation.shader_stack {
                if definitions.contains_key(&entry.shader_id) {
                    continue;
                }
                if let Some(def) = loader.get_shader(&entry.shader_id) {
                    if def.script.is_some() {
                        if let Some(script) = loader.get_shader_script(&entry.shader_id) {
                            scripts.insert(entry.shader_id.clone(), script.clone());
                        }
                    }
                    definitions.insert(entry.shader_id.clone(), def);
                }
            }
        }
        (definitions, scripts)
    };

    // 変換スクリプト用のエンジン（描画 API を持たない純粋な変換用）。
    let engine = new_script_engine();

    for deformation in deformations {
        // スタックに載せられるのは compute シェーダだけです。
        // 見つからない定義と render 用シェーダは警告して読み飛ばします。
        let mut entries: Vec<(ShaderStackEntry, Arc<ShaderDefinition>)> = Vec::new();
        for entry in deformation.shader_stack {
            let Some(definition) = definitions.get(&entry.shader_id) else {
                log::warn!(
                    "shader `{}` not found, skipping stack entry",
                    entry.shader_id.full()
                );
                continue;
            };
            if !matches!(definition.kind, ShaderKind::Compute { .. }) {
                log::warn!(
                    "shader `{}` is not a compute shader, skipping stack entry",
                    entry.shader_id.full()
                );
                continue;
            }
            entries.push((entry.clone(), Arc::clone(definition)));
        }
        if entries.is_empty() {
            continue;
        }

        for batch_index in deformation.batch_range.clone() {
            let Some(batch) = batches.get_mut(batch_index) else {
                continue;
            };
            if batch.vertices.is_empty() {
                continue;
            }

            // バッチの変換行列が `core:transform` になるため、パスはバッチごとに組む。
            let mut passes = Vec::with_capacity(entries.len());
            let mut pack_failed = false;
            for (entry, definition) in &entries {
                let core_values = core_values_for(
                    definition,
                    deformation.media_time,
                    screen_size,
                    view_projection,
                    batch.transform,
                );
                let pass = if definition.script.is_some() {
                    build_script_pass(
                        &engine,
                        &scripts,
                        deformation,
                        entry,
                        definition,
                        &core_values,
                    )
                } else {
                    pack_params(definition, &core_values, &entry.properties).map(|params| {
                        ComputePass {
                            definition,
                            params,
                            packed: None,
                        }
                    })
                };
                match pass {
                    Ok(pass) => passes.push(pass),
                    Err(e) => {
                        log::warn!(
                            "failed to prepare shader `{}`: {e:#}",
                            definition.id.full()
                        );
                        pack_failed = true;
                        break;
                    }
                }
            }
            if pack_failed || passes.is_empty() {
                continue;
            }

            let input = bytemuck::cast_slice(batch.vertices.as_slice());
            match util
                .compute_runner
                .run(&util.device, &util.queue, input, &passes)
            {
                Ok(buffer) => batch.gpu_vertices = Some(buffer),
                Err(e) => log::warn!("shader stack failed for clip batch, drawing undeformed: {e}"),
            }
        }
    }
}

/// 変換スクリプトを持つシェーダのパスを組み立てます。
///
/// props の構築（requires 解決）→ `build_inputs` 呼び出し → naga パック、
/// の順に行い、いずれかの失敗はエラーとして返します。
fn build_script_pass<'a>(
    engine: &rhai::Engine,
    scripts: &HashMap<NamespacedID, CompiledScript>,
    deformation: &ClipDeformation<'_>,
    entry: &ShaderStackEntry,
    definition: &'a ShaderDefinition,
    core_values: &HashMap<String, CoreParamValue>,
) -> anyhow::Result<ComputePass<'a>> {
    let script = scripts.get(&definition.id).with_context(|| {
        format!(
            "shader `{}` declares a conversion script but none was loaded",
            definition.id.full()
        )
    })?;
    let props = build_script_props(deformation, entry, definition, core_values)?;
    let values: Map = script
        .call(engine, "build_inputs", (props,))
        .with_context(|| {
            format!(
                "conversion script for shader `{}` failed",
                definition.id.full()
            )
        })?;
    let packed = pack_bindings(definition, &values)?;
    Ok(ComputePass {
        definition,
        params: Vec::new(),
        packed: Some(packed),
    })
}

/// 変換スクリプトへ渡す props を組み立てます。
///
/// 中身は `core:` 供給値、スタックエントリ自身のプロパティ、
/// `[[requires]]` のエイリアス（capability で解決した値）の順に入れます。
/// 必須の requires が満たせない場合はエラーにします。
fn build_script_props(
    deformation: &ClipDeformation<'_>,
    entry: &ShaderStackEntry,
    definition: &ShaderDefinition,
    core_values: &HashMap<String, CoreParamValue>,
) -> anyhow::Result<Map> {
    let mut props = Map::new();
    for (key, value) in core_values {
        props.insert(key.as_str().into(), core_value_to_dynamic(*value));
    }
    for (key, value) in &entry.properties {
        props.insert(key.as_str().into(), field_value_to_dynamic(value));
    }
    for require in &definition.requires {
        let value = match deformation
            .runtime_def
            .resolve_shader_requirement(require)
        {
            Some(RequirementResolution::Property { schema, .. }) => {
                match deformation.properties.get(&schema.key) {
                    Some(value) => binding_value_to_dynamic(value),
                    None => field_value_to_dynamic(&schema.default),
                }
            }
            Some(RequirementResolution::Member {
                schema, member, ..
            }) => {
                let base = deformation
                    .properties
                    .get(&schema.key)
                    .and_then(|v| v.in_frame_of().cloned())
                    .unwrap_or_else(|| schema.default.clone());
                match member_value(&base, &schema.default, member) {
                    Some(value) => field_value_to_dynamic(&value),
                    None if require.required => {
                        bail!(
                            "shader `{}` requires member `{member}` of property `{}` but it has no value",
                            definition.id.full(),
                            schema.key
                        );
                    }
                    None => Dynamic::UNIT,
                }
            }
            Some(RequirementResolution::DeclaredOnly { .. }) => Dynamic::UNIT,
            None => {
                if require.required {
                    bail!(
                        "shader `{}` requires capability `{}` as `{}` but it is not satisfied",
                        definition.id.full(),
                        require.capability.as_str(),
                        require.name
                    );
                }
                Dynamic::UNIT
            }
        };
        props.insert(require.name.as_str().into(), value);
    }
    Ok(props)
}

/// グループ型の値からメンバーを取り出します。実値に無ければスキーマの
/// デフォルト側から補います。
fn member_value(base: &FieldValue, default: &FieldValue, member: &str) -> Option<FieldValue> {
    if let FieldValue::Map(values) = base {
        if let Some(value) = values.get(member) {
            return Some(value.clone());
        }
    }
    if let FieldValue::Map(values) = default {
        if let Some(value) = values.get(member) {
            return Some(value.clone());
        }
    }
    None
}

/// `core:` 供給値をスクリプト用の値へ変換します。
///
/// 行列はパッカーの行列規約（列ベクトルの配列）に合わせます。
fn core_value_to_dynamic(value: CoreParamValue) -> Dynamic {
    match value {
        CoreParamValue::Float32(v) => Dynamic::from(v as f64),
        CoreParamValue::Vec2F32(v) => {
            Dynamic::from_array(v.iter().map(|f| Dynamic::from(*f as f64)).collect())
        }
        CoreParamValue::Mat4x4F32(v) => Dynamic::from_array(
            v.chunks(4)
                .map(|col| {
                    Dynamic::from_array(col.iter().map(|f| Dynamic::from(*f as f64)).collect())
                })
                .collect(),
        ),
    }
}

/// シェーダ定義が宣言する `core:` パラメータについてだけ、供給値のマップを作ります。
fn core_values_for(
    definition: &ShaderDefinition,
    media_time: f64,
    screen_size: [f32; 2],
    view_projection: Mat4,
    transform: Mat4,
) -> HashMap<String, CoreParamValue> {
    let mut values = HashMap::new();
    for property in &definition.properties {
        let ShaderProperty::Core { key, .. } = property else {
            continue;
        };
        let value = match key.as_str() {
            "core:time" => CoreParamValue::Float32(media_time as f32),
            "core:screen_size" => CoreParamValue::Vec2F32(screen_size),
            "core:view_projection" => CoreParamValue::Mat4x4F32(view_projection.to_cols_array()),
            "core:transform" => CoreParamValue::Mat4x4F32(transform.to_cols_array()),
            // 宣言可能な `core:` キーは読み込み時に検証済みで、上記以外は存在しない。
            _ => continue,
        };
        values.insert(key.clone(), value);
    }
    values
}
