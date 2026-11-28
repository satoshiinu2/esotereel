//! Sample Wasm job for Esotereel (Job ABI v1): analyzes f32 little-endian
//! audio samples and returns 16 bytes — peak (f32), RMS (f32),
//! zero-crossing count (u32), sample count (u32), all little-endian.
//!
//! Instances are created per job and discarded afterwards, so buffers
//! are leaked intentionally instead of being freed.

#[no_mangle]
pub extern "C" fn esotereel_alloc(size: u32) -> u32 {
    if size == 0 {
        return 0;
    }
    let mut buffer = Vec::<u8>::with_capacity(size as usize);
    let ptr = buffer.as_mut_ptr();
    std::mem::forget(buffer);
    ptr as u32
}

#[no_mangle]
pub extern "C" fn esotereel_job(input_ptr: u32, input_len: u32) -> u64 {
    let input = unsafe {
        std::slice::from_raw_parts(input_ptr as *const u8, input_len as usize)
    };
    let sample_count = input.len() / 4;
    let mut peak: f32 = 0.0;
    let mut sum_sq: f64 = 0.0;
    let mut zero_crossings: u32 = 0;
    let mut previous: Option<f32> = None;
    for i in 0..sample_count {
        let bytes: [u8; 4] = match input[i * 4..i * 4 + 4].try_into() {
            Ok(bytes) => bytes,
            Err(_) => [0; 4],
        };
        let sample = f32::from_le_bytes(bytes);
        if sample.abs() > peak {
            peak = sample.abs();
        }
        sum_sq += (sample as f64) * (sample as f64);
        if let Some(prev) = previous {
            if (prev < 0.0) != (sample < 0.0) {
                zero_crossings += 1;
            }
        }
        previous = Some(sample);
    }
    let rms = if sample_count > 0 {
        (sum_sq / sample_count as f64).sqrt() as f32
    } else {
        0.0
    };

    let mut out = Vec::<u8>::with_capacity(16);
    out.extend_from_slice(&peak.to_le_bytes());
    out.extend_from_slice(&rms.to_le_bytes());
    out.extend_from_slice(&zero_crossings.to_le_bytes());
    out.extend_from_slice(&(sample_count as u32).to_le_bytes());
    let out_ptr = out.as_ptr() as u32;
    let out_len = out.len() as u32;
    std::mem::forget(out);
    ((out_ptr as u64) << 32) | (out_len as u64)
}
