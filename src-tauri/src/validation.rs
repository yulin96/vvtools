use std::path::Path;

use serde_json::Value;

use crate::constants::{
    AUDIO_EXTENSIONS, FONT_EXTENSIONS, IMAGE_EXTENSIONS, PDF_EXTENSIONS, TEXT_EXTENSIONS,
    VIDEO_EXTENSIONS, has_extension,
};
use crate::types::{
    AudioOptions, CreateTasksRequest, FontEditValues, FontInputFile, FontOptions, ImageInputFile,
    ImageOptions, PdfOptions, RenameFileRequest, SpriteOptions, TaskKind, VideoOptions,
};

pub fn validate_source_path(path: &str, kind: TaskKind, check_file: bool) -> Result<(), String> {
    let p = Path::new(path);
    if path.is_empty() || path.len() > 8192 || path.contains('\0') || !p.is_absolute() {
        return Err(format!("文件不存在或不可访问：{path}"));
    }
    if check_file && !std::fs::metadata(p).map(|m| m.is_file()).unwrap_or(false) {
        return Err(format!("文件不存在或不可访问：{path}"));
    }
    let allowed = match kind {
        TaskKind::Video | TaskKind::Sprite => has_extension(path, VIDEO_EXTENSIONS),
        TaskKind::Audio => {
            has_extension(path, AUDIO_EXTENSIONS) || has_extension(path, VIDEO_EXTENSIONS)
        }
        TaskKind::Image => has_extension(path, IMAGE_EXTENSIONS),
        TaskKind::Pdf => has_extension(path, PDF_EXTENSIONS),
        TaskKind::Font => has_extension(path, FONT_EXTENSIONS),
    };
    if !allowed {
        return Err(format!("不支持的文件格式：{path}"));
    }
    Ok(())
}

pub fn sanitize_output_suffix(suffix: &str) -> Result<String, String> {
    if suffix.chars().count() > 64 {
        return Err("输出后缀过长".into());
    }
    if suffix
        .chars()
        .any(|c| (c as u32) < 32 || "<>:\"/\\|?*".contains(c))
    {
        return Err("输出后缀包含非法字符".into());
    }
    Ok(suffix.to_string())
}

pub fn sanitize_output_name_template(template: &str) -> Result<String, String> {
    let trimmed = template.trim();
    if trimmed.is_empty() {
        return Err("文件名规则不能为空，请输入包含 {name} 的规则".into());
    }
    if trimmed.chars().count() > 100 {
        return Err("文件名规则超过 100 个字符，请缩短后重试".into());
    }
    let mut rest = trimmed.to_string();
    for token in [
        "{name}",
        "{suffix}",
        "{preset}",
        "{width}",
        "{height}",
        "{page}",
        "{index}",
        "{instance}",
        "{date}",
    ] {
        rest = rest.replace(token, "");
    }
    if rest.contains('{') || rest.contains('}') {
        return Err("文件名规则包含未识别的变量或括号，请使用下方列出的变量".into());
    }
    if rest
        .chars()
        .any(|c| (c as u32) < 32 || "<>:\"/\\|?*".contains(c))
    {
        return Err("文件名规则包含系统不支持的字符，请移除 < > : \" / \\ | ? * 和控制字符".into());
    }
    if !trimmed.contains("{name}") {
        return Err("文件名规则缺少 {name}，请加入以保留原文件名".into());
    }
    Ok(trimmed.to_string())
}

pub fn sanitize_preset_name(preset: Option<String>) -> Option<String> {
    preset
        .map(|s| s.trim().chars().take(64).collect::<String>())
        .filter(|s| !s.is_empty())
}

