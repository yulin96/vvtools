use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::Utc;
use serde_json::{Map, Value};

use crate::constants::{
    default_audio_options, default_concurrency_settings, default_desktop_settings,
    default_font_options, default_image_options, default_pdf_options, default_rename_settings,
    default_sprite_options, default_video_options,
};
use crate::services::task_concurrency::normalize_concurrency_settings;
use crate::types::{
    AppSettings, AudioOptions, CommonSettings, DesktopQuickAction, DesktopSettings, FontOptions,
    ImageOptions, PdfOptions, RenameSettings, SavedImagePreset, SpriteOptions, VideoOptions,
    WorkspaceSettings,
};
use crate::validation::{
    sanitize_output_name_template, sanitize_output_suffix, validate_image_options,
};

pub struct SettingsStore {
    path: PathBuf,
    settings: AppSettings,
    recovery_notice: Option<String>,
}

impl SettingsStore {
    pub fn new(user_data_dir: &Path, downloads_dir: &Path) -> Self {
        let path = user_data_dir.join("settings.json");
        let defaults = default_settings(downloads_dir);
        let mut store = Self {
            path,
            settings: defaults.clone(),
            recovery_notice: None,
        };
        store.settings = store.read_or_default(defaults);
        store
    }

    pub fn get(&self) -> AppSettings {
        self.settings.clone()
    }

    pub fn recovery_notice(&self) -> Option<String> {
        self.recovery_notice.clone()
    }

    pub fn update(&mut self, patch: &Value) -> Result<AppSettings, String> {
        let Some(obj) = patch.as_object() else {
            return Err("设置参数无效".into());
        };
        let mut next = self.settings.clone();

        if let Some(presets) = obj.get("imagePresets") {
            next.image_presets = parse_image_presets(presets)?;
        }
        if let Some(desktop) = obj.get("desktop") {
            next.desktop = normalize_desktop_settings(Some(desktop), &next.desktop);
        }

        if let Some(common) = obj.get("common").and_then(|v| v.as_object()) {
            if let Some(conc) = common.get("concurrency") {
                next.common.concurrency =
                    normalize_concurrency_settings(Some(conc), &next.common.concurrency);
            }
            if let Some(cb) = common.get("closeBehavior").and_then(|v| v.as_str()) {
                if matches!(cb, "ask" | "minimizeToTray" | "quit") {
                    next.common.close_behavior = cb.to_string();
                }
            }
            if let Some(mode) = common.get("outputMode").and_then(|v| v.as_str()) {
                if matches!(mode, "source" | "custom") {
                    next.common.output_mode = mode.to_string();
                }
            }
            if let Some(dir) = common.get("outputDirectory").and_then(|v| v.as_str()) {
                let trimmed = dir.trim();
                if !trimmed.is_empty() && Path::new(trimmed).is_absolute() {
                    next.common.output_directory = trimmed.to_string();
                }
            }
            if let Some(tpl) = common.get("outputNameTemplate").and_then(|v| v.as_str()) {
                next.common.output_name_template = sanitize_output_name_template(tpl)?;
            }
            if let Some(policy) = common.get("outputConflictPolicy").and_then(|v| v.as_str()) {
                if matches!(policy, "rename" | "overwrite" | "skip") {
                    next.common.output_conflict_policy = policy.to_string();
                }
            }
        }

        patch_workspace(&mut next.image, obj.get("image"), |opts| {
            opts.quality = opts.quality.clamp(1, 100);
        })?;
        patch_workspace(&mut next.video, obj.get("video"), |_| {})?;
        patch_workspace(&mut next.sprite, obj.get("sprite"), |_| {})?;
        patch_workspace(&mut next.audio, obj.get("audio"), |_| {})?;
        patch_workspace(&mut next.pdf, obj.get("pdf"), |_| {})?;
        patch_workspace(&mut next.font, obj.get("font"), |_| {})?;

        if let Some(rename) = obj.get("rename") {
            next.rename = normalize_rename_settings(Some(rename), &next.rename);
        }

        self.persist(&next)?;
        self.settings = next;
        Ok(self.settings.clone())
    }

