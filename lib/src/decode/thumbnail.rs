//! 動画ファイルの代表フレームをサムネイルとして取り出します。

use std::path::Path;

use crate::decode::videostreamer::VideoStreamer;

/// RGBA8888 のサムネイル画像です。`rgba.len() == width * height * 4`。
#[derive(Debug, Clone)]
pub struct Thumbnail {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// 動画の代表フレーム（1秒地点、取れなければ先頭）を、長辺が
/// `max_dimension` 以下になるよう縮小して返します。開けない・
/// 映像ストリームが無い場合は `None` です。
pub fn video_thumbnail(path: &Path, max_dimension: u32) -> Option<Thumbnail> {
    let frame = VideoStreamer::new(path)
        .ok()
        .and_then(|mut streamer| streamer.get_frame_at_time(1.0))
        .or_else(|| {
            VideoStreamer::new(path)
                .ok()
                .and_then(|mut streamer| streamer.next_frame())
        })?;
    let width = frame.width();
    let height = frame.height();
    if width == 0 || height == 0 {
        return None;
    }
    let stride = frame.stride(0);
    let data = frame.data(0);
    let scale = (max_dimension.max(1) as f64 / width.max(height) as f64).min(1.0);
    let out_width = ((width as f64 * scale).round() as u32).max(1);
    let out_height = ((height as f64 * scale).round() as u32).max(1);
    let mut rgba = Vec::with_capacity((out_width * out_height * 4) as usize);
    for y in 0..out_height {
        let src_y = (y as u64 * height as u64 / out_height as u64) as usize;
        for x in 0..out_width {
            let src_x = (x as u64 * width as u64 / out_width as u64) as usize;
            let offset = src_y * stride + src_x * 4;
            rgba.extend_from_slice(data.get(offset..offset + 4)?);
        }
    }
    Some(Thumbnail {
        width: out_width,
        height: out_height,
        rgba,
    })
}
