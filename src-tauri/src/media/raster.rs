//! Bounds for media that is decoded into in-process pixel buffers.
use std::fs::File;
use std::io::Read;
use std::sync::LazyLock;

use super::errors::MediaError;
use crate::services::task_resources::device_task_budget;

const MIB: u64 = 1024 * 1024;
const MAX_PIXELS: u64 = 100_000_000;
static LIMIT: LazyLock<u64> = LazyLock::new(|| device_task_budget().memory_bytes.min(2048 * MIB));

// Reserve space for codec state, source bytes and a second copy during parsing.
// All estimates saturate because the queue can also receive untrusted dimensions.
fn base_bytes(source: u64) -> u64 {
    (128 * MIB).saturating_add(source.saturating_mul(2))
}

pub(crate) fn image_bytes(source: u64, input: u64, output: u64) -> u64 {
    // 16-bit RGBA can require two full buffers during EXIF rotation. Resizing
    // and encoding use the input plus intermediate and output pixel buffers.
    let decode = input.saturating_mul(16);
    let resize = input
        .saturating_mul(8)
        .saturating_add(output.saturating_mul(16));
    base_bytes(source).saturating_add(decode.max(resize))
}

pub(crate) fn pdf_bytes(source: u64, pixels: u64, written: u64) -> u64 {
    // Page renderer, RGBA conversion, encoder scratch, and growing PDF writer.
    base_bytes(source)
        .saturating_add(pixels.saturating_mul(24))
        .saturating_add(written.saturating_mul(2))
}

pub(super) fn pixels((width, height): (u32, u32)) -> Result<u64, String> {
    let count = u64::from(width) * u64::from(height);
    if count == 0 || count > MAX_PIXELS {
        return Err(format!("尺寸 {width} × {height} 无效或超过 1 亿像素上限"));
    }
    Ok(count)
}

pub(super) fn check_memory(bytes: u64) -> Result<(), String> {
    if bytes > *LIMIT {
        return Err(format!(
            "预计需要 {} MiB 内存，超过单任务上限 {} MiB",
            bytes.div_ceil(MIB),
            *LIMIT / MIB
        ));
    }
    Ok(())
}

pub(super) fn decoder_limits(source: u64) -> image::Limits {
    let mut limits = image::Limits::default();
    let available = LIMIT.saturating_sub(base_bytes(source));
    limits.max_alloc = Some(available.min(limits.max_alloc.unwrap_or(u64::MAX)));
    limits
}

// Use the opened file's size and bound the read even if it grows concurrently.
pub(super) fn read_source(path: &str, kind: &str) -> Result<Vec<u8>, MediaError> {
    let io_error = |e| MediaError::process(format!("读取{kind}失败：{e}"));
    let mut file = File::open(path).map_err(io_error)?;
    let size = file.metadata().map_err(io_error)?.len();
    check_memory(base_bytes(size))
        .map_err(|e| MediaError::process(format!("{kind}文件过大，{e}，请先减小文件大小")))?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(size as usize)
        .map_err(|_| MediaError::process(format!("没有足够的内存读取{kind}")))?;
    file.by_ref()
        .take(size)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if bytes.len() as u64 != size || file.read(&mut [0]).map_err(io_error)? != 0 {
        return Err(MediaError::process(format!(
            "{kind}文件在读取期间发生变化，请重试"
        )));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_boundaries_and_rejects_excess_without_wrapping() {
        assert_eq!(pixels((10000, 10000)), Ok(MAX_PIXELS));
        assert!(pixels((10001, 10000)).is_err());
        assert!(pixels((u32::MAX, u32::MAX)).is_err());
        assert!(check_memory(*LIMIT).is_ok());
        assert!(check_memory(*LIMIT + 1).is_err());
        assert!(check_memory(image_bytes(0, u64::MAX, 0)).is_err());
        assert!(check_memory(pdf_bytes(0, 1, u64::MAX)).is_err());
        assert!(check_memory(pdf_bytes(0, 1, *LIMIT / 2)).is_err());
    }
}
