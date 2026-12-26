use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use read_fonts::collections::IntSet;
use read_fonts::types::Tag;
use read_fonts::{FileRef, FontRef, TableProvider};
use skeravar::{Plan, SubsetFlags, parse_instancing_spec, subset_font};
use skrifa::MetadataProvider;
use skrifa::string::StringId;
use tokio_util::sync::CancellationToken;
use write_fonts::FontBuilder;

use crate::constants::{
    CHINESE_3500, CHINESE_6500, CHINESE_8105, CHINESE_PUNCTUATION, latin_basic_chars,
    unique_characters,
};
use crate::media::errors::{MediaError, create_task_command};
use crate::types::{
    FontFormatSupport, FontInspection, FontInspectionAxis, FontInspectionMetrics, FontInstance,
    FontOptions, MediaTask,
};

#[derive(Debug, Clone)]
pub struct FontProbe {
    pub format: String,
    pub font_count: u32,
    pub font_instances: Vec<FontInstance>,
}

fn native_format(sig: &[u8; 4]) -> Result<&'static str, String> {
    match sig {
        b"OTTO" => Ok("otf"),
        b"\x00\x01\x00\x00" | b"true" => Ok("ttf"),
        _ => Err("无法识别字体轮廓格式".into()),
    }
}

pub fn read_font_format_support(
    source_path: &str,
    indexes: Option<&[u32]>,
) -> Result<FontFormatSupport, String> {
    let mut file = File::open(source_path).map_err(|e| format!("无法打开字体文件：{e}"))?;
    let file_size = file
        .metadata()
        .map_err(|e| format!("无法读取字体文件信息：{e}"))?
        .len();
    let mut header = [0u8; 12];
    file.read_exact(&mut header)
        .map_err(|_| "字体文件头不完整".to_string())?;
    let sig: [u8; 4] = header[0..4].try_into().unwrap();
    if &sig != b"ttcf" {
        let wrapped = &sig == b"wOFF" || &sig == b"wOF2";
        let flavor_sig: [u8; 4] = if wrapped {
            header[4..8].try_into().unwrap()
        } else {
            sig
        };
        let native = native_format(&flavor_sig)?;
        return Ok(FontFormatSupport {
            collection: false,
            formats: vec![native.into(), "woff".into(), "woff2".into()],
        });
    }

    let count = u32::from_be_bytes(header[8..12].try_into().unwrap());
    if count == 0 || 12u64 + 4u64 * (count as u64) > file_size {
        return Err("字体集合目录不完整".into());
    }
    if let Some(idxs) = indexes {
        if idxs.iter().any(|&i| i >= count) {
            return Err(format!("字体编号不存在：最多只有 {count} 个字体"));
        }
    }
    let selected: Option<BTreeSet<u32>> = indexes
        .filter(|s| !s.is_empty())
        .map(|s| s.iter().copied().collect());
    let mut native_set: BTreeSet<&'static str> = BTreeSet::new();
    for idx in 0..count {
        if let Some(ref sel) = selected {
            if !sel.contains(&idx) {
                continue;
            }
        }
        file.seek(SeekFrom::Start(12 + 4 * idx as u64))
            .map_err(|_| "字体集合目录不完整".to_string())?;
        let mut off_bytes = [0u8; 4];
        file.read_exact(&mut off_bytes)
            .map_err(|_| "字体集合目录不完整".to_string())?;
        let offset = u32::from_be_bytes(off_bytes) as u64;
        file.seek(SeekFrom::Start(offset))
            .map_err(|_| "字体集合目录不完整".to_string())?;
        let mut face_sig = [0u8; 4];
        file.read_exact(&mut face_sig)
            .map_err(|_| "字体文件头不完整".to_string())?;
        native_set.insert(native_format(&face_sig)?);
        if native_set.len() > 1 {
            return Ok(FontFormatSupport {
                collection: true,
                formats: vec!["woff".into(), "woff2".into()],
            });
        }
    }
    let mut formats: Vec<String> = native_set.into_iter().map(|s| s.to_string()).collect();
    formats.push("woff".into());
    formats.push("woff2".into());
    Ok(FontFormatSupport {
        collection: true,
        formats,
    })
}

