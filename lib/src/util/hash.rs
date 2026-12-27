use std::path::Path;

/// ファイル全体の BLAKE3。後埋めと、順不同受信で incremental 計算が
/// 使えなかった場合のアップロード完了時フォールバック用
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
