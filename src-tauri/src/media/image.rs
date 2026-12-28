use std::collections::HashSet;
use std::fs;
use std::io::Cursor;
use std::path::Path;

use fast_image_resize::images::Image as FirImage;
use fast_image_resize::{IntoImageView, Resizer};
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, GenericImageView, ImageDecoder, ImageFormat, ImageReader, RgbImage};
use img_parts::jpeg::Jpeg;
use img_parts::png::Png;
use img_parts::webp::WebP;
use img_parts::{Bytes, ImageEXIF, ImageICC};
use rgb::FromSlice;
use tokio_util::sync::CancellationToken;

use crate::constants::{IMAGE_EXTENSIONS, has_extension};
use crate::media::errors::{MediaError, create_task_command};
use crate::media::raster;
use crate::types::{ImageInputFile, ImageOptions, ImageSourceMetadata, MediaTask};

const MAX_IMAGE_INPUTS: usize = 500;

pub struct StaticImageInfo {
    pub metadata: ImageSourceMetadata,
    pub has_alpha: bool,
}

pub fn collect_image_inputs(input_paths: &[String]) -> Result<Vec<ImageInputFile>, String> {
    if input_paths.is_empty() {
        return Ok(Vec::new());
    }
    let mut inputs = Vec::new();
    let mut seen = HashSet::new();

    for raw in input_paths {
        let path = Path::new(raw);
        if !path.is_absolute() {
            continue;
        }
        let Ok(meta) = fs::metadata(path) else {
            continue;
        };
        if meta.is_file() {
            add_image_file(path, "", &mut inputs, &mut seen)?;
        } else if meta.is_dir() {
            let root_parent = path.parent().unwrap_or(path);
            walk_image_dir(path, root_parent, &mut inputs, &mut seen)?;
        }
    }
    Ok(inputs)
}

fn add_image_file(
    path: &Path,
    relative_dir: &str,
    inputs: &mut Vec<ImageInputFile>,
    seen: &mut HashSet<String>,
) -> Result<(), String> {
    let text = path.to_string_lossy().to_string();
    if !has_extension(&text, IMAGE_EXTENSIONS) || seen.contains(&text) {
        return Ok(());
    }
    if inputs.len() >= MAX_IMAGE_INPUTS {
        return Err("单次最多添加 500 张图片".into());
    }
    seen.insert(text.clone());
    inputs.push(ImageInputFile {
        output_format: None,
        path: text,
        relative_directory: relative_dir.to_string(),
        source_size: None,
        width: None,
        height: None,
        metadata_status: None,
        metadata_error: None,
    });
    Ok(())
}

fn walk_image_dir(
    dir: &Path,
    root_parent: &Path,
    inputs: &mut Vec<ImageInputFile>,
    seen: &mut HashSet<String>,
) -> Result<(), String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        if ft.is_dir() {
            walk_image_dir(&path, root_parent, inputs, seen)?;
        } else if ft.is_file() {
            let rel = path
                .parent()
                .and_then(|p| p.strip_prefix(root_parent).ok())
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();
            add_image_file(&path, &rel, inputs, seen)?;
        }
    }
    Ok(())
}

