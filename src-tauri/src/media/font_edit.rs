use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

use read_fonts::{FileRef, FontRef, TableProvider};
use write_fonts::from_obj::ToOwnedTable;
use write_fonts::tables::glyf::{Bbox, GlyfLocaBuilder, Glyph, SimpleGlyph};
use write_fonts::tables::head::Head;
use write_fonts::tables::hhea::Hhea;
use write_fonts::tables::hmtx::Hmtx;
use write_fonts::tables::os2::Os2;
use write_fonts::tables::post::Post;
use write_fonts::types::{FWord, Fixed, UfWord};
use write_fonts::FontBuilder;

use crate::media::font::{decode_to_sfnt, encode_from_sfnt, resolve_read_only_reason};
use crate::types::FontEditValues;

pub fn save_edited_font_file(
    source_path: &str,
    output_path: &str,
    edits: &FontEditValues,
) -> Result<(), String> {
    let format = Path::new(source_path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .unwrap_or_default();
    let out_ext = Path::new(output_path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .unwrap_or_default();
    if out_ext != format {
        return Err("编辑后的字体必须保持原文件格式".into());
    }

    let raw = fs::read(source_path).map_err(|e| format!("读取源字体失败：{e}"))?;
    let sfnt = decode_to_sfnt(&raw)?;
    let file_ref = FileRef::new(&sfnt).map_err(|_| "字体文件解析失败".to_string())?;
    let fonts: Vec<FontRef<'_>> = file_ref.fonts().filter_map(|r| r.ok()).collect();
    let font = fonts
        .first()
        .ok_or_else(|| "字体文件中没有可编辑的字体".to_string())?;

    let axis_count = font.fvar().map(|f| f.axis_count() as usize).unwrap_or(0);
    if let Some(reason) = resolve_read_only_reason(&format, fonts.len(), axis_count) {
        return Err(reason);
    }

    let edited_sfnt = apply_font_edits(font, edits)?;
    let output_bytes = encode_from_sfnt(&edited_sfnt, &format)?;

    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output_path)
        .map_err(|e| format!("保存编辑字体失败：{e}"))?;
    file.write_all(&output_bytes)
        .map_err(|e| format!("写入编辑字体失败：{e}"))?;
    Ok(())
}

fn clamp_i16(val: f64) -> i16 {
    val.round().clamp(i16::MIN as f64, i16::MAX as f64) as i16
}

fn clamp_u16(val: f64) -> u16 {
    val.round().clamp(0.0, u16::MAX as f64) as u16
}

pub fn apply_font_edits(font: &FontRef<'_>, edits: &FontEditValues) -> Result<Vec<u8>, String> {
    let skew = (edits.skew_x * std::f64::consts::PI / 180.0).tan();

    let loca = font.loca(None).map_err(|_| "字体缺少 loca 表".to_string())?;
    let glyf = font.glyf().map_err(|_| "字体缺少 glyf 表".to_string())?;
    let num_glyphs = font
        .maxp()
        .map(|m| m.num_glyphs() as u32)
        .map_err(|_| "字体缺少 maxp 表".to_string())?;

    let mut builder = GlyfLocaBuilder::new();
    let mut font_x_min = i16::MAX;
    let mut font_y_min = i16::MAX;
    let mut font_x_max = i16::MIN;
    let mut font_y_max = i16::MIN;
    let mut has_bounds = false;
    let mut glyph_x_mins: Vec<Option<i16>> = vec![None; num_glyphs as usize];

    for gid in 0..num_glyphs {
        let glyph_opt = loca
            .get_glyf(read_fonts::types::GlyphId::new(gid), &glyf)
            .map_err(|e| format!("读取字形失败：{e}"))?;
        let owned = match glyph_opt {
            None => Glyph::Empty,
            Some(read_fonts::tables::glyf::Glyph::Simple(simple)) => {
                let mut sg: SimpleGlyph = simple.to_owned_table();
                sg.contours = sg
                    .contours
                    .into_iter()
                    .map(|contour| {
                        let pts: Vec<_> = contour
                            .iter()
                            .map(|pt| {
                                let scaled_y = (pt.y as f64) * edits.scale_y;
                                let mut next = *pt;
                                next.x = clamp_i16(
                                    (pt.x as f64) * edits.scale_x + scaled_y * skew + edits.offset_x,
                                );
                                next.y = clamp_i16(scaled_y + edits.offset_y);
                                next
                            })
                            .collect();
                        write_fonts::tables::glyf::Contour::from(pts)
                    })
                    .collect();
                sg.instructions.clear();
                sg.recompute_bounding_box();
                let b = sg.bbox;
                font_x_min = font_x_min.min(b.x_min);
                font_y_min = font_y_min.min(b.y_min);
                font_x_max = font_x_max.max(b.x_max);
                font_y_max = font_y_max.max(b.y_max);
                has_bounds = true;
                glyph_x_mins[gid as usize] = Some(b.x_min);
                Glyph::Simple(sg)
            }
            Some(read_fonts::tables::glyf::Glyph::Composite(comp)) => {
                let mut cg: write_fonts::tables::glyf::CompositeGlyph = comp.to_owned_table();
                let b = cg.bbox;
                let tx_min = clamp_i16((b.x_min as f64) * edits.scale_x + edits.offset_x);
                let ty_min = clamp_i16((b.y_min as f64) * edits.scale_y + edits.offset_y);
                let tx_max = clamp_i16((b.x_max as f64) * edits.scale_x + edits.offset_x);
                let ty_max = clamp_i16((b.y_max as f64) * edits.scale_y + edits.offset_y);
                cg.bbox = Bbox {
                    x_min: tx_min.min(tx_max),
                    y_min: ty_min.min(ty_max),
                    x_max: tx_min.max(tx_max),
                    y_max: ty_min.max(ty_max),
                };
                font_x_min = font_x_min.min(cg.bbox.x_min);
                font_y_min = font_y_min.min(cg.bbox.y_min);
                font_x_max = font_x_max.max(cg.bbox.x_max);
                font_y_max = font_y_max.max(cg.bbox.y_max);
                has_bounds = true;
                glyph_x_mins[gid as usize] = Some(cg.bbox.x_min);
                Glyph::Composite(cg)
            }
        };
        builder
            .add_glyph(&owned)
            .map_err(|e| format!("写入字形失败：{e}"))?;
    }

    let (new_glyf, new_loca, loca_format) = builder.build();

    let mut head: Head = font
        .head()
        .map_err(|_| "字体缺少 head 表".to_string())?
        .to_owned_table();
    head.index_to_loc_format = match loca_format {
        write_fonts::tables::loca::LocaFormat::Short => 0,
        write_fonts::tables::loca::LocaFormat::Long => 1,
    };
    if has_bounds {
        head.x_min = font_x_min;
        head.y_min = font_y_min;
        head.x_max = font_x_max;
        head.y_max = font_y_max;
    }

    let mut hhea: Hhea = font
        .hhea()
        .map_err(|_| "字体缺少 hhea 表".to_string())?
        .to_owned_table();
    hhea.ascender = FWord::new(clamp_i16(edits.ascent as f64));
    hhea.descender = FWord::new(clamp_i16(edits.descent as f64));
    hhea.line_gap = FWord::new(clamp_i16(edits.line_gap as f64));

    let mut hmtx: Hmtx = font
        .hmtx()
        .map_err(|_| "字体缺少 hmtx 表".to_string())?
        .to_owned_table();
    let mut max_adv = 0u16;
    for (idx, metric) in hmtx.h_metrics.iter_mut().enumerate() {
        let next_adv = clamp_u16((metric.advance as f64) * edits.scale_x + edits.advance_width_delta);
        metric.advance = next_adv;
        max_adv = max_adv.max(next_adv);
        if let Some(Some(x_min)) = glyph_x_mins.get(idx) {
            metric.side_bearing = *x_min;
        }
    }
    let base_idx = hmtx.h_metrics.len();
    for (offset, lsb) in hmtx.left_side_bearings.iter_mut().enumerate() {
        if let Some(Some(x_min)) = glyph_x_mins.get(base_idx + offset) {
            *lsb = *x_min;
        }
    }
    hhea.advance_width_max = UfWord::new(max_adv);

    let mut font_builder = FontBuilder::new();
    font_builder
        .add_table(&head)
        .map_err(|e| format!("写入 head 表失败：{e}"))?;
    font_builder
        .add_table(&hhea)
        .map_err(|e| format!("写入 hhea 表失败：{e}"))?;
    font_builder
        .add_table(&hmtx)
        .map_err(|e| format!("写入 hmtx 表失败：{e}"))?;
    font_builder
        .add_table(&new_glyf)
        .map_err(|e| format!("写入 glyf 表失败：{e}"))?;
    font_builder
        .add_table(&new_loca)
        .map_err(|e| format!("写入 loca 表失败：{e}"))?;

    if let Ok(os2_ref) = font.os2() {
        let mut os2: Os2 = os2_ref.to_owned_table();
        os2.s_typo_ascender = clamp_i16(edits.ascent as f64);
        os2.s_typo_descender = clamp_i16(edits.descent as f64);
        os2.s_typo_line_gap = clamp_i16(edits.line_gap as f64);
        let win_ascent = (edits.ascent as f64)
            .max(if has_bounds { font_y_max as f64 } else { 0.0 })
            .max(0.0);
        let win_descent = (edits.descent.abs() as f64)
            .max(if has_bounds {
                (font_y_min.min(0) as f64).abs()
            } else {
                0.0
            })
            .max(0.0);
        os2.us_win_ascent = clamp_u16(win_ascent);
        os2.us_win_descent = clamp_u16(win_descent);
        if os2.sx_height.is_some() {
            os2.sx_height = Some(clamp_i16(edits.x_height as f64));
        }
        if os2.s_cap_height.is_some() {
            os2.s_cap_height = Some(clamp_i16(edits.cap_height as f64));
        }
        font_builder
            .add_table(&os2)
            .map_err(|e| format!("写入 OS/2 表失败：{e}"))?;
    }

    if let Ok(post_ref) = font.post() {
        let mut post: Post = post_ref.to_owned_table();
        let next_angle = post.italic_angle.to_f64() - edits.skew_x;
        post.italic_angle = Fixed::from_f64(next_angle);
        font_builder
            .add_table(&post)
            .map_err(|e| format!("写入 post 表失败：{e}"))?;
    }

    font_builder.copy_missing_tables(font.clone());
    Ok(font_builder.build())
}
