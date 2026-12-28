use std::collections::HashSet;
use std::path::Path;

use crate::media::output_path::{
    ProtectedSources, ResolveOutputPathOptions, ResolvedGroupOutput, get_output_extension,
    resolve_numbered_output, resolve_output_path, resolve_pdf_image_output, resolve_sprite_output,
};
use crate::path_key::path_key;
use crate::types::{
    AudioOptions, CreateTasksRequest, FontInputFile, FontInstance, FontOptions, ImageInputFile,
    ImageOptions, MediaInputMetadata, PdfOptions, SpriteOptions, TaskKind, VideoOptions,
};

pub(crate) static PASTE_DIRECTORY: std::sync::Mutex<Option<tempfile::TempDir>> =
    std::sync::Mutex::new(None);

#[derive(Debug, Clone)]
pub struct TaskSource {
    pub path: String,
    pub relative_directory: String,
    pub batch_item_id: Option<String>,
    pub output_format: Option<String>,
    pub font_output_format: Option<String>,
    pub font_subset_preset: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PlannedTaskOutput {
    pub output_path: String,
    pub output_paths: Option<Vec<String>>,
    pub page_numbers: Option<Vec<u32>>,
    pub font_index: Option<u32>,
    pub font_instance: Option<FontInstance>,
}

#[derive(Debug, Clone)]
pub struct SourceOutputPlan {
    pub output_path: String,
    pub output_paths: Vec<String>,
    pub units: Vec<PlannedTaskOutput>,
    pub skipped: bool,
    pub skipped_reason: Option<String>,
}

pub fn combines_sources(request: &CreateTasksRequest) -> bool {
    request.kind == TaskKind::Pdf
        && matches!(
            request.options["operation"].as_str(),
            Some("merge" | "images")
        )
}

pub fn task_sources(request: &CreateTasksRequest) -> Vec<TaskSource> {
    let batch_ids = request.batch_item_ids.as_deref().unwrap_or(&[]);
    match request.kind {
        TaskKind::Image => request
            .sources
            .iter()
            .enumerate()
            .filter_map(|(idx, v)| {
                let src: ImageInputFile = serde_json::from_value(v.clone()).ok()?;
                Some(TaskSource {
                    path: src.path,
                    relative_directory: src.relative_directory,
                    batch_item_id: batch_ids.get(idx).cloned(),
                    output_format: src.output_format,
                    font_output_format: None,
                    font_subset_preset: None,
                })
            })
            .collect(),
        TaskKind::Font => request
            .sources
            .iter()
            .enumerate()
            .filter_map(|(idx, v)| {
                let src: FontInputFile = serde_json::from_value(v.clone()).ok()?;
                Some(TaskSource {
                    path: src.path,
                    relative_directory: String::new(),
                    batch_item_id: batch_ids.get(idx).cloned(),
                    output_format: None,
                    font_output_format: Some(src.output_format),
                    font_subset_preset: src.subset_preset,
                })
            })
            .collect(),
        _ => request
            .source_paths
            .iter()
            .enumerate()
            .map(|(idx, path)| TaskSource {
                path: path.clone(),
                relative_directory: String::new(),
                batch_item_id: batch_ids.get(idx).cloned(),
                output_format: None,
                font_output_format: None,
                font_subset_preset: None,
            })
            .collect(),
    }
}

pub fn task_output_directory(request: &CreateTasksRequest, source: &TaskSource) -> String {
    if request.output_mode == "source" {
        // Clipboard inputs have no persistent source directory.
        if request.kind == TaskKind::Image
            && PASTE_DIRECTORY.lock().is_ok_and(|dir| {
                dir.as_ref()
                    .is_some_and(|dir| Path::new(&source.path).parent() == Some(dir.path()))
            })
        {
            return request.output_directory.clone();
        }
        return Path::new(&source.path)
            .parent()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
    }
    if request.kind == TaskKind::Image && !source.relative_directory.is_empty() {
        let preserve = serde_json::from_value::<ImageOptions>(request.options.clone())
            .map(|o| o.preserve_structure)
            .unwrap_or(false);
        if preserve {
            return Path::new(&request.output_directory)
                .join(&source.relative_directory)
                .to_string_lossy()
                .to_string();
        }
    }
    request.output_directory.clone()
}

pub fn plan_source_outputs(
    request: &CreateTasksRequest,
    source: &TaskSource,
    metadata: Option<&MediaInputMetadata>,
    reserved: &mut HashSet<String>,
    protected_sources: &ProtectedSources,
) -> Result<SourceOutputPlan, String> {
    let out_dir = task_output_directory(request, source);
    let tpl = request
        .output_name_template
        .as_deref()
        .unwrap_or("{name}{suffix}");
    let conflict = request
        .output_conflict_policy
        .as_deref()
        .unwrap_or("rename");

    let base_opts = ResolveOutputPathOptions {
        source_path: &source.path,
        output_directory: &out_dir,
        extension: "",
        protected_source_paths: protected_sources,
        output_suffix: &request.output_suffix,
        name_template: tpl,
        conflict_policy: conflict,
        preset_name: request.preset_name.as_deref(),
        width: metadata.and_then(|m| m.width),
        height: metadata.and_then(|m| m.height),
        page: None,
        index: None,
        instance: None,
    };

    if request.kind == TaskKind::Image && request.options["splitEnabled"] == true {
        let mut opts: ImageOptions = serde_json::from_value(request.options.clone())
            .map_err(|_| "图片参数无效".to_string())?;
        if let Some(format) = &source.output_format {
            opts.format = format.clone();
        }
        let (width, height) = base_opts
            .width
            .zip(base_opts.height)
            .ok_or("无法确定图片尺寸，请重新检查文件")?;
        let tiles = super::image_split::plan_tiles(&opts, width, height)?;
        let format = super::image::resolve_target_format(&opts, &source.path);
        let group = resolve_numbered_output(
            &base_opts,
            &format,
            tiles
                .iter()
                .map(|tile| (Some(tile.width), Some(tile.height))),
            reserved,
        );
        return Ok(group_plan(group, None));
    }

    if request.kind == TaskKind::Sprite {
        let opts: SpriteOptions = serde_json::from_value(request.options.clone())
            .map_err(|_| "雪碧图参数无效".to_string())?;
        let sheet_count = metadata.and_then(|m| m.sheet_count).unwrap_or(1);
        let group = resolve_sprite_output(&base_opts, &opts.image_format, sheet_count, reserved);
        return Ok(group_plan(group, None));
    }

    if request.kind == TaskKind::Pdf {
        let opts: PdfOptions = serde_json::from_value(request.options.clone())
            .map_err(|_| "PDF 参数无效".to_string())?;
        if matches!(opts.operation.as_str(), "toImage" | "split") {
            let pages: Vec<u32> = if let Some(ref p) = request.page_numbers {
                p.clone()
            } else if let Some(count) = metadata.and_then(|m| m.page_count) {
                (1..=count).collect()
            } else {
                return Err("无法确定 PDF 页面数量，请重新检查文件".into());
            };
            if pages.is_empty() {
                return Err("无法确定 PDF 页面数量，请重新检查文件".into());
            }
            let group = resolve_pdf_image_output(
                &base_opts,
                if opts.operation == "split" {
                    "pdf"
                } else {
                    &opts.image_format
                },
                &pages,
                reserved,
            );
            return Ok(group_plan(group, Some(pages)));
        }
    }

    let img_fmt = if request.kind == TaskKind::Image {
        source.output_format.clone().or_else(|| {
            serde_json::from_value::<ImageOptions>(request.options.clone())
                .ok()
                .map(|o| o.format)
        })
    } else {
        None
    };
    let vid_fmt = if request.kind == TaskKind::Video {
        serde_json::from_value::<VideoOptions>(request.options.clone())
            .ok()
            .map(|o| match o.operation.as_str() {
                "gif" | "webp" => o.operation,
                "trim" => "source".into(),
                _ => o.format,
            })
    } else {
        None
    };
    let aud_fmt = if request.kind == TaskKind::Audio {
        serde_json::from_value::<AudioOptions>(request.options.clone())
            .ok()
            .map(|o| o.format)
    } else {
        None
    };
    let fnt_fmt = if request.kind == TaskKind::Font {
        source.font_output_format.clone().or_else(|| {
            serde_json::from_value::<FontOptions>(request.options.clone())
                .ok()
                .map(|o| o.output_format)
        })
    } else {
        None
    };

    let extension = get_output_extension(
        request.kind,
        &source.path,
        img_fmt.as_deref(),
        vid_fmt.as_deref(),
        aud_fmt.as_deref(),
        None,
        fnt_fmt.as_deref(),
    );

    let unit_specs = expand_task_units(request, metadata)?;
    let mut units = Vec::new();
    for (font_index, font_instance) in unit_specs {
        let mut unit_opts = base_opts.clone();
        unit_opts.extension = &extension;
        unit_opts.index = font_index.map(|i| i + 1);
        unit_opts.instance = font_instance.as_ref().map(|i| i.name.as_str());
        let resolved = resolve_output_path(&unit_opts, reserved);
        if resolved.skipped {
            let mut paths: Vec<String> = units.iter().map(|u: &PlannedTaskOutput| u.output_path.clone()).collect();
            // A skipped collection creates no tasks, including its earlier members.
            for path in &paths {
                reserved.remove(&path_key(path));
            }
            paths.push(resolved.path.clone());
            return Ok(SourceOutputPlan {
                output_path: resolved.path,
                output_paths: paths,
                units: Vec::new(),
                skipped: true,
                skipped_reason: Some("输出文件已存在，当前冲突策略为跳过".into()),
            });
        }
        units.push(PlannedTaskOutput {
            output_path: resolved.path,
            output_paths: None,
            page_numbers: None,
            font_index,
            font_instance,
        });
    }

    let output_paths: Vec<String> = units.iter().map(|u| u.output_path.clone()).collect();
    let output_path = output_paths.first().cloned().unwrap_or_default();
    Ok(SourceOutputPlan {
        output_path,
        output_paths,
        units,
        skipped: false,
        skipped_reason: None,
    })
}

fn group_plan(group: ResolvedGroupOutput, page_numbers: Option<Vec<u32>>) -> SourceOutputPlan {
    let skipped = group.directory.skipped;
    let units = if skipped {
        Vec::new()
    } else {
        vec![PlannedTaskOutput {
            output_path: group.directory.path.clone(),
            output_paths: Some(group.paths.clone()),
            page_numbers,
            font_index: None,
            font_instance: None,
        }]
    };
    SourceOutputPlan {
        output_path: group.directory.path,
        output_paths: group.paths,
        units,
        skipped,
        skipped_reason: skipped.then(|| "输出文件夹已存在，当前冲突策略为跳过".into()),
    }
}

fn expand_task_units(
    request: &CreateTasksRequest,
    metadata: Option<&MediaInputMetadata>,
) -> Result<Vec<(Option<u32>, Option<FontInstance>)>, String> {
    if request.kind != TaskKind::Font {
        return Ok(vec![(None, None)]);
    }
    let opts: FontOptions = serde_json::from_value(request.options.clone())
        .map_err(|_| "字体参数无效".to_string())?;
    if opts.operation == "splitCollection" {
        let indexes: Vec<u32> = if let Some(ref idx) = request.font_indexes {
            idx.clone()
        } else if let Some(count) = metadata.and_then(|m| m.font_count) {
            (0..count).collect()
        } else {
            return Err("无法确定字体集合数量，请重新检查文件".into());
        };
        if indexes.is_empty() {
            return Err("无法确定字体集合数量，请重新检查文件".into());
        }
        return Ok(indexes.into_iter().map(|i| (Some(i), None)).collect());
    }
    if opts.operation == "variableStatic" {
        let instances = request
            .font_instances
            .clone()
            .or_else(|| metadata.and_then(|m| m.font_instances.clone()))
            .unwrap_or_default();
        if instances.is_empty() {
            return Err("无法确定可变字体实例，请重新检查文件".into());
        }
        return Ok(instances.into_iter().map(|inst| (None, Some(inst))).collect());
    }
    Ok(vec![(None, None)])
}
