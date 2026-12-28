use std::collections::HashSet;

use crate::types::{
    AudioOptions, ConcurrencyMode, ConcurrencySettings, DesktopQuickAction, DesktopSettings,
    FontOptions, ImageOptions, PdfOptions, RenameSettings, SpriteOptions, TaskConcurrencyLimits,
    VideoOptions,
};

pub const VIDEO_EXTENSIONS: &[&str] = &[
    ".mp4", ".mov", ".mkv", ".avi", ".webm", ".m4v", ".mpeg", ".mpg",
];
pub const IMAGE_EXTENSIONS: &[&str] =
    &[".jpg", ".jpeg", ".png", ".webp", ".heic", ".heif", ".avif"];
pub const AUDIO_EXTENSIONS: &[&str] = &[
    ".mp3", ".m4a", ".aac", ".wav", ".flac", ".ogg", ".opus", ".wma",
];
pub const PDF_EXTENSIONS: &[&str] = &[".pdf"];
pub const FONT_EXTENSIONS: &[&str] = &[".ttf", ".otf", ".woff", ".woff2", ".ttc", ".otc"];
pub const TEXT_EXTENSIONS: &[&str] = &[".txt"];

pub const CHINESE_3500: &str = include_str!("../resources/font-subset/chinese-3500.txt");
pub const CHINESE_6500: &str = include_str!("../resources/font-subset/chinese-6500.txt");
pub const CHINESE_8105: &str = include_str!("../resources/font-subset/chinese-8105.txt");
pub const CHINESE_PUNCTUATION: &str = "，。！？；：、…—·“”‘’（）【】《》〈〉〔〕［］｛｝￥～";

pub fn latin_basic_chars() -> String {
    let mut out = String::new();
    for cp in 0x20u32..=0x7eu32 {
        if let Some(ch) = char::from_u32(cp) {
            out.push(ch);
        }
    }
    for cp in 0x2800u32..=0x28ffu32 {
        if let Some(ch) = char::from_u32(cp) {
            out.push(ch);
        }
    }
    for cp in 0x2580u32..=0x259fu32 {
        if let Some(ch) = char::from_u32(cp) {
            out.push(ch);
        }
    }
    out
}

pub fn unique_characters(parts: &[&str]) -> String {
    let mut seen = HashSet::new();
    let mut out = String::new();
    for part in parts {
        for ch in part.chars() {
            if seen.insert(ch) {
                out.push(ch);
            }
        }
    }
    out
}

pub fn default_concurrency_settings() -> ConcurrencySettings {
    ConcurrencySettings {
        mode: ConcurrencyMode::Auto,
        custom: TaskConcurrencyLimits {
            image: 16,
            video: 1,
            sprite: 1,
            audio: 2,
            pdf: 1,
            font: 2,
        },
    }
}

pub fn default_video_options() -> VideoOptions {
    VideoOptions {
        operation: "convert".into(),
        start_time_seconds: 0.0,
        end_time_seconds: 0.0,
        animation_width: 640,
        animation_fps: 12,
        encoder_mode: "auto".into(),
        quality: "balanced".into(),
        resolution: "source".into(),
        custom_resolution_height: 1080,
        format: "mp4".into(),
        codec: "h264".into(),
        rate_control: "quality".into(),
        bitrate_mbps: 6.0,
        frame_rate: "source".into(),
        custom_frame_rate: 30.0,
        audio_mode: "aac".into(),
        audio_bitrate_kbps: 128,
    }
}

pub fn default_sprite_options() -> SpriteOptions {
    SpriteOptions {
        sampling_mode: "interval".into(),
        interval_seconds: 2.0,
        frame_count: 100,
        frame_step: 1,
        start_time_seconds: 0.0,
        end_time_seconds: 0.0,
        frame_width: 240,
        columns: 10,
        export_mode: "batch".into(),
        frames_per_sheet: 100,
        padding: 4,
        margin: 8,
        background_color: "#111111".into(),
        image_format: "png".into(),
        quality: 90,
    }
}

pub fn default_image_options() -> ImageOptions {
    ImageOptions {
        split_enabled: false,
        split_by_pixels: false,
        split_direction: Default::default(),
        split_columns: 3,
        split_rows: 3,
        split_width: 512,
        split_height: 512,
        compression_mode: "quality".into(),
        quality: 90,
        target_size_kb: 500,
        resize_mode: "source".into(),
        width: 1920,
        height: 1080,
        percentage: 100,
        allow_enlargement: false,
        format: "original".into(),
        preserve_structure: true,
        metadata_mode: "colorProfile".into(),
    }
}

pub fn default_audio_options() -> AudioOptions {
    AudioOptions {
        format: "mp3".into(),
        bitrate_kbps: 192,
        channels: "source".into(),
        normalize_loudness: false,
    }
}

pub fn default_pdf_options() -> PdfOptions {
    PdfOptions {
        page_range: String::new(),
        operation: "toImage".into(),
        compression_mode: "lossless".into(),
        compression_dpi: 144,
        compression_quality: 80,
        image_format: "png".into(),
        dpi: 144,
        image_quality: 90,
    }
}

pub fn default_font_options() -> FontOptions {
    FontOptions {
        operation: "convert".into(),
        output_format: "woff2".into(),
        variable_instance_mode: "named".into(),
        subset_mode: "chinese".into(),
        subset_chinese_level: "3500".into(),
        subset_include_latin: true,
        subset_extra_text: Some(String::new()),
        subset_text: Some(String::new()),
        subset_text_file: Some(String::new()),
    }
}

pub fn default_rename_settings() -> RenameSettings {
    RenameSettings {
        mode: "sequence".into(),
        base_mode: "original".into(),
        custom_name: "文件".into(),
        prefix: String::new(),
        suffix: String::new(),
        find_text: String::new(),
        replace_text: String::new(),
        case_mode: "unchanged".into(),
        sequence_enabled: true,
        sequence_position: "suffix".into(),
        sequence_start: 1,
        sequence_step: 1,
        sequence_padding: 3,
        separator: "_".into(),
        date_source: "none".into(),
        date_position: "prefix".into(),
        date_format: "YYYYMMDD".into(),
        sort_field: "name".into(),
        sort_direction: "asc".into(),
    }
}

pub fn default_desktop_settings() -> DesktopSettings {
    let mut share_opts = default_image_options();
    share_opts.quality = 80;
    share_opts.resize_mode = "width".into();
    share_opts.width = 300;
    share_opts.format = "jpeg".into();

    let mut web_opts = default_image_options();
    web_opts.quality = 90;
    web_opts.format = "webp".into();

    DesktopSettings {
        context_menu_enabled: false,
        notify_on_complete: true,
        reveal_on_complete: false,
        actions: vec![
            DesktopQuickAction {
                id: "image-share".into(),
                name: "压缩为分享图".into(),
                enabled: true,
                options: share_opts,
                output_mode: "source".into(),
                output_directory: String::new(),
                output_suffix: "_share".into(),
                output_conflict_policy: "rename".into(),
            },
            DesktopQuickAction {
                id: "image-web".into(),
                name: "转换为网站图片".into(),
                enabled: true,
                options: web_opts,
                output_mode: "source".into(),
                output_directory: String::new(),
                output_suffix: "_web".into(),
                output_conflict_policy: "rename".into(),
            },
        ],
    }
}

pub fn has_extension(path: &str, allowed: &[&str]) -> bool {
    let ext = std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{}", e.to_lowercase()));
    match ext {
        Some(ext) => allowed.contains(&ext.as_str()),
        None => false,
    }
}
