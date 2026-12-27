//! 6. Global Brand Kit & Color Harmony Recolor Wheel:
//! HSL/OKLCH harmony generator (`Complementary`, `Analogous`, `Triadic`, `SplitComplementary`,
//! `Tetradic`, `Monochromatic`) + instant full-illustration color recoloring preserving relative
//! luminance hierarchy.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use vectorcraft_color::oklab::{from_oklch, to_oklch};
use vectorcraft_color::{Color, Paint, hsl_to_rgb, rgb_to_hsl};
use vectorcraft_doc::{AppearanceItem, Document, Node};

use super::geom2d::Rgba8;

/// Standard color harmony rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HarmonyRule {
    Complementary,
    Analogous,
    Triadic,
    SplitComplementary,
    Tetradic,
    Monochromatic,
}

/// Color space used to rotate harmony hues.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HarmonySpace {
    Oklch,
    Hsl,
}

/// Named swatch inside a Brand Kit palette.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BrandSwatch {
    pub name: String,
    pub color: Rgba8,
    pub hex: String,
    pub oklch: [f64; 3],
}

/// Brand palette produced by the harmony generator.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BrandPalette {
    pub rule: HarmonyRule,
    pub space: HarmonySpace,
    pub swatches: Vec<BrandSwatch>,
}