pub fn decode_to_sfnt(raw: &[u8]) -> Result<Vec<u8>, String> {
    if raw.len() < 4 {
        return Err("字体文件头不完整".into());
    }
    match &raw[0..4] {
        b"wOFF" => wuff::decompress_woff1(raw).map_err(|e| format!("WOFF1 解码失败：{e:?}")),
        b"wOF2" => wuff::decompress_woff2(raw).map_err(|e| format!("WOFF2 解码失败：{e:?}")),
        _ => Ok(raw.to_vec()),
    }
}

fn extract_standalone_sfnt(font: &FontRef<'_>) -> Vec<u8> {
    let mut builder = FontBuilder::new();
    builder.copy_missing_tables(font.clone());
    builder.build()
}

pub fn encode_from_sfnt(sfnt: &[u8], target_format: &str) -> Result<Vec<u8>, String> {
    match target_format {
        "ttf" | "otf" => {
            if sfnt.len() < 4 {
                return Err("字体输出内容无效".into());
            }
            let expected = match &sfnt[0..4] {
                b"OTTO" => "otf",
                b"\x00\x01\x00\x00" | b"true" => "ttf",
                _ => return Err("字体输出内容与目标格式不匹配".into()),
            };
            if expected != target_format {
                return Err("字体输出内容与目标格式不匹配".into());
            }
            Ok(sfnt.to_vec())
        }
        "woff" => oxifont_webfont::encode_woff1(sfnt).map_err(|e| format!("WOFF1 编码失败：{e}")),
        "woff2" => ttf2woff2::encode(sfnt, ttf2woff2::BrotliQuality::default())
            .map_err(|e| format!("WOFF2 编码失败：{e}")),
        other => Err(format!("不支持的字体输出格式：{other}")),
    }
}

fn read_name_string(font: &FontRef<'_>, id: StringId) -> String {
    font.localized_strings(id)
        .english_or_first()
        .map(|s| s.to_string().trim().to_string())
        .unwrap_or_default()
}

fn read_variation_axes(font: &FontRef<'_>) -> Vec<FontInspectionAxis> {
    font.axes()
        .iter()
        .map(|axis| {
            let tag = axis.tag().to_string();
            let name = font
                .localized_strings(axis.name_id())
                .english_or_first()
                .map(|s| s.to_string().trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| tag.clone());
            FontInspectionAxis {
                tag,
                name,
                min: axis.min_value() as f64,
                default: axis.default_value() as f64,
                max: axis.max_value() as f64,
            }
        })
        .collect()
}

fn read_font_instances(font: &FontRef<'_>, mode: &str) -> Vec<FontInstance> {
    let axes = font.axes();
    if axes.is_empty() {
        return Vec::new();
    }
    let default_axes = || -> BTreeMap<String, f64> {
        axes.iter()
            .map(|a| (a.tag().to_string(), a.default_value() as f64))
            .collect()
    };
    if mode == "default" {
        return vec![FontInstance {
            name: "默认实例".into(),
            axes: default_axes(),
        }];
    }
    let axis_tags: Vec<String> = axes.iter().map(|a| a.tag().to_string()).collect();
    let named: Vec<FontInstance> = font
        .named_instances()
        .iter()
        .filter_map(|inst| {
            let name = font
                .localized_strings(inst.subfamily_name_id())
                .english_or_first()
                .map(|s| s.to_string().trim().to_string())
                .filter(|s| !s.is_empty())?;
            let coords: BTreeMap<String, f64> = axis_tags
                .iter()
                .zip(inst.user_coords())
                .map(|(tag, val)| (tag.clone(), val as f64))
                .collect();
            Some(FontInstance { name, axes: coords })
        })
        .collect();
    if !named.is_empty() {
        named
    } else {
        vec![FontInstance {
            name: "默认实例".into(),
            axes: default_axes(),
        }]
    }
}

