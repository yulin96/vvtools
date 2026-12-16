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
use crate::media::runtime::{MediaRuntime, hidden_async_command};
use crate::types::{MediaTask, PdfOptions};

#[derive(Debug, Clone)]
pub struct PdfProbe {
    pub page_count: u32,
    pub width: u32,
    pub height: u32,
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

pub async fn probe_pdf(source_path: &str, cancel: CancellationToken) -> Result<PdfProbe, MediaError> {
    if cancel.is_cancelled() {
        return Err(MediaError::Cancelled);
    }
    let path = source_path.to_string();
    tokio::task::spawn_blocking(move || probe_pdf_sync(&path))
        .await
        .map_err(|e| MediaError::process(format!("PDF 检查线程异常：{e}")))?
}

fn probe_pdf_sync(source_path: &str) -> Result<PdfProbe, MediaError> {
    let bytes =
        fs::read(source_path).map_err(|e| MediaError::process(format!("无法读取 PDF：{e}")))?;
    let pdf = Pdf::new(Arc::new(bytes))
        .map_err(|_| MediaError::process("无法解析 PDF，请确认文件未损坏或未加密"))?;
    let pages = pdf.pages();
    let page_count = pages.len() as u32;
    if page_count == 0 {
        return Err(MediaError::process("PDF 中没有可处理的页面"));
    }
    let (w, h) = pages[0].render_dimensions();
    if w <= 0.0 || h <= 0.0 {
        return Err(MediaError::process("无法读取 PDF 页面尺寸"));
    }
    Ok(PdfProbe {
        page_count,
        width: w.round().max(1.0) as u32,
        height: h.round().max(1.0) as u32,
    })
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

    if options.operation == "compress" && options.compression_mode == "lossless" {
        return run_qpdf_lossless(task, cancel, on_progress).await;
    }

    let task_clone = task.clone();
    tokio::task::spawn_blocking(move || {
        process_pdf_hayro_sync(&task_clone, &options, &cancel, &on_progress)
    })
    .await
    .map_err(|e| MediaError::process(format!("PDF 处理线程异常：{e}")))?
}

async fn run_qpdf_lossless(
    task: &MediaTask,
    cancel: CancellationToken,
    on_progress: impl Fn(u32) + Send + Sync + 'static,
) -> Result<u64, MediaError> {
    let exe = MediaRuntime::global()
        .qpdf_path()
        .map_err(MediaError::process)?;
    let args = build_qpdf_args(&task.source_path, &task.output_path);
    let command = create_task_command(exe.to_string_lossy(), args.clone());
    let mut child = hidden_async_command(&exe)
        .args(&args)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| MediaError::Process {
            message: "PDF 无损压缩失败，请确认文件未损坏或未加密".into(),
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
            message: "PDF 无损压缩失败，请确认文件未损坏或未加密".into(),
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
            message: "PDF 无损压缩失败，请确认文件未损坏或未加密".into(),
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

fn process_pdf_hayro_sync(
    task: &MediaTask,
    options: &PdfOptions,
    cancel: &CancellationToken,
    on_progress: &(dyn Fn(u32) + Send + Sync),
) -> Result<u64, MediaError> {
    let bytes =
        fs::read(&task.source_path).map_err(|e| MediaError::process(format!("读取 PDF 失败：{e}")))?;
    let pdf = Pdf::new(Arc::new(bytes))
        .map_err(|_| MediaError::process("PDF 处理失败，请确认文件未损坏或未加密"))?;
    let pages = pdf.pages();
    if pages.is_empty() {
        return Err(MediaError::process("PDF 中没有可处理的页面"));
    }

    let cache = RenderCache::new();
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
        let catalog_id = Ref::new(1);
        let page_tree_id = Ref::new(2);
        let mut next_id = 3i32;
        let mut page_ids = Vec::with_capacity(pages.len());

        on_progress(5);
        for (idx, page) in pages.iter().enumerate() {
            if cancel.is_cancelled() {
                return Err(MediaError::Cancelled);
            }
            let (pt_w, pt_h) = page.render_dimensions();
            let pixmap = hayro::render(
                page,
                &cache,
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

            let page_id = Ref::new(next_id);
            let img_id = Ref::new(next_id + 1);
            let content_id = Ref::new(next_id + 2);
            next_id += 3;
            page_ids.push(page_id);

            let mut img_xobj = writer.image_xobject(img_id, &jpeg);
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
    let page_numbers = task.page_numbers.clone().unwrap_or_default();
    let output_paths = task.output_paths.clone().unwrap_or_default();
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
        if page_num == 0 || (page_num as usize) > pages.len() {
            return Err(MediaError::process(format!("PDF 页面不存在：第 {page_num} 页")));
        }
        let page = &pages[(page_num - 1) as usize];
        let pixmap = hayro::render(
            page,
            &cache,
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
