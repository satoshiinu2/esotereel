use std::sync::{Arc, Mutex, RwLock};

use crate::{
    StreamState,
    decode::streamplayer::StreamPlayer,
    plugin::PluginLoader,
    project::{TimelineTick, camera::CameraInfo, ids::ResourceId},
    render::{
        frame::{MediaFetchCache, update_timline_clips_texture},
        text::cache::TextCache,
        wgpuutil::OffscreenTarget,
    },
    util::result::{EsotereelError, EsotereelResult},
};
use dashmap::DashMap;
use glam::Mat4;

use crate::render::{
    frame::builder::build_vertices, snapshot::RenderSnapshot, vertex::Vertex, wgpuutil::WGpuUtil,
};

pub mod deform;
pub mod frame;
pub mod pipeline;
pub mod snapshot;
pub mod text;
pub mod uniform;
pub mod vertex;
pub mod wgpuutil;

/// 1フレーム描画コンテキスト。各フィールドは `'a` で結びレンダースレッドから
/// 参照。`plugin_loader` は `Arc<RwLock<>>` 共有
pub struct RenderContext<'a> {
    /// パス → ストリーム状態のマップ。
    pub path_to_stream: &'a Arc<DashMap<String, StreamState>>,
    /// リソース ID → ストリームプレイヤーのマップ。
    pub streams: &'a Arc<DashMap<ResourceId, StreamPlayer>>,

    /// テキストテクスチャの CPU キャッシュ。
    pub text_cache: &'a Arc<Mutex<TextCache>>,
    /// メディアフェッチキャッシュ。
    pub media_fetch_cache: &'a Arc<MediaFetchCache>,

    /// プラグインローダー。`Arc<RwLock<>>` で共有される。
    pub plugin_loader: &'a Arc<RwLock<PluginLoader>>,

    /// 現在フレームの描画対象データのスナップショット。
    /// Project のロック保持中に抽出済みで、レンダリング中は
    /// Project 本体へアクセスしない。
    pub snapshot: &'a RenderSnapshot,
    /// カメラ情報（ビュープロジェクション行列の計算に使用）。
    pub camera_info: &'a CameraInfo,
    /// 現在のフレーム（タイムラインティック）。
    pub current_frame: TimelineTick,
}

/// 1バッチ分のレンダー命令（頂点・テクスチャ・変換行列）
#[derive(Debug)]
pub struct RenderBatch {
    pub vertices: Vec<Vertex>,
    pub texture_bind_group: wgpu::BindGroup,
    pub transform: Mat4,
    /// compute 変形済み頂点バッファ。`Some` なら元の `vertices` は
    /// アップロードせずこちらをコピーして描画。頂点数・サイズは一致
    pub gpu_vertices: Option<wgpu::Buffer>,
}

/// オフスクリーンへ1フレーム描画。ウィンドウサイズ 0 はエラー
///
/// シェーダスタック持ちクリップは描画前に compute 変形（`deform`）。
/// Project ロックは呼び出し側がスナップショット抽出までに解放、ここでは
/// 保持しない。GPU 読み戻しも呼び出し側で分離
/// 戻り値は submit の SubmissionIndex（読み戻し待ちの対象指定用）
pub fn render_frame_offscreen(
    util: &mut WGpuUtil,
    offscreen: &OffscreenTarget,
    ctx: &RenderContext,
) -> EsotereelResult<wgpu::SubmissionIndex> {
    if offscreen.width == 0 || offscreen.height == 0 {
        return Err(EsotereelError::RenderError("window size is 0".to_string()).into());
    }

    let screen_size = [offscreen.width as f32, offscreen.height as f32];

    // ビュープロジェクション行列の計算
    let proj_matrix = ctx.camera_info.get_proj_mat(screen_size);
    let view_matrix = ctx.camera_info.get_view_mat();

    let view_projection_matrix = proj_matrix * view_matrix;

    // スクリプトで必要なフレームを記録してから、テクスチャを更新する。
    let built = build_vertices(ctx);
    update_timline_clips_texture(util, ctx);

    let mut batches: Vec<RenderBatch> = built
        .batches
        .into_iter()
        .map(|b| {
            let bind_group = util
                .textures
                .get(&b.texture_ref)
                .map(|(_, bg)| bg.clone())
                .unwrap_or_else(|| util.resources.dummy_bind_group.clone());

            RenderBatch {
                vertices: b.vertices,
                texture_bind_group: bind_group,
                transform: b.transform,
                gpu_vertices: None,
            }
        })
        .collect();

    // シェーダスタックを持つクリップのバッチへ compute 変形を適用する。
    // スタックが無いクリップはこの呼び出しで何も変わらない。
    deform::apply_shader_stacks(
        util,
        ctx,
        &mut batches,
        &built.deformations,
        screen_size,
        view_projection_matrix,
    );

    // バッファの更新（RenderPass開始前に行う）
    if !batches.is_empty() {
        util.resources.update_buffers(
            &util.device,
            &util.queue,
            screen_size,
            view_projection_matrix,
            &batches,
        );
    }

    let view = &offscreen.view;
    let mut encoder = util
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("Encoder"),
        });

    // 変形済み頂点バッファを共有頂点バッファの該当範囲へコピーする。
    // バッチ順の累積オフセットは `update_buffers` の配置と一致します。
    {
        let mut vertex_offset = 0u64;
        for batch in &batches {
            let byte_len = (batch.vertices.len() * std::mem::size_of::<Vertex>()) as u64;
            if let Some(gpu_vertices) = &batch.gpu_vertices {
                encoder.copy_buffer_to_buffer(
                    gpu_vertices,
                    0,
                    &util.resources.vertex_buffer,
                    vertex_offset,
                    byte_len,
                );
            }
            vertex_offset += byte_len;
        }
    }

    {
        // RenderPass の作成
        let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Main Render Pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                resolve_target: None,
                ops: wgpu::Operations {
                    // 背景色（少し暗いグレー）
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: 0.1,
                        g: 0.1,
                        b: 0.1,
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
                depth_slice: None,
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });

        // 描画コマンドの記録
        if !batches.is_empty() {
            util.resources
                .record_render_commands(&mut rpass, &batches, &util.device);
        }
    }

    // 5. GPUへ送信
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &offscreen.texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &offscreen.buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(offscreen.padded_bytes_per_row),
                rows_per_image: Some(offscreen.height),
            },
        },
        wgpu::Extent3d {
            width: offscreen.width,
            height: offscreen.height,
            depth_or_array_layers: 1,
        },
    );

    Ok(util.queue.submit(std::iter::once(encoder.finish())))
}