pub fn validate_create_request(
    mut request: CreateTasksRequest,
    check_files: bool,
) -> Result<CreateTasksRequest, String> {
    if request.output_mode != "source" && request.output_mode != "custom" {
        return Err("输出位置参数无效".into());
    }
    if request.output_mode == "custom"
        && (request.output_directory.is_empty() || !Path::new(&request.output_directory).is_absolute())
    {
        return Err("输出目录无效".into());
    }
    request.output_suffix = sanitize_output_suffix(&request.output_suffix)?;
    request.output_name_template = Some(sanitize_output_name_template(
        request
            .output_name_template
            .as_deref()
            .unwrap_or("{name}{suffix}"),
    )?);
    let conflict = request
        .output_conflict_policy
        .unwrap_or_else(|| "rename".into());
    if !matches!(conflict.as_str(), "rename" | "overwrite" | "skip") {
        return Err("输出冲突策略无效".into());
    }
    request.output_conflict_policy = Some(conflict);
    request.preset_name = sanitize_preset_name(request.preset_name);

    match request.kind {
        TaskKind::Video => {
            if request.source_paths.is_empty() {
                return Err("请至少选择一个视频文件".into());
            }
            if request.source_paths.len() > 500 {
                return Err("单次最多添加 500 个文件".into());
            }
            for p in &request.source_paths {
                validate_source_path(p, TaskKind::Video, check_files)?;
            }
            let opts: VideoOptions = serde_json::from_value(request.options.clone())
                .map_err(|_| "视频任务参数无效".to_string())?;
            validate_video_options(&opts)?;
        }
        TaskKind::Sprite => {
            if request.source_paths.is_empty() {
                return Err("请至少选择一个视频文件".into());
            }
            if request.source_paths.len() > 500 {
                return Err("单次最多添加 500 个文件".into());
            }
            for p in &request.source_paths {
                validate_source_path(p, TaskKind::Sprite, check_files)?;
            }
            let opts: SpriteOptions = serde_json::from_value(request.options.clone())
                .map_err(|_| "雪碧图任务参数无效".to_string())?;
            validate_sprite_options(&opts)?;
        }
        TaskKind::Audio => {
            if request.source_paths.is_empty() {
                return Err("请至少选择一个音频文件".into());
            }
            if request.source_paths.len() > 500 {
                return Err("单次最多添加 500 个文件".into());
            }
            for p in &request.source_paths {
                validate_source_path(p, TaskKind::Audio, check_files)?;
            }
            let opts: AudioOptions = serde_json::from_value(request.options.clone())
                .map_err(|_| "音频任务参数无效".to_string())?;
            validate_audio_options(&opts)?;
        }
        TaskKind::Pdf => {
            if request.source_paths.is_empty() {
                return Err("请至少选择一个 PDF 文件".into());
            }
            if request.source_paths.len() > 500 {
                return Err("单次最多添加 500 个文件".into());
            }
            let opts: PdfOptions = serde_json::from_value(request.options.clone())
                .map_err(|_| "PDF 任务参数无效".to_string())?;
            validate_pdf_options(&opts)?;
            let kind = if opts.operation == "images" {
                TaskKind::Image
            } else {
                TaskKind::Pdf
            };
            for p in &request.source_paths {
                validate_source_path(p, kind, check_files)?;
            }
            if opts.operation == "merge" && request.source_paths.len() < 2 {
                return Err("合并需要至少两个 PDF 文件".into());
            }
        }
        TaskKind::Image => {
            if request.sources.is_empty() {
                return Err("请至少选择一张图片".into());
            }
            if request.sources.len() > 500 {
                return Err("单次最多添加 500 张图片".into());
            }
            for src_val in &request.sources {
                let src: ImageInputFile = serde_json::from_value(src_val.clone())
                    .map_err(|_| "图片来源参数无效".to_string())?;
                validate_source_path(&src.path, TaskKind::Image, check_files)?;
                if let Some(format) = src.output_format.as_deref()
                    && !matches!(format, "jpeg" | "png" | "webp" | "avif")
                {
                    return Err("图片输出格式无效".into());
                }
                if !src.relative_directory.is_empty()
                    && (Path::new(&src.relative_directory).has_root()
                        || matches!(Path::new(&src.relative_directory).components().next(), Some(std::path::Component::Prefix(_)))
                        || src.relative_directory.split(['/', '\\']).any(|s| s == ".."))
                {
                    return Err("相对目录路径无效".into());
                }
            }
            let opts: ImageOptions = serde_json::from_value(request.options.clone())
                .map_err(|_| "图片任务参数无效".to_string())?;
            validate_image_options(&opts)?;
        }
        TaskKind::Font => {
            if request.sources.is_empty() {
                return Err("请至少选择一个字体文件".into());
            }
            if request.sources.len() > 500 {
                return Err("单次最多添加 500 个字体文件".into());
            }
            for src_val in &request.sources {
                let src: FontInputFile = serde_json::from_value(src_val.clone())
                    .map_err(|_| "字体来源参数无效".to_string())?;
                validate_source_path(&src.path, TaskKind::Font, check_files)?;
                if !matches!(src.output_format.as_str(), "ttf" | "otf" | "woff" | "woff2") {
                    return Err("字体输出格式无效".into());
                }
            }
            let opts: FontOptions = serde_json::from_value(request.options.clone())
                .map_err(|_| "字体任务参数无效".to_string())?;
            validate_font_options(&opts)?;
        }
    }

    Ok(request)
}

