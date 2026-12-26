use std::fs;
use std::process::Stdio;
use std::sync::Arc;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::{PixmapSettings, RenderCache, RenderSettings};
use image::{DynamicImage, RgbaImage};
use pdf_writer::{Filter, Finish, Name, Pdf as PdfWriter, Rect, Ref};
use tokio::io::AsyncReadExt;
use tokio_util::sync::CancellationToken;

use crate::media::errors::{MediaError, create_task_command};
use crate::media::image::encode_image_buffer;
use crate::media::raster;
use crate::media::runtime::{MediaRuntime, hidden_async_command};
use crate::types::{MediaTask, PdfOptions};

#[derive(Debug, Clone)]
pub struct PdfProbe {
    pub page_count: u32,
    pub width: f32,
    pub height: f32,
    pub max_raster_pixels: Option<u64>,
}

pub fn build_qpdf_args(source_path: &str, output_path: &str) -> Vec<String> {
    vec![
        "--stream-data=compress".into(),
        "--recompress-flate".into(),
        "--object-streams=generate".into(),
        "--compression-level=9".into(),
        source_path.into(),
        output_path.into(),
    ]
}

pub fn is_qpdf_success_exit_code(code: Option<i32>) -> bool {
    matches!(code, Some(0) | Some(3))
}

pub async fn probe_pdf(
    source_path: &str,
    cancel: CancellationToken,
) -> Result<PdfProbe, MediaError> {
    probe_pdf_for_task(source_path, cancel, None, None).await
}

pub(super) async fn probe_pdf_for_task(
    source_path: &str,
    cancel: CancellationToken,
    options: Option<&PdfOptions>,
    page_numbers: Option<&[u32]>,
) -> Result<PdfProbe, MediaError> {
    if cancel.is_cancelled() {
        return Err(MediaError::Cancelled);
    }
    let path = source_path.to_string();
    let options = options.cloned();
    let selected = page_numbers.map(<[u32]>::to_vec);
    tokio::task::spawn_blocking(move || {
        let pdf = open_pdf(&path)?;
        inspect_pages(&pdf, options.as_ref(), selected.as_deref(), &cancel)
    })
    .await
    .map_err(|e| MediaError::process(format!("PDF 检查线程异常：{e}")))?
}

fn open_pdf(path: &str) -> Result<Pdf, MediaError> {
    let bytes = raster::read_source(path, "PDF")?;
    Pdf::new(Arc::new(bytes))
        .map_err(|_| MediaError::process("无法解析 PDF，请确认文件未损坏或未加密"))
}

// Check the actual selected pages before rendering any of them. Lossy compression
// always rasterizes the entire document. qpdf never creates a page bitmap.
fn inspect_pages(
    pdf: &Pdf,
    options: Option<&PdfOptions>,
    selected: Option<&[u32]>,
    cancel: &CancellationToken,
) -> Result<PdfProbe, MediaError> {
    let pages = pdf.pages();
    let page_count = pages.len() as u32;
    if page_count == 0 {
        return Err(MediaError::process("PDF 中没有可处理的页面"));
    }
    if let Some(opts) = options.filter(|o| matches!(o.operation.as_str(), "extract" | "delete")) {
        selected_pages(opts, page_count).map_err(MediaError::process)?;
    }
    let selected = selected.filter(|_| options.is_some_and(|o| o.operation == "toImage"));
    if selected.is_some_and(|numbers| {
        numbers.is_empty() || numbers.iter().any(|&n| n == 0 || n > page_count)
    }) {
        return Err(MediaError::process(format!(
            "PDF 页码无效，请选择第 1 至 {page_count} 页"
        )));
    }
    let first = selected.map_or(1, |numbers| numbers[0]);
    let (width, height) = pages[(first - 1) as usize].render_dimensions();
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return Err(MediaError::process("无法读取 PDF 页面尺寸"));
    }
    let mut probe = PdfProbe {
        page_count,
        width,
        height,
        max_raster_pixels: None,
    };
    let dpi = match options {
        Some(o) if o.operation == "toImage" => o.dpi,
        Some(o) if o.operation == "compress" && o.compression_mode == "lossy" => o.compression_dpi,
        _ => return Ok(probe),
    };
    let source_size = pdf.data().as_ref().len() as u64;
    let mut largest = 0;
    for index in 0..selected.map_or(pages.len(), <[u32]>::len) {
        if cancel.is_cancelled() {
            return Err(MediaError::Cancelled);
        }
        let number = selected.map_or(index as u32 + 1, |numbers| numbers[index]);
        let dimensions = pages[(number - 1) as usize].render_dimensions();
        let pixels = raster_size(dimensions, dpi as f32 / 72.0)
            .and_then(raster::pixels)
            .map_err(|e| MediaError::process(format!("PDF 第 {number} 页{e}，请降低 DPI")))?;
        raster::check_memory(raster::pdf_bytes(source_size, pixels, 0)).map_err(|e| {
            MediaError::process(format!("PDF 第 {number} 页{e}，请降低 DPI 或拆分文件"))
        })?;
        largest = largest.max(pixels);
    }
    probe.max_raster_pixels = Some(largest);
    Ok(probe)
}

