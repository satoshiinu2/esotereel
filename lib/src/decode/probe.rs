//! メディアファイルのメタデータ取得です。
//!
//! ファイルドロップ時に、素材の寸法・長さをハンドラへ渡すために使います。
//! デコードはせず、コンテナとストリームのヘッダだけを読みます。
//!
//! あわせて、クリップ種別の判別（`accepts` 式）に使う素材の事実
//! （mime・拡張子・`#`タグ）を組み立てます。タグの付け方はここが正です:
//!
//! - `#has-video-stream`: 表紙画像（attached_pic）と静止画ストリームを
//!   除く映像ストリームがあるとき。静止画にも付けるとタグのスコアが
//!   `image/*` に勝って静止画が video 側へ行くため除きます。
//! - `#has-audio-stream`: 音声ストリームがあるとき。
//! - `#animated`: 複数フレームを持つとき（アニメ GIF / APNG /
//!   アニメ WebP 等）。

extern crate ffmpeg_next as ffmpeg;

use std::io::Read;
use std::path::Path;

use ffmpeg::codec::Id as CodecId;
use ffmpeg::format::stream::Disposition;
use ffmpeg::media::Type;

use crate::plugin::clip::accepts::{AssetFacts, MediaTag};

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
    /// 表紙画像と静止画を除く映像ストリームがあるか。
    pub has_video_stream: bool,
    /// 音声ストリームがあるか。
    pub has_audio_stream: bool,
    /// 複数フレームを持つか（アニメーション画像）。
    pub animated: bool,
}

impl Default for MediaInfo {
    fn default() -> Self {
        Self {
            width: None,
            height: None,
            duration_seconds: None,
            has_video_stream: false,
            has_audio_stream: false,
            animated: false,
        }
    }
}

/// 静止画として扱うコーデックです。これらのストリームは
/// `#has-video-stream` の対象にしません（アニメーションの場合は除く）。
fn is_still_image_codec(codec: CodecId) -> bool {
    matches!(
        codec,
        CodecId::PNG
            | CodecId::BMP
            | CodecId::GIF
            | CodecId::TIFF
            | CodecId::WEBP
            | CodecId::TARGA
            | CodecId::PCX
            | CodecId::SGI
            | CodecId::SUNRAST
            | CodecId::WBMP
            | CodecId::PPM
            | CodecId::PBM
            | CodecId::PGM
            | CodecId::PAM
    )
}