fn validate_video_options(opts: &VideoOptions) -> Result<(), String> {
    if !matches!(opts.operation.as_str(), "convert" | "trim" | "gif" | "webp")
        || (matches!(opts.operation.as_str(), "gif" | "webp")
            && (!(16..=4096).contains(&opts.animation_width)
                || !(1..=60).contains(&opts.animation_fps)))
    {
        return Err("视频处理方式、动图宽度或帧率无效".into());
    }
    if opts.operation != "convert" {
        if !opts.start_time_seconds.is_finite()
            || !opts.end_time_seconds.is_finite()
            || opts.start_time_seconds < 0.0
            || (opts.end_time_seconds != 0.0 && opts.end_time_seconds <= opts.start_time_seconds)
        {
            return Err("起点不能为负数，结束时间须晚于起点，填 0 表示到结尾".into());
        }
        if opts.operation == "trim"
            && opts.start_time_seconds == 0.0
            && opts.end_time_seconds == 0.0
        {
            return Err("请设置裁剪的起点或结束时间".into());
        }
        return Ok(());
    }
    if !matches!(opts.encoder_mode.as_str(), "auto" | "software" | "hardware")
        || !matches!(opts.quality.as_str(), "high" | "balanced" | "small")
        || !matches!(opts.resolution.as_str(), "source" | "1080p" | "720p" | "custom")
        || !matches!(opts.format.as_str(), "source" | "mp4" | "mov" | "mkv" | "avi")
        || !matches!(opts.codec.as_str(), "source" | "h264" | "h265" | "mpeg4")
        || !matches!(opts.rate_control.as_str(), "quality" | "bitrate")
        || !matches!(opts.frame_rate.as_str(), "source" | "24" | "30" | "60" | "custom")
        || !matches!(opts.audio_mode.as_str(), "aac" | "copy" | "none")
        || opts.custom_resolution_height < 144
        || opts.custom_resolution_height > 4320
        || !opts.bitrate_mbps.is_finite()
        || opts.bitrate_mbps <= 0.0
        || opts.bitrate_mbps > 500.0
        || !opts.custom_frame_rate.is_finite()
        || opts.custom_frame_rate < 1.0
        || opts.custom_frame_rate > 240.0
        || opts.audio_bitrate_kbps < 32
        || opts.audio_bitrate_kbps > 512
    {
        return Err("视频任务参数无效".into());
    }
    Ok(())
}

fn validate_sprite_options(opts: &SpriteOptions) -> Result<(), String> {
    let hex_ok = opts.background_color.len() == 7
        && opts.background_color.starts_with('#')
        && opts.background_color[1..].chars().all(|c| c.is_ascii_hexdigit());
    if !matches!(opts.sampling_mode.as_str(), "interval" | "count" | "frame")
        || !matches!(opts.export_mode.as_str(), "single" | "batch")
        || !matches!(opts.image_format.as_str(), "png" | "jpeg" | "webp")
        || !hex_ok
        || !opts.interval_seconds.is_finite()
        || opts.interval_seconds <= 0.0
        || opts.frame_count == 0
        || opts.frame_count > 10_000
        || opts.frame_step == 0
        || opts.frame_step > 10_000
        || !opts.start_time_seconds.is_finite()
        || opts.start_time_seconds < 0.0
        || !opts.end_time_seconds.is_finite()
        || opts.end_time_seconds < 0.0
        || (opts.end_time_seconds > 0.0 && opts.end_time_seconds <= opts.start_time_seconds)
        || opts.frame_width < 16
        || opts.frame_width > 4096
        || opts.columns == 0
        || opts.columns > 100
        || opts.frames_per_sheet == 0
        || opts.frames_per_sheet > 10_000
        || opts.padding > 200
        || opts.margin > 256
        || opts.quality == 0
        || opts.quality > 100
    {
        return Err("雪碧图任务参数无效".into());
    }
    Ok(())
}