// Hayro scales the original point dimensions and truncates each axis to u16.
pub(super) fn raster_size((w, h): (f32, f32), scale: f32) -> Result<(u32, u32), String> {
    let width = (w * scale) as u32;
    let height = (h * scale) as u32;
    if width == 0 || height == 0 || width > u16::MAX as u32 || height > u16::MAX as u32 {
        return Err(format!("渲染尺寸 {width} × {height} 超出支持范围"));
    }
    Ok((width, height))
}

fn pixmap_to_dynamic_image(pixmap: hayro::vello_cpu::Pixmap) -> Result<DynamicImage, MediaError> {
    let w = pixmap.width() as u32;
    let h = pixmap.height() as u32;
    let data = pixmap.data();
    let mut raw = Vec::with_capacity(data.len() * 4);
    for px in data {
        if px.a == 0 {
            raw.extend_from_slice(&[0, 0, 0, 0]);
        } else if px.a == 255 {
            raw.extend_from_slice(&[px.r, px.g, px.b, 255]);
        } else {
            let a = px.a as u32;
            let r = (((px.r as u32) * 255 + a / 2) / a).min(255) as u8;
            let g = (((px.g as u32) * 255 + a / 2) / a).min(255) as u8;
            let b = (((px.b as u32) * 255 + a / 2) / a).min(255) as u8;
            raw.extend_from_slice(&[r, g, b, px.a]);
        }
    }
    RgbaImage::from_raw(w, h, raw)
        .map(DynamicImage::ImageRgba8)
        .ok_or_else(|| MediaError::process("转换 PDF 渲染位图失败"))
}

fn selected_pages(options: &PdfOptions, count: u32) -> Result<String, String> {
    let mut seen = std::collections::HashSet::new();
    let mut pages = Vec::new();
    let invalid = || format!("请填写 1 至 {count} 范围内的页码，例如 1,3-5");
    let parse = |v: &str| {
        v.trim()
            .parse::<u32>()
            .ok()
            .filter(|n| (1..=count).contains(n))
            .ok_or_else(invalid)
    };
    for part in options.page_range.split([',', '，']) {
        let (start, end) = part.split_once('-').unwrap_or((part, part));
        let (start, end) = (parse(start)?, parse(end)?);
        if start > end {
            return Err(invalid());
        }
        for n in start..=end {
            if !seen.insert(n) {
                return Err(format!("第 {n} 页重复，请检查页码范围"));
            }
            pages.push(n);
        }
    }
    if options.operation == "delete" {
        pages = (1..=count).filter(|n| !seen.contains(n)).collect();
        if pages.is_empty() {
            return Err("至少需要保留一页".into());
        }
    }
    // Compact consecutive numbers so long documents stay within command-line limits.
    let mut ranges = Vec::new();
    let mut iter = pages.into_iter().peekable();
    while let Some(start) = iter.next() {
        let mut end = start;
        while iter.peek() == Some(&(end + 1)) {
            end = iter.next().unwrap();
        }
        ranges.push(if start == end {
            start.to_string()
        } else {
            format!("{start}-{end}")
        });
    }
    Ok(ranges.join(","))
}

