//! compute シェーダのスタック実行ランナーです。
//!
//! 頂点データを storage buffer に置き、シェーダ 1 つ = compute パス 1 回として
//! バッファを ping-pong しながら順に適用します。各パスの入力は直前のパスの
//! 出力ですが、呼び出し側が常に元の頂点列を渡すため、フレームをまたいだ
//! 変形の累積は起きません。
//!
//! バインドレイアウトはフェーズ 1 の契約どおり、@group(0) が Params uniform、
//! @group(1) の binding 0 / 1 が入力（read）/ 出力（read_write）の頂点バッファです。
//! レンダーループからは `render::deform` 経由で使われます。
//!
//! 変換スクリプトを持つシェーダについては、頂点バッファ以外のグローバルを
//! naga の列挙から自動生成したレイアウトでバインドします（`pack` 参照）。
//! 頂点バッファはどちらの経路でもランナーが ping-pong で管理します。

use std::collections::HashMap;

use anyhow::{bail, Context};
use wgpu::util::DeviceExt;

use crate::{
    plugin::{
        shader::{
            ShaderDefinition, ShaderKind,
            pack::{BoundGlobal, PackedBinding, PackedBindingKind},
        },
        NamespacedID,
    },
    render::vertex::Vertex,
};

/// 頂点 1 つ分のバイト数です（`Vertex` は 9 × f32 = 36 バイト）。
const VERTEX_STRIDE: u64 = std::mem::size_of::<Vertex>() as u64;

/// 1 回の compute パス分の入力です。
pub struct ComputePass<'a> {
    /// 適用する compute シェーダ定義。
    pub definition: &'a ShaderDefinition,
    /// `pack_params` で生成した Params uniform のバイト列。
    /// スクリプト経路（`packed` が `Some`）では使いません。
    pub params: Vec<u8>,
    /// 変換スクリプト経路のパック済みバインディング（頂点バッファ以外）。
    /// `Some` の場合は自動レイアウトでバインドします。
    pub packed: Option<Vec<PackedBinding>>,
}

enum PipelineLayouts {
    /// 従来経路: group(0) = Params、group(1) = 頂点バッファ。
    Legacy {
        params_layout: wgpu::BindGroupLayout,
        vertices_layout: wgpu::BindGroupLayout,
    },
    /// スクリプト経路: グローバル列挙から生成したグループ別レイアウト。
    Auto {
        group_layouts: Vec<wgpu::BindGroupLayout>,
        globals: Vec<BoundGlobal>,
    },
}

struct CachedPipeline {
    pipeline: wgpu::ComputePipeline,
    layouts: PipelineLayouts,
    workgroup_size: u32,
}

/// compute シェーダのスタックを実行するランナーです。
///
/// パイプラインはシェーダ定義ごとに生成してキャッシュします。
#[derive(Default)]
pub struct ComputeStackRunner {
    pipelines: HashMap<NamespacedID, CachedPipeline>,
}

impl ComputeStackRunner {
    /// 空のランナーを作成します。
    pub fn new() -> Self {
        Self::default()
    }

