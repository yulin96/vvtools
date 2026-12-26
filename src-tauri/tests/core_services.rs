use std::collections::HashSet;
use std::fs;

use tempfile::tempdir;
use vvtools_lib::media::output_commit::{commit_staged_output, create_staging_output_path};
use vvtools_lib::media::output_directory::{is_replaceable_output_directory, mark_output_directory};
use vvtools_lib::media::output_path::{ResolveOutputPathOptions, resolve_output_path};
use vvtools_lib::services::desktop_integration::{mac_workflow, windows_registration};
use vvtools_lib::services::desktop_request::{is_desktop_launch, read_desktop_launch};
use vvtools_lib::services::file_renamer::{inspect_rename_files, inspect_rename_plan, rename_files};
use vvtools_lib::services::settings_store::SettingsStore;
use vvtools_lib::services::task_concurrency::{normalize_concurrency_settings, resolve_task_concurrency};
use vvtools_lib::services::window_state::{WindowBounds, restore_window_bounds};
use vvtools_lib::types::{ConcurrencyMode, RenameFileRequest};

#[test]
fn settings_store_migrates_legacy_global_suffix_and_video_options() {
    let dir = tempdir().unwrap();
    let downloads = dir.path().join("Downloads");
    fs::create_dir_all(&downloads).unwrap();

    let legacy = serde_json::json!({
        "outputSuffix": "_legacy",
        "concurrency": 3,
        "video": { "codec": "copy", "frameRate": "25" }
    });
    fs::write(dir.path().join("settings.json"), legacy.to_string()).unwrap();

    let store = SettingsStore::new(dir.path(), &downloads);
    let settings = store.get();
    assert_eq!(settings.image.output_suffix, "_legacy");
    assert_eq!(settings.video.output_suffix, "_legacy");
    assert_eq!(settings.sprite.output_suffix, "_legacy");
    assert_eq!(settings.audio.output_suffix, "_legacy");
    assert_eq!(settings.pdf.output_suffix, "_legacy");
    assert_eq!(settings.font.output_suffix, "_legacy");
    assert_eq!(settings.video.last_options.codec, "source");
    assert_eq!(settings.video.last_options.format, "source");
    assert_eq!(settings.video.last_options.frame_rate, "custom");
    assert_eq!(settings.video.last_options.custom_frame_rate, 25.0);
    assert_eq!(settings.common.concurrency.mode, ConcurrencyMode::Custom);
    assert_eq!(settings.common.concurrency.custom.image, 3);
    assert_eq!(settings.common.concurrency.custom.video, 2);
}

#[test]
fn settings_store_backs_up_corrupt_file_and_sets_recovery_notice() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("settings.json"), "{invalid json").unwrap();

    let store = SettingsStore::new(dir.path(), dir.path());
    let notice = store.recovery_notice().expect("should report recovery notice");
    assert!(notice.contains("设置文件损坏"));
    let backups: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().contains(".corrupt-"))
        .collect();
    assert_eq!(backups.len(), 1);
}

#[test]
fn window_bounds_clamp_and_recenter_when_offscreen() {
    let primary = WindowBounds {
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    };
    let offscreen = WindowBounds {
        x: 4000,
        y: 2000,
        width: 1200,
        height: 800,
    };
    let restored = restore_window_bounds(Some(offscreen), &[primary], primary, 1040, 680).unwrap();
    assert_eq!(restored.x, (1920 - 1200) / 2);
    assert_eq!(restored.y, (1080 - 800) / 2);
    assert_eq!(restored.width, 1200);
    assert_eq!(restored.height, 800);
}

#[test]
fn file_renamer_swaps_names_two_phase_and_blocks_active_paths() {
    let dir = tempdir().unwrap();
    let a = dir.path().join("a.txt");
    let b = dir.path().join("b.txt");
    fs::write(&a, "alpha").unwrap();
    fs::write(&b, "beta").unwrap();

    let a_str = a.to_string_lossy().to_string();
    let b_str = b.to_string_lossy().to_string();

    let inspected = inspect_rename_files(&[a_str.clone(), b_str.clone()]).unwrap();
    assert_eq!(inspected.files.len(), 2);
    assert!(inspected.rejected.is_empty());

    let requests = vec![
        RenameFileRequest {
            source_path: a_str.clone(),
            target_name: "b.txt".into(),
        },
        RenameFileRequest {
            source_path: b_str.clone(),
            target_name: "a.txt".into(),
        },
    ];

    let mut blocked = HashSet::new();
    blocked.insert(a_str.clone());
    let plan_blocked = inspect_rename_plan(&requests, &blocked, None);
    assert!(!plan_blocked[0].valid);

    let results = rename_files(&requests, &HashSet::new(), None).unwrap();
    assert_eq!(results.len(), 2);
    assert!(results.iter().all(|r| r.renamed));
    assert_eq!(fs::read_to_string(&a).unwrap(), "beta");
    assert_eq!(fs::read_to_string(&b).unwrap(), "alpha");
}

