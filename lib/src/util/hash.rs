use std::path::Path;

/// ファイル全体の BLAKE3 ハッシュを計算します。
///
/// External アセットのバックグラウンドでの後埋めや、アップロード完了時の
/// フォールバック（順不同の受信で受信時の incremental 計算が使えなかった
/// 場合）で使います。
pub fn hash_file_blake3(path: &Path) -> std::io::Result<blake3::Hash> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = [0u8; 65536];
    loop {
        let read = file.read(&mut buf)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    Ok(hasher.finalize())
}