pub fn probe_font_sync(source_path: &str, options: &FontOptions) -> Result<FontProbe, String> {
    let raw = fs::read(source_path).map_err(|e| format!("无法读取字体文件：{e}"))?;
    let sfnt = decode_to_sfnt(&raw)?;
    let file_ref = FileRef::new(&sfnt).map_err(|_| "字体文件解析失败".to_string())?;
    let fonts: Vec<FontRef<'_>> = file_ref.fonts().filter_map(|r| r.ok()).collect();
    if fonts.is_empty() {
        return Err("字体文件中没有可处理的字体".into());
    }
    let font_instances = if options.operation == "variableStatic" {
        read_font_instances(&fonts[0], &options.variable_instance_mode)
    } else {
        Vec::new()
    };
    let ext = Path::new(source_path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_uppercase())
        .unwrap_or_else(|| "字体".into());
    Ok(FontProbe {
        format: ext,
        font_count: fonts.len() as u32,
        font_instances,
    })
}

pub fn inspect_font_file(source_path: &str, preview_url: String) -> Result<FontInspection, String> {
    let raw = fs::read(source_path).map_err(|e| format!("无法读取字体文件：{e}"))?;
    let file_size = raw.len() as u64;
    let sfnt = decode_to_sfnt(&raw)?;
    let file_ref = FileRef::new(&sfnt).map_err(|_| "字体文件解析失败".to_string())?;
    let fonts: Vec<FontRef<'_>> = file_ref.fonts().filter_map(|r| r.ok()).collect();
    let font = fonts
        .first()
        .ok_or_else(|| "字体文件中没有可检查的字体".to_string())?;

    let format = Path::new(source_path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .unwrap_or_default();
    let variation_axes = read_variation_axes(font);
    let read_only_reason = resolve_read_only_reason(font, &format, fonts.len(), variation_axes.len());

    let mut code_points: Vec<u32> = font
        .charmap()
        .mappings()
        .map(|(cp, _)| cp)
        .filter(|&cp| cp <= 0x10_FFFF && !(0xD800..=0xDFFF).contains(&cp))
        .collect();
    code_points.sort_unstable();
    code_points.dedup();

    let head = font.head().ok();
    let hhea = font.hhea().ok();
    let os2 = font.os2().ok();
    let maxp = font.maxp().ok();

    let units_per_em = head
        .as_ref()
        .map(|h| h.units_per_em() as i32)
        .filter(|&u| u > 0)
        .unwrap_or(1000);
    let ascent = hhea
        .as_ref()
        .map(|h| h.ascender().to_i16() as i32)
        .or_else(|| os2.as_ref().map(|o| o.s_typo_ascender() as i32))
        .unwrap_or(0);
    let descent = hhea
        .as_ref()
        .map(|h| h.descender().to_i16() as i32)
        .or_else(|| os2.as_ref().map(|o| o.s_typo_descender() as i32))
        .unwrap_or(0);
    let line_gap = hhea
        .as_ref()
        .map(|h| h.line_gap().to_i16() as i32)
        .or_else(|| os2.as_ref().map(|o| o.s_typo_line_gap() as i32))
        .unwrap_or(0);
    let x_height = os2
        .as_ref()
        .and_then(|o| o.sx_height())
        .map(|v| v as i32)
        .unwrap_or(0);
    let cap_height = os2
        .as_ref()
        .and_then(|o| o.s_cap_height())
        .map(|v| v as i32)
        .unwrap_or(0);
    let glyph_count = maxp.map(|m| m.num_glyphs() as usize).unwrap_or(0);

    Ok(FontInspection {
        source_path: source_path.to_string(),
        preview_url,
        file_name: Path::new(source_path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string(),
        file_size,
        format,
        family_name: read_name_string(font, StringId::FAMILY_NAME),
        subfamily_name: read_name_string(font, StringId::SUBFAMILY_NAME),
        full_name: read_name_string(font, StringId::FULL_NAME),
        postscript_name: read_name_string(font, StringId::POSTSCRIPT_NAME),
        version: read_name_string(font, StringId::VERSION_STRING),
        font_count: fonts.len(),
        glyph_count,
        code_points,
        metrics: FontInspectionMetrics {
            units_per_em,
            ascent,
            descent,
            line_gap,
            x_height,
            cap_height,
        },
        variation_axes,
        editable: read_only_reason.is_none(),
        read_only_reason,
    })
}

pub(super) fn resolve_read_only_reason(
    font: &FontRef<'_>,
    format: &str,
    font_count: usize,
    axis_count: usize,
) -> Option<String> {
    if font_count > 1 || matches!(format, "ttc" | "otc") {
        return Some("字体集合仅支持检查和预览".into());
    }
    if axis_count > 0 {
        return Some("可变字体仅支持检查和预览".into());
    }
    if !matches!(format, "ttf" | "woff" | "woff2") {
        return Some("OTF 字体仅支持检查和预览".into());
    }
    if font.glyf().is_err() || font.loca(None).is_err() {
        return Some("缺少 TrueType 字形轮廓，仅支持检查和预览".into());
    }
    None
}

pub fn resolve_font_subset_text(options: &FontOptions) -> Result<String, String> {
    let latin = latin_basic_chars();
    let extra = options.subset_extra_text.as_deref().unwrap_or("");
    match options.subset_mode.as_str() {
        "latin" => Ok(unique_characters(&[&latin, extra])),
        "chinese" => {
            let preset = match options.subset_chinese_level.as_str() {
                "6500" => CHINESE_6500,
                "8105" => CHINESE_8105,
                _ => CHINESE_3500,
            };
            Ok(unique_characters(&[&latin, CHINESE_PUNCTUATION, preset, extra]))
        }
        _ => {
            let custom = if let Some(ref file) = options.subset_text_file {
                if !file.is_empty() {
                    fs::read_to_string(file).map_err(|e| format!("读取字符集文件失败：{e}"))?
                } else {
                    options.subset_text.clone().unwrap_or_default()
                }
            } else {
                options.subset_text.clone().unwrap_or_default()
            };
            if options.subset_include_latin {
                Ok(unique_characters(&[&latin, &custom]))
            } else {
                Ok(unique_characters(&[&custom]))
            }
        }
    }
}

pub async fn process_font(
    task: &MediaTask,
    cancel: CancellationToken,
    on_progress: impl Fn(u32) + Send + Sync + 'static,
) -> Result<u64, MediaError> {
    if cancel.is_cancelled() {
        return Err(MediaError::Cancelled);
    }
    let task_clone = task.clone();
    tokio::task::spawn_blocking(move || process_font_sync(&task_clone, &cancel, &on_progress))
        .await
        .map_err(|e| MediaError::process(format!("字体处理线程异常：{e}")))?
}

fn process_font_sync(
    task: &MediaTask,
    cancel: &CancellationToken,
    on_progress: &(dyn Fn(u32) + Send + Sync),
) -> Result<u64, MediaError> {
    let options: FontOptions = serde_json::from_value(task.options.clone())
        .map_err(|_| MediaError::process("字体任务参数无效"))?;
    let command = create_task_command(
        "rust-fontations",
        vec![
            options.operation.clone(),
            task.source_path.clone(),
            format!("--output-format={}", options.output_format),
            task.output_path.clone(),
        ],
    );
    let map_err = |msg: String| MediaError::Process {
        message: "字体处理失败，请确认字体文件未损坏或参数有效".into(),
        exit_code: None,
        command: Some(command.clone()),
        stderr_tail: Some(msg),
        log_path: None,
    };

    on_progress(10);
    let raw = fs::read(&task.source_path).map_err(|e| map_err(e.to_string()))?;
    let sfnt = decode_to_sfnt(&raw).map_err(&map_err)?;
    if cancel.is_cancelled() {
        return Err(MediaError::Cancelled);
    }

    let font_index = task.font_index.unwrap_or(0);
    let font = FontRef::from_index(&sfnt, font_index)
        .map_err(|e| map_err(format!("解析字体失败：{e}")))?;

    let output_sfnt = match options.operation.as_str() {
        "subset" => {
            let text = resolve_font_subset_text(&options).map_err(&map_err)?;
            let mut unicodes = IntSet::empty();
            for ch in text.chars() {
                unicodes.insert(ch as u32);
            }
            if unicodes.is_empty() {
                return Err(MediaError::Process {
                    message: "没有指定要保留的字符，无法生成子集字体".into(),
                    exit_code: None,
                    command: Some(command.clone()),
                    stderr_tail: Some("子集字符列表为空".into()),
                    log_path: None,
                });
            }
            let charmap = font.charmap();
            let has_match = unicodes.iter().any(|cp| charmap.map(cp).is_some());
            if !has_match {
                return Err(MediaError::Process {
                    message: "原字体不包含任何所选字符，无法生成子集字体".into(),
                    exit_code: None,
                    command: Some(command.clone()),
                    stderr_tail: Some("所选字符与原字体字符映射表无交集".into()),
                    log_path: None,
                });
            }

            let mut drop_tables = IntSet::empty();
            drop_tables.insert(Tag::new(b"meta"));
            let mut all_scripts = IntSet::empty();
            all_scripts.invert();
            let mut all_features = IntSet::empty();
            all_features.invert();
            let mut all_name_ids = IntSet::empty();
            all_name_ids.invert();
            let mut all_name_langs = IntSet::empty();
            all_name_langs.invert();

            on_progress(35);
            let plan = Plan::new(
                &IntSet::empty(),
                &unicodes,
                &font,
                SubsetFlags::SUBSET_FLAGS_DEFAULT | SubsetFlags::SUBSET_FLAGS_NAME_LEGACY,
                &drop_tables,
                &all_scripts,
                &all_features,
                &all_name_ids,
                &all_name_langs,
                &None,
            );
            let out = subset_font(&font, &plan)
                .map_err(|e| map_err(format!("字体子集/转换失败：{e:?}")))?;
            let out_font = FontRef::new(&out)
                .map_err(|e| map_err(format!("验证子集字体失败：{e}")))?;
            if out_font.charmap().mappings().next().is_none() {
                return Err(MediaError::Process {
                    message: "原字体不包含任何所选字符，无法生成子集字体".into(),
                    exit_code: None,
                    command: Some(command.clone()),
                    stderr_tail: Some("生成的子集字体不包含任何有效字符映射".into()),
                    log_path: None,
                });
            }
            out
        }
        "variableStatic" => {
            let mut drop_tables = IntSet::empty();
            drop_tables.insert(Tag::new(b"meta"));
            let mut all_scripts = IntSet::empty();
            all_scripts.invert();
            let mut all_features = IntSet::empty();
            all_features.invert();
            let mut all_name_ids = IntSet::empty();
            all_name_ids.invert();
            let mut all_name_langs = IntSet::empty();
            all_name_langs.invert();

            let mut gids = IntSet::empty();
            gids.invert();
            let mut unicodes = IntSet::empty();
            unicodes.invert();
            let spec_str = task
                .font_instance
                .as_ref()
                .map(|inst| {
                    inst.axes
                        .iter()
                        .map(|(k, v)| format!("{k}={v}"))
                        .collect::<Vec<_>>()
                        .join(",")
                })
                .unwrap_or_else(|| "*=drop".into());
            let spec = parse_instancing_spec(&spec_str)
                .map_err(|e| map_err(format!("解析可变字体轴参数失败：{e:?}")))?;

            on_progress(35);
            let plan = Plan::new(
                &gids,
                &unicodes,
                &font,
                SubsetFlags::SUBSET_FLAGS_DEFAULT | SubsetFlags::SUBSET_FLAGS_NAME_LEGACY,
                &drop_tables,
                &all_scripts,
                &all_features,
                &all_name_ids,
                &all_name_langs,
                &Some(spec),
            );
            subset_font(&font, &plan)
                .map_err(|e| map_err(format!("字体子集/转换失败：{e:?}")))?
        }
        _ => {
            on_progress(35);
            extract_standalone_sfnt(&font)
        }
    };
    if cancel.is_cancelled() {
        return Err(MediaError::Cancelled);
    }

    on_progress(75);
    let target_ext = Path::new(&task.output_path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .unwrap_or_else(|| options.output_format.clone());
    let output_bytes = encode_from_sfnt(&output_sfnt, &target_ext).map_err(&map_err)?;
    if output_bytes.is_empty() {
        return Err(map_err("字体处理器没有生成有效输出".into()));
    }
    fs::write(&task.output_path, &output_bytes).map_err(|e| map_err(e.to_string()))?;
    on_progress(100);
    Ok(output_bytes.len() as u64)
}
