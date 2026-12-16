use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{MAIN_SEPARATOR, Path};

use chrono::{Datelike, Local};

use crate::media::output_directory::is_replaceable_output_directory;
use crate::path_key::path_key;
use crate::types::TaskKind;

pub fn get_output_extension(
    kind: TaskKind,
    source_path: &str,
    image_format: Option<&str>,
    video_format: Option<&str>,
    audio_format: Option<&str>,
    pdf_image_format: Option<&str>,
    font_format: Option<&str>,
) -> String {
    let source_ext = Path::new(source_path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{}", e.to_lowercase()))
        .unwrap_or_default();

    match kind {
        TaskKind::Video => match video_format {
            None => ".mp4".into(),
            Some("source") => source_ext,
            Some(fmt) => format!(".{fmt}"),
        },
        TaskKind::Audio => format!(".{}", audio_format.unwrap_or("mp3")),
        TaskKind::Pdf => match pdf_image_format {
            None => ".pdf".into(),
            Some("jpeg") => ".jpg".into(),
            Some(fmt) => format!(".{fmt}"),
        },
        TaskKind::Font => format!(".{}", font_format.unwrap_or("ttf")),
        TaskKind::Sprite => ".png".into(),
        TaskKind::Image => match image_format {
            Some("jpeg") => ".jpg".into(),
            Some("png") => ".png".into(),
            Some("webp") => ".webp".into(),
            Some("avif") => ".avif".into(),
            _ => {
                if source_ext == ".jpeg" {
                    ".jpg".into()
                } else {
                    source_ext
                }
            }
        },
    }
}

#[derive(Debug, Clone)]
pub struct ResolveOutputPathOptions<'a> {
    pub source_path: &'a str,
    pub output_directory: &'a str,
    pub extension: &'a str,
    pub protected_source_paths: &'a HashSet<String>,
    pub output_suffix: &'a str,
    pub name_template: &'a str,
    pub conflict_policy: &'a str,
    pub preset_name: Option<&'a str>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub page: Option<u32>,
    pub index: Option<u32>,
    pub instance: Option<&'a str>,
}

#[derive(Debug, Clone)]
pub struct ResolvedOutputPath {
    pub path: String,
    pub skipped: bool,
    pub overwrites_existing: bool,
}

#[derive(Debug, Clone)]
pub struct ResolvedGroupOutput {
    pub directory: ResolvedOutputPath,
    pub paths: Vec<String>,
}

pub fn output_contains_source_path(output_path: &str, source_path: &str) -> bool {
    let output = path_key(output_path);
    let source = path_key(source_path);
    source == output || source.starts_with(&format!("{output}{MAIN_SEPARATOR}"))
}

pub fn get_protected_source_paths(
    source_paths: &[String],
    source_index: usize,
    active_source_paths: &HashSet<String>,
) -> HashSet<String> {
    let mut set = active_source_paths.clone();
    for (idx, path) in source_paths.iter().enumerate() {
        if idx != source_index {
            set.insert(path.clone());
        }
    }
    set
}

fn has_reserved_path(reserved: &HashSet<String>, candidate: &str) -> bool {
    if reserved.contains(candidate) {
        return true;
    }
    let key = path_key(candidate);
    reserved.iter().any(|p| path_key(p) == key)
}