fn check_not_animated(bytes: &Bytes, format: ImageFormat) -> Result<(), MediaError> {
    match format {
        ImageFormat::WebP => {
            if let Ok(info) = oxideav_webp::info(bytes) {
                if info.frames > 1 {
                    return Err(MediaError::process("当前不支持动画图片，请选择静态图片"));
                }
            }
        }
        ImageFormat::Png => {
            // APNG contains an acTL chunk before IDAT
            if let Ok(png_container) = Png::from_bytes(bytes.clone()) {
                if png_container.chunk_by_type(*b"acTL").is_some() {
                    return Err(MediaError::process("当前不支持动画图片，请选择静态图片"));
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn image_decoder(bytes: &Bytes) -> Result<(ImageFormat, impl ImageDecoder + '_), MediaError> {
    let mut reader = ImageReader::new(Cursor::new(bytes.as_ref()))
        .with_guessed_format()
        .map_err(|e| MediaError::process(format!("无法识别图片格式：{e}")))?;
    let format = reader
        .format()
        .ok_or_else(|| MediaError::process("无法识别图片格式"))?;
    check_not_animated(bytes, format)?;
    reader.limits(raster::decoder_limits(bytes.len() as u64));
    let decoder = reader
        .into_decoder()
        .map_err(|e| MediaError::process(format!("无法解码图片头：{e}")))?;
    let pixels = raster::pixels(decoder.dimensions())
        .map_err(|e| MediaError::process(format!("原图{e}，请先缩小原图")))?;
    raster::check_memory(raster::image_bytes(bytes.len() as u64, pixels, 0))
        .map_err(|e| MediaError::process(format!("解码原图时{e}，请先缩小原图")))?;
    Ok((format, decoder))
}

fn oriented_dimensions(
    (w, h): (u32, u32),
    orientation: image::metadata::Orientation,
) -> (u32, u32) {
    match orientation {
        image::metadata::Orientation::Rotate90
        | image::metadata::Orientation::Rotate270
        | image::metadata::Orientation::Rotate90FlipH
        | image::metadata::Orientation::Rotate270FlipH => (h, w),
        _ => (w, h),
    }
}

// Decode HEIF containers to a private, short-lived PNG. Keep the original
// path for naming, conflict checks, format comparisons and task snapshots.
struct ImageInput {
    path: String,
    _directory: Option<tempfile::TempDir>,
}

const HEIF_EXTENSIONS: &[&str] = &[".heic", ".heif", ".avif"];

// HEIF stores transparency in an auxiliary image. FFmpeg exposes that as
// a second video stream (or a second tile grid), separate from the color plane.
async fn heif_header(path: &str) -> Result<Vec<u8>, MediaError> {
    use tokio::io::AsyncReadExt;
    let file = tokio::fs::File::open(path)
        .await
        .map_err(|e| MediaError::process(e.to_string()))?;
    let mut bytes = Vec::new();
    file.take(128 * 1024)
        .read_to_end(&mut bytes)
        .await
        .map_err(|e| MediaError::process(e.to_string()))?;
    if bytes.get(4..8) != Some(b"ftyp") {
        return Err(MediaError::process("无法识别 HEIC、HEIF 或 AVIF 图片"));
    }
    if matches!(
        bytes.get(8..12),
        Some(b"avis" | b"msf1" | b"hevs" | b"hevx")
    ) {
        return Err(MediaError::process("当前不支持动画图片，请选择静态图片"));
    }
    Ok(bytes)
}

// sips reports the stored pixel size but omits orientation. ImageIO resolves
// the primary image's container transform and EXIF into one orientation.
#[cfg(target_os = "macos")]
fn image_io_info(path: &str) -> Option<StaticImageInfo> {
    use objc2_core_foundation::{
        CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType, CFURL,
    };
    use objc2_image_io::{
        CGImageSource, kCGImagePropertyHasAlpha, kCGImagePropertyOrientation,
        kCGImagePropertyPixelHeight, kCGImagePropertyPixelWidth,
    };

    let url = CFURL::from_file_path(path)?;
    // SAFETY: No options dictionaries are passed. ImageIO returns a retained
    // dictionary with CFString keys and CFType values, checked below by type.
    let properties: CFRetained<CFDictionary<CFString, CFType>> = unsafe {
        let source = CGImageSource::with_url(&url, None)?;
        let props = source.properties_at_index(source.primary_image_index(), None)?;
        CFRetained::cast_unchecked(props)
    };
    let number = |key: &CFString| {
        u32::try_from(properties.get(key)?.downcast_ref::<CFNumber>()?.as_i64()?).ok()
    };
    // SAFETY: These are immutable property keys exported by ImageIO.
    let (width, height, orientation, alpha) = unsafe {
        (
            number(kCGImagePropertyPixelWidth)?,
            number(kCGImagePropertyPixelHeight)?,
            number(kCGImagePropertyOrientation)?,
            properties.get(kCGImagePropertyHasAlpha),
        )
    };
    let orientation = image::metadata::Orientation::from_exif(orientation.try_into().ok()?)?;
    let (width, height) = oriented_dimensions((width, height), orientation);
    Some(StaticImageInfo {
        metadata: ImageSourceMetadata {
            width,
            height,
            source_size: fs::metadata(path).ok()?.len(),
            format: Path::new(path)
                .extension()?
                .to_string_lossy()
                .to_ascii_lowercase(),
        },
        has_alpha: match alpha {
            Some(value) => value.downcast_ref::<CFBoolean>()?.as_bool(),
            None => false,
        },
    })
}

async fn prepare_image(path: &str, cancel: &CancellationToken) -> Result<ImageInput, MediaError> {
    use super::runtime::{MediaRuntime, hidden_async_command};
    if !has_extension(path, HEIF_EXTENSIONS) {
        return Ok(ImageInput {
            path: path.into(),
            _directory: None,
        });
    }
    let header = heif_header(path).await?;
    let directory = tempfile::tempdir().map_err(|e| MediaError::process(e.to_string()))?;
    let png = directory.path().join("image.png");
    let output = png.to_string_lossy().into_owned();
    let mut commands = Vec::new();
    if cfg!(target_os = "macos") {
        let mut sips = hidden_async_command(&"/usr/bin/sips".into());
        sips.args(["-s", "format", "png", path, "--out", &output]);
        commands.push(sips);
    }
    let mut ffmpeg = hidden_async_command(&MediaRuntime::global().ffmpeg_path());
    ffmpeg.args([
        "-nostdin",
        "-v",
        "error",
        "-y",
        "-protocol_whitelist",
        "file",
        "-f",
        "mov",
        "-max_pixels",
        "100000000",
        "-i",
        path,
    ]);
    let contains = |tag: &[u8]| header.windows(tag.len()).any(|bytes| bytes == tag);
    if contains(b"urn:mpeg:mpegB:cicp:systems:auxiliary:alpha")
        || contains(b"urn:mpeg:hevc:2015:auxid:1")
    {
        let filter = if contains(b"grid") {
            "[0:g:0][0:g:1]alphamerge"
        } else {
            "[0:v:0][0:v:1]alphamerge"
        };
        ffmpeg.args(["-filter_complex", filter]);
    }
    ffmpeg.args(["-frames:v", "1", "-update", "1", &output]);
    commands.push(ffmpeg);
    for mut command in commands {
        let status = tokio::select! {
            _ = cancel.cancelled() => return Err(MediaError::Cancelled),
            status = command.kill_on_drop(true).stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null()).status() => status,
        };
        if status.is_ok_and(|s| s.success()) && png.is_file() {
            return Ok(ImageInput {
                path: output,
                _directory: Some(directory),
            });
        }
    }
    Err(MediaError::process(
        "无法解码 HEIC、HEIF 或 AVIF 图片，请检查文件是否完整",
    ))
}

pub async fn read_static_image_info(path: &str) -> Result<StaticImageInfo, MediaError> {
    #[cfg(target_os = "macos")]
    if has_extension(path, HEIF_EXTENSIONS) {
        heif_header(path).await?;
        let source = path.to_owned();
        let info = tokio::task::spawn_blocking(move || image_io_info(&source))
            .await
            .map_err(|e| MediaError::process(e.to_string()))?;
        if let Some(info) = info {
            let m = &info.metadata;
            let pixels = raster::pixels((m.width, m.height)).map_err(MediaError::process)?;
            raster::check_memory(raster::image_bytes(m.source_size, pixels, 0))
                .map_err(MediaError::process)?;
            return Ok(info);
        }
    }
    let input = prepare_image(path, &CancellationToken::new()).await?;
    let source = path.to_string();
    tokio::task::spawn_blocking(move || {
        let mut info = inspect_static_input(&input.path)?;
        if input.path != source {
            info.metadata.format = Path::new(&source)
                .extension()
                .unwrap_or_default()
                .to_string_lossy()
                .to_ascii_lowercase();
            info.metadata.source_size = fs::metadata(source)
                .map_err(|e| MediaError::process(e.to_string()))?
                .len();
        }
        Ok(info)
    })
    .await
    .map_err(|e| MediaError::process(e.to_string()))?
}

pub async fn decoded_image(
    path: &str,
    cancel: &CancellationToken,
) -> Result<DynamicImage, MediaError> {
    let input = prepare_image(path, cancel).await?;
    tokio::task::spawn_blocking(move || {
        let bytes = Bytes::from(raster::read_source(&input.path, "图片")?);
        let (_, mut decoder) = image_decoder(&bytes)?;
        let orientation = decoder
            .orientation()
            .unwrap_or(image::metadata::Orientation::NoTransforms);
        let mut image = DynamicImage::from_decoder(decoder)
            .map_err(|e| MediaError::process(format!("图片解码失败：{e}")))?;
        image.apply_orientation(orientation);
        Ok(image)
    })
    .await
    .map_err(|e| MediaError::process(e.to_string()))?
}

pub(crate) fn encode_preview(
    image: DynamicImage,
    max_edge: u32,
    include_dimensions: bool,
) -> Result<Vec<u8>, String> {
    let mut bytes = Cursor::new(Vec::new());
    if include_dimensions {
        // Split previews need exact oriented source dimensions even when the PNG is scaled.
        bytes.get_mut().extend_from_slice(&image.width().to_le_bytes());
        bytes.get_mut().extend_from_slice(&image.height().to_le_bytes());
        bytes.set_position(8);
    }
    let image = if image.width().max(image.height()) > max_edge {
        image.resize(max_edge, max_edge, image::imageops::FilterType::Triangle)
    } else {
        image
    };
    image
        .write_to(&mut bytes, ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(bytes.into_inner())
}

#[cfg(test)]
mod preview_tests {
    use super::*;

    #[test]
    fn split_preview_preserves_source_dimensions_when_downscaled() {
        let image = DynamicImage::new_rgba8(41, 20);
        let data = encode_preview(image, 16, true).unwrap();
        assert_eq!(&data[..4], &41u32.to_le_bytes());
        assert_eq!(&data[4..8], &20u32.to_le_bytes());
        let preview = image::load_from_memory(&data[8..]).unwrap();
        assert_eq!(preview.dimensions(), (16, 8));
        assert!(preview.color().has_alpha());
    }

    #[test]
    fn comparison_preview_remains_a_plain_png() {
        let data = encode_preview(DynamicImage::new_rgb8(7, 5), 2560, false).unwrap();
        assert_eq!(image::load_from_memory(&data).unwrap().dimensions(), (7, 5));
    }
}

fn inspect_static_input(path: &str) -> Result<StaticImageInfo, MediaError> {
    let bytes = Bytes::from(raster::read_source(path, "图片")?);
    let source_size = bytes.len() as u64;
    let (format, mut decoder) = image_decoder(&bytes)?;
    let color = decoder.color_type();
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let (width, height) = oriented_dimensions(decoder.dimensions(), orientation);
    let fmt_name = match format {
        ImageFormat::Jpeg => "jpeg",
        ImageFormat::Png => "png",
        ImageFormat::WebP => "webp",
        ImageFormat::Avif => "avif",
        _ => "unknown",
    };
    Ok(StaticImageInfo {
        metadata: ImageSourceMetadata {
            source_size,
            format: fmt_name.into(),
            width,
            height,
        },
        has_alpha: color.has_alpha(),
    })
}

pub async fn inspect_image_metadata(path: &str) -> Result<ImageSourceMetadata, String> {
    read_static_image_info(path)
        .await
        .map(|info| info.metadata)
        .map_err(|e| e.to_string())
}

#[derive(Default)]
struct ExtractedMetadata {
    icc: Option<Bytes>,
    exif: Option<Bytes>,
}

fn extract_metadata(raw: Bytes, format: ImageFormat) -> ExtractedMetadata {
    match format {
        ImageFormat::Jpeg => match Jpeg::from_bytes(raw) {
            Ok(j) => ExtractedMetadata {
                icc: j.icc_profile(),
                exif: j.exif(),
            },
            Err(_) => ExtractedMetadata {
                icc: None,
                exif: None,
            },
        },
        ImageFormat::Png => match Png::from_bytes(raw) {
            Ok(p) => ExtractedMetadata {
                icc: p.icc_profile(),
                exif: p.exif(),
            },
            Err(_) => ExtractedMetadata {
                icc: None,
                exif: None,
            },
        },
        ImageFormat::WebP => match WebP::from_bytes(raw) {
            Ok(w) => ExtractedMetadata {
                icc: w.icc_profile(),
                exif: w.exif(),
            },
            Err(_) => ExtractedMetadata {
                icc: None,
                exif: None,
            },
        },
        _ => ExtractedMetadata {
            icc: None,
            exif: None,
        },
    }
}

fn read_u16_endian(data: &[u8], offset: usize, little_endian: bool) -> Option<u16> {
    let slice = data.get(offset..offset + 2)?;
    let arr: [u8; 2] = slice.try_into().ok()?;
    Some(if little_endian {
        u16::from_le_bytes(arr)
    } else {
        u16::from_be_bytes(arr)
    })
}

fn read_u32_endian(data: &[u8], offset: usize, little_endian: bool) -> Option<u32> {
    let slice = data.get(offset..offset + 4)?;
    let arr: [u8; 4] = slice.try_into().ok()?;
    Some(if little_endian {
        u32::from_le_bytes(arr)
    } else {
        u32::from_be_bytes(arr)
    })
}

/// Resets the TIFF IFD0 Orientation tag (0x0112) to 1 (normal) after pixel data
/// has already been physically oriented via `DynamicImage::apply_orientation`.
fn normalize_exif_orientation(exif: &[u8]) -> Vec<u8> {
    let mut out = exif.to_vec();
    let tiff_start = if out.starts_with(b"Exif\0\0") { 6 } else { 0 };
    let Some(header) = out.get(tiff_start..tiff_start + 8) else {
        return out;
    };
    let little_endian = match &header[0..4] {
        [b'I', b'I', 0x2A, 0x00] => true,
        [b'M', b'M', 0x00, 0x2A] => false,
        _ => return out,
    };
    let Some(ifd0_rel) = read_u32_endian(&out, tiff_start + 4, little_endian) else {
        return out;
    };
    let Some(ifd0_pos) = tiff_start.checked_add(ifd0_rel as usize) else {
        return out;
    };
    let Some(entry_count) = read_u16_endian(&out, ifd0_pos, little_endian) else {
        return out;
    };
    for idx in 0..entry_count as usize {
        let Some(entry_pos) = ifd0_pos
            .checked_add(2)
            .and_then(|base| base.checked_add(idx * 12))
        else {
            break;
        };
        if entry_pos + 12 > out.len() {
            break;
        }
        let Some(tag) = read_u16_endian(&out, entry_pos, little_endian) else {
            break;
        };
        if tag != 0x0112 {
            continue;
        }
        let Some(field_type) = read_u16_endian(&out, entry_pos + 2, little_endian) else {
            break;
        };
        let Some(count) = read_u32_endian(&out, entry_pos + 4, little_endian) else {
            break;
        };
        if count == 1 && field_type == 3 {
            let val = if little_endian {
                1u16.to_le_bytes()
            } else {
                1u16.to_be_bytes()
            };
            out[entry_pos + 8..entry_pos + 10].copy_from_slice(&val);
            out[entry_pos + 10..entry_pos + 12].fill(0);
        } else if count == 1 && field_type == 4 {
            let val = if little_endian {
                1u32.to_le_bytes()
            } else {
                1u32.to_be_bytes()
            };
            out[entry_pos + 8..entry_pos + 12].copy_from_slice(&val);
        }
        break;
    }
    out
}

fn parse_iso_box(data: &[u8], offset: usize) -> Option<(usize, usize, [u8; 4], usize)> {
    if offset + 8 > data.len() {
        return None;
    }
    let size32 = u32::from_be_bytes(data[offset..offset + 4].try_into().ok()?) as usize;
    let box_type: [u8; 4] = data[offset + 4..offset + 8].try_into().ok()?;
    let (payload_start, box_end) = if size32 == 0 {
        (offset + 8, data.len())
    } else if size32 == 1 {
        if offset + 16 > data.len() {
            return None;
        }
        let size64 = u64::from_be_bytes(data[offset + 8..offset + 16].try_into().ok()?) as usize;
        if size64 < 16 {
            return None;
        }
        (offset + 16, offset.checked_add(size64)?)
    } else {
        if size32 < 8 {
            return None;
        }
        (offset + 8, offset.checked_add(size32)?)
    };
    if box_end > data.len() {
        return None;
    }
    Some((offset, payload_start, box_type, box_end))
}

fn build_iso_box(box_type: [u8; 4], payload: &[u8]) -> Option<Vec<u8>> {
    let total = u32::try_from(8usize.checked_add(payload.len())?).ok()?;
    let mut out = Vec::with_capacity(total as usize);
    out.extend_from_slice(&total.to_be_bytes());
    out.extend_from_slice(&box_type);
    out.extend_from_slice(payload);
    Some(out)
}

fn shift_iloc_offsets(iloc_payload: &[u8], meta_end: u64, delta: u64) -> Option<Vec<u8>> {
    if iloc_payload.len() < 8 {
        return None;
    }
    let mut out = iloc_payload.to_vec();
    let version = out[0];
    let offset_size = ((out[4] >> 4) & 0x0F) as usize;
    let length_size = (out[4] & 0x0F) as usize;
    let base_offset_size = ((out[5] >> 4) & 0x0F) as usize;
    let index_size = if version == 1 || version == 2 {
        (out[5] & 0x0F) as usize
    } else {
        0
    };
    let mut pos = 6usize;
    let item_count = if version < 2 {
        let v = u16::from_be_bytes(out.get(pos..pos + 2)?.try_into().ok()?) as usize;
        pos += 2;
        v
    } else {
        let v = u32::from_be_bytes(out.get(pos..pos + 4)?.try_into().ok()?) as usize;
        pos += 4;
        v
    };

    let patch_uint = |buf: &mut [u8], at: usize, size: usize, min_off: u64, add: u64| -> Option<()> {
        match size {
            0 => Some(()),
            4 => {
                let cur = u32::from_be_bytes(buf.get(at..at + 4)?.try_into().ok()?) as u64;
                if cur >= min_off {
                    let next = u32::try_from(cur.checked_add(add)?).ok()?;
                    buf[at..at + 4].copy_from_slice(&next.to_be_bytes());
                }
                Some(())
            }
            8 => {
                let cur = u64::from_be_bytes(buf.get(at..at + 8)?.try_into().ok()?);
                if cur >= min_off {
                    let next = cur.checked_add(add)?;
                    buf[at..at + 8].copy_from_slice(&next.to_be_bytes());
                }
                Some(())
            }
            _ => None,
        }
    };

    for _ in 0..item_count {
        // item_id
        pos = pos.checked_add(if version < 2 { 2 } else { 4 })?;
        let construction_method = if version == 1 || version == 2 {
            let cm = u16::from_be_bytes(out.get(pos..pos + 2)?.try_into().ok()?) & 0x000F;
            pos += 2;
            cm
        } else {
            0
        };
        // data_reference_index
        pos = pos.checked_add(2)?;
        if pos.checked_add(base_offset_size)? > out.len() {
            return None;
        }
        if construction_method == 0 && base_offset_size > 0 {
            patch_uint(&mut out, pos, base_offset_size, meta_end, delta)?;
        }
        pos += base_offset_size;

        let extent_count = u16::from_be_bytes(out.get(pos..pos + 2)?.try_into().ok()?) as usize;
        pos += 2;
        for _ in 0..extent_count {
            pos = pos.checked_add(index_size)?;
            if pos.checked_add(offset_size)?.checked_add(length_size)? > out.len() {
                return None;
            }
            if construction_method == 0 && base_offset_size == 0 && offset_size > 0 {
                patch_uint(&mut out, pos, offset_size, meta_end, delta)?;
            }
            pos += offset_size + length_size;
        }
    }
    Some(out)
}

/// Injects an unrestricted ICC profile (`colr` box with type `prof`) into an AVIF
/// container's `meta/iprp/ipco` and associates it with the primary image item in `ipma`,
/// updating `iloc` offsets accordingly.
fn inject_avif_icc(avif: &[u8], icc: &[u8]) -> Option<Vec<u8>> {
    if icc.is_empty() {
        return None;
    }

    let mut pos = 0usize;
    let mut meta_box = None;
    while pos < avif.len() {
        let (start, payload_start, typ, end) = parse_iso_box(avif, pos)?;
        if typ == *b"meta" {
            meta_box = Some((start, payload_start, end));
            break;
        }
        pos = end;
    }
    let (meta_start, meta_payload_start, meta_end) = meta_box?;
    let meta_children_start = meta_payload_start.checked_add(4)?;
    if meta_children_start > meta_end {
        return None;
    }
    let meta_full_header = &avif[meta_payload_start..meta_children_start];

    let mut primary_item_id = 1u32;
    let mut meta_children: Vec<(usize, usize, [u8; 4], usize)> = Vec::new();
    let mut child_pos = meta_children_start;
    while child_pos < meta_end {
        let child = parse_iso_box(avif, child_pos)?;
        if child.2 == *b"pitm" {
            let pitm_payload = &avif[child.1..child.3];
            if pitm_payload.len() >= 6 {
                primary_item_id = if pitm_payload[0] == 0 {
                    u16::from_be_bytes(pitm_payload[4..6].try_into().ok()?) as u32
                } else if pitm_payload.len() >= 8 {
                    u32::from_be_bytes(pitm_payload[4..8].try_into().ok()?)
                } else {
                    1
                };
            }
        }
        child_pos = child.3;
        meta_children.push(child);
    }

    let iprp_child = meta_children.iter().find(|c| c.2 == *b"iprp").copied()?;
    let iloc_child = meta_children.iter().find(|c| c.2 == *b"iloc").copied()?;

    // Parse iprp children (ipco, ipma)
    let mut iprp_children: Vec<(usize, usize, [u8; 4], usize)> = Vec::new();
    let mut iprp_pos = iprp_child.1;
    while iprp_pos < iprp_child.3 {
        let sub = parse_iso_box(avif, iprp_pos)?;
        iprp_pos = sub.3;
        iprp_children.push(sub);
    }

    let ipco_sub = iprp_children.iter().find(|c| c.2 == *b"ipco").copied()?;
    let ipma_sub = iprp_children.iter().find(|c| c.2 == *b"ipma").copied()?;

    // Count existing properties in ipco
    let mut prop_count = 0usize;
    let mut ipco_pos = ipco_sub.1;
    while ipco_pos < ipco_sub.3 {
        let prop = parse_iso_box(avif, ipco_pos)?;
        prop_count += 1;
        ipco_pos = prop.3;
    }
    let new_prop_index = prop_count.checked_add(1)?;

    // Build colr('prof') box and updated ipco
    let mut colr_payload = Vec::with_capacity(4 + icc.len());
    colr_payload.extend_from_slice(b"prof");
    colr_payload.extend_from_slice(icc);
    let colr_box = build_iso_box(*b"colr", &colr_payload)?;

    let mut new_ipco_payload =
        Vec::with_capacity((ipco_sub.3 - ipco_sub.1) + colr_box.len());
    new_ipco_payload.extend_from_slice(&avif[ipco_sub.1..ipco_sub.3]);
    new_ipco_payload.extend_from_slice(&colr_box);
    let new_ipco = build_iso_box(*b"ipco", &new_ipco_payload)?;

    // Patch ipma to associate primary_item_id with new_prop_index (non-essential)
    let ipma_payload = &avif[ipma_sub.1..ipma_sub.3];
    if ipma_payload.len() < 8 {
        return None;
    }
    let ipma_version = ipma_payload[0];
    let ipma_flags = ((ipma_payload[1] as u32) << 16)
        | ((ipma_payload[2] as u32) << 8)
        | (ipma_payload[3] as u32);
    let large_prop = (ipma_flags & 1) != 0;
    if (!large_prop && new_prop_index > 127) || (large_prop && new_prop_index > 32767) {
        return None;
    }
    let entry_count = u32::from_be_bytes(ipma_payload[4..8].try_into().ok()?) as usize;
    let mut new_ipma_payload = Vec::with_capacity(ipma_payload.len() + 2);
    new_ipma_payload.extend_from_slice(&ipma_payload[0..8]);
    let mut p = 8usize;
    let mut patched_primary = false;
    for _ in 0..entry_count {
        let item_id = if ipma_version < 1 {
            let id = u16::from_be_bytes(ipma_payload.get(p..p + 2)?.try_into().ok()?) as u32;
            new_ipma_payload.extend_from_slice(&ipma_payload[p..p + 2]);
            p += 2;
            id
        } else {
            let id = u32::from_be_bytes(ipma_payload.get(p..p + 4)?.try_into().ok()?);
            new_ipma_payload.extend_from_slice(&ipma_payload[p..p + 4]);
            p += 4;
            id
        };
        let assoc_count = *ipma_payload.get(p)?;
        p += 1;
        let assoc_bytes = (assoc_count as usize) * if large_prop { 2 } else { 1 };
        let assoc_slice = ipma_payload.get(p..p + assoc_bytes)?;
        p += assoc_bytes;
        if item_id == primary_item_id {
            let next_count = assoc_count.checked_add(1)?;
            new_ipma_payload.push(next_count);
            new_ipma_payload.extend_from_slice(assoc_slice);
            if large_prop {
                new_ipma_payload.extend_from_slice(&(new_prop_index as u16).to_be_bytes());
            } else {
                new_ipma_payload.push(new_prop_index as u8);
            }
            patched_primary = true;
        } else {
            new_ipma_payload.push(assoc_count);
            new_ipma_payload.extend_from_slice(assoc_slice);
        }
    }
    if !patched_primary {
        return None;
    }
    new_ipma_payload.extend_from_slice(&ipma_payload[p..]);
    let new_ipma = build_iso_box(*b"ipma", &new_ipma_payload)?;

    // Rebuild iprp
    let mut new_iprp_payload = Vec::new();
    for sub in &iprp_children {
        if sub.2 == *b"ipco" {
            new_iprp_payload.extend_from_slice(&new_ipco);
        } else if sub.2 == *b"ipma" {
            new_iprp_payload.extend_from_slice(&new_ipma);
        } else {
            new_iprp_payload.extend_from_slice(&avif[sub.0..sub.3]);
        }
    }
    let new_iprp = build_iso_box(*b"iprp", &new_iprp_payload)?;

    let old_iprp_len = iprp_child.3 - iprp_child.0;
    let delta = new_iprp.len().checked_sub(old_iprp_len)?;

    // Patch iloc offsets by +delta
    let new_iloc_payload =
        shift_iloc_offsets(&avif[iloc_child.1..iloc_child.3], meta_end as u64, delta as u64)?;
    let new_iloc = build_iso_box(*b"iloc", &new_iloc_payload)?;
    if new_iloc.len() != iloc_child.3 - iloc_child.0 {
        return None;
    }

    // Rebuild meta
    let mut new_meta_payload = Vec::with_capacity((meta_end - meta_payload_start) + delta);
    new_meta_payload.extend_from_slice(meta_full_header);
    for child in &meta_children {
        if child.2 == *b"iprp" {
            new_meta_payload.extend_from_slice(&new_iprp);
        } else if child.2 == *b"iloc" {
            new_meta_payload.extend_from_slice(&new_iloc);
        } else {
            new_meta_payload.extend_from_slice(&avif[child.0..child.3]);
        }
    }
    let new_meta = build_iso_box(*b"meta", &new_meta_payload)?;
    if new_meta.len() != (meta_end - meta_start) + delta {
        return None;
    }

    let mut out = Vec::with_capacity(avif.len() + delta);
    out.extend_from_slice(&avif[..meta_start]);
    out.extend_from_slice(&new_meta);
    out.extend_from_slice(&avif[meta_end..]);
    Some(out)
}

fn attach_metadata(encoded: Vec<u8>, target_format: &str, mode: &str, meta: &ExtractedMetadata) -> Vec<u8> {
    if mode == "strip" {
        return encoded;
    }
    let icc = meta.icc.clone();
    let exif = if mode == "all" { meta.exif.clone() } else { None };
    if icc.is_none() && exif.is_none() {
        return encoded;
    }
    if target_format == "avif" {
        if let Some(ref icc_bytes) = icc {
            if let Some(patched) = inject_avif_icc(&encoded, icc_bytes) {
                return patched;
            }
        }
        return encoded;
    }
    let raw = Bytes::from(encoded);
    let mut out = Vec::new();
    match target_format {
        "jpeg" => {
            if let Ok(mut container) = Jpeg::from_bytes(raw.clone()) {
                if icc.is_some() {
                    container.set_icc_profile(icc);
                }
                if exif.is_some() {
                    container.set_exif(exif);
                }
                if container.encoder().write_to(&mut out).is_ok() {
                    return out;
                }
            }
        }
        "png" => {
            if let Ok(mut container) = Png::from_bytes(raw.clone()) {
                if icc.is_some() {
                    container.set_icc_profile(icc);
                }
                if exif.is_some() {
                    container.set_exif(exif);
                }
                if container.encoder().write_to(&mut out).is_ok() {
                    return out;
                }
            }
        }
        "webp" => {
            if let Ok(mut container) = WebP::from_bytes(raw.clone()) {
                if icc.is_some() {
                    container.set_icc_profile(icc);
                }
                if exif.is_some() {
                    container.set_exif(exif);
                }
                if container.encoder().write_to(&mut out).is_ok() {
                    return out;
                }
            }
        }
        _ => {}
    }
    raw.into()
}

pub(super) fn checked_target_dimensions(
    options: &ImageOptions,
    source_size: u64,
    (width, height): (u32, u32),
) -> Result<(u32, u32), String> {
    let target = if options.split_enabled {
        (width, height)
    } else {
        resolve_target_dimensions(options, width, height)
    };
    let output =
        raster::pixels(target).map_err(|e| format!("输出图片{e}，请减小尺寸或缩放比例"))?;
    let input = u64::from(width) * u64::from(height);
    raster::check_memory(raster::image_bytes(source_size, input, output))
        .map_err(|e| format!("处理图片时{e}，请减小输出尺寸或缩放比例"))?;
    Ok(target)
}

fn resolve_target_dimensions(options: &ImageOptions, width: u32, height: u32) -> (u32, u32) {
    match options.resize_mode.as_str() {
        "longEdge" => {
            let scale = (options.width as f64 / width.max(height) as f64).min(1.0);
            (
                (width as f64 * scale).round().max(1.0) as u32,
                (height as f64 * scale).round().max(1.0) as u32,
            )
        }
        "width" => {
            let dst_w = if options.allow_enlargement {
                options.width
            } else {
                width.min(options.width)
            }
            .max(1);
            let dst_h = ((height as f64 * dst_w as f64) / width as f64)
                .round()
                .max(1.0) as u32;
            (dst_w, dst_h)
        }
        "height" => {
            let dst_h = if options.allow_enlargement {
                options.height
            } else {
                height.min(options.height)
            }
            .max(1);
            let dst_w = ((width as f64 * dst_h as f64) / height as f64)
                .round()
                .max(1.0) as u32;
            (dst_w, dst_h)
        }
        "percentage" => {
            let pct = if options.allow_enlargement {
                options.percentage
            } else {
                options.percentage.min(100)
            };
            let dst_w = ((width as f64 * pct as f64) / 100.0).round().max(1.0) as u32;
            let dst_h = ((height as f64 * pct as f64) / 100.0).round().max(1.0) as u32;
            (dst_w, dst_h)
        }
        _ => (width, height),
    }
}

fn resize_image(img: DynamicImage, dst_w: u32, dst_h: u32) -> Result<DynamicImage, MediaError> {
    let (src_w, src_h) = img.dimensions();
    if src_w == dst_w && src_h == dst_h {
        return Ok(img);
    }
    // Keep RGB8 as-is. All other inputs use the same RGBA8 path as the encoder.
    let img = match img {
        DynamicImage::ImageRgb8(_) | DynamicImage::ImageRgba8(_) => img,
        other => DynamicImage::ImageRgba8(other.into_rgba8()),
    };
    let pixel_type = img
        .pixel_type()
        .ok_or_else(|| MediaError::process("不支持的图片像素格式"))?;
    let mut dst = FirImage::new(dst_w, dst_h, pixel_type);
    let mut resizer = Resizer::new();
    resizer
        .resize(&img, &mut dst, None)
        .map_err(|e| MediaError::process(format!("缩放图片失败：{e}")))?;
    let buf = dst.into_vec();
    match img {
        DynamicImage::ImageRgb8(_) => image::RgbImage::from_raw(dst_w, dst_h, buf)
            .map(DynamicImage::ImageRgb8)
            .ok_or_else(|| MediaError::process("重建 RGB 图片失败")),
        _ => image::RgbaImage::from_raw(dst_w, dst_h, buf)
            .map(DynamicImage::ImageRgba8)
            .ok_or_else(|| MediaError::process("重建 RGBA 图片失败")),
    }
}

fn flatten_on_white(img: &DynamicImage) -> RgbImage {
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let mut out = RgbImage::new(w, h);
    for (x, y, px) in rgba.enumerate_pixels() {
        let a = px[3] as u32;
        let inv = 255 - a;
        let r = ((px[0] as u32 * a + 255 * inv) / 255) as u8;
        let g = ((px[1] as u32 * a + 255 * inv) / 255) as u8;
        let b = ((px[2] as u32 * a + 255 * inv) / 255) as u8;
        out.put_pixel(x, y, image::Rgb([r, g, b]));
    }
    out
}

pub fn encode_image_buffer(
    img: &DynamicImage,
    target_format: &str,
    quality: u32,
    threads: Option<usize>,
) -> Result<Vec<u8>, MediaError> {
    encode_image_buffer_with_exif(img, target_format, quality, threads, None)
}

fn encode_image_buffer_with_exif(
    img: &DynamicImage,
    target_format: &str,
    quality: u32,
    threads: Option<usize>,
    avif_exif: Option<&[u8]>,
) -> Result<Vec<u8>, MediaError> {
    let q = quality.clamp(1, 100);
    match target_format {
        "jpeg" => {
            let rgb = if img.color().has_alpha() {
                flatten_on_white(img)
            } else {
                img.to_rgb8()
            };
            let mut buf = Vec::new();
            let mut enc = JpegEncoder::new_with_quality(&mut buf, q as u8);
            enc.encode_image(&rgb)
                .map_err(|e| MediaError::process(format!("JPEG 编码失败：{e}")))?;
            Ok(buf)
        }
        "png" => encode_png_with_quality(img, q),
        "webp" => {
            let opts = if q == 100 {
                oxideav_webp::EncodeOptions::default()
            } else {
                oxideav_webp::EncodeOptions::default().with_quality(q as f32)
            };
            if img.color().has_alpha() {
                let rgba = img.to_rgba8();
                oxideav_webp::encode_rgba8(rgba.width(), rgba.height(), rgba.as_raw(), &opts)
                    .map_err(|e| MediaError::process(format!("WebP 编码失败：{e}")))
            } else {
                let rgb = img.to_rgb8();
                oxideav_webp::encode_rgb8(rgb.width(), rgb.height(), rgb.as_raw(), &opts)
                    .map_err(|e| MediaError::process(format!("WebP 编码失败：{e}")))
            }
        }
        "avif" => {
            let rgba = img.to_rgba8();
            let pixels = rgba.as_raw().as_rgba();
            let img_ref = ravif::Img::new(pixels, rgba.width() as usize, rgba.height() as usize);
            let mut encoder = ravif::Encoder::new()
                .with_quality(q as f32)
                .with_speed(6)
                .with_num_threads(threads);
            if let Some(exif_bytes) = avif_exif {
                encoder = encoder.with_exif(exif_bytes);
            }
            let encoded = encoder
                .encode_rgba(img_ref)
                .map_err(|e| MediaError::process(format!("AVIF 编码失败：{e}")))?;
            Ok(encoded.avif_file)
        }
        other => Err(MediaError::process(format!("不支持的图片输出格式：{other}"))),
    }
}

fn encode_quantized_rgb_png(rgb: &RgbImage, max_colors: u16) -> Result<Option<Vec<u8>>, MediaError> {
    let Ok(k) = quantette::PaletteSize::try_from(max_colors) else {
        return Ok(None);
    };
    let Ok(img_ref) = quantette::ImageRef::try_from(rgb) else {
        return Ok(None);
    };
    let indexed = quantette::Pipeline::new()
        .palette_size(k)
        .input_image(img_ref)
        .output_srgb8_indexed_image();
    let mut buf = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut buf, rgb.width(), rgb.height());
        encoder.set_color(png::ColorType::Indexed);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::High);
        encoder.set_filter(png::Filter::NoFilter);
        let palette: Vec<u8> = indexed
            .palette()
            .iter()
            .flat_map(|c| [c.red, c.green, c.blue])
            .collect();
        encoder.set_palette(palette);
        let mut writer = encoder
            .write_header()
            .map_err(|e| MediaError::process(format!("PNG 编码失败：{e}")))?;
        writer
            .write_image_data(indexed.indices())
            .map_err(|e| MediaError::process(format!("PNG 编码失败：{e}")))?;
    }
    Ok(Some(buf))
}

fn quantize_color_group(
    hist: &exoquant::Histogram,
    unique: &[exoquant::Color],
    budget: usize,
    colorspace: &exoquant::SimpleColorSpace,
    force_alpha: Option<u8>,
) -> Vec<exoquant::Color> {
    if unique.is_empty() || budget == 0 {
        return Vec::new();
    }
    let mut colors = if unique.len() <= budget {
        unique.to_vec()
    } else {
        let initial = exoquant::Quantizer::create_palette(hist, colorspace, budget);
        exoquant::optimizer::Optimizer::optimize_palette(
            &exoquant::optimizer::KMeans,
            colorspace,
            &initial,
            hist,
            4,
        )
    };
    if let Some(alpha) = force_alpha {
        for c in &mut colors {
            c.a = alpha;
        }
    }
    colors
}

fn encode_quantized_rgba_png(
    rgba: &image::RgbaImage,
    max_colors: usize,
) -> Result<Vec<u8>, MediaError> {
    let (width, height) = rgba.dimensions();
    let mut has_fully_transparent = false;
    let mut semi_count = 0usize;
    let mut opaque_count = 0usize;
    let pixels: Vec<exoquant::Color> = rgba
        .pixels()
        .map(|p| {
            if p[3] == 0 {
                has_fully_transparent = true;
                exoquant::Color::new(0, 0, 0, 0)
            } else {
                if p[3] == 255 {
                    opaque_count += 1;
                } else {
                    semi_count += 1;
                }
                exoquant::Color::new(p[0], p[1], p[2], p[3])
            }
        })
        .collect();

    let colorspace = exoquant::SimpleColorSpace::default();
    let semi_hist: exoquant::Histogram = pixels
        .iter()
        .copied()
        .filter(|c| c.a > 0 && c.a < 255)
        .collect();
    let opaque_hist: exoquant::Histogram = pixels
        .iter()
        .copied()
        .filter(|c| c.a == 255)
        .collect();
    let unique_semi: Vec<exoquant::Color> = semi_hist.iter().map(|(c, _)| *c).collect();
    let unique_opaque: Vec<exoquant::Color> = opaque_hist.iter().map(|(c, _)| *c).collect();

    let total_budget = max_colors.clamp(2, 256);
    let visible_budget = if has_fully_transparent {
        total_budget.saturating_sub(1).max(1)
    } else {
        total_budget
    };

    let (semi_budget, opaque_budget) = match (unique_semi.is_empty(), unique_opaque.is_empty()) {
        (true, true) => (0, 0),
        (false, true) => (visible_budget, 0),
        (true, false) => (0, visible_budget),
        (false, false) => {
            if visible_budget == 1 {
                if opaque_count >= semi_count { (0, 1) } else { (1, 0) }
            } else {
                let total_vis = (semi_count + opaque_count).max(1);
                let mut sb = ((visible_budget as f64) * (semi_count as f64) / (total_vis as f64))
                    .round() as usize;
                sb = sb.clamp(1, visible_budget - 1);
                let mut ob = visible_budget - sb;
                if unique_semi.len() < sb {
                    let spare = sb - unique_semi.len();
                    sb = unique_semi.len();
                    ob += spare;
                } else if unique_opaque.len() < ob {
                    let spare = ob - unique_opaque.len();
                    ob = unique_opaque.len();
                    sb += spare;
                }
                (sb, ob)
            }
        }
    };

    let semi_palette = quantize_color_group(&semi_hist, &unique_semi, semi_budget, &colorspace, None);
    let opaque_palette =
        quantize_color_group(&opaque_hist, &unique_opaque, opaque_budget, &colorspace, Some(255));

    let mut palette: Vec<exoquant::Color> =
        Vec::with_capacity(semi_palette.len() + opaque_palette.len() + 1);
    let visible_offset = if has_fully_transparent {
        palette.push(exoquant::Color::new(0, 0, 0, 0));
        1usize
    } else {
        0usize
    };
    let visible_palette: Vec<exoquant::Color> = semi_palette
        .iter()
        .chain(opaque_palette.iter())
        .copied()
        .collect();
    palette.extend(visible_palette.iter().copied());

    let raw_indices: Vec<u8> = if visible_palette.is_empty() {
        vec![0u8; pixels.len()]
    } else {
        let ditherer = exoquant::ditherer::FloydSteinberg::new();
        let remapper = exoquant::Remapper::new(&visible_palette, &colorspace, &ditherer);
        let mapped = remapper.remap(&pixels, width as usize);
        if has_fully_transparent {
            pixels
                .iter()
                .zip(mapped.into_iter())
                .map(|(px, idx)| {
                    if px.a == 0 {
                        0u8
                    } else {
                        (idx as usize + visible_offset).min(255) as u8
                    }
                })
                .collect()
        } else {
            mapped
        }
    };

    // Sort palette so transparent entries (a < 255) come first for a compact tRNS chunk.
    let mut order: Vec<usize> = (0..palette.len()).collect();
    order.sort_by_key(|&i| {
        let c = palette[i];
        (c.a, c.r, c.g, c.b)
    });
    let mut remap = vec![0u8; palette.len()];
    let mut sorted_palette = Vec::with_capacity(palette.len());
    for (new_idx, &old_idx) in order.iter().enumerate() {
        remap[old_idx] = new_idx as u8;
        sorted_palette.push(palette[old_idx]);
    }
    let indices: Vec<u8> = raw_indices
        .into_iter()
        .map(|i| remap[i as usize])
        .collect();

    let plte: Vec<u8> = sorted_palette
        .iter()
        .flat_map(|c| [c.r, c.g, c.b])
        .collect();
    let last_transparent = sorted_palette.iter().rposition(|c| c.a < 255);
    let trns: Vec<u8> = match last_transparent {
        Some(last) => sorted_palette[..=last].iter().map(|c| c.a).collect(),
        None => Vec::new(),
    };

    let mut buf = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut buf, width, height);
        encoder.set_color(png::ColorType::Indexed);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::High);
        encoder.set_filter(png::Filter::NoFilter);
        encoder.set_palette(plte);
        if !trns.is_empty() {
            encoder.set_trns(trns);
        }
        let mut writer = encoder
            .write_header()
            .map_err(|e| MediaError::process(format!("PNG 编码失败：{e}")))?;
        writer
            .write_image_data(&indices)
            .map_err(|e| MediaError::process(format!("PNG 编码失败：{e}")))?;
    }
    Ok(buf)
}