pub(crate) fn validate_image_options(opts: &ImageOptions) -> Result<(), String> {
    if opts.split_enabled {
        crate::media::image_split::validate_split(opts)?;
    }
    if !matches!(opts.compression_mode.as_str(), "quality" | "targetSize")
        || !matches!(
            opts.resize_mode.as_str(),
            "source" | "width" | "height" | "percentage" | "longEdge"
        )
        || !matches!(
            opts.format.as_str(),
            "original" | "jpeg" | "png" | "webp" | "avif"
        )
        || !matches!(
            opts.metadata_mode.as_str(),
            "strip" | "colorProfile" | "all"
        )
        || opts.quality == 0
        || opts.quality > 100
        || opts.target_size_kb == 0
        || opts.target_size_kb > 100_000
        || opts.width == 0
        || opts.width > 32_768
        || opts.height == 0
        || opts.height > 32_768
        || opts.percentage == 0
        || opts.percentage > 1000
    {
        return Err("图片任务参数无效".into());
    }
    Ok(())
}

fn validate_audio_options(opts: &AudioOptions) -> Result<(), String> {
    if !matches!(opts.format.as_str(), "mp3" | "m4a" | "wav" | "flac")
        || !matches!(opts.channels.as_str(), "source" | "mono" | "stereo")
        || opts.bitrate_kbps < 32
        || opts.bitrate_kbps > 512
    {
        return Err("音频任务参数无效".into());
    }
    Ok(())
}

fn validate_pdf_options(opts: &PdfOptions) -> Result<(), String> {
    let valid = match opts.operation.as_str() {
        "split" | "merge" | "extract" | "delete" => true,
        "compress" => match opts.compression_mode.as_str() {
            "lossless" => true,
            "lossy" => {
                (36..=600).contains(&opts.compression_dpi)
                    && (1..=100).contains(&opts.compression_quality)
            }
            _ => false,
        },
        "toImage" | "images" => {
            (opts.operation == "images"
                || matches!(opts.image_format.as_str(), "png" | "jpeg" | "webp"))
                && (36..=600).contains(&opts.dpi)
                && (1..=100).contains(&opts.image_quality)
        }
        _ => false,
    };
    if !valid {
        return Err("PDF 任务参数无效".into());
    }
    Ok(())
}

fn validate_font_options(opts: &FontOptions) -> Result<(), String> {
    if !matches!(
        opts.operation.as_str(),
        "convert" | "splitCollection" | "variableStatic" | "subset"
    ) || !matches!(opts.output_format.as_str(), "ttf" | "otf" | "woff" | "woff2")
        || !matches!(opts.variable_instance_mode.as_str(), "named" | "default")
        || !matches!(opts.subset_mode.as_str(), "latin" | "chinese" | "custom")
        || !matches!(opts.subset_chinese_level.as_str(), "3500" | "6500" | "8105")
    {
        return Err("字体任务参数无效".into());
    }
    if let Some(ref file) = opts.subset_text_file {
        if !file.is_empty() {
            if !Path::new(file).is_absolute() || !has_extension(file, TEXT_EXTENSIONS) {
                return Err("字符集文本文件无效".into());
            }
        }
    }
    Ok(())
}

pub fn validate_font_edit_values(input: Value) -> Result<FontEditValues, String> {
    let edits: FontEditValues =
        serde_json::from_value(input).map_err(|_| "字体编辑参数无效".to_string())?;
    let upm = edits.units_per_em;
    if upm <= 0 || upm > 16384 {
        return Err("字体 UPM 参数无效".into());
    }
    let limit = (upm as f64) * 2.0;
    if !edits.offset_x.is_finite()
        || edits.offset_x.abs() > limit
        || !edits.offset_y.is_finite()
        || edits.offset_y.abs() > limit
        || !edits.scale_x.is_finite()
        || !(0.25..=4.0).contains(&edits.scale_x)
        || !edits.scale_y.is_finite()
        || !(0.25..=4.0).contains(&edits.scale_y)
        || !edits.skew_x.is_finite()
        || !(-45.0..=45.0).contains(&edits.skew_x)
        || !edits.advance_width_delta.is_finite()
        || edits.advance_width_delta.abs() > limit
    {
        return Err("字形变换参数超出有效范围".into());
    }
    Ok(edits)
}

pub fn sanitize_rename_requests(input: Value) -> Result<Vec<RenameFileRequest>, String> {
    let items: Vec<RenameFileRequest> =
        serde_json::from_value(input).map_err(|_| "批量重命名参数无效".to_string())?;
    if items.len() > 500 {
        return Err("单次最多重命名 500 个文件".into());
    }
    Ok(items)
}
