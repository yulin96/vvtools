use std::fs;
use std::io::Cursor;

use image::{DynamicImage, ImageDecoder, ImageReader, RgbImage, RgbaImage};
use img_parts::jpeg::Jpeg;
use img_parts::png::Png;
use img_parts::webp::WebP;
use img_parts::{Bytes, ImageEXIF, ImageICC};
use pdf_writer::{Content, Finish, Pdf as PdfWriter, Rect, Ref};
use read_fonts::tables::glyf::CurvePoint;
use read_fonts::{FontRef, TableProvider};
use skrifa::MetadataProvider;
use tempfile::tempdir;
use tokio_util::sync::CancellationToken;
use write_fonts::FontBuilder;
use write_fonts::tables::cmap::Cmap;
use write_fonts::tables::glyf::{
    Anchor, Bbox, Component, ComponentFlags, CompositeGlyph, Contour, GlyfLocaBuilder, Glyph,
    SimpleGlyph, Transform,
};
use write_fonts::tables::head::Head;
use write_fonts::tables::hhea::Hhea;
use write_fonts::tables::hmtx::{Hmtx, LongMetric};
use write_fonts::tables::maxp::Maxp;
use write_fonts::tables::name::{Name, NameRecord};
use write_fonts::tables::os2::Os2;
use write_fonts::tables::post::Post;
use write_fonts::types::{F2Dot14, FWord, GlyphId, NameId, UfWord};

use vvtools_lib::constants::{
    CHINESE_3500, CHINESE_6500, CHINESE_8105, default_audio_options, default_font_options,
    default_image_options, default_pdf_options, default_sprite_options, default_video_options,
    latin_basic_chars,
};
use vvtools_lib::media::audio::build_audio_args;
use vvtools_lib::media::errors::MediaError;
use vvtools_lib::media::font::{
    decode_to_sfnt, encode_from_sfnt, inspect_font_file, process_font, read_font_format_support,
    resolve_font_subset_text,
};
use vvtools_lib::media::font_edit::apply_font_edits;
use vvtools_lib::media::image::{encode_image_buffer, inspect_image_metadata, process_image};
use vvtools_lib::media::pdf::{is_qpdf_success_exit_code, probe_pdf, process_pdf};
use vvtools_lib::media::sprite::{build_sprite_args, create_sprite_plan};
use vvtools_lib::media::video::{VideoProbe, build_video_args};
use vvtools_lib::types::{FontEditValues, MediaTask, TaskKind, TaskStatus};