fn encode_png_with_quality(img: &DynamicImage, quality: u32) -> Result<Vec<u8>, MediaError> {
    let has_alpha = img.color().has_alpha();
    if quality < 100 {
        let max_colors = ((quality as f64 / 100.0) * 252.0 + 4.0)
            .round()
            .clamp(2.0, 256.0) as usize;
        if has_alpha {
            let rgba = img.to_rgba8();
            if rgba.pixels().any(|p| p[3] < 255) {
                return encode_quantized_rgba_png(&rgba, max_colors);
            }
            let rgb = img.to_rgb8();
            if let Some(encoded) = encode_quantized_rgb_png(&rgb, max_colors as u16)? {
                return Ok(encoded);
            }
        } else {
            let rgb = img.to_rgb8();
            if let Some(encoded) = encode_quantized_rgb_png(&rgb, max_colors as u16)? {
                return Ok(encoded);
            }
        }
    }

    let mut buf = Vec::new();
    {
        let (w, h) = img.dimensions();
        let mut encoder = png::Encoder::new(&mut buf, w, h);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::High);
        if has_alpha {
            encoder.set_color(png::ColorType::Rgba);
            let mut writer = encoder
                .write_header()
                .map_err(|e| MediaError::process(format!("PNG 编码失败：{e}")))?;
            writer
                .write_image_data(img.to_rgba8().as_raw())
                .map_err(|e| MediaError::process(format!("PNG 编码失败：{e}")))?;
        } else {
            encoder.set_color(png::ColorType::Rgb);
            let mut writer = encoder
                .write_header()
                .map_err(|e| MediaError::process(format!("PNG 编码失败：{e}")))?;
            writer
                .write_image_data(img.to_rgb8().as_raw())
                .map_err(|e| MediaError::process(format!("PNG 编码失败：{e}")))?;
        }
    }
    Ok(buf)
}