#[test]
fn output_directory_marker_protects_non_vvtools_and_modified_folders() {
    let dir = tempdir().unwrap();
    let export_dir = dir.path().join("demo_c");
    fs::create_dir_all(&export_dir).unwrap();
    fs::write(export_dir.join("page_001.png"), b"img").unwrap();

    assert!(!is_replaceable_output_directory(&export_dir));
    mark_output_directory(&export_dir).unwrap();
    assert!(is_replaceable_output_directory(&export_dir));

    // Adding an extra file invalidates replaceability
    fs::write(export_dir.join("user_note.txt"), b"keep").unwrap();
    assert!(!is_replaceable_output_directory(&export_dir));
}

#[test]
fn skipped_collection_releases_only_its_own_reservations() {
    use vvtools_lib::media::output_path::ProtectedSources;
    use vvtools_lib::media::task_plan::{plan_source_outputs, task_sources};
    use vvtools_lib::path_key::path_key;

    let dir = tempdir().unwrap();
    let mut options = vvtools_lib::constants::default_font_options();
    options.operation = "splitCollection".into();
    let request = serde_json::from_value(serde_json::json!({
        "kind": "font",
        "sources": [{"path": dir.path().join("family.ttc"), "outputFormat": "ttf"}],
        "outputMode": "source", "outputSuffix": "", "outputNameTemplate": "{name}_{index}",
        "outputConflictPolicy": "skip", "fontIndexes": [0, 1], "options": options
    })).unwrap();
    let source = &task_sources(&request)[0];
    let occupied = path_key(&dir.path().join("family_2.ttf").to_string_lossy());
    let mut reserved = HashSet::from([occupied.clone()]);
    let plan = plan_source_outputs(
        &request, source, None, &mut reserved, &ProtectedSources::default(),
    ).unwrap();
    assert!(plan.skipped);
    assert_eq!(reserved, HashSet::from([occupied]));
}

#[test]
fn image_request_validates_file_overrides_and_relative_directories() {
    use vvtools_lib::validation::validate_create_request;
    let dir = tempdir().unwrap();
    let validate = |format: &str, relative: &str| {
        let request = serde_json::from_value(serde_json::json!({
            "kind": "image",
            "sources": [{"path": dir.path().join("photo.jpg"), "outputFormat": format,
                         "relativeDirectory": relative}],
            "outputMode": "source", "outputSuffix": "",
            "options": vvtools_lib::constants::default_image_options()
        })).unwrap();
        validate_create_request(request, false)
    };
    assert!(validate("png", "album/sub").is_ok());
    assert!(validate("bad", "album").is_err());
    assert!(validate("png", "../album").is_err());
    #[cfg(windows)]
    {
        assert!(validate("png", r"\album").is_err());
        assert!(validate("png", "C:album").is_err());
    }
}

#[test]
fn output_suffix_accepts_chinese_within_the_ui_limit() {
    use vvtools_lib::validation::sanitize_output_suffix;
    let suffix = "图".repeat(50);
    assert_eq!(sanitize_output_suffix(&suffix).unwrap(), suffix);
    assert!(sanitize_output_suffix(&"a".repeat(65)).is_err());
}

#[test]
fn output_path_resolves_rename_skip_and_stages_commit() {
    let dir = tempdir().unwrap();
    let src = dir.path().join("photo.png");
    let existing = dir.path().join("photo_c.png");
    fs::write(&src, b"source").unwrap();
    fs::write(&existing, b"existing").unwrap();

    let src_str = src.to_string_lossy().to_string();
    let out_dir = dir.path().to_string_lossy().to_string();
    let protected = vvtools_lib::media::output_path::ProtectedSources::default();

    let skip_opts = ResolveOutputPathOptions {
        source_path: &src_str,
        output_directory: &out_dir,
        extension: ".png",
        protected_source_paths: &protected,
        output_suffix: "_c",
        name_template: "{name}{suffix}",
        conflict_policy: "skip",
        preset_name: None,
        width: None,
        height: None,
        page: None,
        index: None,
        instance: None,
    };
    let mut reserved = HashSet::new();
    let literal = ResolveOutputPathOptions {
        source_path: "图{suffix}{date}.png",
        output_suffix: "_{width}",
        ..skip_opts
    };
    assert_eq!(
        vvtools_lib::media::output_path::render_output_base_name(&literal),
        "图{suffix}{date}_{width}"
    );
    let skipped = resolve_output_path(&skip_opts, &mut reserved);
    assert!(skipped.skipped);

    let rename_opts = ResolveOutputPathOptions {
        conflict_policy: "rename",
        ..skip_opts
    };
    let renamed = resolve_output_path(&rename_opts, &mut reserved);
    assert!(!renamed.skipped);
    assert!(renamed.path.ends_with("photo_c_1.png"));

    let staged = create_staging_output_path(&renamed.path, "task-1", false);
    fs::write(&staged, b"new-content").unwrap();
    commit_staged_output(&staged, std::path::Path::new(&renamed.path), false).unwrap();
    assert_eq!(fs::read(&renamed.path).unwrap(), b"new-content");
}