pub async fn process_pdf(
    task: &MediaTask,
    cancel: CancellationToken,
    on_progress: impl Fn(u32) + Send + Sync + 'static,
) -> Result<u64, MediaError> {
    if cancel.is_cancelled() {
        return Err(MediaError::Cancelled);
    }
    let options: PdfOptions = serde_json::from_value(task.options.clone())
        .map_err(|_| MediaError::process("PDF 任务参数无效"))?;

    let args = match options.operation.as_str() {
        "images" => return images_to_pdf(task, &options, cancel, on_progress).await,
        "merge" => {
            let mut args = vec!["--empty".into(), "--pages".into()];
            args.extend(task.combined_sources.iter().cloned());
            args.extend(["--".into(), task.output_path.clone()]);
            Some(args)
        }
        "split" => {
            fs::create_dir(&task.output_path).map_err(|e| MediaError::process(e.to_string()))?;
            let scratch = std::path::Path::new(&task.output_path).join(".parts");
            fs::create_dir(&scratch).map_err(|e| MediaError::process(e.to_string()))?;
            let pattern = scratch.join("part-%d.pdf");
            Some(vec![
                task.source_path.clone(),
                "--split-pages".into(),
                pattern.to_string_lossy().into_owned(),
            ])
        }
        "extract" | "delete" => {
            let probe = probe_pdf(&task.source_path, cancel.clone()).await?;
            let pages = selected_pages(&options, probe.page_count).map_err(MediaError::process)?;
            Some(vec![
                task.source_path.clone(),
                "--pages".into(),
                ".".into(),
                pages,
                "--".into(),
                task.output_path.clone(),
            ])
        }
        "compress" if options.compression_mode == "lossless" => {
            Some(build_qpdf_args(&task.source_path, &task.output_path))
        }
        _ => None,
    };
    if let Some(args) = args {
        return run_qpdf(task, args, cancel, on_progress).await;
    }

    let task_clone = task.clone();
    tokio::task::spawn_blocking(move || {
        process_pdf_hayro_sync(&task_clone, &options, &cancel, &on_progress)
    })
    .await
    .map_err(|e| MediaError::process(format!("PDF 处理线程异常：{e}")))?
}