pub fn render_output_base_name(options: &ResolveOutputPathOptions<'_>) -> String {
    let now = Local::now();
    let date = format!("{:04}{:02}{:02}", now.year(), now.month(), now.day());
    let name = Path::new(options.source_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("未命名");
    let width = options
        .width
        .map(|v| v.to_string())
        .unwrap_or_else(|| "未知".into());
    let height = options
        .height
        .map(|v| v.to_string())
        .unwrap_or_else(|| "未知".into());
    let page = options
        .page
        .map(|v| format!("{v:03}"))
        .unwrap_or_else(|| "未知".into());
    let index = options
        .index
        .map(|v| v.to_string())
        .unwrap_or_else(|| "未知".into());
    let preset = options.preset_name.unwrap_or("自定义");
    let instance = options.instance.unwrap_or("默认");

    let rendered = options
        .name_template
        .replace("{name}", name)
        .replace("{suffix}", options.output_suffix)
        .replace("{preset}", preset)
        .replace("{width}", &width)
        .replace("{height}", &height)
        .replace("{page}", &page)
        .replace("{index}", &index)
        .replace("{instance}", instance)
        .replace("{date}", &date);

    let cleaned: String = rendered
        .chars()
        .map(|c| {
            if (c as u32) < 32 || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim_end_matches(['.', ' ']).trim();
    if trimmed.is_empty() {
        "未命名".into()
    } else {
        trimmed.to_string()
    }
}

pub fn resolve_output_path(
    options: &ResolveOutputPathOptions<'_>,
    reserved_paths: &mut HashSet<String>,
) -> ResolvedOutputPath {
    let base_name = render_output_base_name(options);
    let mut index = 0usize;

    loop {
        let num_suffix = if index == 0 {
            String::new()
        } else {
            format!("_{index}")
        };
        let candidate = Path::new(options.output_directory)
            .join(format!("{base_name}{num_suffix}{}", options.extension))
            .to_string_lossy()
            .to_string();

        let source_inside_candidate =
            path_key(options.source_path).starts_with(&format!("{}{MAIN_SEPARATOR}", path_key(&candidate)));
        let conflicts_protected = options
            .protected_source_paths
            .iter()
            .any(|p| output_contains_source_path(&candidate, p));

        if source_inside_candidate || has_reserved_path(reserved_paths, &candidate) || conflicts_protected {
            if options.conflict_policy == "skip" {
                return ResolvedOutputPath {
                    path: candidate,
                    skipped: true,
                    overwrites_existing: false,
                };
            }
            index += 1;
            continue;
        }

        let entry = fs::symlink_metadata(&candidate).ok();
        let Some(meta) = entry else {
            reserved_paths.insert(candidate.clone());
            return ResolvedOutputPath {
                path: candidate,
                skipped: false,
                overwrites_existing: false,
            };
        };

        if options.conflict_policy == "skip" {
            return ResolvedOutputPath {
                path: candidate,
                skipped: true,
                overwrites_existing: false,
            };
        }

        let can_overwrite = if options.extension.is_empty() {
            is_replaceable_output_directory(Path::new(&candidate))
        } else {
            !meta.is_dir()
        };
        if options.conflict_policy == "overwrite" && can_overwrite {
            reserved_paths.insert(candidate.clone());
            return ResolvedOutputPath {
                path: candidate,
                skipped: false,
                overwrites_existing: true,
            };
        }

        index += 1;
    }
}

fn group_output_paths(directory: &str, names: &[String], extension: &str) -> Vec<String> {
    let mut used = HashSet::new();
    let mut next_suffix: HashMap<String, usize> = HashMap::new();
    names
        .iter()
        .map(|name| {
            let base = path_key(
                &Path::new(directory)
                    .join(format!("{name}{extension}"))
                    .to_string_lossy(),
            );
            let mut idx = *next_suffix.get(&base).unwrap_or(&0);
            loop {
                let candidate = Path::new(directory)
                    .join(if idx == 0 {
                        format!("{name}{extension}")
                    } else {
                        format!("{name}_{idx}{extension}")
                    })
                    .to_string_lossy()
                    .to_string();
                let key = path_key(&candidate);
                idx += 1;
                if used.insert(key) {
                    next_suffix.insert(base.clone(), idx);
                    return candidate;
                }
            }
        })
        .collect()
}

pub fn resolve_sprite_output(
    base_options: &ResolveOutputPathOptions<'_>,
    image_format: &str,
    sheet_count: u32,
    reserved_paths: &mut HashSet<String>,
) -> ResolvedGroupOutput {
    let dir_opts = ResolveOutputPathOptions {
        extension: "",
        name_template: "{name}{suffix}",
        ..*base_options
    };
    let directory = resolve_output_path(&dir_opts, reserved_paths);
    if directory.skipped {
        return ResolvedGroupOutput {
            directory,
            paths: Vec::new(),
        };
    }
    let ext = if image_format == "jpeg" {
        ".jpg".into()
    } else {
        format!(".{image_format}")
    };
    let tpl = if base_options.name_template.contains("{index}") {
        base_options.name_template.to_string()
    } else {
        format!("{}_{{index}}", base_options.name_template)
    };
    let names: Vec<String> = (1..=sheet_count.max(1))
        .map(|idx| {
            let mut o = base_options.clone();
            o.name_template = &tpl;
            o.index = Some(idx);
            render_output_base_name(&o)
        })
        .collect();
    let paths = group_output_paths(&directory.path, &names, &ext);
    ResolvedGroupOutput { directory, paths }
}

pub fn resolve_pdf_image_output(
    base_options: &ResolveOutputPathOptions<'_>,
    image_format: &str,
    page_numbers: &[u32],
    reserved_paths: &mut HashSet<String>,
) -> ResolvedGroupOutput {
    let dir_opts = ResolveOutputPathOptions {
        extension: "",
        name_template: "{name}{suffix}",
        ..*base_options
    };
    let directory = resolve_output_path(&dir_opts, reserved_paths);
    if directory.skipped {
        return ResolvedGroupOutput {
            directory,
            paths: Vec::new(),
        };
    }
    let ext = if image_format == "jpeg" {
        ".jpg".into()
    } else {
        format!(".{image_format}")
    };
    let names: Vec<String> = page_numbers
        .iter()
        .map(|&page| {
            let mut o = base_options.clone();
            o.page = Some(page);
            render_output_base_name(&o)
        })
        .collect();
    let paths = group_output_paths(&directory.path, &names, &ext);
    ResolvedGroupOutput { directory, paths }
}
