use std::fs;

use image::{DynamicImage, RgbImage};
use pdf_writer::{Content, Finish, Pdf as PdfWriter, Rect, Ref};
use tempfile::tempdir;
use tokio_util::sync::CancellationToken;

use vvtools_lib::constants::{
    CHINESE_3500, CHINESE_6500, CHINESE_8105, default_audio_options, default_font_options,
    default_image_options, default_pdf_options, default_sprite_options, default_video_options,
    latin_basic_chars,
};
use vvtools_lib::media::audio::build_audio_args;
use vvtools_lib::media::font::{read_font_format_support, resolve_font_subset_text};
use vvtools_lib::media::image::{inspect_image_metadata, process_image};
use vvtools_lib::media::pdf::{is_qpdf_success_exit_code, probe_pdf, process_pdf};
use vvtools_lib::media::sprite::{build_sprite_args, create_sprite_plan};
use vvtools_lib::media::video::{VideoProbe, build_video_args};
use vvtools_lib::types::{MediaTask, TaskKind, TaskStatus};

fn sample_task(kind: TaskKind, src: String, dst: String, options: serde_json::Value) -> MediaTask {
    let source_size = fs::metadata(&src).map(|m| m.len()).unwrap_or(10_000);
    MediaTask {
        desktop_request_id: None,
        id: "test-task".into(),
        kind,
        batch_input_id: None,
        batch_item_id: None,
        source_path: src,
        relative_directory: None,
        output_path: dst,
        status: TaskStatus::Pending,
        progress: Some(0),
        options,
        source_size,
        output_size: None,
        created_at: "2026-12-16T00:00:00Z".into(),
        started_at: None,
        completed_at: None,
        retry_of: None,
        output_suffix: Some("_c".into()),
        output_name_template: Some("{name}{suffix}".into()),
        output_conflict_policy: Some("rename".into()),
        preset_name: None,
        source_width: None,
        source_height: None,
        input_width: None,
        input_height: None,
        processing_threads: Some(2),
        frame_count: None,
        source_frame_count: None,
        page_number: None,
        page_numbers: None,
        output_paths: None,
        font_index: None,
        font_instance: None,
        skipped_reason: None,
        failure: None,
    }
}

#[tokio::test]
async fn pure_rust_image_processor_encodes_jpeg_webp_and_target_size() {
    let dir = tempdir().unwrap();
    let src = dir.path().join("gradient.png");
    let mut img = RgbImage::new(256, 128);
    for (x, y, px) in img.enumerate_pixels_mut() {
        *px = image::Rgb([(x % 256) as u8, (y * 2 % 256) as u8, ((x + y) % 256) as u8]);
    }
    DynamicImage::ImageRgb8(img).save(&src).unwrap();

    let meta = inspect_image_metadata(&src.to_string_lossy()).unwrap();
    assert_eq!(meta.width, 256);
    assert_eq!(meta.height, 128);
    assert_eq!(meta.format, "png");

    let mut webp_opts = default_image_options();
    webp_opts.format = "webp".into();
    webp_opts.quality = 80;
    webp_opts.resize_mode = "width".into();
    webp_opts.width = 128;

    let out_webp = dir.path().join("out.webp");
    let mut task = sample_task(
        TaskKind::Image,
        src.to_string_lossy().to_string(),
        out_webp.to_string_lossy().to_string(),
        serde_json::to_value(&webp_opts).unwrap(),
    );
    task.source_size = 500_000;
    let size = process_image(&task, CancellationToken::new(), |_| {})
        .await
        .unwrap();
    assert!(size > 0);
    let out_meta = inspect_image_metadata(&out_webp.to_string_lossy()).unwrap();
    assert_eq!(out_meta.width, 128);
    assert_eq!(out_meta.height, 64);
    assert_eq!(out_meta.format, "webp");

    // Target-size binary search in memory
    let mut target_opts = default_image_options();
    target_opts.format = "jpeg".into();
    target_opts.compression_mode = "targetSize".into();
    target_opts.target_size_kb = 10;
    let out_jpg = dir.path().join("out.jpg");
    let mut task_jpg = sample_task(
        TaskKind::Image,
        src.to_string_lossy().to_string(),
        out_jpg.to_string_lossy().to_string(),
        serde_json::to_value(&target_opts).unwrap(),
    );
    task_jpg.source_size = 500_000;
    let jpg_size = process_image(&task_jpg, CancellationToken::new(), |_| {})
        .await
        .unwrap();
    assert!(jpg_size <= 10 * 1024);
}