/// メディアファイルを開いて寸法・長さ・ストリーム構成を取得します。
///
/// 開けない場合は `None` を返します（呼び出し側は情報なしとして続行する
/// 前提です）。映像ストリームが無いファイル（音声のみ等）は、長さだけが
/// 入った `MediaInfo` を返します。
pub fn probe_media(path: &Path) -> Option<MediaInfo> {
    let ictx = ffmpeg::format::input(path).ok()?;
    let format_name = ictx.format().name().to_string();

    let mut info = MediaInfo::default();

    for stream in ictx.streams() {
        let parameters = stream.parameters();
        match parameters.medium() {
            Type::Audio => {
                info.has_audio_stream = true;
            }
            Type::Video => {
                if stream.disposition().contains(Disposition::ATTACHED_PIC) {
                    // 表紙画像は映像ストリームに数えない。寸法も取らない。
                    continue;
                }
                let codec = parameters.id();
                let animated = is_animated_stream(codec, &stream);
                if animated {
                    info.animated = true;
                }
                // 静止画ストリーム（PNG 等）と、image2 系形式の単一
                // フレーム（JPEG は format 名が "image2"、PNG は
                // "png_pipe"）は映像ストリームに数えない。MJPEG 動画
                // （mov / avi 等）は format 名が違うため数える。
                let still_image = !animated
                    && (is_still_image_codec(codec)
                        || format_name == "image2"
                        || format_name.ends_with("_pipe"));
                if !still_image {
                    info.has_video_stream = true;
                }

                if info.width.is_none() {
                    if let Ok(context) =
                        ffmpeg::codec::context::Context::from_parameters(parameters)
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
                }

                if info.duration_seconds.is_none() {
                    let duration = stream.duration();
                    if duration > 0 {
                        let seconds = duration as f64 * f64::from(stream.time_base());
                        if seconds.is_finite() && seconds > 0.0 {
                            info.duration_seconds = Some(seconds);
                        }
                    }
                }
            }
            _ => {}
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

/// ストリームが複数フレームを持つ（アニメーション）かどうかです。
///
/// APNG / アニメ WebP はコーデック自体がアニメーションを表します。
/// GIF 等はフレーム数（`nb_frames`）で判定し、フレーム数が不明な場合は
/// 長さとフレームレートの積で補います。
fn is_animated_stream(codec: CodecId, stream: &ffmpeg::format::stream::Stream) -> bool {
    if codec == CodecId::APNG {
        return true;
    }
    if stream.frames() > 1 {
        return true;
    }
    // nb_frames が不明（0 以下）なコンテナ向けの補完。静止画は長さが
    // 無いか 0 なので、長さ×レートが 1 フレームを明確に超えたら
    // アニメーションとみなします。
    if stream.frames() <= 0 && is_still_image_codec(codec) {
        let duration = stream.duration();
        let rate = f64::from(stream.avg_frame_rate());
        if duration > 0 && rate > 0.0 {
            let seconds = duration as f64 * f64::from(stream.time_base());
            return seconds * rate > 1.5;
        }
    }
    false
}

/// 判別式に渡す素材の事実を組み立てます。
///
/// mime はマジックバイト判定を優先し、次に拡張子表を使います
/// （拡張子は嘘をつくため）。probe できなかった素材でも mime と
/// 拡張子だけで判別できるよう、`info` は任意です。
pub fn asset_facts(path: &Path, info: Option<&MediaInfo>) -> AssetFacts {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| extension.to_ascii_lowercase());
    let mime = sniff_mime(path).map(str::to_string).or_else(|| {
        extension
            .as_deref()
            .and_then(mime_for_extension)
            .map(str::to_string)
    });

    let mut facts = AssetFacts {
        mime,
        extension,
        tags: Default::default(),
    };
    // アニメ WebP は ffmpeg-next のコーデック列挙に無い場合があるため、
    // ANIM チャンクの有無でも判定します。
    if facts.mime.as_deref() == Some("image/webp") && webp_has_anim_chunk(path) {
        facts.tags.insert(MediaTag::Animated);
    }
    if let Some(info) = info {
        if info.animated {
            facts.tags.insert(MediaTag::Animated);
        }
        if info.has_video_stream {
            facts.tags.insert(MediaTag::HasVideoStream);
        }
        if info.has_audio_stream {
            facts.tags.insert(MediaTag::HasAudioStream);
        }
    }
    facts
}

/// WebP ファイルに ANIM チャンクがあるか（アニメーション WebP か）です。
fn webp_has_anim_chunk(path: &Path) -> bool {
    let mut head = [0u8; 64];
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let Ok(read) = file.read(&mut head) else {
        return false;
    };
    head[..read].windows(4).any(|window| window == b"ANIM")
}

/// 先頭バイトから mime を判定します。判定できなければ `None` です。
fn sniff_mime(path: &Path) -> Option<&'static str> {
    let mut head = [0u8; 16];
    let mut file = std::fs::File::open(path).ok()?;
    let read = file.read(&mut head).ok()?;
    let head = &head[..read];

    if head.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some("image/png");
    }
    if head.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("image/jpeg");
    }
    if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        return Some("image/gif");
    }
    if head.len() >= 12 && &head[0..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    if head.len() >= 12 && &head[0..4] == b"RIFF" && &head[8..12] == b"WAVE" {
        return Some("audio/wav");
    }
    if head.starts_with(b"BM") {
        return Some("image/bmp");
    }
    if head.starts_with(&[0x49, 0x49, 0x2A, 0x00]) || head.starts_with(&[0x4D, 0x4D, 0x00, 0x2A]) {
        return Some("image/tiff");
    }
    if head.starts_with(b"fLaC") {
        return Some("audio/flac");
    }
    if head.starts_with(b"OggS") {
        // 音声か映像かは中身次第なので、ここでは決めない。
        return None;
    }
    if head.starts_with(b"ID3")
        || head.starts_with(&[0xFF, 0xFB])
        || head.starts_with(&[0xFF, 0xF3])
    {
        return Some("audio/mpeg");
    }
    if head.len() >= 12 && &head[4..8] == b"ftyp" {
        // ISO BMFF。ブランドで QuickTime と分ける。
        return Some(if &head[8..11] == b"qt " {
            "video/quicktime"
        } else {
            "video/mp4"
        });
    }
    None
}

/// 拡張子から mime を引く表です。マジックバイトで判定できない形式の
/// フォールバックとして使います。
fn mime_for_extension(extension: &str) -> Option<&'static str> {
    Some(match extension {
        "png" | "apng" => "image/png",
        "jpg" | "jpeg" | "jfif" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "avif" => "image/avif",
        "svg" => "image/svg+xml",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "avi" => "video/x-msvideo",
        "mpg" | "mpeg" => "video/mpeg",
        "wmv" => "video/x-ms-wmv",
        "flv" => "video/x-flv",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "ogg" | "oga" => "audio/ogg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "opus" => "audio/opus",
        _ => return None,
    })
}

#[cfg(test)]
#[path = "../../tests/unit/decode/probe_tests.rs"]
mod tests;