    fn read_or_default(&mut self, defaults: AppSettings) -> AppSettings {
        if !self.path.exists() {
            return defaults;
        }
        let content = match fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(_) => {
                self.recovery_notice =
                    Some("无法读取设置文件，已使用默认设置；原设置文件未改动。".into());
                return defaults;
            }
        };
        match serde_json::from_str::<Value>(&content) {
            Ok(Value::Object(map)) => migrate_settings(&map, &defaults),
            _ => {
                let ts = Utc::now().to_rfc3339().replace([':', '.'], "-");
                let backup = PathBuf::from(format!(
                    "{}.corrupt-{ts}.json",
                    self.path.to_string_lossy()
                ));
                match fs::rename(&self.path, &backup) {
                    Ok(()) => {
                        self.recovery_notice = Some(format!(
                            "设置文件损坏，已恢复默认设置；原文件已备份为 {}",
                            backup.to_string_lossy()
                        ));
                    }
                    Err(_) => {
                        self.recovery_notice = Some(
                            "设置文件损坏，已恢复默认设置；原文件备份失败，请检查文件权限。".into(),
                        );
                    }
                }
                defaults
            }
        }
    }

    fn persist(&self, settings: &AppSettings) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("无法创建设置目录：{e}"))?;
        }
        let tmp = PathBuf::from(format!("{}.tmp", self.path.to_string_lossy()));
        let json = serde_json::to_string_pretty(settings)
            .map_err(|e| format!("序列化设置失败：{e}"))?;
        fs::write(&tmp, json).map_err(|e| format!("写入设置失败：{e}"))?;
        if let Err(err) = fs::rename(&tmp, &self.path) {
            let _ = fs::remove_file(&tmp);
            return Err(format!("保存设置失败：{err}"));
        }
        Ok(())
    }
}

pub fn default_settings(downloads_dir: &Path) -> AppSettings {
    AppSettings {
        image_presets: Vec::new(),
        desktop: default_desktop_settings(),
        common: CommonSettings {
            concurrency: default_concurrency_settings(),
            close_behavior: "ask".into(),
            output_mode: "custom".into(),
            output_directory: downloads_dir.join("VVTools").to_string_lossy().to_string(),
            output_name_template: "{name}{suffix}".into(),
            output_conflict_policy: "rename".into(),
        },
        image: WorkspaceSettings {
            output_suffix: "_c".into(),
            last_options: default_image_options(),
        },
        video: WorkspaceSettings {
            output_suffix: "_c".into(),
            last_options: default_video_options(),
        },
        sprite: WorkspaceSettings {
            output_suffix: "_sprite".into(),
            last_options: default_sprite_options(),
        },
        audio: WorkspaceSettings {
            output_suffix: "_c".into(),
            last_options: default_audio_options(),
        },
        pdf: WorkspaceSettings {
            output_suffix: "_c".into(),
            last_options: default_pdf_options(),
        },
        font: WorkspaceSettings {
            output_suffix: "_c".into(),
            last_options: default_font_options(),
        },
        rename: default_rename_settings(),
    }
}

fn patch_workspace<T, F>(
    target: &mut WorkspaceSettings<T>,
    patch: Option<&Value>,
    post: F,
) -> Result<(), String>
where
    T: serde::Serialize + serde::de::DeserializeOwned,
    F: FnOnce(&mut T),
{
    let Some(obj) = patch.and_then(|v| v.as_object()) else {
        return Ok(());
    };
    if let Some(suffix) = obj.get("outputSuffix").and_then(|v| v.as_str()) {
        target.output_suffix = sanitize_output_suffix(suffix)?;
    }
    if let Some(opts) = obj.get("lastOptions").and_then(|v| v.as_object()) {
        let mut merged = serde_json::to_value(&target.last_options).unwrap_or(Value::Null);
        if let Some(m) = merged.as_object_mut() {
            for (k, v) in opts {
                m.insert(k.clone(), v.clone());
            }
        }
        if let Ok(mut parsed) = serde_json::from_value::<T>(merged) {
            post(&mut parsed);
            target.last_options = parsed;
        }
    }
    Ok(())
}

fn merge_struct<T>(fallback: &T, overlay: Option<&Value>) -> T
where
    T: serde::Serialize + serde::de::DeserializeOwned + Clone,
{
    let Some(obj) = overlay.and_then(|v| v.as_object()) else {
        return fallback.clone();
    };
    let mut base = serde_json::to_value(fallback).unwrap_or(Value::Null);
    if let Some(m) = base.as_object_mut() {
        for (k, v) in obj {
            m.insert(k.clone(), v.clone());
        }
    }
    serde_json::from_value(base).unwrap_or_else(|_| fallback.clone())
}