    /// 頂点列に compute シェーダのスタックを順に適用し、最終頂点バッファを返します。
    ///
    /// `input` は `Vertex` 列のバイト表現です。返るバッファは入力と同じサイズで、
    /// `VERTEX` 用途を含みます。`passes` が空の場合は入力のコピーを返します。
    pub fn run(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        input: &[u8],
        passes: &[ComputePass<'_>],
    ) -> anyhow::Result<wgpu::Buffer> {
        if input.is_empty() || input.len() as u64 % VERTEX_STRIDE != 0 {
            bail!(
                "input must be a non-empty sequence of vertices ({VERTEX_STRIDE} bytes each), got {} bytes",
                input.len()
            );
        }
        for pass in passes {
            if !matches!(pass.definition.kind, ShaderKind::Compute { .. }) {
                bail!(
                    "shader `{}` is not a compute shader",
                    pass.definition.id.full()
                );
            }
        }

        let vertex_count = (input.len() as u64 / VERTEX_STRIDE) as u32;
        let usage = wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::VERTEX
            | wgpu::BufferUsages::COPY_DST
            | wgpu::BufferUsages::COPY_SRC;
        let buffers: [wgpu::Buffer; 2] = std::array::from_fn(|_| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("compute stack vertices"),
                size: input.len() as u64,
                usage,
                mapped_at_creation: false,
            })
        });
        queue.write_buffer(&buffers[0], 0, input);
        if passes.is_empty() {
            return Ok(buffers[0].clone());
        }

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("compute stack"),
        });
        for (i, pass) in passes.iter().enumerate() {
            let cached = self.pipeline_for(device, pass.definition)?;
            let bind_groups: Vec<(u32, wgpu::BindGroup)> = match &cached.layouts {
                PipelineLayouts::Legacy {
                    params_layout,
                    vertices_layout,
                } => {
                    // プロパティの無いシェーダでも group(0) のバインドは必要で、
                    // サイズ 0 のバッファは作れないため最小サイズで代替する。
                    let params_data: &[u8] = if pass.params.is_empty() {
                        &[0u8; 4]
                    } else {
                        &pass.params
                    };
                    let params_buffer =
                        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                            label: Some("compute stack params"),
                            contents: params_data,
                            usage: wgpu::BufferUsages::UNIFORM,
                        });
                    let params_bind_group =
                        device.create_bind_group(&wgpu::BindGroupDescriptor {
                            label: Some("compute stack params bind group"),
                            layout: params_layout,
                            entries: &[wgpu::BindGroupEntry {
                                binding: 0,
                                resource: params_buffer.as_entire_binding(),
                            }],
                        });
                    let vertices_bind_group =
                        device.create_bind_group(&wgpu::BindGroupDescriptor {
                            label: Some("compute stack vertices bind group"),
                            layout: vertices_layout,
                            entries: &[
                                wgpu::BindGroupEntry {
                                    binding: 0,
                                    resource: buffers[i % 2].as_entire_binding(),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 1,
                                    resource: buffers[(i + 1) % 2].as_entire_binding(),
                                },
                            ],
                        });
                    vec![(0, params_bind_group), (1, vertices_bind_group)]
                }
                PipelineLayouts::Auto {
                    group_layouts,
                    globals,
                } => {
                    let packed = pass.packed.as_ref().with_context(|| {
                        format!(
                            "shader `{}` uses the script path but the pass has no packed bindings",
                            pass.definition.id.full()
                        )
                    })?;
                    let mut groups = Vec::with_capacity(group_layouts.len());
                    for (group_index, layout) in group_layouts.iter().enumerate() {
                        // 先にこのグループのバッファをすべて作り切ってから
                        // エントリを組み立てる（Vec の再確保で参照が壊れないように）。
                        // バインドグループがバッファを参照し続けるため、生成後に
                        // ハンドルを drop しても wgpu 側の保持で問題ない。
                        let mut owned_buffers: Vec<wgpu::Buffer> = Vec::new();
                        // (binding, バッファの所在)。所在は頂点バッファ in / out、
                        // または owned_buffers のインデックス。
                        enum Source {
                            VertexIn,
                            VertexOut,
                            Owned(usize),
                        }
                        let mut plan: Vec<(u32, Source)> = Vec::new();
                        for global in globals
                            .iter()
                            .filter(|g| g.group as usize == group_index)
                        {
                            if global.reserved {
                                let source = if global.name == "vertices_in" {
                                    Source::VertexIn
                                } else {
                                    Source::VertexOut
                                };
                                plan.push((global.binding, source));
                                continue;
                            }
                            let data = packed
                                .iter()
                                .find(|p| {
                                    p.group == global.group && p.binding == global.binding
                                })
                                .with_context(|| {
                                    format!(
                                        "no packed binding for global `{}` of shader `{}`",
                                        global.name,
                                        pass.definition.id.full()
                                    )
                                })?;
                            // サイズ 0 のバッファは作れないため最小サイズで代替する
                            // （要素数 0 の runtime-sized array 用）。
                            let contents: &[u8] = if data.bytes.is_empty() {
                                &[0u8; 4]
                            } else {
                                &data.bytes
                            };
                            let usage = match data.kind {
                                PackedBindingKind::Uniform => wgpu::BufferUsages::UNIFORM,
                                PackedBindingKind::Storage { .. } => {
                                    wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST
                                }
                            };
                            owned_buffers.push(device.create_buffer_init(
                                &wgpu::util::BufferInitDescriptor {
                                    label: Some("compute stack packed binding"),
                                    contents,
                                    usage,
                                },
                            ));
                            plan.push((data.binding, Source::Owned(owned_buffers.len() - 1)));
                        }
                        let entries: Vec<wgpu::BindGroupEntry> = plan
                            .iter()
                            .map(|(binding, source)| {
                                let resource = match source {
                                    Source::VertexIn => buffers[i % 2].as_entire_binding(),
                                    Source::VertexOut => {
                                        buffers[(i + 1) % 2].as_entire_binding()
                                    }
                                    Source::Owned(index) => {
                                        owned_buffers[*index].as_entire_binding()
                                    }
                                };
                                wgpu::BindGroupEntry {
                                    binding: *binding,
                                    resource,
                                }
                            })
                            .collect();
                        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                            label: Some("compute stack auto bind group"),
                            layout,
                            entries: &entries,
                        });
                        drop(owned_buffers);
                        groups.push((group_index as u32, bind_group));
                    }
                    groups
                }
            };

            let mut cpass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("compute stack pass"),
                timestamp_writes: None,
            });
            cpass.set_pipeline(&cached.pipeline);
            for (index, bind_group) in &bind_groups {
                cpass.set_bind_group(*index, bind_group, &[]);
            }
            cpass.dispatch_workgroups(vertex_count.div_ceil(cached.workgroup_size), 1, 1);
            drop(cpass);
        }
        queue.submit([encoder.finish()]);

        Ok(buffers[passes.len() % 2].clone())
    }

    fn pipeline_for(
        &mut self,
        device: &wgpu::Device,
        definition: &ShaderDefinition,
    ) -> anyhow::Result<&CachedPipeline> {
        if !self.pipelines.contains_key(&definition.id) {
            let cached = Self::create_pipeline(device, definition)?;
            self.pipelines.insert(definition.id.clone(), cached);
        }
        Ok(self.pipelines.get(&definition.id).unwrap())
    }

    fn create_pipeline(
        device: &wgpu::Device,
        definition: &ShaderDefinition,
    ) -> anyhow::Result<CachedPipeline> {
        let ShaderKind::Compute { entry_compute } = &definition.kind else {
            bail!("shader `{}` is not a compute shader", definition.id.full());
        };

        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(definition.id.full()),
            source: wgpu::ShaderSource::Wgsl(definition.compiled_wgsl.as_str().into()),
        });
        let buffer_entry = |binding: u32, ty: wgpu::BufferBindingType| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };

        let (layouts, layout) = if definition.script.is_some() {
            // スクリプト経路: バインド対象グローバルを列挙し、グループごとに
            // レイアウトを自動生成する。グローバルの無いグループは空レイアウトで埋める。
            let globals = crate::plugin::shader::pack::bound_globals(definition)?;
            let max_group = globals.iter().map(|g| g.group).max().unwrap_or(0);
            let mut group_layouts = Vec::with_capacity(max_group as usize + 1);
            for group_index in 0..=max_group {
                let entries: Vec<wgpu::BindGroupLayoutEntry> = globals
                    .iter()
                    .filter(|g| g.group == group_index)
                    .map(|g| {
                        let ty = match g.kind {
                            PackedBindingKind::Uniform => wgpu::BufferBindingType::Uniform,
                            PackedBindingKind::Storage { read_only } => {
                                wgpu::BufferBindingType::Storage { read_only }
                            }
                        };
                        buffer_entry(g.binding, ty)
                    })
                    .collect();
                group_layouts.push(device.create_bind_group_layout(
                    &wgpu::BindGroupLayoutDescriptor {
                        label: Some("compute stack auto layout"),
                        entries: &entries,
                    },
                ));
            }
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("compute stack pipeline layout"),
                bind_group_layouts: &group_layouts
                    .iter()
                    .map(Some)
                    .collect::<Vec<_>>(),
                immediate_size: 0,
            });
            (
                PipelineLayouts::Auto {
                    group_layouts,
                    globals,
                },
                layout,
            )
        } else {
            let params_layout =
                device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("compute stack params layout"),
                    entries: &[buffer_entry(0, wgpu::BufferBindingType::Uniform)],
                });
            let vertices_layout =
                device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("compute stack vertices layout"),
                    entries: &[
                        buffer_entry(0, wgpu::BufferBindingType::Storage { read_only: true }),
                        buffer_entry(1, wgpu::BufferBindingType::Storage { read_only: false }),
                    ],
                });
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("compute stack pipeline layout"),
                bind_group_layouts: &[Some(&params_layout), Some(&vertices_layout)],
                immediate_size: 0,
            });
            (
                PipelineLayouts::Legacy {
                    params_layout,
                    vertices_layout,
                },
                layout,
            )
        };
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(definition.id.full()),
            layout: Some(&layout),
            module: &module,
            entry_point: Some(entry_compute.as_str()),
            compilation_options: Default::default(),
            cache: None,
        });
        let workgroup_size = Self::workgroup_size(definition, entry_compute)?;

        Ok(CachedPipeline {
            pipeline,
            layouts,
            workgroup_size,
        })
    }

    /// コンパイル済み WGSL を naga で読み、compute エントリの workgroup サイズ（x）を返します。
    fn workgroup_size(definition: &ShaderDefinition, entry: &str) -> anyhow::Result<u32> {
        let module = naga::front::wgsl::parse_str(&definition.compiled_wgsl).map_err(|e| {
            anyhow::anyhow!(
                "naga parse failed for `{}`:\n{}",
                definition.id.full(),
                e.emit_to_string(&definition.compiled_wgsl)
            )
        })?;
        let entry_point = module
            .entry_points
            .iter()
            .find(|ep| ep.name == entry && ep.stage == naga::ShaderStage::Compute)
            .with_context(|| {
                format!(
                    "compute entry point `{entry}` not found in shader `{}`",
                    definition.id.full()
                )
            })?;
        Ok(entry_point.workgroup_size[0].max(1))
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/plugin/shader/compute_tests.rs"]
mod tests;
