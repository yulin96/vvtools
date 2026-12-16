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

fn check_not_animated(bytes: &[u8], format: ImageFormat) -> Result<(), MediaError> {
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
            if let Ok(png_container) = Png::from_bytes(Bytes::copy_from_slice(bytes)) {
                if png_container.chunk_by_type(*b"acTL").is_some() {
                    return Err(MediaError::process("当前不支持动画图片，请选择静态图片"));
                }
            }
        }
        _ => {}
    }
    Ok(())
}

pub fn read_static_image_info(path: &str) -> Result<StaticImageInfo, MediaError> {
    let bytes = fs::read(path).map_err(|e| MediaError::process(format!("无法读取图片：{e}")))?;
    let source_size = bytes.len() as u64;
    let reader = ImageReader::new(Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|e| MediaError::process(format!("无法识别图片格式：{e}")))?;
    let format = reader
        .format()
        .ok_or_else(|| MediaError::process("无法识别图片格式"))?;
    check_not_animated(&bytes, format)?;
    let mut decoder = reader
        .into_decoder()
        .map_err(|e| MediaError::process(format!("无法解码图片头：{e}")))?;
    let (raw_w, raw_h) = decoder.dimensions();
    let color = decoder.color_type();
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let swaps = matches!(
        orientation,
        image::metadata::Orientation::Rotate90
            | image::metadata::Orientation::Rotate270
            | image::metadata::Orientation::Rotate90FlipH
            | image::metadata::Orientation::Rotate270FlipH
    );
    let (width, height) = if swaps {
        (raw_h, raw_w)
    } else {
        (raw_w, raw_h)
    };
    if width == 0 || height == 0 {
        return Err(MediaError::process("无法读取图片尺寸"));
    }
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

pub fn inspect_image_metadata(path: &str) -> Result<ImageSourceMetadata, String> {
    read_static_image_info(path)
        .map(|info| info.metadata)
        .map_err(|e| e.to_string())
}

struct ExtractedMetadata {
    icc: Option<Bytes>,
    exif: Option<Bytes>,
}

fn extract_metadata(bytes: &[u8], format: ImageFormat) -> ExtractedMetadata {
    let raw = Bytes::copy_from_slice(bytes);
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

fn attach_metadata(encoded: Vec<u8>, target_format: &str, mode: &str, meta: &ExtractedMetadata) -> Vec<u8> {
    if mode == "strip" {
        return encoded;
    }
    let icc = meta.icc.clone();
    let exif = if mode == "all" { meta.exif.clone() } else { None };
    if icc.is_none() && exif.is_none() {
        return encoded;
    }
    let raw = Bytes::from(encoded.clone());
    let mut out = Vec::new();
    match target_format {
        "jpeg" => {
            if let Ok(mut container) = Jpeg::from_bytes(raw) {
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
            if let Ok(mut container) = Png::from_bytes(raw) {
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
            if let Ok(mut container) = WebP::from_bytes(raw) {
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
    encoded
}

fn resolve_target_dimensions(options: &ImageOptions, width: u32, height: u32) -> (u32, u32) {
    match options.resize_mode.as_str() {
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
        _ => {
            let rgba = img.to_rgba8();
            let src_fir = FirImage::from_vec_u8(src_w, src_h, rgba.into_raw(), fast_image_resize::PixelType::U8x4)
                .map_err(|e| MediaError::process(format!("缩放准备失败：{e}")))?;
            let mut dst_rgba = FirImage::new(dst_w, dst_h, fast_image_resize::PixelType::U8x4);
            resizer
                .resize(&src_fir, &mut dst_rgba, None)
                .map_err(|e| MediaError::process(format!("缩放图片失败：{e}")))?;
            image::RgbaImage::from_raw(dst_w, dst_h, dst_rgba.into_vec())
                .map(DynamicImage::ImageRgba8)
                .ok_or_else(|| MediaError::process("重建 RGBA 图片失败"))
        }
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
            let encoded = ravif::Encoder::new()
                .with_quality(q as f32)
                .with_speed(6)
                .with_num_threads(threads)
                .encode_rgba(img_ref)
                .map_err(|e| MediaError::process(format!("AVIF 编码失败：{e}")))?;
            Ok(encoded.avif_file)
        }
        other => Err(MediaError::process(format!("不支持的图片输出格式：{other}"))),
    }
}

fn encode_png_with_quality(img: &DynamicImage, quality: u32) -> Result<Vec<u8>, MediaError> {
    if quality < 100 && !img.color().has_alpha() {
        let rgb = img.to_rgb8();
        let max_colors = ((quality as f64 / 100.0) * 240.0 + 16.0)
            .round()
            .clamp(16.0, 256.0) as u16;
        if let Ok(k) = quantette::PaletteSize::try_from(max_colors) {
            if let Ok(img_ref) = quantette::ImageRef::try_from(&rgb) {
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
                return Ok(buf);
            }
        }
    }

    let mut buf = Vec::new();
    {
        let (w, h) = img.dimensions();
        let mut encoder = png::Encoder::new(&mut buf, w, h);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::High);
        if img.color().has_alpha() {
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

fn resolve_target_format(options: &ImageOptions, source_path: &str) -> String {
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
    tokio::task::spawn_blocking(move || process_image_sync(&task_clone, &cancel, &on_progress))
        .await
        .map_err(|e| MediaError::process(format!("图片处理线程异常：{e}")))?
}

fn process_image_sync(
    task: &MediaTask,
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

    let bytes = fs::read(&task.source_path).map_err(|e| MediaError::Process {
        message: "图片处理失败，请确认文件格式和参数有效".into(),
        exit_code: None,
        command: Some(command.clone()),
        stderr_tail: Some(e.to_string()),
        log_path: None,
    })?;
    let reader = ImageReader::new(Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|e| MediaError::Process {
            message: "图片处理失败，请确认文件格式和参数有效".into(),
            exit_code: None,
            command: Some(command.clone()),
            stderr_tail: Some(e.to_string()),
            log_path: None,
        })?;
    let src_format = reader
        .format()
        .ok_or_else(|| MediaError::process("无法识别图片格式"))?;
    check_not_animated(&bytes, src_format)?;
    let meta = extract_metadata(&bytes, src_format);

    let mut decoder = reader.into_decoder().map_err(|e| MediaError::Process {
        message: "图片处理失败，请确认文件格式和参数有效".into(),
        exit_code: None,
        command: Some(command.clone()),
        stderr_tail: Some(e.to_string()),
        log_path: None,
    })?;
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder).map_err(|e| MediaError::Process {
        message: "图片处理失败，请确认文件格式和参数有效".into(),
        exit_code: None,
        command: Some(command.clone()),
        stderr_tail: Some(e.to_string()),
        log_path: None,
    })?;
    img.apply_orientation(orientation);
    on_progress(10);
    if cancel.is_cancelled() {
        return Err(MediaError::Cancelled);
    }

    let (w, h) = img.dimensions();
    let (dst_w, dst_h) = resolve_target_dimensions(&options, w, h);
    let transformed = resize_image(img, dst_w, dst_h)?;
    let target_format = resolve_target_format(&options, &task.source_path);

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
                encode_image_buffer(&transformed, &target_format, q, task.processing_threads)?,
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
            encode_image_buffer(
                &transformed,
                &target_format,
                options.quality,
                task.processing_threads,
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
    if output_size > task.source_size {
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