fn migrate_settings(saved: &Map<String, Value>, defaults: &AppSettings) -> AppSettings {
    let common_map = saved
        .get("common")
        .and_then(|v| v.as_object())
        .unwrap_or(saved);
    let legacy_suffix = common_map
        .get("outputSuffix")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    let extract_ws = |key: &str| -> (Option<String>, Option<&Value>) {
        match saved.get(key) {
            Some(Value::Object(obj)) if obj.contains_key("lastOptions") => (
                obj.get("outputSuffix")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string()),
                obj.get("lastOptions"),
            ),
            other => (None, other),
        }
    };

    let (img_suf, img_opts) = extract_ws("image");
    let (vid_suf, vid_opts) = extract_ws("video");
    let (spr_suf, spr_opts) = extract_ws("sprite");
    let (aud_suf, aud_opts) = extract_ws("audio");
    let (pdf_suf, pdf_opts) = extract_ws("pdf");
    let (fnt_suf, fnt_opts) = extract_ws("font");

    let mut video_last: VideoOptions = merge_struct(&defaults.video.last_options, vid_opts);
    if let Some(obj) = vid_opts.and_then(|v| v.as_object()) {
        if obj.get("codec").and_then(|v| v.as_str()) == Some("copy") {
            video_last.codec = "source".into();
            video_last.format = "source".into();
        }
        if obj.get("frameRate").and_then(|v| v.as_str()) == Some("25") {
            video_last.frame_rate = "custom".into();
            video_last.custom_frame_rate = 25.0;
        }
    }

    let mut font_last: FontOptions = merge_struct(&defaults.font.last_options, fnt_opts);
    if let Some(obj) = fnt_opts.and_then(|v| v.as_object()) {
        if !obj.contains_key("subsetMode")
            && (font_last
                .subset_text
                .as_deref()
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false)
                || font_last
                    .subset_text_file
                    .as_deref()
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false))
        {
            font_last.subset_mode = "custom".into();
        }
    }

    let output_dir = common_map
        .get("outputDirectory")
        .and_then(|v| v.as_str())
        .filter(|s| Path::new(s).is_absolute())
        .map(|s| s.to_string())
        .unwrap_or_else(|| defaults.common.output_directory.clone());

    AppSettings {
        image_presets: saved
            .get("imagePresets")
            .and_then(|v| parse_image_presets(v).ok())
            .unwrap_or_default(),
        desktop: normalize_desktop_settings(saved.get("desktop"), &defaults.desktop),
        common: CommonSettings {
            concurrency: normalize_concurrency_settings(
                common_map.get("concurrency"),
                &defaults.common.concurrency,
            ),
            close_behavior: common_map
                .get("closeBehavior")
                .and_then(|v| v.as_str())
                .filter(|s| matches!(*s, "ask" | "minimizeToTray" | "quit"))
                .unwrap_or(&defaults.common.close_behavior)
                .to_string(),
            output_mode: common_map
                .get("outputMode")
                .and_then(|v| v.as_str())
                .filter(|s| matches!(*s, "source" | "custom"))
                .unwrap_or(&defaults.common.output_mode)
                .to_string(),
            output_directory: output_dir,
            output_name_template: common_map
                .get("outputNameTemplate")
                .and_then(|v| v.as_str())
                .and_then(|s| sanitize_output_name_template(s).ok())
                .unwrap_or_else(|| defaults.common.output_name_template.clone()),
            output_conflict_policy: common_map
                .get("outputConflictPolicy")
                .and_then(|v| v.as_str())
                .filter(|s| matches!(*s, "rename" | "overwrite" | "skip"))
                .unwrap_or(&defaults.common.output_conflict_policy)
                .to_string(),
        },
        image: WorkspaceSettings {
            output_suffix: img_suf
                .or_else(|| legacy_suffix.clone())
                .unwrap_or_else(|| defaults.image.output_suffix.clone()),
            last_options: merge_struct::<ImageOptions>(&defaults.image.last_options, img_opts),
        },
        video: WorkspaceSettings {
            output_suffix: vid_suf
                .or_else(|| legacy_suffix.clone())
                .unwrap_or_else(|| defaults.video.output_suffix.clone()),
            last_options: video_last,
        },
        sprite: WorkspaceSettings {
            output_suffix: spr_suf
                .or_else(|| legacy_suffix.clone())
                .unwrap_or_else(|| defaults.sprite.output_suffix.clone()),
            last_options: merge_struct::<SpriteOptions>(&defaults.sprite.last_options, spr_opts),
        },
        audio: WorkspaceSettings {
            output_suffix: aud_suf
                .or_else(|| legacy_suffix.clone())
                .unwrap_or_else(|| defaults.audio.output_suffix.clone()),
            last_options: merge_struct::<AudioOptions>(&defaults.audio.last_options, aud_opts),
        },
        pdf: WorkspaceSettings {
            output_suffix: pdf_suf
                .or_else(|| legacy_suffix.clone())
                .unwrap_or_else(|| defaults.pdf.output_suffix.clone()),
            last_options: merge_struct::<PdfOptions>(&defaults.pdf.last_options, pdf_opts),
        },
        font: WorkspaceSettings {
            output_suffix: fnt_suf
                .or(legacy_suffix)
                .unwrap_or_else(|| defaults.font.output_suffix.clone()),
            last_options: font_last,
        },
        rename: normalize_rename_settings(saved.get("rename"), &defaults.rename),
    }
}