#[tokio::test]
async fn pure_rust_pdf_probe_to_image_and_lossy_compress() {
    let dir = tempdir().unwrap();
    let pdf_path = dir.path().join("sample.pdf");

    // Build a minimal valid 1-page PDF with pdf-writer
    let mut writer = PdfWriter::new();
    let catalog_id = Ref::new(1);
    let page_tree_id = Ref::new(2);
    let page_id = Ref::new(3);
    let content_id = Ref::new(4);
    writer.catalog(catalog_id).pages(page_tree_id);
    writer.pages(page_tree_id).kids([page_id]).count(1);
    let mut content = Content::new();
    content.set_fill_rgb(0.2, 0.4, 0.8);
    content.rect(20.0, 20.0, 160.0, 60.0);
    content.fill_nonzero();
    writer.stream(content_id, &content.finish());
    let mut page = writer.page(page_id);
    page.parent(page_tree_id);
    page.media_box(Rect::new(0.0, 0.0, 200.0, 100.0));
    page.contents(content_id);
    page.finish();
    fs::write(&pdf_path, writer.finish()).unwrap();

    let probe = probe_pdf(&pdf_path.to_string_lossy(), CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(probe.page_count, 1);
    assert_eq!(probe.width, 200);
    assert_eq!(probe.height, 100);

    // Render to PNG
    let img_dir = dir.path().join("rendered");
    let page1_png = img_dir.join("page_001.png");
    let mut to_img_opts = default_pdf_options();
    to_img_opts.operation = "toImage".into();
    to_img_opts.dpi = 72;
    to_img_opts.image_format = "png".into();
    let mut task_img = sample_task(
        TaskKind::Pdf,
        pdf_path.to_string_lossy().to_string(),
        img_dir.to_string_lossy().to_string(),
        serde_json::to_value(&to_img_opts).unwrap(),
    );
    task_img.page_numbers = Some(vec![1]);
    task_img.output_paths = Some(vec![page1_png.to_string_lossy().to_string()]);
    let rendered_size = process_pdf(&task_img, CancellationToken::new(), |_| {})
        .await
        .unwrap();
    assert!(rendered_size > 0);
    let png_meta = inspect_image_metadata(&page1_png.to_string_lossy()).unwrap();
    assert_eq!(png_meta.width, 200);
    assert_eq!(png_meta.height, 100);

    // Lossy PDF compress
    let compressed_pdf = dir.path().join("compressed.pdf");
    let mut lossy_opts = default_pdf_options();
    lossy_opts.operation = "compress".into();
    lossy_opts.compression_mode = "lossy".into();
    lossy_opts.compression_dpi = 72;
    lossy_opts.compression_quality = 75;
    let task_lossy = sample_task(
        TaskKind::Pdf,
        pdf_path.to_string_lossy().to_string(),
        compressed_pdf.to_string_lossy().to_string(),
        serde_json::to_value(&lossy_opts).unwrap(),
    );
    let comp_size = process_pdf(&task_lossy, CancellationToken::new(), |_| {})
        .await
        .unwrap();
    assert!(comp_size > 0);
    let comp_probe = probe_pdf(&compressed_pdf.to_string_lossy(), CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(comp_probe.page_count, 1);

    assert!(is_qpdf_success_exit_code(Some(0)));
    assert!(is_qpdf_success_exit_code(Some(3)));
    assert!(!is_qpdf_success_exit_code(Some(2)));
}

#[test]
fn font_presets_and_header_detection_work() {
    assert_eq!(CHINESE_3500.chars().count(), 3500);
    assert_eq!(CHINESE_6500.chars().count(), 6500);
    assert_eq!(CHINESE_8105.chars().count(), 8105);
    assert_eq!(latin_basic_chars().chars().count(), 383);

    let mut opts = default_font_options();
    opts.operation = "subset".into();
    opts.subset_mode = "custom".into();
    opts.subset_include_latin = false;
    opts.subset_text = Some("测试测试A".into());
    assert_eq!(resolve_font_subset_text(&opts).unwrap(), "测试A");

    let dir = tempdir().unwrap();
    let ttf_header = dir.path().join("fake.ttf");
    fs::write(&ttf_header, b"\x00\x01\x00\x00\x00\x01\x00\x00\x00\x00\x00\x00").unwrap();
    let support = read_font_format_support(&ttf_header.to_string_lossy(), None).unwrap();
    assert!(!support.collection);
    assert_eq!(support.formats, vec!["ttf", "woff", "woff2"]);

    let otf_header = dir.path().join("fake.otf");
    fs::write(&otf_header, b"OTTO\x00\x01\x00\x00\x00\x00\x00\x00").unwrap();
    let otf_support = read_font_format_support(&otf_header.to_string_lossy(), None).unwrap();
    assert_eq!(otf_support.formats, vec!["otf", "woff", "woff2"]);
}

#[test]
fn video_audio_and_sprite_command_builders_produce_valid_args() {
    let vid_opts = default_video_options();
    let vid_task = sample_task(
        TaskKind::Video,
        "/tmp/in.mp4".into(),
        "/tmp/out.mp4".into(),
        serde_json::to_value(&vid_opts).unwrap(),
    );
    let vid_args = build_video_args(&vid_task, &vid_opts, Some("h264"), None).unwrap();
    assert!(vid_args.contains(&"libx264".to_string()));
    assert!(vid_args.contains(&"+faststart".to_string()));

    let mut aud_opts = default_audio_options();
    aud_opts.normalize_loudness = true;
    aud_opts.channels = "mono".into();
    let aud_task = sample_task(
        TaskKind::Audio,
        "/tmp/in.wav".into(),
        "/tmp/out.mp3".into(),
        serde_json::to_value(&aud_opts).unwrap(),
    );
    let aud_args = build_audio_args(&aud_task, &aud_opts);
    assert!(aud_args.contains(&"libmp3lame".to_string()));
    assert!(aud_args.contains(&"loudnorm=I=-16:LRA=11:TP=-1.5".to_string()));
    assert!(aud_args.contains(&"1".to_string()));

    let spr_opts = default_sprite_options();
    let probe = VideoProbe {
        duration: 20.0,
        video_codec: "h264".into(),
        width: Some(1920),
        height: Some(1080),
        format: Some("mp4".into()),
        frame_count: None,
    };
    let plan = create_sprite_plan(&spr_opts, &probe).unwrap();
    assert_eq!(plan.frame_count, 10);
    assert_eq!(plan.sheet_count, 1);
    let spr_task = sample_task(
        TaskKind::Sprite,
        "/tmp/in.mp4".into(),
        "/tmp/out".into(),
        serde_json::to_value(&spr_opts).unwrap(),
    );
    let spr_args = build_sprite_args(&spr_task, &spr_opts, &plan, 0, "/tmp/out/sheet_1.png");
    assert!(spr_args.iter().any(|a| a.contains("tile=10x1")));
}
