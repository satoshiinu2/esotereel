use std::collections::HashMap;

use wgpu::ExperimentalFeatures;

/// submit 完了待ちの対象指定用（呼び出し側が wgpu へ直接依存しないため再公開）
pub use wgpu::SubmissionIndex;

use crate::{
    plugin::shader::ComputeStackRunner,
    project::ids::ResourceId,
    render::{frame::builder::TextureRef, pipeline::WgpuRenderResources},
};

// TODO: redocument/comment
/// wgpu デバイス・キュー・リソース。オフスクリーン専用
/// （サーフェスなし、読み戻しあり）
pub struct WGpuUtil {
    pub instance: wgpu::Instance,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub format: wgpu::TextureFormat,
    pub config_width: u32,
    pub config_height: u32,
    pub resources: WgpuRenderResources,
    pub textures: HashMap<TextureRef, (wgpu::Texture, wgpu::BindGroup)>,
    /// シェーダスタック実行ランナー。パイプラインキャッシュをフレーム間で保持します。
    pub compute_runner: ComputeStackRunner,
}

impl WGpuUtil {
    /// ハイパフォーマンスアダプター選択＋デバイス・キュー・リソース初期化
    pub fn new(width: u32, height: u32) -> Self {
        let instance = wgpu::Instance::default();

        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            compatible_surface: None, // Offscreen専用なのでウィンドウ互換性は不要
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .expect("Could not get an adapter (GPU).");

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: None,
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::defaults(),
            memory_hints: Default::default(),
            experimental_features: ExperimentalFeatures::disabled(),
            trace: wgpu::Trace::Off,
        }))
        .expect("Failed to create device");

        let format = wgpu::TextureFormat::Rgba8Unorm;
        let resources = WgpuRenderResources::new(&device, &queue, format);

        Self {
            instance,
            device,
            queue,
            format,
            config_width: width,
            config_height: height,
            resources,
            textures: HashMap::new(),
            compute_runner: ComputeStackRunner::new(),
        }
    }
}

/// オフスクリーンターゲット（テクスチャ・ビュー・読み戻しバッファ）。
/// 結果は密な RGBA バイト列で取得可
pub struct OffscreenTarget {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub buffer: wgpu::Buffer,
    pub width: u32,
    pub height: u32,
    pub padded_bytes_per_row: u32,
    pub unpadded_bytes_per_row: u32,
    /// 非同期読み戻し中（start_readback 済み、finish_readback 前）
    pending_readback: Option<std::sync::mpsc::Receiver<Result<(), wgpu::BufferAsyncError>>>,
}

const BYTES_PER_PIXEL: u32 = 4; // RGBA8

impl OffscreenTarget {
    /// レンダーアタッチメント＋コピー元テクスチャとマップ可能バッファ作成
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        width: u32,
        height: u32,
    ) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("offscreen render target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());

        // wgpuはcopy_texture_to_bufferで各行を256バイト境界に揃える必要がある
        let unpadded_bytes_per_row = width * BYTES_PER_PIXEL;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded_bytes_per_row = (unpadded_bytes_per_row + align - 1) / align * align;

        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback buffer"),
            size: (padded_bytes_per_row * height) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        Self {
            texture,
            view,
            buffer,
            width,
            height,
            padded_bytes_per_row,
            unpadded_bytes_per_row,
            pending_readback: None,
        }
    }

    /// 読み戻し＋パディング除去した密な RGBA バイト列
    /// （行は 256 バイト境界に整列されているため）
    /// 同期版。非同期版は start_readback / finish_readback
    pub fn readback(&self, device: &wgpu::Device) -> Result<Vec<u8>, String> {
        let rx = self.map_buffer();
        Self::wait_submission(device, None)?;
        Self::recv_map(rx)?;
        Ok(self.copy_out())
    }

    /// 非同期読み戻し開始（map_async のみ、待たない）
    /// submit 済みである前提。完了取得は finish_readback
    pub fn start_readback(&mut self) {
        if self.pending_readback.is_none() {
            self.pending_readback = Some(self.map_buffer());
        }
    }

    /// 非同期読み戻し完了。対象 submission の完了まで待って取り出す
    /// start_readback 前に呼ぶとエラー
    pub fn finish_readback(
        &mut self,
        device: &wgpu::Device,
        submission: wgpu::SubmissionIndex,
    ) -> Result<Vec<u8>, String> {
        let rx = self
            .pending_readback
            .take()
            .ok_or_else(|| "finish_readback without start_readback".to_string())?;
        Self::wait_submission(device, Some(submission))?;
        Self::recv_map(rx)?;
        Ok(self.copy_out())
    }

    fn map_buffer(&self) -> std::sync::mpsc::Receiver<Result<(), wgpu::BufferAsyncError>> {
        let (tx, rx) = std::sync::mpsc::channel();
        self.buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |res| {
                let _ = tx.send(res);
            });
        rx
    }

    fn wait_submission(
        device: &wgpu::Device,
        submission_index: Option<wgpu::SubmissionIndex>,
    ) -> Result<(), String> {
        device
            .poll(wgpu::PollType::Wait {
                submission_index,
                timeout: None, // 無期限に待つ(エラー検知するまで)
            })
            .map_err(|e| format!("device poll failed: {e:?}"))?;
        Ok(())
    }

    fn recv_map(
        rx: std::sync::mpsc::Receiver<Result<(), wgpu::BufferAsyncError>>,
    ) -> Result<(), String> {
        rx.recv()
            .map_err(|e| format!("map_async channel recv failed: {e}"))?
            .map_err(|e| format!("buffer map failed: {e:?}"))
    }

    /// マップ済みバッファから密な RGBA へコピーして unmap
    fn copy_out(&self) -> Vec<u8> {
        let data = self.buffer.slice(..).get_mapped_range();

        // 各行がpadded_bytes_per_rowでアラインされているので、
        // unpadded_bytes_per_row分だけ取り出して詰め直す
        // パディング無し（幅×4 が256の倍数）は一括コピー
        let mut out = Vec::with_capacity((self.unpadded_bytes_per_row * self.height) as usize);
        if self.padded_bytes_per_row == self.unpadded_bytes_per_row {
            out.extend_from_slice(&data[..out.capacity()]);
        } else {
            for row in 0..self.height {
                let start = (row * self.padded_bytes_per_row) as usize;
                let end = start + self.unpadded_bytes_per_row as usize;
                out.extend_from_slice(&data[start..end]);
            }
        }

        drop(data);
        self.buffer.unmap();
        out
    }
}