fn parse_image_presets(value: &Value) -> Result<Vec<SavedImagePreset>, String> {
    let mut presets: Vec<SavedImagePreset> =
        serde_json::from_value(value.clone()).map_err(|_| "图片预设无效".to_string())?;
    let mut names = HashSet::new();
    let mut ids = HashSet::new();
    for preset in &mut presets {
        preset.name = preset.name.trim().to_string();
        if preset.name.is_empty()
            || preset.name.chars().count() > 40
            || !names.insert(preset.name.clone())
            || !ids.insert(preset.id.clone())
            || !preset.id.starts_with("user-")
        {
            return Err("预设名称不能为空、重复或超过 40 个字符".into());
        }
        validate_image_options(&preset.options)?;
    }
    Ok(presets)
}

fn desktop_image_options(saved: Option<&Value>, fallback: &ImageOptions) -> ImageOptions {
    if let Some(value) = saved
        && let Ok(options) = serde_json::from_value::<ImageOptions>(value.clone())
        && validate_image_options(&options).is_ok()
    {
        return options;
    }
    let Some(fields) = saved.and_then(Value::as_object) else {
        return fallback.clone();
    };
    // A malformed field in saved settings must not discard the other valid options.
    let mut options = fallback.clone();
    for (key, value) in fields {
        let next = merge_struct(&options, Some(&serde_json::json!({(key): value})));
        if validate_image_options(&next).is_ok() {
            options = next;
        }
    }
    options
}

pub fn normalize_desktop_settings(
    value: Option<&Value>,
    fallback: &DesktopSettings,
) -> DesktopSettings {
    let Some(saved) = value.and_then(|v| v.as_object()) else {
        return fallback.clone();
    };
    let mut actions = Vec::new();
    let mut seen = HashSet::new();
    if let Some(arr) = saved.get("actions").and_then(|v| v.as_array()) {
        for item in arr {
            let Some(obj) = item.as_object() else {
                continue;
            };
            let Some(id) = obj.get("id").and_then(|v| v.as_str()) else {
                continue;
            };
            let Some(orig) = fallback.actions.iter().find(|a| a.id == id) else {
                continue;
            };
            if !seen.insert(orig.id.clone()) {
                continue;
            }
            let opts = desktop_image_options(obj.get("options"), &orig.options);
            let name = obj
                .get("name")
                .and_then(|v| v.as_str())
                .filter(|s| !s.chars().any(char::is_control))
                .map(|s| s.trim().chars().take(40).collect::<String>())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| orig.name.clone());
            let output_mode = obj
                .get("outputMode")
                .and_then(|v| v.as_str())
                .filter(|s| matches!(*s, "source" | "custom"))
                .unwrap_or(&orig.output_mode)
                .to_string();
            let output_directory = obj
                .get("outputDirectory")
                .and_then(|v| v.as_str())
                .filter(|s| s.is_empty() || Path::new(s).is_absolute())
                .unwrap_or(&orig.output_directory)
                .to_string();
            let output_suffix = obj
                .get("outputSuffix")
                .and_then(|v| v.as_str())
                .and_then(|s| sanitize_output_suffix(s).ok())
                .unwrap_or_else(|| orig.output_suffix.clone());
            let output_conflict_policy = obj
                .get("outputConflictPolicy")
                .and_then(|v| v.as_str())
                .filter(|s| matches!(*s, "rename" | "skip"))
                .unwrap_or(&orig.output_conflict_policy)
                .to_string();
            actions.push(DesktopQuickAction {
                id: orig.id.clone(),
                name,
                enabled: obj
                    .get("enabled")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(orig.enabled),
                options: opts,
                output_mode,
                output_directory,
                output_suffix,
                output_conflict_policy,
            });
        }
    }
    for orig in &fallback.actions {
        if !seen.contains(&orig.id) {
            actions.push(orig.clone());
        }
    }
    DesktopSettings {
        context_menu_enabled: saved
            .get("contextMenuEnabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(fallback.context_menu_enabled),
        notify_on_complete: saved
            .get("notifyOnComplete")
            .and_then(|v| v.as_bool())
            .unwrap_or(fallback.notify_on_complete),
        reveal_on_complete: saved
            .get("revealOnComplete")
            .and_then(|v| v.as_bool())
            .unwrap_or(fallback.reveal_on_complete),
        actions,
    }
}

