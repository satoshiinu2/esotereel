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
//! `build_inputs(props, imports)` が組み立てます。props は、シェーダの
//! `[[requires]]` で宣言した依存先コンポーネントのプロパティ（コンポーネントの
//! ローカル ID で引く Map）、スタックエントリ自身のプロパティ、`core:` 供給値です。
//! imports は依存先コンポーネントのスクリプト関数を FnPtr として集めた
//! Map で、各関数はそのコンポーネントのプロパティ Map を curry 済みのため、
//! スクリプトからは `imports.<関数名>()` と引数なしで呼べます。依存先の
//! 関数は `fn(props) -> value` という純粋な規約に従います（ctx は渡りません）。
//! スクリプトは WGSL のグローバル変数名をキーにした Map を返し、それを
//! naga パッカー（`plugin::shader::pack`）がバイト列へ詰めます。
//! 依存解決・スクリプト・パックのいずれかが失敗した場合は警告を出して
//! そのバッチを変形なしで描画します（見える失敗）。

use crate::util::result::EsotereelError;
use std::{collections::HashMap, sync::Arc};

use anyhow::{Context, bail};
use glam::Mat4;
use rhai::{Dynamic, Map};

use crate::{
    plugin::{
        NamespacedID,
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
    // ロックを解放してから GPU 処理する。依存先コンポーネントのスクリプトは
    // imports の FnPtr を作るために（関数名の一覧として）併せて集める。
    let (definitions, scripts, component_scripts): (
        HashMap<NamespacedID, Arc<ShaderDefinition>>,
        HashMap<NamespacedID, CompiledScript>,
        HashMap<NamespacedID, CompiledScript>,
    ) = {
        let Ok(loader) = ctx.plugin_loader.read_or_err() else {
            log::warn!("plugin_loader lock poisoned, skipping shader stacks");
            return;
        };
        let mut definitions: HashMap<NamespacedID, Arc<ShaderDefinition>> = HashMap::new();
        let mut scripts: HashMap<NamespacedID, CompiledScript> = HashMap::new();
        let mut component_scripts: HashMap<NamespacedID, CompiledScript> = HashMap::new();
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
                        for req in &def.requires {
                            if component_scripts.contains_key(&req.component) {
                                continue;
                            }
                            if let Some(script) = loader.get_component_script(&req.component) {
                                component_scripts.insert(req.component.clone(), script.clone());
                            }
                        }
                    }
                    definitions.insert(entry.shader_id.clone(), def);
                }
            }
        }
        (definitions, scripts, component_scripts)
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
                    deformation.clip_time,
                    screen_size,
                    view_projection,
                    batch.transform,
                );
                let pass = if definition.script.is_some() {
                    build_script_pass(
                        &engine,
                        &scripts,
                        &component_scripts,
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
/// props / imports の構築 → `build_inputs` 呼び出し → naga パック、
/// の順に行い、いずれかの失敗はエラーとして返します。
fn build_script_pass<'a>(
    engine: &rhai::Engine,
    scripts: &HashMap<NamespacedID, CompiledScript>,
    component_scripts: &HashMap<NamespacedID, CompiledScript>,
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
    let (props, imports) =
        build_script_inputs(deformation, entry, definition, core_values, component_scripts)?;
    let values: Map = script
        .call(engine, "build_inputs", (props, imports))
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

/// 変換スクリプトへ渡す props と imports を組み立てます。
///
/// props の中身は `core:` 供給値、スタックエントリ自身のプロパティ、
/// `[[requires]]` のキー（依存先コンポーネントのプロパティ Map）の
/// 順に入れます。imports には依存先コンポーネントのスクリプト関数を
/// FnPtr として入れます。各 FnPtr にはそのコンポーネントのプロパティ
/// Map を curry 済みのため、スクリプト側は引数なしで呼べます。
/// 必須の requires が満たせない場合はエラーにします。任意の依存が
/// 満たせない場合は、キーも関数も渡りません。
fn build_script_inputs(
    deformation: &ClipDeformation<'_>,
    entry: &ShaderStackEntry,
    definition: &ShaderDefinition,
    core_values: &HashMap<String, CoreParamValue>,
    component_scripts: &HashMap<NamespacedID, CompiledScript>,
) -> anyhow::Result<(Map, Map)> {
    let mut props = Map::new();
    for (key, value) in core_values {
        props.insert(key.as_str().into(), core_value_to_dynamic(*value));
    }
    for (key, value) in &entry.properties {
        props.insert(key.as_str().into(), field_value_to_dynamic(value));
    }
    let mut imports = Map::new();
    for req in &definition.requires {
        let Some(component) = deformation
            .runtime_def
            .components
            .iter()
            .find(|c| c.id == req.component)
        else {
            if req.required {
                bail!(EsotereelError::InvalidInput(format!("shader `{}` requires component `{}` but the clip kind does not include it",
                    definition.id.full(),
                    req.component.full())));
            }
            continue;
        };
        // 依存先コンポーネントのプロパティを、ローカル名をキーにした
        // Map として渡す。値が無いプロパティはスキーマのデフォルトを使う。
        let mut component_map = Map::new();
        for schema in &component.properties {
            let value = match deformation.properties.get(&schema.key) {
                Some(value) => binding_value_to_dynamic(value),
                None => field_value_to_dynamic(&schema.default),
            };
            component_map.insert(schema.key.local_name().into(), value);
        }
        props.insert(
            req.name().into(),
            Dynamic::from_map(component_map.clone()),
        );
        // 依存先の関数は読み込み時に合流済みの AST 上にあるため、FnPtr で
        // 名前参照するだけで呼べる。同名関数の衝突は読み込み時に弾かれて
        // いるが、ここでも二重登録はエラーとして扱う。
        if let Some(component_script) = component_scripts.get(&req.component) {
            for fn_name in &component_script.available_functions {
                if imports.contains_key(fn_name.as_str()) {
                    bail!(EsotereelError::InvalidInput(format!("shader `{}`: function `{fn_name}` is provided by more than one depended component",
                        definition.id.full())));
                }
                let mut fn_ptr = rhai::FnPtr::new(fn_name.as_str()).map_err(|e| {
                    anyhow::anyhow!(EsotereelError::InvalidInput(format!("invalid function name `{fn_name}` in imports: {e}")))
                })?;
                fn_ptr.add_curry(Dynamic::from_map(component_map.clone()));
                imports.insert(fn_name.as_str().into(), Dynamic::from(fn_ptr));
            }
        }
    }
    Ok((props, imports))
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
