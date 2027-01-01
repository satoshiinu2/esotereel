//! シェーダスタックを描画バッチへ適用
//!
//! `build_vertices` のバッチ範囲ごとに compute を順に実行し、変形済み頂点を
//! `RenderBatch::gpu_vertices` へ差し替え。変換行列適用は変形後に1回のみ。
//!
//! 失敗時の扱い: シェーダ不在・compute でないエントリは警告＋読み飛ばして
//! 続行。パッキング失敗はそのバッチの変形全体を中止し変形なし描画。
//! 変換スクリプト持ちは `build_inputs(props)` が入力を組み立てる。
//! props は依存先プロパティ（ローカル ID キー）＋エントリ自身＋`core:` 供給値。
//! 依存先の関数は変換スクリプトが `import` で取り込む（ctx なし）。
//! 返した Map を naga パッカーが
//! 詰める。依存解決・スクリプト・パックの失敗は警告＋変形なし描画

use crate::util::result::EsotereelError;
use std::{collections::HashMap, sync::Arc};

use anyhow::{Context, bail};
use glam::Mat4;
use rhai::{Dynamic, Map};

use crate::{
    plugin::{
        NamespacedID,
        script::{CompiledScript, PluginModuleResolver, new_plugin_script_engine},
        shader::{ComputePass, CoreParamValue, ShaderDefinition, ShaderKind, ShaderProperty},
    },
    project::clip::ShaderStackEntry,
    render::{RenderBatch, RenderContext, video::builder::ClipDeformation, wgpuutil::WGpuUtil},
    util::result::LockExt,
};

/// スタックを全バッチへ適用。`core:` 供給値は time＝メディア時刻、
/// transform＝バッチ行列、view_projection / screen_size＝フレーム共通。
/// 未宣言値は渡さない（`pack_params` が未知キーをエラーにするため）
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
    // ロックを解放してから GPU 処理する。import resolver はプラグイン単位
    let (definitions, scripts, resolvers): (
        HashMap<NamespacedID, Arc<ShaderDefinition>>,
        HashMap<NamespacedID, CompiledScript>,
        HashMap<String, PluginModuleResolver>,
    ) = {
        let Ok(loader) = ctx.plugin_loader.read_or_err() else {
            log::warn!("plugin_loader lock poisoned, skipping shader stacks");
            return;
        };
        let mut definitions: HashMap<NamespacedID, Arc<ShaderDefinition>> = HashMap::new();
        let mut scripts: HashMap<NamespacedID, CompiledScript> = HashMap::new();
        let mut resolvers: HashMap<String, PluginModuleResolver> = HashMap::new();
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
                        let plugin_id = entry.shader_id.plugin_id();
                        if !resolvers.contains_key(plugin_id) {
                            if let Some(resolver) = loader.plugin_module_resolver(plugin_id) {
                                resolvers.insert(plugin_id.to_string(), resolver);
                            }
                        }
                    }
                    definitions.insert(entry.shader_id.clone(), def);
                }
            }
        }
        (definitions, scripts, resolvers)
    };

    // 変換スクリプト用のエンジン（描画 API を持たない純粋な変換用）。
    // import の解決範囲がプラグイン単位のため、エンジンもプラグイン単位
    let mut engines: HashMap<String, rhai::Engine> = HashMap::new();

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
                    deformation.clip_time,
                    screen_size,
                    view_projection,
                    batch.transform,
                );
                let pass = if definition.script.is_some() {
                    let plugin_id = definition.id.plugin_id();
                    let engine = engines.entry(plugin_id.to_string()).or_insert_with(|| {
                        match resolvers.get(plugin_id) {
                            Some(resolver) => new_plugin_script_engine(resolver.clone()),
                            // resolver 不在は import 無効エンジンで失敗させる
                            None => crate::plugin::script::new_script_engine(),
                        }
                    });
                    build_script_pass(
                        engine,
                        &scripts,
                        deformation,
                        entry,
                        definition,
                        &core_values,
                    )
                } else {
                    definition
                        .pack_params(&core_values, &entry.properties)
                        .map(|params| ComputePass {
                            definition,
                            params,
                            packed: None,
                        })
                };
                match pass {
                    Ok(pass) => passes.push(pass),
                    Err(e) => {
                        log::warn!("failed to prepare shader `{}`: {e:#}", definition.id.full());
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

/// 変換スクリプト持ちシェーダのパス組み立て。props →
/// `build_inputs` → naga パック。失敗はエラー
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
    let props = build_script_inputs(deformation, entry, definition, core_values)?;
    let values: Map = script
        .call(engine, "build_inputs", (props,))
        .with_context(|| {
            format!(
                "conversion script for shader `{}` failed",
                definition.id.full()
            )
        })?;
    let packed = definition.pack_bindings(&values)?;
    Ok(ComputePass {
        definition,
        params: Vec::new(),
        packed: Some(packed),
    })
}

/// 変換スクリプト用 props 組み立て
///
/// props は `core:` 供給値 → エントリ自身 → `[[requires]]` 依存先 Map の順。
/// 必須依存が満たせなければエラー、任意依存はキーを渡さない。
/// 依存先の関数は変換スクリプトが `import` で取り込む
fn build_script_inputs(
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
        props.insert(key.as_str().into(), value.to_dynamic());
    }
    for req in &definition.requires {
        let Some(component) = deformation
            .runtime_def
            .components
            .iter()
            .find(|c| c.id == req.component)
        else {
            if req.required {
                bail!(EsotereelError::InvalidInput(format!(
                    "shader `{}` requires component `{}` but the clip kind does not include it",
                    definition.id.full(),
                    req.component.full()
                )));
            }
            continue;
        };
        // 依存先コンポーネントのプロパティを、ローカル名をキーにした
        // Map として渡す。値が無いプロパティはスキーマのデフォルトを使う。
        let mut component_map = Map::new();
        for schema in &component.properties {
            let value = match deformation.properties.get(&schema.key) {
                Some(value) => value.to_dynamic(),
                None => schema.default.to_dynamic(),
            };
            component_map.insert(schema.key.local_name().into(), value);
        }
        props.insert(req.name().into(), Dynamic::from_map(component_map.clone()));
    }
    Ok(props)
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
    clip_time: f64,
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
            "core:time" => CoreParamValue::Float32(clip_time as f32),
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
