use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::Arc;

use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use crate::media::audio::probe_audio;
use crate::media::font::{probe_font_sync, read_font_format_support};
use crate::media::image::inspect_image_metadata;
use crate::media::output_path::get_protected_source_paths;
use crate::media::pdf::probe_pdf;
use crate::media::sprite::create_sprite_plan;
use crate::media::task_plan::{plan_source_outputs, task_output_directory, task_sources};
use crate::media::video::{get_video_resolution_bounds, probe_video};
use crate::types::{
    CreateTasksRequest, FontOptions, ImageOptions, MediaInputMetadata, MediaInspection, PdfOptions,
    SpriteOptions, TaskKind, VideoOptions,
};

fn assert_output_dir_writable(output_dir: &str) -> Result<(), String> {
    let mut candidate = Path::new(output_dir);
    while !candidate.exists() {
        let Some(parent) = candidate.parent() else {
            return Err("输出目录不可访问".into());
        };
        if parent == candidate {
            return Err("输出目录不可访问".into());
        }
        candidate = parent;
    }
    let meta = fs::metadata(candidate).map_err(|_| "输出目录不可访问".to_string())?;
    if !meta.is_dir() {
        return Err("输出位置不是目录".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;

        // Windows uses the directory read-only attribute for Explorer customization.
        // Request creation rights on the directory without writing a probe file.
        const FILE_ADD_FILE: u32 = 0x0002;
        const FILE_ADD_SUBDIRECTORY: u32 = 0x0004;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        fs::OpenOptions::new()
            .access_mode(if candidate == Path::new(output_dir) {
                FILE_ADD_FILE
            } else {
                FILE_ADD_SUBDIRECTORY
            })
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(candidate)
            .map_err(|e| format!("输出目录不可写：{}（{e}）", candidate.display()))?;
    }
    #[cfg(not(windows))]
    if meta.permissions().readonly() {
        return Err("输出目录不可写".into());
    }
    Ok(())
}

fn expected_image_dimensions(options: &ImageOptions, width: u32, height: u32) -> (u32, u32) {
    match options.resize_mode.as_str() {
        "width" => {
            let out_w = if options.allow_enlargement {
                options.width
            } else {
                width.min(options.width)
            }
            .max(1);
            let out_h = ((height as f64 * out_w as f64) / width as f64)
                .round()
                .max(1.0) as u32;
            (out_w, out_h)
        }
        "height" => {
            let out_h = if options.allow_enlargement {
                options.height
            } else {
                height.min(options.height)
            }
            .max(1);
            let out_w = ((width as f64 * out_h as f64) / height as f64)
                .round()
                .max(1.0) as u32;
            (out_w, out_h)
        }
        "percentage" => {
            let pct = if options.allow_enlargement {
                options.percentage
            } else {
                options.percentage.min(100)
            };
            (
                ((width as f64 * pct as f64) / 100.0).round().max(1.0) as u32,
                ((height as f64 * pct as f64) / 100.0).round().max(1.0) as u32,
            )
        }
        _ => (width, height),
    }
}

fn expected_video_dimensions(
    options: &VideoOptions,
    width: Option<u32>,
    height: Option<u32>,
) -> (Option<u32>, Option<u32>) {
    let (Some(w), Some(h)) = (width, height) else {
        return (width, height);
    };
    let Some((bw, bh)) = get_video_resolution_bounds(options) else {
        if options.copies_video() {
            return (width, height);
        }
        return (Some(w.saturating_add(w % 2)), Some(h.saturating_add(h % 2)));
    };
    let scale = 1.0f64
        .min(bw as f64 / w as f64)
        .min(bh as f64 / h as f64);
    let out_w = ((((w as f64 * scale) / 2.0).floor() as u32) * 2).max(2);
    let out_h = ((((h as f64 * scale) / 2.0).floor() as u32) * 2).max(2);
    (Some(out_w), Some(out_h))
}

fn empty_inspection(source_path: String, source_size: u64, valid: bool) -> MediaInspection {
    MediaInspection {
        source_path,
        output_path: String::new(),
        output_paths: None,
        valid,
        skipped: None,
        source_size,
        format: None,
        width: None,
        height: None,
        output_width: None,
        output_height: None,
        duration: None,
        frame_count: None,
        source_frame_count: None,
        sheet_count: None,
        video_codec: None,
        audio_codec: None,
        channels: None,
        sample_rate: None,
        page_count: None,
        font_count: None,
        font_instances: None,
        error: None,
    }
}

pub async fn inspect_tasks(
    request: &CreateTasksRequest,
    existing_reserved: &HashSet<String>,
    active_sources: &HashSet<String>,
) -> Vec<MediaInspection> {
    let sources = task_sources(request);
    let source_paths: Vec<String> = sources.iter().map(|s| s.path.clone()).collect();
    let sem = Arc::new(Semaphore::new(4));
    let req_arc = Arc::new(request.clone());

    let mut handles = Vec::with_capacity(sources.len());
    for source in sources.clone() {
        let sem = sem.clone();
        let req = req_arc.clone();
        handles.push(tokio::spawn(async move {
            let _permit = sem.acquire_owned().await;
            inspect_single_source(&req, &source).await
        }));
    }

    let mut inspections = Vec::with_capacity(handles.len());
    for (idx, handle) in handles.into_iter().enumerate() {
        match handle.await {
            Ok(item) => inspections.push(item),
            Err(err) => {
                let mut failed = empty_inspection(source_paths[idx].clone(), 0, false);
                failed.error = Some(err.to_string());
                inspections.push(failed);
            }
        }
    }

    let mut reserved = existing_reserved.clone();
    let mut results = Vec::with_capacity(inspections.len());
    for (idx, mut inspection) in inspections.into_iter().enumerate() {
        if !inspection.valid {
            results.push(inspection);
            continue;
        }
        let source = &sources[idx];
        let protected = get_protected_source_paths(&source_paths, idx, active_sources);
        let meta = MediaInputMetadata {
            path: source.path.clone(),
            width: inspection.output_width.or(inspection.width),
            height: inspection.output_height.or(inspection.height),
            input_width: inspection.width,
            input_height: inspection.height,
            frame_count: inspection.frame_count,
            source_frame_count: inspection.source_frame_count,
            sheet_count: inspection.sheet_count,
            page_count: inspection.page_count,
            font_count: inspection.font_count,
            font_instances: inspection.font_instances.clone(),
        };
        match plan_source_outputs(request, source, Some(&meta), &reserved, &protected) {
            Ok(plan) => {
                for unit in &plan.units {
                    reserved.insert(unit.output_path.clone());
                }
                inspection.output_path = plan.output_path;
                inspection.output_paths = Some(plan.output_paths);
                if plan.skipped {
                    inspection.valid = false;
                    inspection.skipped = Some(true);
                    inspection.error = plan.skipped_reason;
                }
            }
            Err(err) => {
                inspection.valid = false;
                inspection.error = Some(err);
            }
        }
        results.push(inspection);
    }
    results
}

async fn inspect_single_source(
    request: &CreateTasksRequest,
    source: &crate::media::task_plan::TaskSource,
) -> MediaInspection {
    let safe_size = fs::metadata(&source.path).map(|m| m.len()).unwrap_or(0);
    let res: Result<MediaInspection, String> = async {
        assert_output_dir_writable(&task_output_directory(request, source))?;
        let meta = fs::metadata(&source.path)
            .map_err(|_| format!("文件不存在或不可访问：{}", source.path))?;
        if !meta.is_file() {
            return Err(format!("文件不存在或不可访问：{}", source.path));
        }
        let source_size = meta.len();
        let cancel = CancellationToken::new();

        match request.kind {
            TaskKind::Video => {
                let opts: VideoOptions = serde_json::from_value(request.options.clone())
                    .map_err(|_| "视频参数无效".to_string())?;
                let probe = probe_video(&source.path, cancel, None)
                    .await
                    .map_err(|e| e.to_string())?;
                let (ow, oh) = expected_video_dimensions(&opts, probe.width, probe.height);
                let mut item = empty_inspection(source.path.clone(), source_size, true);
                item.format = probe.format;
                item.width = probe.width;
                item.height = probe.height;
                item.output_width = ow;
                item.output_height = oh;
                item.duration = Some(probe.duration);
                item.video_codec = Some(probe.video_codec);
                Ok(item)
            }
            TaskKind::Sprite => {
                let opts: SpriteOptions = serde_json::from_value(request.options.clone())
                    .map_err(|_| "雪碧图参数无效".to_string())?;
                let frame_range = if opts.sampling_mode == "frame" {
                    Some((
                        opts.start_time_seconds,
                        (opts.end_time_seconds > 0.0).then_some(opts.end_time_seconds),
                    ))
                } else {
                    None
                };
                let probe = probe_video(&source.path, cancel, frame_range)
                    .await
                    .map_err(|e| e.to_string())?;
                let plan = create_sprite_plan(&opts, &probe)?;
                let mut item = empty_inspection(source.path.clone(), source_size, true);
                item.format = probe.format;
                item.width = probe.width;
                item.height = probe.height;
                item.output_width = Some(plan.sheet_width);
                item.output_height = Some(plan.sheet_height);
                item.duration = Some(probe.duration);
                item.frame_count = Some(plan.frame_count);
                item.source_frame_count = probe.frame_count;
                item.sheet_count = Some(plan.sheet_count);
                item.video_codec = Some(probe.video_codec);
                Ok(item)
            }
            TaskKind::Audio => {
                let probe = probe_audio(&source.path, cancel)
                    .await
                    .map_err(|e| e.to_string())?;
                let mut item = empty_inspection(source.path.clone(), source_size, true);
                item.format = probe.format;
                item.duration = Some(probe.duration);
                item.audio_codec = Some(probe.audio_codec);
                item.channels = probe.channels;
                item.sample_rate = probe.sample_rate;
                Ok(item)
            }
            TaskKind::Pdf => {
                let opts: PdfOptions = serde_json::from_value(request.options.clone())
                    .map_err(|_| "PDF 参数无效".to_string())?;
                let probe = probe_pdf(&source.path, cancel)
                    .await
                    .map_err(|e| e.to_string())?;
                if let Some(ref pages) = request.page_numbers {
                    if pages.iter().any(|&p| p > probe.page_count) {
                        return Err(format!("PDF 页面不存在：最多只有 {} 页", probe.page_count));
                    }
                }
                let scale = opts.dpi as f64 / 72.0;
                let mut item = empty_inspection(source.path.clone(), source_size, true);
                item.format = Some("pdf".into());
                item.width = Some(probe.width);
                item.height = Some(probe.height);
                item.output_width = Some(if opts.operation == "toImage" {
                    ((probe.width as f64) * scale).round().max(1.0) as u32
                } else {
                    probe.width
                });
                item.output_height = Some(if opts.operation == "toImage" {
                    ((probe.height as f64) * scale).round().max(1.0) as u32
                } else {
                    probe.height
                });
                item.page_count = Some(probe.page_count);
                Ok(item)
            }
            TaskKind::Font => {
                let opts: FontOptions = serde_json::from_value(request.options.clone())
                    .map_err(|_| "字体参数无效".to_string())?;
                let support = read_font_format_support(&source.path, request.font_indexes.as_deref())?;
                if support.collection && opts.operation != "splitCollection" {
                    return Err("请切换到字体拆分".into());
                }
                let format = source
                    .font_output_format
                    .as_deref()
                    .unwrap_or(&opts.output_format);
                if !support.formats.iter().any(|f| f == format) {
                    return Err("字体轮廓不支持所选格式，请重新选择输出格式".into());
                }
                let path_clone = source.path.clone();
                let opts_clone = opts.clone();
                let probe = tokio::task::spawn_blocking(move || probe_font_sync(&path_clone, &opts_clone))
                    .await
                    .map_err(|e| e.to_string())??;
                if opts.operation == "variableStatic" && probe.font_instances.is_empty() {
                    return Err("字体文件不包含可变字体轴".into());
                }
                if opts.operation == "splitCollection" {
                    if let Some(ref indexes) = request.font_indexes {
                        if indexes.iter().any(|&i| i >= probe.font_count) {
                            return Err(format!("字体编号不存在：最多只有 {} 个字体", probe.font_count));
                        }
                    }
                }
                let mut item = empty_inspection(source.path.clone(), source_size, true);
                item.format = Some(probe.format);
                item.font_count = Some(probe.font_count);
                item.font_instances = Some(probe.font_instances);
                Ok(item)
            }
            TaskKind::Image => {
                let opts: ImageOptions = serde_json::from_value(request.options.clone())
                    .map_err(|_| "图片参数无效".to_string())?;
                let path_clone = source.path.clone();
                let img_meta = tokio::task::spawn_blocking(move || inspect_image_metadata(&path_clone))
                    .await
                    .map_err(|e| e.to_string())??;
                let (ow, oh) = expected_image_dimensions(&opts, img_meta.width, img_meta.height);
                let mut item = empty_inspection(source.path.clone(), img_meta.source_size, true);
                item.format = Some(img_meta.format);
                item.width = Some(img_meta.width);
                item.height = Some(img_meta.height);
                item.output_width = Some(ow);
                item.output_height = Some(oh);
                Ok(item)
            }
        }
    }
    .await;

    match res {
        Ok(item) => item,
        Err(err) => {
            let mut failed = empty_inspection(source.path.clone(), safe_size, false);
            failed.error = Some(err);
            failed
        }
    }
}

#[allow(dead_code)]
fn _unused(_: HashMap<String, String>) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn accepts_writable_directory_with_readonly_attribute() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let original = fs::metadata(path).unwrap().permissions();
        let mut readonly = original.clone();
        readonly.set_readonly(true);
        fs::set_permissions(path, readonly).unwrap();
        assert!(fs::metadata(path).unwrap().permissions().readonly());
        let existing = assert_output_dir_writable(path.to_str().unwrap());
        let nested = assert_output_dir_writable(path.join("new").to_str().unwrap());
        assert_eq!(fs::read_dir(path).unwrap().count(), 0);
        fs::write(path.join("test.txt"), b"ok").unwrap();
        fs::set_permissions(path, original).unwrap();
        existing.unwrap();
        nested.unwrap();
    }

    #[test]
    fn rejects_file_as_output_directory() {
        let file = tempfile::NamedTempFile::new().unwrap();
        assert_eq!(
            assert_output_dir_writable(file.path().to_str().unwrap()),
            Err("输出位置不是目录".into())
        );
    }
}