async fn run_qpdf(
    task: &MediaTask,
    args: Vec<String>,
    cancel: CancellationToken,
    on_progress: impl Fn(u32) + Send + Sync + 'static,
) -> Result<u64, MediaError> {
    let exe = MediaRuntime::global()
        .qpdf_path()
        .map_err(MediaError::process)?;
    let command = create_task_command(exe.to_string_lossy(), args.clone());
    let mut child = hidden_async_command(&exe)
        .args(&args)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| MediaError::Process {
            message: "PDF 处理失败，请确认文件未损坏或未加密".into(),
            exit_code: None,
            command: Some(command.clone()),
            stderr_tail: Some(e.to_string()),
            log_path: None,
        })?;

    on_progress(15);
    let mut stderr_pipe = child.stderr.take().unwrap();
    let mut stderr_buf = Vec::new();
    let status = tokio::select! {
        _ = cancel.cancelled() => {
            let _ = child.kill().await;
            let _ = fs::remove_file(&task.output_path);
            return Err(MediaError::Cancelled);
        }
        res = async {
            let _ = stderr_pipe.read_to_end(&mut stderr_buf).await;
            child.wait().await
        } => res.map_err(|e| MediaError::Process {
            message: "PDF 处理失败，请确认文件未损坏或未加密".into(),
            exit_code: None,
            command: Some(command.clone()),
            stderr_tail: Some(e.to_string()),
            log_path: None,
        })?
    };

    if !is_qpdf_success_exit_code(status.code()) {
        let _ = fs::remove_file(&task.output_path);
        let stderr = String::from_utf8_lossy(&stderr_buf).trim().to_string();
        return Err(MediaError::Process {
            message: "PDF 处理失败，请确认文件未损坏或未加密".into(),
            exit_code: status.code(),
            command: Some(command),
            stderr_tail: Some(if stderr.is_empty() {
                format!("qpdf 退出码 {:?}", status.code())
            } else {
                stderr
            }),
            log_path: None,
        });
    }
    if let Some(paths) = &task.output_paths {
        let scratch = std::path::Path::new(&task.output_path).join(".parts");
        let mut parts = fs::read_dir(&scratch)
            .map_err(|e| MediaError::process(e.to_string()))?
            .map(|e| e.map(|item| item.path()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| MediaError::process(e.to_string()))?;
        parts.sort_by_key(|path| {
            path.file_stem()
                .and_then(|n| n.to_str())
                .and_then(|n| n.rsplit('-').next())
                .and_then(|n| n.parse::<usize>().ok())
        });
        if paths.is_empty() || parts.len() != paths.len() {
            return Err(MediaError::process("PDF 页数已变化，请重新提交"));
        }
        let mut total = 0;
        for (part, path) in parts.iter().zip(paths) {
            if cancel.is_cancelled() {
                return Err(MediaError::Cancelled);
            }
            let size = fs::metadata(part)
                .map_err(|e| MediaError::process(e.to_string()))?
                .len();
            if size == 0 {
                return Err(MediaError::process("拆分得到空白文件"));
            }
            total += size;
            fs::rename(part, path).map_err(|e| MediaError::process(e.to_string()))?;
        }
        fs::remove_dir(scratch).map_err(|e| MediaError::process(e.to_string()))?;
        on_progress(100);
        return Ok(total);
    }
    let size = fs::metadata(&task.output_path)
        .map(|m| m.len())
        .unwrap_or(0);
    if size == 0 {
        return Err(MediaError::Process {
            message: "qpdf 未生成有效的 PDF 输出".into(),
            exit_code: status.code(),
            command: Some(command),
            stderr_tail: None,
            log_path: None,
        });
    }
    on_progress(100);
    Ok(size)
}

fn write_image_page(
    writer: &mut PdfWriter,
    index: usize,
    (pt_w, pt_h): (f32, f32),
    (px_w, px_h): (i32, i32),
    jpeg: &[u8],
) -> Ref {
    let page_tree_id = Ref::new(2);
    let next_id = 3 + index as i32 * 3;
    let page_id = Ref::new(next_id);
    let img_id = Ref::new(next_id + 1);
    let content_id = Ref::new(next_id + 2);

    let mut img_xobj = writer.image_xobject(img_id, jpeg);
    img_xobj.filter(Filter::DctDecode);
    img_xobj.width(px_w);
    img_xobj.height(px_h);
    img_xobj.color_space().device_rgb();
    img_xobj.bits_per_component(8);
    img_xobj.finish();

    let mut content = pdf_writer::Content::new();
    content.save_state();
    content.transform([pt_w, 0.0, 0.0, pt_h, 0.0, 0.0]);
    content.x_object(Name(b"Im0"));
    content.restore_state();
    writer.stream(content_id, &content.finish());

    let mut page_writer = writer.page(page_id);
    page_writer.parent(page_tree_id);
    page_writer.media_box(Rect::new(0.0, 0.0, pt_w, pt_h));
    page_writer
        .resources()
        .x_objects()
        .pair(Name(b"Im0"), img_id);
    page_writer.contents(content_id);
    page_writer.finish();

    page_id
}

