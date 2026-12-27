//! Pure-Rust anti-aliased RGBA specimen and single-glyph preview renderer.

use serde::{Deserialize, Serialize};

use crate::glyph::{FontProject, Glyph};
use crate::interpolate::{flatten_contour_to_quads, materialize_instance};

/// Rendering configuration for specimen previews.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpecimenConfig {
    pub text: String,
    pub width: u32,
    pub height: u32,
    pub font_px: f32,
    pub show_guides: bool,
    pub bg_rgba: [u8; 4],
    pub fg_rgba: [u8; 4],
}

impl Default for SpecimenConfig {
    fn default() -> Self {
        Self {
            text: "COCUT TYPE 01".into(),
            width: 640,
            height: 200,
            font_px: 72.0,
            show_guides: true,
            bg_rgba: [0x0D, 0x0F, 0x14, 0xFF],
            fg_rgba: [0xEC, 0xEF, 0xF4, 0xFF],
        }
    }
}

/// Render a single glyph centered on an obsidian inspection canvas with metrics guides.
pub fn render_glyph_rgba(glyph: &Glyph, units_per_em: u16, width: u32, height: u32) -> Vec<u8> {
    let w = width.clamp(16, 1024);
    let h = height.clamp(16, 1024);
    let mut buf = fill_rgba(w, h, [0x0D, 0x0F, 0x14, 0xFF]);
    let scale = (h as f32 * 0.62) / units_per_em.max(100) as f32;
    let base_y = h as f32 * 0.76;
    let origin_x = (w as f32 - glyph.advance_width as f32 * scale) * 0.5;
    draw_horizontal_guide(&mut buf, w, h, base_y.round() as i32, [0x3B, 0x82, 0xF6, 0x88]);
    draw_horizontal_guide(&mut buf, w, h, (base_y - 700.0 * scale).round() as i32, [0x3A, 0x42, 0x56, 0x99]);
    let polys = glyph_polygons(glyph, origin_x, base_y, scale);
    rasterize_polygons_aa(&mut buf, w, h, &polys, [0xEC, 0xEF, 0xF4, 0xFF]);
    buf
}

/// Render a kerning-aware multi-character specimen line with 4x supersampled AA.
pub fn render_specimen_rgba(project: &FontProject, cfg: &SpecimenConfig) -> Vec<u8> {
    let w = cfg.width.clamp(32, 2048);
    let h = cfg.height.clamp(32, 1024);
    let mut buf = fill_rgba(w, h, cfg.bg_rgba);
    let inst = materialize_instance(project);
    let scale = cfg.font_px / project.meta.units_per_em.max(100) as f32;
    let base_y = h as f32 * 0.68;

    if cfg.show_guides {
        draw_horizontal_guide(&mut buf, w, h, base_y.round() as i32, [0x3B, 0x82, 0xF6, 0x66]);
        let cap_y = (base_y - 700.0 * scale).round() as i32;
        draw_horizontal_guide(&mut buf, w, h, cap_y, [0x2C, 0x33, 0x42, 0xAA]);
    }

    let mut pen_x = 28.0f32;
    let mut prev_cp: Option<u32> = None;
    let mut all_polys: Vec<Vec<(f32, f32)>> = Vec::new();
    for ch in cfg.text.chars() {
        let cp = ch as u32;
        if let Some(prev) = prev_cp {
            pen_x += project.kerning_between(prev, cp) as f32 * scale;
        }
        if let Some(g) = inst.glyphs.get(&cp) {
            let mut gp = glyph_polygons(g, pen_x, base_y, scale);
            all_polys.append(&mut gp);
            pen_x += g.advance_width as f32 * scale;
        } else {
            pen_x += 320.0 * scale;
        }
        prev_cp = Some(cp);
    }
    rasterize_polygons_aa(&mut buf, w, h, &all_polys, cfg.fg_rgba);
    buf
}

fn fill_rgba(w: u32, h: u32, color: [u8; 4]) -> Vec<u8> {
    let mut buf = Vec::with_capacity((w as usize) * (h as usize) * 4);
    for _ in 0..((w as usize) * (h as usize)) {
        buf.extend_from_slice(&color);
    }
    buf
}

