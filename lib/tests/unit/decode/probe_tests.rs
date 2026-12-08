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
    let path = std::env::temp_dir().join(format!(
        "esotereel-probe-test-{}.bmp",
        uuid::Uuid::new_v4()
    ));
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
