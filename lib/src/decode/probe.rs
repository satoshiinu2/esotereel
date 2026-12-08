//! メディアファイルのメタデータ取得です。
//!
//! ファイルドロップ時に、素材の寸法・長さをハンドラへ渡すために使います。
//! デコードはせず、コンテナとストリームのヘッダだけを読みます。

extern crate ffmpeg_next as ffmpeg;

use std::path::Path;

use ffmpeg::media::Type;

/// プローブで取得できたメディア情報です。
/// 取れなかった項目は `None` です（画像の長さなど）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MediaInfo {
    /// 映像の幅（ピクセル）。
    pub width: Option<u32>,
    /// 映像の高さ（ピクセル）。
    pub height: Option<u32>,
    /// 素材の長さ（秒）。
    pub duration_seconds: Option<f64>,
}

/// メディアファイルを開いて寸法・長さを取得します。
///
/// 開けない場合は `None` を返します（呼び出し側は情報なしとして続行する
/// 前提です）。映像ストリームが無いファイル（音声のみ等）は、長さだけが
/// 入った `MediaInfo` を返します。
pub fn probe_media(path: &Path) -> Option<MediaInfo> {
    let ictx = ffmpeg::format::input(path).ok()?;

    let mut info = MediaInfo {
        width: None,
        height: None,
        duration_seconds: None,
    };

    if let Some(stream) = ictx.streams().best(Type::Video) {
        if let Ok(context) = ffmpeg::codec::context::Context::from_parameters(stream.parameters())
        {
            if let Ok(decoder) = context.decoder().video() {
                let width = decoder.width();
                let height = decoder.height();
                if width > 0 {
                    info.width = Some(width);
                }
                if height > 0 {
                    info.height = Some(height);
                }
            }
        }

        let duration = stream.duration();
        if duration > 0 {
            let seconds = duration as f64 * f64::from(stream.time_base());
            if seconds.is_finite() && seconds > 0.0 {
                info.duration_seconds = Some(seconds);
            }
        }
    }

    if info.duration_seconds.is_none() {
        // コンテナ全体の長さ（マイクロ秒）にフォールバックします。
        let duration = ictx.duration();
        if duration > 0 {
            let seconds = duration as f64 / 1_000_000.0;
            if seconds.is_finite() && seconds > 0.0 {
                info.duration_seconds = Some(seconds);
            }
        }
    }

    Some(info)
}

#[cfg(test)]
#[path = "../../tests/unit/decode/probe_tests.rs"]
mod tests;