fn sample_task(kind: TaskKind, src: String, dst: String, options: serde_json::Value) -> MediaTask {
    let source_size = fs::metadata(&src).map(|m| m.len()).unwrap_or(10_000);
    MediaTask {
        combined_sources: Vec::new(),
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
        max_raster_pixels: None,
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
async fn larger_image_is_skipped_only_when_the_format_is_unchanged() {
    let dir = tempdir().unwrap();
    let src = dir.path().join("source.jpeg");
    let img = DynamicImage::ImageRgb8(RgbImage::from_fn(96, 96, |x, y| {
        image::Rgb([(x * 23) as u8, (y * 37) as u8, (x * y) as u8])
    }));
    fs::write(&src, encode_image_buffer(&img, "jpeg", 15, None).unwrap()).unwrap();

    for format in ["original", "jpeg", "png"] {
        let dst = dir.path().join(if format == "png" { "out.png" } else { "out.jpg" });
        let mut options = default_image_options();
        options.format = format.into();
        options.quality = 100;
        let task = sample_task(
            TaskKind::Image,
            src.to_string_lossy().into_owned(),
            dst.to_string_lossy().into_owned(),
            serde_json::to_value(options).unwrap(),
        );
        let result = process_image(&task, CancellationToken::new(), |_| {}).await;
        if format == "png" {
            let size = result.unwrap();
            assert!(size > task.source_size);
            assert_eq!(fs::metadata(&dst).unwrap().len(), size);
            assert_eq!(
                inspect_image_metadata(&task.output_path)
                    .await
                    .unwrap()
                    .format,
                "png"
            );
        } else {
            assert!(matches!(
                result,
                Err(MediaError::Skipped { output_size: Some(size), .. }) if size > task.source_size
            ));
            assert!(!dst.exists());
        }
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

    let meta = inspect_image_metadata(&src.to_string_lossy())
        .await
        .unwrap();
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
    let out_meta = inspect_image_metadata(&out_webp.to_string_lossy())
        .await
        .unwrap();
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
    assert_eq!(probe.width, 200.0);
    assert_eq!(probe.height, 100.0);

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
    let png_meta = inspect_image_metadata(&page1_png.to_string_lossy())
        .await
        .unwrap();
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

fn build_exif_with_orientation(orientation: u16, little_endian: bool) -> Vec<u8> {
    let mut buf = Vec::new();
    let push_u16 = |b: &mut Vec<u8>, v: u16| {
        if little_endian {
            b.extend_from_slice(&v.to_le_bytes());
        } else {
            b.extend_from_slice(&v.to_be_bytes());
        }
    };
    let push_u32 = |b: &mut Vec<u8>, v: u32| {
        if little_endian {
            b.extend_from_slice(&v.to_le_bytes());
        } else {
            b.extend_from_slice(&v.to_be_bytes());
        }
    };

    if little_endian {
        buf.extend_from_slice(b"II");
    } else {
        buf.extend_from_slice(b"MM");
    }
    push_u16(&mut buf, 42);
    push_u32(&mut buf, 8); // IFD0 offset

    // IFD0: 2 entries -> Make (0x010F), Orientation (0x0112)
    push_u16(&mut buf, 2);
    let make_offset = 8 + 2 + 2 * 12 + 4; // 38
    // Entry 1: Make (ASCII, len 7 = "VVTest\0")
    push_u16(&mut buf, 0x010F);
    push_u16(&mut buf, 2);
    push_u32(&mut buf, 7);
    push_u32(&mut buf, make_offset as u32);
    // Entry 2: Orientation (SHORT, count 1)
    push_u16(&mut buf, 0x0112);
    push_u16(&mut buf, 3);
    push_u32(&mut buf, 1);
    push_u16(&mut buf, orientation);
    push_u16(&mut buf, 0);
    // Next IFD offset = 0
    push_u32(&mut buf, 0);
    // Make string value
    buf.extend_from_slice(b"VVTest\0");
    buf
}

fn make_rect_glyph(x0: i16, y0: i16, x1: i16, y1: i16) -> SimpleGlyph {
    let contour = Contour::from(vec![
        CurvePoint::on_curve(x0, y0),
        CurvePoint::on_curve(x1, y0),
        CurvePoint::on_curve(x1, y1),
        CurvePoint::on_curve(x0, y1),
    ]);
    let mut sg = SimpleGlyph {
        bbox: Bbox::default(),
        contours: vec![contour],
        instructions: Vec::new(),
        overlaps: false,
    };
    sg.recompute_bounding_box();
    sg
}

fn build_synthetic_ttf(family: &str, subfamily: &str, mac_only_names: bool) -> Vec<u8> {
    let notdef = make_rect_glyph(50, 0, 450, 600);
    let glyph_a = make_rect_glyph(40, 0, 460, 620);
    let glyph_b = make_rect_glyph(100, 650, 240, 760);

    // Composite C = A at (0,0) + B at (150, 80)
    let mut comp_c = CompositeGlyph::new(
        Component::new(
            GlyphId::new(1),
            Anchor::Offset { x: 0, y: 0 },
            Transform::default(),
            ComponentFlags::default(),
        ),
        glyph_a.bbox,
    );
    comp_c.add_component(
        Component::new(
            GlyphId::new(2),
            Anchor::Offset { x: 150, y: 80 },
            Transform::default(),
            ComponentFlags::default(),
        ),
        Bbox {
            x_min: glyph_b.bbox.x_min + 150,
            y_min: glyph_b.bbox.y_min + 80,
            x_max: glyph_b.bbox.x_max + 150,
            y_max: glyph_b.bbox.y_max + 80,
        },
    );

    // Composite D = mirrored/scaled B (xx=-1, yy=0.5) at (500, 200) + nested C at (60, -30)
    let mut comp_d = CompositeGlyph::new(
        Component::new(
            GlyphId::new(2),
            Anchor::Offset { x: 500, y: 200 },
            Transform {
                xx: F2Dot14::from_f32(-1.0),
                yx: F2Dot14::from_f32(0.0),
                xy: F2Dot14::from_f32(0.0),
                yy: F2Dot14::from_f32(0.5),
            },
            ComponentFlags::default(),
        ),
        Bbox {
            x_min: 260,
            y_min: 525,
            x_max: 400,
            y_max: 580,
        },
    );
    comp_d.add_component(
        Component::new(
            GlyphId::new(3),
            Anchor::Offset { x: 60, y: -30 },
            Transform::default(),
            ComponentFlags::default(),
        ),
        Bbox {
            x_min: comp_c.bbox.x_min + 60,
            y_min: comp_c.bbox.y_min - 30,
            x_max: comp_c.bbox.x_max + 60,
            y_max: comp_c.bbox.y_max - 30,
        },
    );

    let mut glyf_builder = GlyfLocaBuilder::new();
    for g in [
        Glyph::Simple(notdef.clone()),
        Glyph::Simple(glyph_a.clone()),
        Glyph::Simple(glyph_b.clone()),
        Glyph::Composite(comp_c.clone()),
        Glyph::Composite(comp_d.clone()),
    ] {
        glyf_builder.add_glyph(&g).unwrap();
    }
    let (glyf, loca, loca_format) = glyf_builder.build();

    let mut head = Head::default();
    head.units_per_em = 1000;
    head.index_to_loc_format = match loca_format {
        write_fonts::tables::loca::LocaFormat::Short => 0,
        write_fonts::tables::loca::LocaFormat::Long => 1,
    };
    head.x_min = 40;
    head.y_min = -30;
    head.x_max = 520;
    head.y_max = 840;

    let mut hhea = Hhea::default();
    hhea.ascender = FWord::new(800);
    hhea.descender = FWord::new(-200);
    hhea.advance_width_max = UfWord::new(600);
    hhea.number_of_h_metrics = 5;

    let mut maxp = Maxp::new(5);
    maxp.max_points = Some(4);
    maxp.max_contours = Some(1);
    maxp.max_composite_points = Some(12);
    maxp.max_composite_contours = Some(3);
    maxp.max_zones = Some(1);
    maxp.max_twilight_points = Some(0);
    maxp.max_storage = Some(0);
    maxp.max_function_defs = Some(0);
    maxp.max_instruction_defs = Some(0);
    maxp.max_stack_elements = Some(0);
    maxp.max_size_of_instructions = Some(0);
    maxp.max_component_elements = Some(2);
    maxp.max_component_depth = Some(2);

    let hmtx = Hmtx::new(
        vec![
            LongMetric::new(500, 50),
            LongMetric::new(520, 40),
            LongMetric::new(350, 100),
            LongMetric::new(560, 40),
            LongMetric::new(600, 100),
        ],
        Vec::new(),
    );

    let cmap = Cmap::from_mappings([
        ('A', GlyphId::new(1)),
        ('B', GlyphId::new(2)),
        ('C', GlyphId::new(3)),
        ('D', GlyphId::new(4)),
    ])
    .unwrap();

    let full_name = format!("{family} {subfamily}");
    let ps_name = format!("{family}-{subfamily}").replace(' ', "");
    let mut name_records = Vec::new();
    let entries = [
        (NameId::FAMILY_NAME, family.to_string()),
        (NameId::SUBFAMILY_NAME, subfamily.to_string()),
        (NameId::FULL_NAME, full_name),
        (NameId::POSTSCRIPT_NAME, ps_name),
    ];
    for (name_id, text) in &entries {
        name_records.push(NameRecord::new(1, 0, 0, *name_id, text.clone().into()));
        if !mac_only_names {
            name_records.push(NameRecord::new(3, 1, 0x0409, *name_id, text.clone().into()));
        }
    }
    let name = Name::new(name_records);

    let mut os2 = Os2::default();
    os2.s_typo_ascender = 800;
    os2.s_typo_descender = -200;
    os2.us_win_ascent = 850;
    os2.us_win_descent = 200;

    let post = Post::new_v2([".notdef", "A", "B", "C", "D"]);

    let mut fb = FontBuilder::new();
    fb.add_table(&head).unwrap();
    fb.add_table(&hhea).unwrap();
    fb.add_table(&maxp).unwrap();
    fb.add_table(&os2).unwrap();
    fb.add_table(&hmtx).unwrap();
    fb.add_table(&cmap).unwrap();
    fb.add_table(&glyf).unwrap();
    fb.add_table(&loca).unwrap();
    fb.add_table(&name).unwrap();
    fb.add_table(&post).unwrap();
    fb.build()
}

fn build_ttc(fonts: &[Vec<u8>]) -> Vec<u8> {
    let header_len = 12 + 4 * fonts.len();
    let mut out = Vec::new();
    out.extend_from_slice(b"ttcf");
    out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    out.extend_from_slice(&(fonts.len() as u32).to_be_bytes());

    let mut offsets = Vec::with_capacity(fonts.len());
    let mut cursor = header_len;
    for f in fonts {
        offsets.push(cursor as u32);
        cursor += (f.len() + 3) & !3;
    }
    for off in &offsets {
        out.extend_from_slice(&off.to_be_bytes());
    }

    // Patch each SFNT's table record offsets to be relative to start of TTC file
    for (idx, f) in fonts.iter().enumerate() {
        let mut patched = f.clone();
        let base = offsets[idx];
        let num_tables = u16::from_be_bytes([patched[4], patched[5]]) as usize;
        for t in 0..num_tables {
            let rec_off = 12 + t * 16 + 8;
            let orig = u32::from_be_bytes(patched[rec_off..rec_off + 4].try_into().unwrap());
            let shifted = orig + base;
            patched[rec_off..rec_off + 4].copy_from_slice(&shifted.to_be_bytes());
        }
        out.extend_from_slice(&patched);
        while out.len() % 4 != 0 {
            out.push(0);
        }
    }
    out
}

#[test]
fn transparent_png_quality_controls_palette_and_output_size() {
    let mut rgba = RgbaImage::new(256, 128);
    let mut seed: u32 = 0x1234_5678;
    for (x, y, px) in rgba.enumerate_pixels_mut() {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let jitter = ((seed >> 24) as i32 % 25) - 12;
        let alpha = if x < 32 {
            0
        } else if x > 224 {
            255
        } else {
            (((x - 32) * 255 / 192) as i32 + jitter).clamp(1, 254) as u8
        };
        let r = ((x as i32 + jitter * 2).clamp(0, 255)) as u8;
        let g = ((y as i32 * 2 + jitter * 2).clamp(0, 255)) as u8;
        let b = ((((x + y) as i32 / 2) - jitter * 2).clamp(0, 255)) as u8;
        *px = image::Rgba([r, g, b, alpha]);
    }
    let img = DynamicImage::ImageRgba8(rgba);

    let q5 = encode_image_buffer(&img, "png", 5, None).unwrap();
    let q95 = encode_image_buffer(&img, "png", 95, None).unwrap();
    let q100 = encode_image_buffer(&img, "png", 100, None).unwrap();

    assert_ne!(q5, q95, "transparent PNG quality 5 and 95 must differ");
    assert!(
        q5.len() < q95.len(),
        "quality 5 ({}) should be smaller than quality 95 ({})",
        q5.len(),
        q95.len()
    );
    assert!(
        q95.len() < q100.len(),
        "quality 95 ({}) should be smaller than lossless 100 ({})",
        q95.len(),
        q100.len()
    );

    // Both outputs must remain valid transparent PNGs preserving transparent, semi-transparent, and opaque pixels
    for (label, bytes) in [("q5", &q5), ("q95", &q95)] {
        let decoded = image::load_from_memory(bytes).unwrap().to_rgba8();
        assert_eq!(decoded.dimensions(), (256, 128), "{label} dimensions");
        assert!(decoded.pixels().any(|p| p[3] == 0), "{label} must keep fully transparent pixels");
        assert!(
            decoded.pixels().any(|p| p[3] > 0 && p[3] < 255),
            "{label} must keep semi-transparent pixels"
        );
        assert!(decoded.pixels().any(|p| p[3] == 255), "{label} must keep opaque pixels");
    }
}

#[tokio::test]
async fn exif_orientation_is_normalized_when_keeping_all_metadata() {
    let dir = tempdir().unwrap();
    // Raw 64x32 image with bright red block in top-left corner and blue elsewhere.
    // With EXIF Orientation = 6 (90 deg CW), the displayed image is 32x64 with red at top-right.
    let mut raw_img = RgbImage::new(64, 32);
    for (x, y, px) in raw_img.enumerate_pixels_mut() {
        *px = if x < 16 && y < 16 {
            image::Rgb([240, 20, 20])
        } else {
            image::Rgb([20, 60, 220])
        };
    }
    let raw_jpg = encode_image_buffer(&DynamicImage::ImageRgb8(raw_img), "jpeg", 95, None).unwrap();
    let mut jpeg_container = Jpeg::from_bytes(Bytes::from(raw_jpg)).unwrap();
    jpeg_container.set_exif(Some(Bytes::from(build_exif_with_orientation(6, true))));
    let mut src_bytes = Vec::new();
    jpeg_container.encoder().write_to(&mut src_bytes).unwrap();
    let src_path = dir.path().join("rotated.jpg");
    fs::write(&src_path, &src_bytes).unwrap();

    for (fmt, ext) in [("jpeg", "jpg"), ("png", "png"), ("webp", "webp"), ("avif", "avif")] {
        let out_path = dir.path().join(format!("out.{ext}"));
        let mut opts = default_image_options();
        opts.format = fmt.into();
        opts.quality = 90;
        opts.metadata_mode = "all".into();
        let mut task = sample_task(
            TaskKind::Image,
            src_path.to_string_lossy().to_string(),
            out_path.to_string_lossy().to_string(),
            serde_json::to_value(&opts).unwrap(),
        );
        task.source_size = 10_000_000;
        process_image(&task, CancellationToken::new(), |_| {})
            .await
            .unwrap();

        let out_bytes = fs::read(&out_path).unwrap();
        if fmt != "avif" {
            let reader = ImageReader::new(Cursor::new(&out_bytes))
                .with_guessed_format()
                .unwrap();
            let mut decoder = reader.into_decoder().unwrap();
            let (raw_w, raw_h) = decoder.dimensions();
            let orientation = decoder.orientation().unwrap();
            assert_eq!(
                (raw_w, raw_h),
                (32, 64),
                "{fmt} physical pixels should already be rotated to 32x64"
            );
            assert_eq!(
                orientation,
                image::metadata::Orientation::NoTransforms,
                "{fmt} EXIF orientation must be reset to 1 to avoid double rotation"
            );

            let extracted_exif = match fmt {
                "jpeg" => Jpeg::from_bytes(Bytes::from(out_bytes.clone())).unwrap().exif(),
                "png" => Png::from_bytes(Bytes::from(out_bytes.clone())).unwrap().exif(),
                "webp" => WebP::from_bytes(Bytes::from(out_bytes.clone())).unwrap().exif(),
                _ => None,
            }
            .expect("EXIF must still be preserved in metadata_mode=all");
            assert!(
                extracted_exif.windows(6).any(|w| w == b"VVTest"),
                "{fmt} should preserve non-orientation EXIF fields"
            );
        } else {
            // AVIF embeds normalized EXIF (orientation reset to 1)
            assert!(
                out_bytes.windows(4).any(|w| w == b"Exif"),
                "AVIF must include Exif item"
            );
            assert!(
                out_bytes.windows(6).any(|w| w == b"VVTest"),
                "AVIF EXIF must retain Make tag"
            );
            // Verify orientation tag value in embedded TIFF is 1, not 6
            let tiff_pos = out_bytes
                .windows(4)
                .position(|w| w == b"II*\0")
                .expect("AVIF must contain TIFF EXIF header");
            let tiff = &out_bytes[tiff_pos..];
            // Entry 2 is at offset 8 + 2 + 12 = 22, value at 22 + 8 = 30
            assert_eq!(u16::from_le_bytes([tiff[30], tiff[31]]), 1);
        }
    }
}

#[tokio::test]
async fn avif_export_preserves_icc_and_exif_by_metadata_mode() {
    let dir = tempdir().unwrap();
    let mut img = RgbImage::new(64, 64);
    for (x, y, px) in img.enumerate_pixels_mut() {
        *px = image::Rgb([(x * 4) as u8, (y * 4) as u8, 128]);
    }
    let raw_jpg = encode_image_buffer(&DynamicImage::ImageRgb8(img), "jpeg", 95, None).unwrap();
    let fake_icc = b"TEST_ICC_PROFILE_PAYLOAD_0123456789ABCDEF".to_vec();
    let fake_exif = build_exif_with_orientation(1, false);

    let mut jpeg = Jpeg::from_bytes(Bytes::from(raw_jpg)).unwrap();
    jpeg.set_icc_profile(Some(Bytes::from(fake_icc.clone())));
    jpeg.set_exif(Some(Bytes::from(fake_exif.clone())));
    let mut src_bytes = Vec::new();
    jpeg.encoder().write_to(&mut src_bytes).unwrap();
    let src_path = dir.path().join("with_meta.jpg");
    fs::write(&src_path, &src_bytes).unwrap();

    for (mode, expect_icc, expect_exif) in [
        ("all", true, true),
        ("icc", true, false),
        ("strip", false, false),
    ] {
        let out_path = dir.path().join(format!("out_{mode}.avif"));
        let mut opts = default_image_options();
        opts.format = "avif".into();
        opts.quality = 80;
        opts.metadata_mode = mode.into();
        let mut task = sample_task(
            TaskKind::Image,
            src_path.to_string_lossy().to_string(),
            out_path.to_string_lossy().to_string(),
            serde_json::to_value(&opts).unwrap(),
        );
        task.source_size = 10_000_000;
        process_image(&task, CancellationToken::new(), |_| {})
            .await
            .unwrap();

        let avif = fs::read(&out_path).unwrap();
        let has_colr_prof = avif.windows(8).any(|w| w == b"colrprof");
        let has_icc = avif
            .windows(fake_icc.len())
            .any(|w| w == fake_icc.as_slice());
        let has_exif = avif.windows(6).any(|w| w == b"VVTest");
        assert_eq!(has_colr_prof, expect_icc, "mode={mode} colr('prof')");
        assert_eq!(has_icc, expect_icc, "mode={mode} ICC payload");
        assert_eq!(has_exif, expect_exif, "mode={mode} EXIF payload");
    }
}

#[tokio::test]
async fn woff2_decode_ttc_split_names_composite_edit_and_empty_subset() {
    let dir = tempdir().unwrap();
    let ttf_regular = build_synthetic_ttf("MenloTest", "Regular", true);
    let ttf_bold = build_synthetic_ttf("MenloTest", "Bold", true);

    // 1. WOFF2 round-trip decode & convert
    let woff2_bytes = encode_from_sfnt(&ttf_regular, "woff2").unwrap();
    let decoded_sfnt = decode_to_sfnt(&woff2_bytes).unwrap();
    let decoded_font = FontRef::new(&decoded_sfnt).unwrap();
    assert_eq!(decoded_font.maxp().unwrap().num_glyphs(), 5);
    assert!(decoded_font.charmap().map('A' as u32).is_some());
    assert!(decoded_font.charmap().map('D' as u32).is_some());

    // 2. TTC split preserves Mac-only legacy font names on every face
    let ttc_bytes = build_ttc(&[ttf_regular.clone(), ttf_bold.clone()]);
    let ttc_path = dir.path().join("menlo_test.ttc");
    fs::write(&ttc_path, &ttc_bytes).unwrap();

    for (idx, expected_subfamily, expected_ps) in [
        (0u32, "Regular", "MenloTest-Regular"),
        (1u32, "Bold", "MenloTest-Bold"),
    ] {
        let out_ttf = dir.path().join(format!("split_{idx}.ttf"));
        let mut opts = default_font_options();
        opts.operation = "splitCollection".into();
        opts.output_format = "ttf".into();
        let mut task = sample_task(
            TaskKind::Font,
            ttc_path.to_string_lossy().to_string(),
            out_ttf.to_string_lossy().to_string(),
            serde_json::to_value(&opts).unwrap(),
        );
        task.font_index = Some(idx);
        process_font(&task, CancellationToken::new(), |_| {})
            .await
            .unwrap();

        let inspected = inspect_font_file(&out_ttf.to_string_lossy(), String::new()).unwrap();
        assert_eq!(inspected.family_name, "MenloTest");
        assert_eq!(inspected.subfamily_name, expected_subfamily);
        assert_eq!(inspected.postscript_name, expected_ps);
    }

    // 3. Font editing scales/skews/offsets composite glyphs accurately
    let src_font = FontRef::new(&ttf_regular).unwrap();
    let edits = FontEditValues {
        units_per_em: 1000,
        offset_x: 40.0,
        offset_y: -25.0,
        scale_x: 1.25,
        scale_y: 0.85,
        skew_x: 10.0,
        advance_width_delta: 20.0,
        ascent: 800,
        descent: -200,
        line_gap: 0,
        x_height: 500,
        cap_height: 700,
    };
    let edited_bytes = apply_font_edits(&src_font, &edits).unwrap();
    let edited_font = FontRef::new(&edited_bytes).unwrap();
    let edited_loca = edited_font.loca(None).unwrap();
    let edited_glyf = edited_font.glyf().unwrap();

    // Check composite C (gid 3): second component originally had offset (150, 80)
    let skew = (edits.skew_x * std::f64::consts::PI / 180.0).tan();
    let comp_c = match edited_loca.get_glyf(GlyphId::new(3), &edited_glyf).unwrap().unwrap() {
        read_fonts::tables::glyf::Glyph::Composite(c) => c,
        _ => panic!("gid 3 should remain composite"),
    };
    let c_components: Vec<_> = comp_c.components().collect();
    assert_eq!(c_components.len(), 2);
    assert_eq!(c_components[0].anchor, Anchor::Offset { x: 0, y: 0 });
    let expected_dx = (150.0 * edits.scale_x + 80.0 * edits.scale_y * skew).round() as i16;
    let expected_dy = (80.0 * edits.scale_y).round() as i16;
    assert_eq!(
        c_components[1].anchor,
        Anchor::Offset {
            x: expected_dx,
            y: expected_dy,
        }
    );

    // Check composite D (gid 4) has transformed bbox matching actual outline bounds (including nested composite)
    let comp_d = match edited_loca.get_glyf(GlyphId::new(4), &edited_glyf).unwrap().unwrap() {
        read_fonts::tables::glyf::Glyph::Composite(c) => c,
        _ => panic!("gid 4 should remain composite"),
    };
    // Verify via skrifa outline extraction that every transformed point in composite C and D matches A*orig + t
    let orig_outlines = skrifa::OutlineGlyphCollection::new(&src_font);
    let edit_outlines = skrifa::OutlineGlyphCollection::new(&edited_font);
    struct BoundsPen {
        min_x: f32,
        min_y: f32,
        max_x: f32,
        max_y: f32,
        pts: Vec<(f32, f32)>,
    }
    impl BoundsPen {
        fn new() -> Self {
            Self {
                min_x: f32::INFINITY,
                min_y: f32::INFINITY,
                max_x: f32::NEG_INFINITY,
                max_y: f32::NEG_INFINITY,
                pts: Vec::new(),
            }
        }
        fn push(&mut self, x: f32, y: f32) {
            self.min_x = self.min_x.min(x);
            self.min_y = self.min_y.min(y);
            self.max_x = self.max_x.max(x);
            self.max_y = self.max_y.max(y);
            self.pts.push((x, y));
        }
    }
    impl skrifa::outline::OutlinePen for BoundsPen {
        fn move_to(&mut self, x: f32, y: f32) {
            self.push(x, y);
        }
        fn line_to(&mut self, x: f32, y: f32) {
            self.push(x, y);
        }
        fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
            self.push(cx, cy);
            self.push(x, y);
        }
        fn curve_to(&mut self, c0x: f32, c0y: f32, c1x: f32, c1y: f32, x: f32, y: f32) {
            self.push(c0x, c0y);
            self.push(c1x, c1y);
            self.push(x, y);
        }
        fn close(&mut self) {}
    }

    for gid in [3u32, 4u32] {
        let mut orig_pen = BoundsPen::new();
        orig_outlines
            .get(GlyphId::new(gid))
            .unwrap()
            .draw(skrifa::outline::DrawSettings::unhinted(skrifa::instance::Size::unscaled(), skrifa::instance::LocationRef::default()), &mut orig_pen)
            .unwrap();
        let mut edit_pen = BoundsPen::new();
        edit_outlines
            .get(GlyphId::new(gid))
            .unwrap()
            .draw(skrifa::outline::DrawSettings::unhinted(skrifa::instance::Size::unscaled(), skrifa::instance::LocationRef::default()), &mut edit_pen)
            .unwrap();
        assert_eq!(orig_pen.pts.len(), edit_pen.pts.len());
        for (&(ox, oy), &(ex, ey)) in orig_pen.pts.iter().zip(edit_pen.pts.iter()) {
            let ty = (oy as f64) * edits.scale_y + edits.offset_y;
            let tx = (ox as f64) * edits.scale_x + (oy as f64) * edits.scale_y * skew + edits.offset_x;
            assert!(
                (ex as f64 - tx).abs() <= 2.5 && (ey as f64 - ty).abs() <= 2.5,
                "gid {gid} point mismatch: orig=({ox},{oy}) expected=({tx:.1},{ty:.1}) got=({ex},{ey})"
            );
        }
    }
    assert!((comp_d.x_min() as f32 - {
        let mut p = BoundsPen::new();
        edit_outlines.get(GlyphId::new(4)).unwrap().draw(skrifa::outline::DrawSettings::unhinted(skrifa::instance::Size::unscaled(), skrifa::instance::LocationRef::default()), &mut p).unwrap();
        p.min_x
    }).abs() <= 2.0);

    // 4. Empty subset (completely unmatched characters) fails with a clear error instead of writing an empty font
    let regular_path = dir.path().join("latin_only.ttf");
    fs::write(&regular_path, &ttf_regular).unwrap();
    let empty_out = dir.path().join("empty_subset.ttf");
    let mut sub_opts = default_font_options();
    sub_opts.operation = "subset".into();
    sub_opts.output_format = "ttf".into();
    sub_opts.subset_mode = "custom".into();
    sub_opts.subset_include_latin = false;
    sub_opts.subset_text = Some("中文测试".into());
    let sub_task = sample_task(
        TaskKind::Font,
        regular_path.to_string_lossy().to_string(),
        empty_out.to_string_lossy().to_string(),
        serde_json::to_value(&sub_opts).unwrap(),
    );
    let err = process_font(&sub_task, CancellationToken::new(), |_| {})
        .await
        .expect_err("unmatched subset must fail");
    match err {
        MediaError::Process { message, .. } => {
            assert!(
                message.contains("不包含任何所选字符"),
                "unexpected error message: {message}"
            );
        }
        other => panic!("expected MediaError::Process, got {other:?}"),
    }
    assert!(
        !empty_out.exists(),
        "empty subset output file must not be created"
    );
}

#[tokio::test]
async fn fractional_pdf_size_matches_rendered_pixels() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("fractional.pdf");
    let mut pdf = PdfWriter::new();
    pdf.catalog(Ref::new(1)).pages(Ref::new(2));
    pdf.pages(Ref::new(2)).kids([Ref::new(3)]).count(1);
    pdf.page(Ref::new(3))
        .parent(Ref::new(2))
        .media_box(Rect::new(0.0, 0.0, 100.75, 120.25));
    fs::write(&path, pdf.finish()).unwrap();
    let mut opts = default_pdf_options();
    opts.operation = "toImage".into();
    opts.dpi = 150;
    opts.image_format = "png".into();
    let request = serde_json::from_value(serde_json::json!({
        "kind":"pdf", "sourcePaths":[path], "outputMode":"source",
        "outputSuffix":"_out", "outputNameTemplate":"{name}-{width}x{height}", "options":opts
    }))
    .unwrap();
    let inspected = vvtools_lib::media::preflight::inspect_tasks(
        &request,
        &Default::default(),
        &Default::default(),
    )
    .await;
    let item = &inspected[0];
    let mut task = sample_task(
        TaskKind::Pdf,
        item.source_path.clone(),
        item.output_path.clone(),
        request.options,
    );
    task.page_numbers = Some(vec![1]);
    task.output_paths = item.output_paths.clone();
    process_pdf(&task, CancellationToken::new(), |_| {})
        .await
        .unwrap();
    let file = &task.output_paths.as_ref().unwrap()[0];
    let (w, h) = image::image_dimensions(file).unwrap();
    assert_eq!((item.output_width, item.output_height), (Some(w), Some(h)));
    assert!(file.ends_with(&format!("fractional-{w}x{h}.png")));
}

#[test]
fn sprite_accepts_ui_limits_and_rejects_oversized_sheets() {
    let mut opts = default_sprite_options();
    opts.margin = 256;
    opts.frames_per_sheet = 10_000;
    let request = serde_json::from_value(serde_json::json!({
        "kind":"sprite", "sourcePaths":[std::env::temp_dir().join("sample.mp4")],
        "outputMode":"source", "outputSuffix":"_out", "options":opts
    }))
    .unwrap();
    vvtools_lib::validation::validate_create_request(request, false).unwrap();
    opts.sampling_mode = "frame".into();
    opts.export_mode = "single".into();
    opts.frame_width = 4096;
    opts.columns = 1;
    let probe = VideoProbe {
        duration: 4000.0,
        video_codec: "h264".into(),
        width: Some(100),
        height: Some(2000),
        format: None,
        frame_count: Some(100_000),
    };
    assert!(create_sprite_plan(&opts, &probe).is_err());
}

#[test]
fn webfont_editability_requires_truetype_outlines() {
    let dir = tempdir().unwrap();
    let ttf = build_synthetic_ttf("Sample", "Regular", true);
    let font = FontRef::new(&ttf).unwrap();
    let mut without_outlines = FontBuilder::new();
    for record in font.table_directory().table_records() {
        let tag = record.tag();
        if tag != write_fonts::types::Tag::new(b"glyf")
            && tag != write_fonts::types::Tag::new(b"loca")
        {
            without_outlines.add_raw(tag, font.data_for_tag(tag).unwrap());
        }
    }
    let path = dir.path().join("sample.woff");
    for (bytes, editable) in [(&ttf, true), (&without_outlines.build(), false)] {
        fs::write(&path, encode_from_sfnt(bytes, "woff").unwrap()).unwrap();
        let info = inspect_font_file(path.to_str().unwrap(), String::new()).unwrap();
        assert_eq!(info.editable, editable);
    }
}

#[tokio::test]
#[ignore = "requires staged qpdf"]
async fn lossless_pdf_can_be_reopened_after_qpdf() {
    let dir = tempdir().unwrap();
    let src = dir.path().join("sample file.pdf");
    let dst = dir.path().join("压缩后.pdf");
    let mut pdf = PdfWriter::new();
    pdf.catalog(Ref::new(1)).pages(Ref::new(2));
    pdf.pages(Ref::new(2)).kids([Ref::new(3)]).count(1);
    pdf.page(Ref::new(3))
        .parent(Ref::new(2))
        .media_box(Rect::new(0.0, 0.0, 200.5, 120.25));
    fs::write(&src, pdf.finish()).unwrap();
    let mut options = default_pdf_options();
    options.operation = "compress".into();
    options.compression_mode = "lossless".into();
    let task = sample_task(
        TaskKind::Pdf,
        src.to_string_lossy().into_owned(),
        dst.to_string_lossy().into_owned(),
        serde_json::to_value(options).unwrap(),
    );
    let size = process_pdf(&task, CancellationToken::new(), |_| {})
        .await
        .unwrap();
    assert_eq!(size, fs::metadata(&dst).unwrap().len());
    let page = probe_pdf(&task.output_path, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(
        (page.page_count, page.width, page.height),
        (1, 200.5, 120.25)
    );
}

#[tokio::test]
async fn downsampling_png_preserves_transparency() {
    let dir = tempdir().unwrap();
    let src = dir.path().join("source.png");
    let dst = dir.path().join("small.png");
    let image = RgbaImage::from_fn(120, 60, |x, _| {
        image::Rgba([30, 40, 50, if x < 60 { 0 } else { 255 }])
    });
    image.save(&src).unwrap();
    let mut options = default_image_options();
    options.format = "png".into();
    options.quality = 100;
    options.resize_mode = "width".into();
    options.width = 60;
    let task = sample_task(
        TaskKind::Image,
        src.to_string_lossy().into_owned(),
        dst.to_string_lossy().into_owned(),
        serde_json::to_value(options).unwrap(),
    );
    process_image(&task, CancellationToken::new(), |_| {})
        .await
        .unwrap();
    let output = image::open(dst).unwrap().into_rgba8();
    assert_eq!(output.dimensions(), (60, 30));
    assert_eq!(output.get_pixel(0, 0)[3], 0);
    assert_eq!(output.get_pixel(59, 29)[3], 255);
}

#[tokio::test]
async fn raster_guard_rejects_enlargement_before_allocating_output() {
    let dir = tempdir().unwrap();
    let src = dir.path().join("small.png");
    RgbImage::new(100, 100).save(&src).unwrap();
    let mut options = default_image_options();
    options.resize_mode = "width".into();
    options.width = 12000;
    options.allow_enlargement = true;
    let request = serde_json::from_value(serde_json::json!({
        "kind":"image","sources":[{"path":src}],"outputMode":"source",
        "outputSuffix":"_out","options":options
    }))
    .unwrap();
    let checked = vvtools_lib::media::preflight::inspect_tasks(
        &request,
        &Default::default(),
        &Default::default(),
    )
    .await;
    assert!(!checked[0].valid, "oversized output passed preflight");
    assert!(checked[0].error.as_deref().unwrap().contains("像素"));
    let out = dir.path().join("output.png");
    let task = sample_task(
        TaskKind::Image,
        src.to_string_lossy().into_owned(),
        out.to_string_lossy().into_owned(),
        request.options,
    );
    let err = process_image(&task, CancellationToken::new(), |_| {})
        .await
        .unwrap_err();
    assert!(err.to_string().contains("像素"), "{err}");
    assert!(!out.exists());
}

#[tokio::test]
async fn raster_guard_checks_only_rendered_pdf_pages_with_the_correct_dpi() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("mixed.pdf");
    let mut pdf = PdfWriter::new();
    pdf.catalog(Ref::new(1)).pages(Ref::new(2));
    pdf.pages(Ref::new(2))
        .kids([Ref::new(3), Ref::new(4)])
        .count(2);
    for (id, side) in [(3, 100.0), (4, 1440.0)] {
        pdf.page(Ref::new(id))
            .parent(Ref::new(2))
            .media_box(Rect::new(0.0, 0.0, side, side));
    }
    fs::write(&path, pdf.finish()).unwrap();
    for (operation, mode, dpi, compression_dpi, selection, error) in [
        ("toImage", "lossless", 600, 72, None, Some("像素")),
        ("toImage", "lossless", 480, 72, None, Some("内存")),
        ("toImage", "lossless", 600, 72, Some(vec![1]), None),
        ("toImage", "lossless", 72, 600, None, None),
        ("compress", "lossy", 72, 600, None, Some("像素")),
        ("compress", "lossy", 600, 72, None, None),
        ("compress", "lossless", 600, 600, None, None),
    ] {
        let mut opts = default_pdf_options();
        opts.operation = operation.into();
        opts.compression_mode = mode.into();
        opts.dpi = dpi;
        opts.compression_dpi = compression_dpi;
        let req = serde_json::from_value(serde_json::json!({
            "kind":"pdf","sourcePaths":[path],"outputMode":"source",
            "outputSuffix":"_out","options":opts,"pageNumbers":selection
        }))
        .unwrap();
        let checked = vvtools_lib::media::preflight::inspect_tasks(
            &req,
            &Default::default(),
            &Default::default(),
        )
        .await;
        let item = &checked[0];
        assert_eq!(
            item.valid,
            error.is_none(),
            "{operation} {mode} {dpi} {compression_dpi} {selection:?} {:?}",
            item.error
        );
        if item.valid {
            let peak = match (operation, mode, selection.is_some()) {
                ("compress", "lossless", _) => None,
                ("toImage", _, true) => Some(833 * 833),
                _ => Some(1440 * 1440),
            };
            assert_eq!(item.max_raster_pixels, peak);
        }
        if let Some(reason) = error {
            let message = item.error.as_deref().unwrap();
            assert!(
                message.contains("第 2 页") && message.contains(reason),
                "{message}"
            );
            let out = dir.path().join("output");
            let mut task = sample_task(
                TaskKind::Pdf,
                path.to_string_lossy().into_owned(),
                out.to_string_lossy().into_owned(),
                req.options,
            );
            task.page_numbers = Some(vec![1, 2]);
            task.output_paths = Some(vec![
                out.join("1.png").to_string_lossy().into_owned(),
                out.join("2.png").to_string_lossy().into_owned(),
            ]);
            let err = process_pdf(&task, CancellationToken::new(), |_| {})
                .await
                .unwrap_err();
            assert_eq!(err.to_string(), message);
            assert!(!out.exists());
        }
    }
}

#[tokio::test]
async fn raster_guard_rejects_huge_headers_before_decoding_pixels() {
    let dir = tempdir().unwrap();
    for (side, reason) in [(12000, "像素"), (9500, "内存")] {
        // Supply a valid PNG header followed by a tiny payload. The guard must
        // run before decoding that payload, without allocating a large bitmap.
        let path = dir.path().join("header.png");
        let mut bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bytes, side, side);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_chunk(png::chunk::IDAT, &[1, 2, 3]).unwrap();
        }
        fs::write(&path, bytes).unwrap();
        let options = default_image_options();
        let req = serde_json::from_value(serde_json::json!({
            "kind":"image","sources":[{"path":path}],"outputMode":"source",
            "outputSuffix":"_out","options":options
        }))
        .unwrap();
        let checked = vvtools_lib::media::preflight::inspect_tasks(
            &req,
            &Default::default(),
            &Default::default(),
        )
        .await;
        let message = checked[0].error.as_deref().unwrap();
        assert!(message.contains(reason), "{message}");
        let out = dir.path().join("out.png");
        let task = sample_task(
            TaskKind::Image,
            path.to_string_lossy().into_owned(),
            out.to_string_lossy().into_owned(),
            req.options,
        );
        let error = process_image(&task, CancellationToken::new(), |_| {})
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), message);
        assert!(!out.exists());
    }
}