#[test]
fn desktop_launch_and_integration_formats_are_valid() {
    let argv = vec![
        "vvtools".into(),
        "--vvtools-action=open".into(),
        "--".into(),
        if cfg!(windows) {
            r"C:\tmp\demo.png".into()
        } else {
            "/tmp/demo.png".into()
        },
    ];
    assert!(is_desktop_launch(&argv));
    let dir = tempdir().unwrap();
    let req = read_desktop_launch(&argv, dir.path()).unwrap().unwrap();
    assert_eq!(req.action_id, "open");
    assert_eq!(req.paths.len(), 1);

    let defaults = vvtools_lib::constants::default_desktop_settings();
    let reg = windows_registration(&defaults, r"C:\VVTools\vvtools.exe", r"C:\VVTools\shell.dll", r"C:\req", false);
    assert!(reg.contains("Windows Registry Editor Version 5.00"));
    assert!(reg.contains("ExplorerCommandHandler"));

    let (plist, doc) = mac_workflow("image-web", "VVTools · 网站图片", "/Applications/VVTools.app/Contents/MacOS/vvtools");
    assert!(plist.contains("com.vvtools.quickaction.image-web"));
    assert!(doc.contains("--vvtools-action=image-web"));
}

#[test]
fn concurrency_resolution_respects_auto_and_custom_modes() {
    let auto = normalize_concurrency_settings(None, &vvtools_lib::constants::default_concurrency_settings());
    let limits = resolve_task_concurrency(&auto, 16);
    assert_eq!(limits.image, 16);
    assert_eq!(limits.video, 2);
    assert_eq!(limits.sprite, 1);
    assert_eq!(limits.audio, 2);
    assert_eq!(limits.pdf, 2);
    assert_eq!(limits.font, 4);
}

#[test]
fn desktop_settings_recover_invalid_fields_and_keep_partial_updates() {
    let dir = tempdir().unwrap();
    fs::write(
        dir.path().join("settings.json"),
        serde_json::json!({
            "desktop": {"actions": [
                {"id": "image-web", "name": "Custom", "enabled": false,
                 "options": {"format":"bad", "quality":0, "width":640},
                 "outputConflictPolicy":"overwrite"},
                {"id":"image-web","name":"Duplicate"}, {"id":"unknown"},
                {"id":"image-share","name":"a\u{0}b"}
            ]}
        })
        .to_string(),
    )
    .unwrap();
    let mut store = SettingsStore::new(dir.path(), dir.path());
    let desktop = store.get().desktop;
    assert_eq!(desktop.actions.len(), 2);
    let web = &desktop.actions[0];
    assert_eq!(web.name, "Custom");
    assert!(!web.enabled);
    assert_eq!(web.options.format, "webp");
    assert_eq!(web.options.quality, 90);
    assert_eq!(web.options.width, 640);
    assert_eq!(web.output_conflict_policy, "rename");
    assert_eq!(desktop.actions[1].name, "压缩为分享图");
    let next = store
        .update(&serde_json::json!({"desktop":{"notifyOnComplete":false}}))
        .unwrap();
    assert!(!next.desktop.notify_on_complete);
    assert_eq!(next.desktop.actions, desktop.actions);
}

#[test]
fn successive_workspace_patches_preserve_other_fields() {
    let dir = tempdir().unwrap();
    let mut store = SettingsStore::new(dir.path(), dir.path());
    store
        .update(&serde_json::json!({"image":{"lastOptions":{"width":731}}}))
        .unwrap();
    store
        .update(&serde_json::json!({"image":{"lastOptions":{"quality":61}}}))
        .unwrap();
    let image = SettingsStore::new(dir.path(), dir.path())
        .get()
        .image
        .last_options;
    assert_eq!((image.width, image.quality), (731, 61));
}

#[test]
fn custom_image_presets_survive_reload_and_can_be_replaced_or_removed() {
    let dir = tempdir().unwrap();
    let mut store = SettingsStore::new(dir.path(), dir.path());
    let mut image = store.get().image.last_options;
    image.resize_mode = "longEdge".into();
    image.width = 1234;
    let preset = serde_json::json!({"id":"user-test","name":"常用", "options":image});
    store
        .update(&serde_json::json!({"imagePresets":[preset]}))
        .unwrap();
    let mut store = SettingsStore::new(dir.path(), dir.path());
    assert_eq!(store.get().image_presets[0].options, image);
    assert!(
        store
            .update(&serde_json::json!({"imagePresets":[preset,preset]}))
            .is_err()
    );
    assert_eq!(store.get().image_presets.len(), 1);
    store
        .update(&serde_json::json!({"imagePresets":[]}))
        .unwrap();
    assert!(
        SettingsStore::new(dir.path(), dir.path())
            .get()
            .image_presets
            .is_empty()
    );
}

#[test]
fn invalid_clip_boundaries_are_rejected_before_encoding() {
    use vvtools_lib::constants::default_video_options;
    use vvtools_lib::media::video::clip_duration;
    let mut opts = default_video_options();
    opts.operation = "gif".into();
    opts.start_time_seconds = 1.5;
    assert_eq!(clip_duration(&opts, 4.0).unwrap(), 2.5);
    for end in [1.0, 1.5, 5.0] {
        opts.end_time_seconds = end;
        assert!(clip_duration(&opts, 4.0).is_err());
    }
}