pub(super) fn resolve_target_format(options: &ImageOptions, source_path: &str) -> String {
    if options.format != "original" {
        return options.format.clone();
    }
    match Path::new(source_path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .as_deref()
    {
        Some("png") => "png".into(),
        Some("webp") => "webp".into(),
        Some("avif") => "avif".into(),
        _ => "jpeg".into(),
    }
}

pub async fn process_image(
    task: &MediaTask,
    cancel: CancellationToken,
    on_progress: impl Fn(u32) + Send + Sync + 'static,
) -> Result<u64, MediaError> {
    if cancel.is_cancelled() {
        return Err(MediaError::Cancelled);
    }
    let task_clone = task.clone();
    let input = prepare_image(&task.source_path, &cancel).await?;
    tokio::task::spawn_blocking(move || {
        process_image_sync(&task_clone, &input.path, &cancel, &on_progress)
    })
    .await
    .map_err(|e| MediaError::process(format!("图片处理线程异常：{e}")))?
}

fn process_image_sync(
    task: &MediaTask,
    input_path: &str,
    cancel: &CancellationToken,
    on_progress: &(dyn Fn(u32) + Send + Sync),
) -> Result<u64, MediaError> {
    let options: ImageOptions = serde_json::from_value(task.options.clone())
        .map_err(|_| MediaError::process("图片任务参数无效"))?;
    let command = create_task_command(
        "rust-image",
        vec![
            task.source_path.clone(),
            "--format".into(),
            options.format.clone(),
            "--compression-mode".into(),
            options.compression_mode.clone(),
            "--quality".into(),
            options.quality.to_string(),
            "--output".into(),
            task.output_path.clone(),
        ],
    );

    let bytes = Bytes::from(raster::read_source(input_path, "图片")?);
    let (src_format, mut decoder) = image_decoder(&bytes)?;
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let (dst_w, dst_h) = checked_target_dimensions(
        &options,
        bytes.len() as u64,
        oriented_dimensions(decoder.dimensions(), orientation),
    )
    .map_err(MediaError::process)?;
    let mut meta = if options.metadata_mode == "strip" {
        ExtractedMetadata::default()
    } else {
        extract_metadata(bytes.clone(), src_format)
    };

    let mut img = DynamicImage::from_decoder(decoder).map_err(|e| MediaError::Process {
        message: "图片处理失败，请确认文件格式和参数有效".into(),
        exit_code: None,
        command: Some(command.clone()),
        stderr_tail: Some(e.to_string()),
        log_path: None,
    })?;
    img.apply_orientation(orientation);
    if orientation != image::metadata::Orientation::NoTransforms {
        if let Some(exif) = meta.exif.as_ref() {
            meta.exif = Some(Bytes::from(normalize_exif_orientation(exif)));
        }
    }
    on_progress(10);
    if cancel.is_cancelled() {
        return Err(MediaError::Cancelled);
    }

    let target_format = resolve_target_format(&options, &task.source_path);
    let avif_exif = if target_format == "avif" && options.metadata_mode == "all" {
        meta.exif.as_deref()
    } else {
        None
    };

    if options.split_enabled {
        if task.source_width.zip(task.source_height) != Some(img.dimensions()) {
            return Err(MediaError::process("图片尺寸已变化，请重新添加图片"));
        }
        let tiles =
            super::image_split::plan_tiles(&options, dst_w, dst_h).map_err(MediaError::process)?;
        let paths = task.output_paths.as_deref().unwrap_or_default();
        if paths.len() != tiles.len() {
            return Err(MediaError::process(
                "切片数量与输出路径不一致，请重新添加图片",
            ));
        }
        fs::create_dir(&task.output_path)
            .map_err(|e| MediaError::process(format!("无法创建切片文件夹：{e}")))?;
        let mut total = 0;
        for (index, (tile, path)) in tiles.iter().zip(paths).enumerate() {
            if cancel.is_cancelled() {
                return Err(MediaError::Cancelled);
            }
            let part = img.crop_imm(tile.x, tile.y, tile.width, tile.height);
            let bytes = attach_metadata(
                encode_image_buffer_with_exif(
                    &part,
                    &target_format,
                    100,
                    task.processing_threads,
                    avif_exif,
                )?,
                &target_format,
                &options.metadata_mode,
                &meta,
            );
            fs::write(path, &bytes).map_err(|e| {
                MediaError::process(format!("写入第 {} 张切片失败：{e}", index + 1))
            })?;
            total += bytes.len() as u64;
            on_progress(10 + (90 * (index + 1) / paths.len()) as u32);
        }
        return Ok(total);
    }

    let transformed = resize_image(img, dst_w, dst_h)?;
    let final_bytes = if options.compression_mode == "targetSize" {
        let target_bytes = (options.target_size_kb as usize) * 1024;
        let mut low = 1u32;
        let mut high = 100u32;
        let mut best: Option<(u32, Vec<u8>)> = None;
        let mut attempts = 0u32;
        while low <= high && attempts < 8 {
            if cancel.is_cancelled() {
                return Err(MediaError::Cancelled);
            }
            let q = if attempts == 0 { 100 } else { (low + high) / 2 };
            let encoded = attach_metadata(
                encode_image_buffer_with_exif(
                    &transformed,
                    &target_format,
                    q,
                    task.processing_threads,
                    avif_exif,
                )?,
                &target_format,
                &options.metadata_mode,
                &meta,
            );
            attempts += 1;
            if encoded.len() <= target_bytes {
                if best.as_ref().map(|(bq, _)| q > *bq).unwrap_or(true) {
                    best = Some((q, encoded));
                }
                low = q + 1;
            } else {
                high = q.saturating_sub(1);
            }
            on_progress(((attempts as f64 / 8.0) * 90.0).round().min(90.0) as u32);
        }
        best.map(|(_, data)| data).ok_or_else(|| MediaError::Process {
            message: format!(
                "无法压缩到 {} KB，请降低尺寸或改用 JPEG/WebP/AVIF",
                options.target_size_kb
            ),
            exit_code: None,
            command: Some(command.clone()),
            stderr_tail: None,
            log_path: None,
        })?
    } else {
        attach_metadata(
            encode_image_buffer_with_exif(
                &transformed,
                &target_format,
                options.quality,
                task.processing_threads,
                avif_exif,
            )?,
            &target_format,
            &options.metadata_mode,
            &meta,
        )
    };

    if cancel.is_cancelled() {
        return Err(MediaError::Cancelled);
    }
    let output_size = final_bytes.len() as u64;
    let original_format = if input_path == task.source_path {
        Some(src_format)
    } else {
        ImageFormat::from_path(&task.source_path).ok()
    };
    if output_size > task.source_size
        && ImageFormat::from_extension(&target_format) == original_format
    {
        return Err(MediaError::Skipped {
            message: "转换后文件更大，已跳过且未保存".into(),
            output_size: Some(output_size),
        });
    }
    fs::write(&task.output_path, &final_bytes).map_err(|e| MediaError::Process {
        message: "图片写入失败".into(),
        exit_code: None,
        command: Some(command),
        stderr_tail: Some(e.to_string()),
        log_path: None,
    })?;
    on_progress(100);
    Ok(output_size)
}
