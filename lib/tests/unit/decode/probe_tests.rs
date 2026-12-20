use super::*;

/// 24bpp BMP を組み立てます（フィクスチャを持たずに寸法取得を検証するため）。
fn bmp_bytes(width: u32, height: u32) -> Vec<u8> {
    let row_bytes = (width * 3).div_ceil(4) * 4;
    let image_size = row_bytes * height;
    let file_size = 54 + image_size;
    let mut bytes = Vec::with_capacity(file_size as usize);
    bytes.extend_from_slice(b"BM");
    bytes.extend_from_slice(&file_size.to_le_bytes());
    bytes.extend_from_slice(&[0; 4]); // reserved
    bytes.extend_from_slice(&54u32.to_le_bytes()); // pixel data offset
    bytes.extend_from_slice(&40u32.to_le_bytes()); // BITMAPINFOHEADER size
    bytes.extend_from_slice(&(width as i32).to_le_bytes());
    bytes.extend_from_slice(&(height as i32).to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes()); // planes
    bytes.extend_from_slice(&24u16.to_le_bytes()); // bits per pixel
    bytes.extend_from_slice(&0u32.to_le_bytes()); // compression
    bytes.extend_from_slice(&image_size.to_le_bytes());
    bytes.extend_from_slice(&[0; 16]); // resolution / palette fields
    bytes.resize(file_size as usize, 0);
    bytes
}

#[test]
fn probe_reads_image_dimensions() {
    let path =
        std::env::temp_dir().join(format!("esotereel-probe-test-{}.bmp", uuid::Uuid::new_v4()));
    std::fs::write(&path, bmp_bytes(320, 240)).unwrap();

    let info = probe_media(&path).expect("probe should open a BMP image");
    assert_eq!(info.width, Some(320));
    assert_eq!(info.height, Some(240));

    std::fs::remove_file(&path).unwrap();
}

#[test]
fn probe_missing_file_returns_none() {
    assert_eq!(probe_media(Path::new("/nonexistent/media.mp4")), None);
}

fn hex_bytes(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&hex[index..index + 2], 16).unwrap())
        .collect()
}

fn write_temp(name: &str, bytes: &[u8]) -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!(
        "esotereel-probe-test-{}-{name}",
        uuid::Uuid::new_v4()
    ));
    std::fs::write(&path, bytes).unwrap();
    path
}

/// 4x4・2フレームのアニメ GIF です。
const ANIMATED_GIF_HEX: &str = "47494638396104000400810000ff000000000000000000000021ff0b4e45545343415045322e30030100000021f904000a0000002c00000000040004000008090001081c48b02080800021f904010a0001002c00000000040004008100ff0000000000000000000008090001081c48b0208080003b";
/// 4x4 の静止 PNG です。
const STILL_PNG_HEX: &str = "89504e470d0a1a0a0000000d4948445200000004000000040802000000269309290000001049444154789c63fccf80004c0c44710033d101073a843eb80000000049454e44ae426082";
/// 4x4 の静止 JPEG です（format 名は "image2"、コーデックは MJPEG）。
const STILL_JPEG_HEX: &str = "ffd8ffe000104a46494600010200000100010000fffe00104c61766336332e32342e31303000ffdb0043000804040404040505050505050606060606060606060606060607070708080807070706060707080808080909090808080809090a0a0a0c0c0b0b0e0e0e111114ffc4004c0001010000000000000000000000000000000601010100000000000000000000000000000607100100000000000000000000000000000000110100000000000000000000000000000000ffc00011080004000403012200021100031100ffda000c03010002110311003f008b004d7f7fffd9";

#[test]
fn probe_marks_animated_gif() {
    let path = write_temp("anim.gif", &hex_bytes(ANIMATED_GIF_HEX));
    let info = probe_media(&path).expect("probe should open an animated GIF");
    assert!(info.animated);
    assert!(info.has_video_stream);
    assert!(!info.has_audio_stream);

    let facts = asset_facts(&path, Some(&info));
    assert_eq!(facts.mime.as_deref(), Some("image/gif"));
    assert!(facts.tags.contains(&MediaTag::Animated));
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn probe_still_image_has_no_video_stream_tag() {
    let path = write_temp("still.png", &hex_bytes(STILL_PNG_HEX));
    let info = probe_media(&path).expect("probe should open a PNG");
    assert!(!info.animated);
    // 静止画ストリームは #has-video-stream に数えない（判別スコアの前提）。
    assert!(!info.has_video_stream);

    let facts = asset_facts(&path, Some(&info));
    assert_eq!(facts.mime.as_deref(), Some("image/png"));
    assert!(facts.tags.is_empty());
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn probe_still_jpeg_has_no_video_stream_tag() {
    // JPEG は MJPEG コーデック + image2 形式で来る。静止画として
    // 除外しないと #has-video-stream が付き、video 側へ判別される。
    let path = write_temp("still.jpg", &hex_bytes(STILL_JPEG_HEX));
    let info = probe_media(&path).expect("probe should open a JPEG");
    assert!(!info.animated);
    assert!(!info.has_video_stream);

    let facts = asset_facts(&path, Some(&info));
    assert_eq!(facts.mime.as_deref(), Some("image/jpeg"));
    assert!(facts.tags.is_empty());
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn asset_facts_sniffed_mime_beats_lying_extension() {
    // PNG の中身に .mp4 と名付けても mime は image/png になる。
    let path = write_temp("lying.mp4", &hex_bytes(STILL_PNG_HEX));
    let facts = asset_facts(&path, None);
    assert_eq!(facts.mime.as_deref(), Some("image/png"));
    assert_eq!(facts.extension.as_deref(), Some("mp4"));
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn asset_facts_extension_fallback_for_unknown_magic() {
    let path = write_temp("movie.mkv", b"not really matroska");
    let facts = asset_facts(&path, None);
    assert_eq!(facts.mime.as_deref(), Some("video/x-matroska"));
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn transparent_png_alpha_survives_decode_to_rgba() {
    // 4x4、赤・アルファ 128 の PNG。描画経路は RGBA テクスチャ +
    // ALPHA_BLENDING なので、デコード時点でアルファが残れば透過する。
    let path = write_temp(
        "alpha.png",
        &hex_bytes("89504e470d0a1a0a0000000d4948445200000004000000040806000000a9f19e7e0000001549444154789c63fccfc0d0c080049818d00061010064110187472457640000000049454e44ae426082"),
    );
    let mut streamer = crate::decode::videostreamer::VideoStreamer::new(&path).unwrap();
    let frame = streamer.next_frame().expect("PNG frame should decode");
    let data = frame.data(0);
    assert_eq!(&data[0..4], &[255, 0, 0, 128]);
    std::fs::remove_file(&path).unwrap();
}
