use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

use read_fonts::{FileRef, FontRef, TableProvider};
use write_fonts::from_obj::ToOwnedTable;
use write_fonts::tables::glyf::{Anchor, Bbox, CompositeGlyph, GlyfLocaBuilder, Glyph, SimpleGlyph, Transform};
use write_fonts::tables::head::Head;
use write_fonts::tables::hhea::Hhea;
use write_fonts::tables::hmtx::Hmtx;
use write_fonts::tables::os2::Os2;
use write_fonts::types::{F2Dot14, FWord, Fixed, Tag, UfWord};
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
    if let Some(reason) = resolve_read_only_reason(font, &format, fonts.len(), axis_count) {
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

fn collect_glyph_points(gid: u32, glyphs: &[Glyph], depth: usize) -> Vec<(f64, f64)> {
    if depth > 32 {
        return Vec::new();
    }
    let Some(glyph) = glyphs.get(gid as usize) else {
        return Vec::new();
    };
    match glyph {
        Glyph::Empty => Vec::new(),
        Glyph::Simple(sg) => sg
            .contours
            .iter()
            .flat_map(|c| c.iter().map(|pt| (pt.x as f64, pt.y as f64)))
            .collect(),
        Glyph::Composite(cg) => {
            let mut acc: Vec<(f64, f64)> = Vec::new();
            for comp in cg.components() {
                let sub_pts = collect_glyph_points(comp.glyph.to_u32(), glyphs, depth + 1);
                if sub_pts.is_empty() {
                    continue;
                }
                let xx = comp.transform.xx.to_f32() as f64;
                let xy = comp.transform.xy.to_f32() as f64;
                let yx = comp.transform.yx.to_f32() as f64;
                let yy = comp.transform.yy.to_f32() as f64;
                let transformed: Vec<(f64, f64)> = sub_pts
                    .into_iter()
                    .map(|(px, py)| (xx * px + xy * py, yx * px + yy * py))
                    .collect();
                let (dx, dy) = match comp.anchor {
                    Anchor::Offset { x, y } => (x as f64, y as f64),
                    Anchor::Point { base, component } => {
                        if let (Some(&bp), Some(&cp)) =
                            (acc.get(base as usize), transformed.get(component as usize))
                        {
                            (bp.0 - cp.0, bp.1 - cp.1)
                        } else {
                            (0.0, 0.0)
                        }
                    }
                };
                acc.extend(transformed.into_iter().map(|(x, y)| (x + dx, y + dy)));
            }
            acc
        }
    }
}

pub fn apply_font_edits(font: &FontRef<'_>, edits: &FontEditValues) -> Result<Vec<u8>, String> {
    let sx = edits.scale_x;
    let sy = edits.scale_y;
    if !sx.is_finite() || !sy.is_finite() || sx.abs() < 1e-6 || sy.abs() < 1e-6 {
        return Err("字体缩放比例无效".into());
    }
    let skew = (edits.skew_x * std::f64::consts::PI / 180.0).tan();
    let k_eff = sy * skew;
    let ox = edits.offset_x;
    let oy = edits.offset_y;

    let loca = font.loca(None).map_err(|_| "字体缺少 loca 表".to_string())?;
    let glyf = font.glyf().map_err(|_| "字体缺少 glyf 表".to_string())?;
    let num_glyphs = font
        .maxp()
        .map(|m| m.num_glyphs() as u32)
        .map_err(|_| "字体缺少 maxp 表".to_string())?;

    // Pass 1: transform simple glyph contours and composite component transforms/offsets.
    let mut glyphs: Vec<Glyph> = Vec::with_capacity(num_glyphs as usize);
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
                                let scaled_y = (pt.y as f64) * sy;
                                let mut next = *pt;
                                next.x = clamp_i16((pt.x as f64) * sx + scaled_y * skew + ox);
                                next.y = clamp_i16(scaled_y + oy);
                                next
                            })
                            .collect();
                        write_fonts::tables::glyf::Contour::from(pts)
                    })
                    .collect();
                sg.instructions.clear();
                sg.recompute_bounding_box();
                Glyph::Simple(sg)
            }
            Some(read_fonts::tables::glyf::Glyph::Composite(comp)) => {
                let mut cg: CompositeGlyph = comp.to_owned_table();
                cg.set_instructions(&[]);
                for component in cg.components_mut() {
                    let xx = component.transform.xx.to_f32() as f64;
                    let xy = component.transform.xy.to_f32() as f64;
                    let yx = component.transform.yx.to_f32() as f64;
                    let yy = component.transform.yy.to_f32() as f64;
                    let is_identity = (xx - 1.0).abs() < 1e-6
                        && (yy - 1.0).abs() < 1e-6
                        && xy.abs() < 1e-6
                        && yx.abs() < 1e-6;

                    // Global transform T(p) = A*p + t, with A = [[sx, k_eff], [0, sy]], t = [ox, oy],
                    // where k_eff = sy * tan(skew_x) to match simple glyph x' = sx*x + (sy*y)*skew + ox.
                    // Component glyphs are already transformed to p' = A*p + t, so the composite
                    // component transform becomes M' = A * M * A^-1 and d' = A*d + (I - M')*t.
                    let (n_xx, n_xy, n_yx, n_yy) = if is_identity {
                        (1.0, 0.0, 0.0, 1.0)
                    } else {
                        let n_xx = xx + (k_eff / sx) * yx;
                        let n_xy = (sx / sy) * xy + (k_eff / sy) * (yy - xx)
                            - (k_eff * k_eff / (sx * sy)) * yx;
                        let n_yx = (sy / sx) * yx;
                        let n_yy = yy - (k_eff / sx) * yx;
                        (n_xx, n_xy, n_yx, n_yy)
                    };
                    let next_is_identity = (n_xx - 1.0).abs() < 1e-6
                        && (n_yy - 1.0).abs() < 1e-6
                        && n_xy.abs() < 1e-6
                        && n_yx.abs() < 1e-6;
                    component.transform = if next_is_identity {
                        Transform::default()
                    } else {
                        Transform {
                            xx: F2Dot14::from_f32(n_xx.clamp(-2.0, 1.99993896484375) as f32),
                            yx: F2Dot14::from_f32(n_yx.clamp(-2.0, 1.99993896484375) as f32),
                            xy: F2Dot14::from_f32(n_xy.clamp(-2.0, 1.99993896484375) as f32),
                            yy: F2Dot14::from_f32(n_yy.clamp(-2.0, 1.99993896484375) as f32),
                        }
                    };

                    if let Anchor::Offset { x, y } = component.anchor {
                        let mut dx = x as f64;
                        let mut dy = y as f64;
                        if !is_identity
                            && component.flags.scaled_component_offset
                            && !component.flags.unscaled_component_offset
                        {
                            let eff_x = xx * dx + xy * dy;
                            let eff_y = yx * dx + yy * dy;
                            dx = eff_x;
                            dy = eff_y;
                            component.flags.scaled_component_offset = false;
                            component.flags.unscaled_component_offset = true;
                        }
                        let q_xx = component.transform.xx.to_f32() as f64;
                        let q_xy = component.transform.xy.to_f32() as f64;
                        let q_yx = component.transform.yx.to_f32() as f64;
                        let q_yy = component.transform.yy.to_f32() as f64;
                        let next_dx = sx * dx + k_eff * dy + (1.0 - q_xx) * ox - q_xy * oy;
                        let next_dy = sy * dy - q_yx * ox + (1.0 - q_yy) * oy;
                        component.anchor = Anchor::Offset {
                            x: clamp_i16(next_dx),
                            y: clamp_i16(next_dy),
                        };
                    }
                }
                Glyph::Composite(cg)
            }
        };
        glyphs.push(owned);
    }

    // Pass 2: recompute exact composite bounding boxes from transformed component outlines.
    let mut composite_bboxes: Vec<Option<Bbox>> = vec![None; glyphs.len()];
    for (gid, glyph) in glyphs.iter().enumerate() {
        if let Glyph::Composite(cg) = glyph {
            let pts = collect_glyph_points(gid as u32, &glyphs, 0);
            let bbox = if pts.is_empty() {
                let b = cg.bbox;
                let corners = [
                    (b.x_min as f64, b.y_min as f64),
                    (b.x_max as f64, b.y_min as f64),
                    (b.x_min as f64, b.y_max as f64),
                    (b.x_max as f64, b.y_max as f64),
                ];
                let mut x_min = f64::INFINITY;
                let mut y_min = f64::INFINITY;
                let mut x_max = f64::NEG_INFINITY;
                let mut y_max = f64::NEG_INFINITY;
                for (cx, cy) in corners {
                    let ny = cy * sy + oy;
                    let nx = cx * sx + cy * sy * skew + ox;
                    x_min = x_min.min(nx);
                    y_min = y_min.min(ny);
                    x_max = x_max.max(nx);
                    y_max = y_max.max(ny);
                }
                Bbox {
                    x_min: clamp_i16(x_min),
                    y_min: clamp_i16(y_min),
                    x_max: clamp_i16(x_max),
                    y_max: clamp_i16(y_max),
                }
            } else {
                let mut x_min = f64::INFINITY;
                let mut y_min = f64::INFINITY;
                let mut x_max = f64::NEG_INFINITY;
                let mut y_max = f64::NEG_INFINITY;
                for (px, py) in pts {
                    x_min = x_min.min(px);
                    y_min = y_min.min(py);
                    x_max = x_max.max(px);
                    y_max = y_max.max(py);
                }
                Bbox {
                    x_min: clamp_i16(x_min),
                    y_min: clamp_i16(y_min),
                    x_max: clamp_i16(x_max),
                    y_max: clamp_i16(y_max),
                }
            };
            composite_bboxes[gid] = Some(bbox);
        }
    }

    let mut builder = GlyfLocaBuilder::new();
    let mut font_x_min = i16::MAX;
    let mut font_y_min = i16::MAX;
    let mut font_x_max = i16::MIN;
    let mut font_y_max = i16::MIN;
    let mut has_bounds = false;
    let mut glyph_x_mins: Vec<Option<i16>> = vec![None; num_glyphs as usize];

    for (gid, glyph) in glyphs.iter_mut().enumerate() {
        match glyph {
            Glyph::Empty => {}
            Glyph::Simple(sg) => {
                let b = sg.bbox;
                font_x_min = font_x_min.min(b.x_min);
                font_y_min = font_y_min.min(b.y_min);
                font_x_max = font_x_max.max(b.x_max);
                font_y_max = font_y_max.max(b.y_max);
                has_bounds = true;
                glyph_x_mins[gid] = Some(b.x_min);
            }
            Glyph::Composite(cg) => {
                if let Some(b) = composite_bboxes[gid] {
                    cg.bbox = b;
                }
                let b = cg.bbox;
                font_x_min = font_x_min.min(b.x_min);
                font_y_min = font_y_min.min(b.y_min);
                font_x_max = font_x_max.max(b.x_max);
                font_y_max = font_y_max.max(b.y_max);
                has_bounds = true;
                glyph_x_mins[gid] = Some(b.x_min);
            }
        }
        builder
            .add_glyph(glyph)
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

    if let Some(post_data) = font.data_for_tag(Tag::new(b"post")) {
        if post_data.len() >= 8 {
            let mut raw_post = post_data.as_bytes().to_vec();
            let cur_bits = i32::from_be_bytes([raw_post[4], raw_post[5], raw_post[6], raw_post[7]]);
            let next_angle = Fixed::from_bits(cur_bits).to_f64() - edits.skew_x;
            let next_bits = Fixed::from_f64(next_angle).to_bits().to_be_bytes();
            raw_post[4..8].copy_from_slice(&next_bits);
            font_builder.add_raw(Tag::new(b"post"), raw_post);
        }
    }

    font_builder.copy_missing_tables(font.clone());
    Ok(font_builder.build())
}