fn draw_horizontal_guide(buf: &mut [u8], w: u32, h: u32, y: i32, color: [u8; 4]) {
    if y < 0 || y >= h as i32 {
        return;
    }
    let alpha = color[3] as f32 / 255.0;
    for x in 0..(w as usize) {
        let idx = ((y as usize) * (w as usize) + x) * 4;
        blend_pixel(&mut buf[idx..idx + 4], color, alpha);
    }
}

fn glyph_polygons(glyph: &Glyph, origin_x: f32, base_y: f32, scale: f32) -> Vec<Vec<(f32, f32)>> {
    glyph
        .contours
        .iter()
        .filter_map(|c| {
            let raw = flatten_contour_to_quads(c, 5);
            if raw.len() < 3 {
                return None;
            }
            let mapped = raw
                .into_iter()
                .map(|(x, y)| (origin_x + x * scale, base_y - y * scale))
                .collect();
            Some(mapped)
        })
        .collect()
}

fn rasterize_polygons_aa(
    buf: &mut [u8],
    w: u32,
    h: u32,
    polys: &[Vec<(f32, f32)>],
    color: [u8; 4],
) {
    if polys.is_empty() {
        return;
    }
    let edges = collect_edges(polys);
    let sub_y: [f32; 4] = [0.125, 0.375, 0.625, 0.875];
    let mut xs: Vec<(f32, i32)> = Vec::with_capacity(64);
    for py in 0..h {
        let mut row_cov = vec![0u8; w as usize];
        for &sy in &sub_y {
            let scan_y = py as f32 + sy;
            xs.clear();
            for &(x0, y0, x1, y1, dir) in &edges {
                if (y0 <= scan_y && y1 > scan_y) || (y1 <= scan_y && y0 > scan_y) {
                    let t = (scan_y - y0) / (y1 - y0);
                    xs.push((x0 + t * (x1 - x0), dir));
                }
            }
            xs.sort_by(|a, b| a.0.total_cmp(&b.0));
            accumulate_winding_span(&xs, &mut row_cov);
        }
        apply_row_coverage(buf, w, py, &row_cov, color);
    }
}

fn collect_edges(polys: &[Vec<(f32, f32)>]) -> Vec<(f32, f32, f32, f32, i32)> {
    let mut edges = Vec::new();
    for poly in polys {
        let n = poly.len();
        for i in 0..n {
            let (x0, y0) = poly[i];
            let (x1, y1) = poly[(i + 1) % n];
            if (y1 - y0).abs() > 1e-5 {
                let dir = if y1 > y0 { 1 } else { -1 };
                edges.push((x0, y0, x1, y1, dir));
            }
        }
    }
    edges
}

fn accumulate_winding_span(xs: &[(f32, i32)], row_cov: &mut [u8]) {
    let w = row_cov.len();
    let mut winding = 0i32;
    for i in 0..xs.len().saturating_sub(1) {
        winding += xs[i].1;
        if winding != 0 {
            let start = xs[i].0.floor().max(0.0) as usize;
            let end = xs[i + 1].0.ceil().max(0.0).min(w as f32) as usize;
            for cov in row_cov.iter_mut().take(end).skip(start) {
                *cov = cov.saturating_add(1);
            }
        }
    }
}

fn apply_row_coverage(buf: &mut [u8], w: u32, py: u32, row_cov: &[u8], color: [u8; 4]) {
    let base = (py as usize) * (w as usize) * 4;
    let base_alpha = color[3] as f32 / 255.0;
    for (x, &cov) in row_cov.iter().enumerate() {
        if cov > 0 {
            let alpha = (cov.min(4) as f32 * 0.25) * base_alpha;
            let idx = base + x * 4;
            blend_pixel(&mut buf[idx..idx + 4], color, alpha);
        }
    }
}

#[inline]
fn blend_pixel(dst: &mut [u8], src: [u8; 4], alpha: f32) {
    let inv = 1.0 - alpha;
    dst[0] = (src[0] as f32 * alpha + dst[0] as f32 * inv).round().clamp(0.0, 255.0) as u8;
    dst[1] = (src[1] as f32 * alpha + dst[1] as f32 * inv).round().clamp(0.0, 255.0) as u8;
    dst[2] = (src[2] as f32 * alpha + dst[2] as f32 * inv).round().clamp(0.0, 255.0) as u8;
    dst[3] = 255;
}