/// Relative sRGB luminance (WCAG 2.1) for contrast checking.
pub fn relative_luminance(c: Rgba8) -> f64 {
    let lin = |u: u8| -> f64 {
        let s = f64::from(u) / 255.0;
        if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
}

/// WCAG 2.1 contrast ratio between two colors (`1.0..=21.0`).
pub fn contrast_ratio(a: Rgba8, b: Rgba8) -> f64 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

fn rotate_color(seed: Rgba8, hue_delta_deg: f64, l_delta: f64, space: HarmonySpace) -> Rgba8 {
    let rgb = seed.to_f32_rgb();
    let out_rgb = match space {
        HarmonySpace::Oklch => {
            let [l, c, h] = to_oklch(rgb);
            let nl = (l + l_delta).clamp(0.05, 0.96);
            let nh = (h + hue_delta_deg).rem_euclid(360.0);
            from_oklch(nl, c, nh).0
        }
        HarmonySpace::Hsl => {
            let [h, s, l] = rgb_to_hsl(rgb);
            let nh = (h + hue_delta_deg as f32).rem_euclid(360.0);
            let nl = (l + l_delta as f32).clamp(0.05, 0.95);
            hsl_to_rgb([nh, s, nl])
        }
    };
    Rgba8::from_f32_rgba([out_rgb[0], out_rgb[1], out_rgb[2], f32::from(seed.a) / 255.0])
}

/// Generate a color harmony palette from `seed` using `rule` in `space`.
pub fn generate_harmony(seed: Rgba8, rule: HarmonyRule, space: HarmonySpace, spread_deg: f64) -> BrandPalette {
    let spread = spread_deg.clamp(5.0, 90.0);
    let offsets: Vec<(&'static str, f64, f64)> = match rule {
        HarmonyRule::Complementary => vec![("Primary", 0.0, 0.0), ("Complement", 180.0, 0.0), ("Tint", 0.0, 0.16), ("Shade", 180.0, -0.14)],
        HarmonyRule::Analogous => vec![
            ("Analogous -", -spread, 0.0),
            ("Primary", 0.0, 0.0),
            ("Analogous +", spread, 0.0),
            ("Accent", spread * 2.0, 0.06),
        ],
        HarmonyRule::Triadic => vec![("Primary", 0.0, 0.0), ("Triad B", 120.0, 0.0), ("Triad C", 240.0, 0.0)],
        HarmonyRule::SplitComplementary => vec![
            ("Primary", 0.0, 0.0),
            ("Split -", 180.0 - spread, 0.0),
            ("Split +", 180.0 + spread, 0.0),
        ],
        HarmonyRule::Tetradic => vec![
            ("Primary", 0.0, 0.0),
            ("Tetrad B", 90.0, 0.0),
            ("Tetrad C", 180.0, 0.0),
            ("Tetrad D", 270.0, 0.0),
        ],
        HarmonyRule::Monochromatic => vec![
            ("Deep Shade", 0.0, -0.24),
            ("Shade", 0.0, -0.12),
            ("Primary", 0.0, 0.0),
            ("Tint", 0.0, 0.14),
            ("Highlight", 0.0, 0.26),
        ],
    };

    let swatches = offsets
        .into_iter()
        .map(|(name, dh, dl)| {
            let color = rotate_color(seed, dh, dl, space);
            let oklch = to_oklch(color.to_f32_rgb());
            BrandSwatch { name: name.to_owned(), color, hex: color.to_hex(), oklch }
        })
        .collect();

    BrandPalette { rule, space, swatches }
}

fn hue_distance_deg(a: f64, b: f64) -> f64 {
    let diff = (a - b).abs() % 360.0;
    if diff > 180.0 { 360.0 - diff } else { diff }
}

/// Recolor a single color toward `target_palette` in OKLCH while preserving relative luminance.
pub fn recolor_single(color: Rgba8, target_palette: &[Rgba8], preserve_luminance: bool, strength: f64) -> Rgba8 {
    if target_palette.is_empty() {
        return color;
    }
    let mix = strength.clamp(0.0, 1.0);
    if mix <= 1e-6 {
        return color;
    }
    let [src_l, src_c, src_h] = to_oklch(color.to_f32_rgb());
    // Keep pure achromatic neutrals close to gray unless strength forces tinting.
    if src_c < 0.015 {
        return color;
    }

    let mut best_target = to_oklch(target_palette[0].to_f32_rgb());
    let mut best_score = f64::INFINITY;
    for &cand in target_palette {
        let lch = to_oklch(cand.to_f32_rgb());
        let score = hue_distance_deg(src_h, lch[2]) + (src_l - lch[0]).abs() * 40.0;
        if score < best_score {
            best_score = score;
            best_target = lch;
        }
    }

    let out_l = if preserve_luminance { src_l } else { src_l + (best_target[0] - src_l) * mix };
    let out_c = src_c + (best_target[1] - src_c) * mix;
    // Shortest angular interpolation for hue.
    let mut dh = (best_target[2] - src_h + 540.0).rem_euclid(360.0) - 180.0;
    if !dh.is_finite() {
        dh = 0.0;
    }
    let out_h = (src_h + dh * mix).rem_euclid(360.0);
    let (rgb, _) = from_oklch(out_l, out_c, out_h);
    Rgba8::from_f32_rgba([rgb[0], rgb[1], rgb[2], f32::from(color.a) / 255.0])
}

/// Recolor an entire list of artwork colors in one pass, preserving luminance ordering.
pub fn recolor_illustration(colors: &[Rgba8], target_palette: &[Rgba8], preserve_luminance: bool, strength: f64) -> Vec<Rgba8> {
    colors
        .iter()
        .map(|&c| recolor_single(c, target_palette, preserve_luminance, strength))
        .collect()
}

fn recolor_paint_in_place(paint: &mut Paint, palette: &[Rgba8], preserve_luminance: bool, strength: f64) -> usize {
    match paint {
        Paint::Solid { color, .. } => {
            let [r, g, b, a] = color.to_rgba8(1.0);
            let mapped = recolor_single(Rgba8::new(r, g, b, a), palette, preserve_luminance, strength);
            *color = Color::rgb8(mapped.r, mapped.g, mapped.b);
            1
        }
        Paint::Gradient(gp) => {
            let mut count = 0;
            for stop in &mut gp.gradient.stops {
                let [r, g, b, a] = stop.color.to_rgba8(1.0);
                let mapped = recolor_single(Rgba8::new(r, g, b, a), palette, preserve_luminance, strength);
                stop.color = Color::rgb8(mapped.r, mapped.g, mapped.b);
                count += 1;
            }
            count
        }
        Paint::None | Paint::Pattern { .. } => 0,
    }
}

const MAX_RECOLOR_DEPTH: usize = 256;

fn recolor_node_recursive(node: &mut Node, palette: &[Rgba8], preserve_luminance: bool, strength: f64, depth: usize) -> usize {
    if depth > MAX_RECOLOR_DEPTH {
        return 0;
    }
    let mut changed = 0usize;
    for item in &mut node.appearance.items {
        match item {
            AppearanceItem::Fill(f) => changed += recolor_paint_in_place(&mut f.paint, palette, preserve_luminance, strength),
            AppearanceItem::Stroke(s) => changed += recolor_paint_in_place(&mut s.paint, palette, preserve_luminance, strength),
        }
    }
    if let Some(children) = node.children_mut() {
        for ch in children {
            changed += recolor_node_recursive(Arc::make_mut(ch), palette, preserve_luminance, strength, depth + 1);
        }
    }
    changed
}

/// Instantly recolor all solid fills, strokes, and gradient stops across a `vectorcraft_doc::Document`.
pub fn recolor_document_colors(doc: &mut Document, target_palette: &[Rgba8], preserve_luminance: bool, strength: f64) -> usize {
    if target_palette.is_empty() {
        return 0;
    }
    let mut total = 0usize;
    for layer in &mut doc.layers {
        total += recolor_node_recursive(Arc::make_mut(layer), target_palette, preserve_luminance, strength, 0);
    }
    total
}