async fn images_to_pdf(
    task: &MediaTask,
    options: &PdfOptions,
    cancel: CancellationToken,
    on_progress: impl Fn(u32),
) -> Result<u64, MediaError> {
    let mut writer = PdfWriter::new();
    let mut pages = Vec::new();
    for (index, path) in task.combined_sources.iter().enumerate() {
        if cancel.is_cancelled() {
            return Err(MediaError::Cancelled);
        }
        let image = super::image::decoded_image(path, &cancel).await?;
        let (w, h) = (image.width(), image.height());
        let pixels = raster::pixels((w, h)).map_err(MediaError::process)?;
        let size = fs::metadata(path)
            .map_err(|e| MediaError::process(e.to_string()))?
            .len();
        raster::check_memory(raster::pdf_bytes(size, pixels, writer.len() as u64))
            .map_err(MediaError::process)?;
        let quality = options.image_quality;
        let jpeg =
            tokio::task::spawn_blocking(move || encode_image_buffer(&image, "jpeg", quality, None))
                .await
                .map_err(|e| MediaError::process(e.to_string()))??;
        raster::check_memory(raster::pdf_bytes(
            size,
            pixels,
            (writer.len() + jpeg.len()) as u64,
        ))
        .map_err(MediaError::process)?;
        let scale = 72.0 / options.dpi as f32;
        pages.push(write_image_page(
            &mut writer,
            index,
            (w as f32 * scale, h as f32 * scale),
            (w as i32, h as i32),
            &jpeg,
        ));
        on_progress(((index + 1) * 99 / task.combined_sources.len()) as u32);
    }
    if pages.is_empty() {
        return Err(MediaError::process("请添加图片"));
    }
    writer.catalog(Ref::new(1)).pages(Ref::new(2));
    writer
        .pages(Ref::new(2))
        .kids(pages.iter().copied())
        .count(pages.len() as i32);
    let bytes = writer.finish();
    let size = bytes.len() as u64;
    tokio::fs::write(&task.output_path, bytes)
        .await
        .map_err(|e| MediaError::process(e.to_string()))?;
    Ok(size)
}