#[test]
fn pdf_scheduler_reserves_memory_for_the_largest_rendered_page() {
    use vvtools_lib::services::task_resources::{device_task_budget_from, task_resources};
    let mut opts = default_pdf_options();
    opts.compression_mode = "lossy".into();
    let mut task = sample_task(
        TaskKind::Pdf,
        "input.pdf".into(),
        "out.pdf".into(),
        serde_json::to_value(opts).unwrap(),
    );
    task.source_width = Some(100);
    task.source_height = Some(100);
    let budget = device_task_budget_from(4, 8 << 30);
    let small = task_resources(&task, budget, 1, 4);
    task.max_raster_pixels = Some(36_000_000);
    let large = task_resources(&task, budget, 1, 4);
    assert!(large.memory_bytes > small.memory_bytes);
    assert!(large.memory_bytes >= 36_000_000 * 24);
}

#[tokio::test]
#[ignore = "requires system sips or staged FFmpeg"]
async fn avif_input_can_be_resized_and_reopened() {
    let dir = tempdir().unwrap();
    let src = dir.path().join("原图.avif");
    let img = DynamicImage::ImageRgba8(RgbaImage::from_fn(40, 80, |x, y| {
        image::Rgba([x as u8, y as u8, 66, if x < 20 { 0 } else { 255 }])
    }));
    fs::write(&src, encode_image_buffer(&img, "avif", 90, None).unwrap()).unwrap();
    let path = src.to_string_lossy().into_owned();
    let info = vvtools_lib::media::image::read_static_image_info(&path)
        .await
        .unwrap();
    assert!(info.has_alpha);
    let meta = info.metadata;
    assert_eq!(
        (meta.format.as_str(), meta.width, meta.height),
        ("avif", 40, 80)
    );
    let mut opts = default_image_options();
    opts.resize_mode = "longEdge".into();
    opts.width = 32;
    opts.format = "png".into();
    let out = dir.path().join("out.png");
    let task = sample_task(
        TaskKind::Image,
        path,
        out.to_string_lossy().into_owned(),
        serde_json::json!(opts),
    );
    process_image(&task, CancellationToken::new(), |_| {})
        .await
        .unwrap();
    let image = image::open(out).unwrap().into_rgba8();
    assert_eq!(image.dimensions(), (16, 32));
    assert!(image.get_pixel(0, 0).0[3] < 10);
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn rotated_heif_preflight_and_filename_match_exported_dimensions() {
    use vvtools_lib::media::preflight::inspect_tasks;
    use vvtools_lib::validation::validate_create_request;

    // Both fixtures store 120 × 60 pixels with matching irot and EXIF tags.
    let heic = include_bytes!("fixtures/orientation-6.heic").as_slice();
    let avif = include_bytes!("fixtures/orientation-8.avif").as_slice();
    for (ext, bytes, mode, expected) in [
        ("heic", heic, "width", (60, 120)),
        ("heif", heic, "height", (30, 60)),
        ("avif", avif, "width", (60, 120)),
    ] {
        let dir = tempdir().unwrap();
        let src = dir.path().join(format!("photo.{ext}"));
        fs::write(&src, bytes).unwrap();
        let mut opts = default_image_options();
        opts.format = "jpeg".into();
        opts.resize_mode = mode.into();
        opts.width = 60;
        opts.height = 60;
        let request = serde_json::from_value(serde_json::json!({
            "kind": "image", "sources": [{"path": src}], "outputMode": "source",
            "outputNameTemplate": "{name}_{width}x{height}", "options": opts
        }))
        .unwrap();
        let request = validate_create_request(request, true).unwrap();
        let inspections = inspect_tasks(&request, &Default::default(), &Default::default()).await;
        let item = &inspections[0];
        assert!(item.valid, "{ext}: {:?}", item.error);
        let task = sample_task(
            TaskKind::Image,
            item.source_path.clone(),
            item.output_path.clone(),
            request.options,
        );
        process_image(&task, CancellationToken::new(), |_| {})
            .await
            .unwrap();
        let (w, h) = image::image_dimensions(&item.output_path).unwrap();
        assert_eq!((w, h), expected, "{ext}");
        assert_eq!((item.width, item.height), (Some(60), Some(120)), "{ext}");
        assert_eq!(
            (item.output_width, item.output_height),
            (Some(w), Some(h)),
            "{ext}"
        );
        assert_eq!(
            std::path::Path::new(&item.output_path),
            dir.path().join(format!("photo_{w}x{h}.jpg")),
            "{ext}"
        );
    }
}

#[cfg(target_os = "macos")]
#[tokio::test]
#[ignore = "requires macOS sips with HEIC encoding"]
async fn heic_input_to_jpeg_never_enlarges_a_small_image() {
    use vvtools_lib::media::output_path::get_output_extension;
    use vvtools_lib::media::runtime::hidden_async_command;
    let dir = tempdir().unwrap();
    let src = dir.path().join("photo.heic");
    let original = dir.path().join("photo.png");
    image::RgbImage::new(816, 612).save(&original).unwrap();
    let status = hidden_async_command(&"/usr/bin/sips".into())
        .args(["-s", "format", "heic"])
        .arg(&original)
        .arg("--out")
        .arg(&src)
        .status()
        .await
        .unwrap();
    assert!(status.success());
    let path = src.to_string_lossy().into_owned();
    let meta = inspect_image_metadata(&path).await.unwrap();
    assert_eq!(
        (meta.format.as_str(), meta.width, meta.height),
        ("heic", 816, 612)
    );
    assert_eq!(
        get_output_extension(
            TaskKind::Image,
            &path,
            Some("original"),
            None,
            None,
            None,
            None
        ),
        ".jpg"
    );
    let mut opts = default_image_options();
    opts.resize_mode = "longEdge".into();
    opts.allow_enlargement = true;
    opts.width = 1000;
    let out = dir.path().join("out.jpg");
    let task = sample_task(
        TaskKind::Image,
        path,
        out.to_string_lossy().into_owned(),
        serde_json::json!(opts),
    );
    process_image(&task, CancellationToken::new(), |_| {})
        .await
        .unwrap();
    assert_eq!(image::image_dimensions(out).unwrap(), (816, 612));
}