pub fn normalize_rename_settings(
    value: Option<&Value>,
    fallback: &RenameSettings,
) -> RenameSettings {
    let Some(obj) = value.and_then(|v| v.as_object()) else {
        return fallback.clone();
    };
    let str_val = |k: &str, cur: &str, max: usize| -> String {
        obj.get(k)
            .and_then(|v| v.as_str())
            .map(|s| s.chars().take(max).collect())
            .unwrap_or_else(|| cur.to_string())
    };
    let int_val = |k: &str, cur: i64, min: i64, max: i64| -> i64 {
        obj.get(k)
            .and_then(|v| v.as_f64())
            .filter(|n| n.is_finite())
            .map(|n| (n.trunc() as i64).clamp(min, max))
            .unwrap_or(cur)
    };
    let enum_val = |k: &str, allowed: &[&str], cur: &str| -> String {
        obj.get(k)
            .and_then(|v| v.as_str())
            .filter(|s| allowed.contains(s))
            .unwrap_or(cur)
            .to_string()
    };

    RenameSettings {
        mode: enum_val("mode", &["sequence", "custom"], &fallback.mode),
        base_mode: enum_val("baseMode", &["original", "custom"], &fallback.base_mode),
        custom_name: str_val("customName", &fallback.custom_name, 200),
        prefix: str_val("prefix", &fallback.prefix, 200),
        suffix: str_val("suffix", &fallback.suffix, 200),
        find_text: str_val("findText", &fallback.find_text, 200),
        replace_text: str_val("replaceText", &fallback.replace_text, 200),
        case_mode: enum_val(
            "caseMode",
            &["unchanged", "lower", "upper", "title"],
            &fallback.case_mode,
        ),
        sequence_enabled: obj
            .get("sequenceEnabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(fallback.sequence_enabled),
        sequence_position: enum_val(
            "sequencePosition",
            &["prefix", "suffix"],
            &fallback.sequence_position,
        ),
        sequence_start: int_val("sequenceStart", fallback.sequence_start, 0, 999_999),
        sequence_step: int_val("sequenceStep", fallback.sequence_step, 1, 9_999),
        sequence_padding: int_val("sequencePadding", fallback.sequence_padding, 1, 8),
        separator: str_val("separator", &fallback.separator, 10),
        date_source: enum_val(
            "dateSource",
            &["none", "createdAt", "modifiedAt"],
            &fallback.date_source,
        ),
        date_position: enum_val("datePosition", &["prefix", "suffix"], &fallback.date_position),
        date_format: enum_val(
            "dateFormat",
            &["YYYYMMDD", "YYYY-MM-DD", "YYYYMMDD-HHmmss"],
            &fallback.date_format,
        ),
        sort_field: enum_val(
            "sortField",
            &["name", "createdAt", "modifiedAt", "size", "extension"],
            &fallback.sort_field,
        ),
        sort_direction: enum_val("sortDirection", &["asc", "desc"], &fallback.sort_direction),
    }
}