fn process_pdf_hayro_sync(
    task: &MediaTask,
    options: &PdfOptions,
    cancel: &CancellationToken,
    on_progress: &(dyn Fn(u32) + Send + Sync),
) -> Result<u64, MediaError> {
    let pdf = open_pdf(&task.source_path)?;
    let probe = inspect_pages(&pdf, Some(options), task.page_numbers.as_deref(), cancel)?;
    let pages = pdf.pages();
    // Use a fresh render cache per page so decoded images do not accumulate.
    let interp_settings = InterpreterSettings::default();
    let render_settings = RenderSettings::default();

    if options.operation == "compress" {
        let scale = options.compression_dpi as f32 / 72.0;
        let pixmap_settings = PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: hayro::vello_cpu::color::palette::css::WHITE,
        };
        let mut writer = PdfWriter::new();
        let source_size = pdf.data().as_ref().len() as u64;
        let peak_pixels = probe.max_raster_pixels.unwrap_or(0);
        let catalog_id = Ref::new(1);
        let page_tree_id = Ref::new(2);
        let mut page_ids = Vec::with_capacity(pages.len());

        on_progress(5);
        for (idx, page) in pages.iter().enumerate() {
            if cancel.is_cancelled() {
                return Err(MediaError::Cancelled);
            }
            let (pt_w, pt_h) = page.render_dimensions();
            let pixmap = hayro::render(
                page,
                &RenderCache::new(),
                &interp_settings,
                &render_settings,
                &pixmap_settings,
            );
            let px_w = pixmap.width() as i32;
            let px_h = pixmap.height() as i32;
            let dyn_img = pixmap_to_dynamic_image(pixmap)?;
            let jpeg = encode_image_buffer(
                &dyn_img,
                "jpeg",
                options.compression_quality,
                task.processing_threads,
            )?;

            // The output PDF accumulates encoded pages in memory. Bound growth
            // before copying the JPEG into the writer, including its next page.
            let written = writer.len() as u64 + jpeg.len() as u64;
            raster::check_memory(raster::pdf_bytes(source_size, peak_pixels, written)).map_err(
                |e| {
                    MediaError::process(format!(
                        "PDF 压缩至第 {} 页时{e}，请降低 DPI 或拆分文件",
                        idx + 1
                    ))
                },
            )?;
            page_ids.push(write_image_page(
                &mut writer,
                idx,
                (pt_w, pt_h),
                (px_w, px_h),
                &jpeg,
            ));

            on_progress(5 + (((idx + 1) as f64 / pages.len() as f64) * 85.0).round() as u32);
        }

        writer.catalog(catalog_id).pages(page_tree_id);
        writer
            .pages(page_tree_id)
            .kids(page_ids.iter().copied())
            .count(page_ids.len() as i32);

        let pdf_bytes = writer.finish();
        if pdf_bytes.is_empty() {
            return Err(MediaError::process("PDF 有损压缩未生成有效输出"));
        }
        fs::write(&task.output_path, &pdf_bytes)
            .map_err(|e| MediaError::process(format!("写入压缩 PDF 失败：{e}")))?;
        on_progress(100);
        return Ok(pdf_bytes.len() as u64);
    }

    // toImage
    let page_numbers = task.page_numbers.as_deref().unwrap_or_default();
    let output_paths = task.output_paths.as_deref().unwrap_or_default();
    if page_numbers.is_empty() || page_numbers.len() != output_paths.len() {
        return Err(MediaError::process("PDF 页面与输出文件数量不匹配"));
    }
    fs::create_dir_all(&task.output_path)
        .map_err(|e| MediaError::process(format!("创建输出目录失败：{e}")))?;

    let scale = options.dpi as f32 / 72.0;
    let bg = if options.image_format == "jpeg" {
        hayro::vello_cpu::color::palette::css::WHITE
    } else {
        hayro::vello_cpu::color::palette::css::TRANSPARENT
    };
    let pixmap_settings = PixmapSettings {
        x_scale: scale,
        y_scale: scale,
        bg_color: bg,
    };

    let mut total_size = 0u64;
    for (idx, (&page_num, out_path)) in page_numbers.iter().zip(output_paths.iter()).enumerate() {
        if cancel.is_cancelled() {
            return Err(MediaError::Cancelled);
        }
        let page = &pages[(page_num - 1) as usize];
        let pixmap = hayro::render(
            page,
            &RenderCache::new(),
            &interp_settings,
            &render_settings,
            &pixmap_settings,
        );
        let dyn_img = pixmap_to_dynamic_image(pixmap)?;
        let encoded = encode_image_buffer(
            &dyn_img,
            &options.image_format,
            options.image_quality,
            task.processing_threads,
        )?;
        fs::write(out_path, &encoded)
            .map_err(|e| MediaError::process(format!("写入 PDF 渲染图片失败：{e}")))?;
        total_size += encoded.len() as u64;
        on_progress((((idx + 1) as f64 / page_numbers.len() as f64) * 99.0).round() as u32);
    }
    on_progress(100);
    Ok(total_size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_ranges_preserve_order_and_cannot_remove_every_page() {
        let mut opts = crate::constants::default_pdf_options();
        opts.operation = "extract".into();
        opts.page_range = "5， 1-3".into();
        assert_eq!(selected_pages(&opts, 5).unwrap(), "5,1-3");
        for invalid in ["", "0", "1-6", "3-1", "1,1", "1-2,2-3", "2,"] {
            opts.page_range = invalid.into();
            assert!(selected_pages(&opts, 5).is_err());
        }
        opts.operation = "delete".into();
        opts.page_range = "1-5".into();
        assert!(selected_pages(&opts, 5).is_err());
        opts.page_range = "1,4".into();
        assert_eq!(selected_pages(&opts, 5).unwrap(), "2-3,5");
    }
}
