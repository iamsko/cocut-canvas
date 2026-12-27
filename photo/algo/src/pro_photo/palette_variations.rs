//! Color Palette Extractor, WCAG 2.1 Contrast Checker & 4-Up Variation Board.
//!
//! 1. **6-Color Dominant Palette Extractor:** Fast strided median-cut + k-means refinement that
//!    extracts exact dominant swatches with coverage ratios and `#RRGGBB` hex codes.
//! 2. **WCAG 2.1 Contrast Checker:** Exact W3C relative luminance and contrast ratio calculation
//!    (`1.0..=21.0`) with `AA Normal (4.5:1)`, `AA Large (3.0:1)`, `AAA Normal (7.0:1)`,
//!    `AAA Large (4.5:1)` pass/fail verdicts and accessible foreground suggestion.
//! 3. **4-Up Automated Variation Board:** Generates a crisp 2×2 studio variation sheet
//!    (Original, Warm Editorial, Cool Studio, High-Contrast Palette Duotone) automatically seeded
//!    from the image's extracted dominant colors.

use photocraft_geom::Rect;
use photocraft_raster::{AllocationError, Surface};
use serde::{Deserialize, Serialize};

use crate::pro_photo::gradient_map::{GradientMapParams, GradientStop, SplitToneParams, apply_gradient_map};
use crate::pro_photo::{RgbaBuffer, format_hex_rgb, lerp, luma};

/// One extracted dominant color swatch.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PaletteSwatch {
    pub rgb: [f32; 3],
    pub hex: String,
    /// Fraction of opaque pixels represented by this cluster (`0.0..=1.0`).
    pub ratio: f32,
    pub luminance: f32,
}

/// WCAG 2.1 legibility classification.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WcagLevel {
    Fail,
    AaLarge,
    Aa,
    Aaa,
}

/// Complete WCAG 2.1 contrast analysis between a foreground text color and a background surface.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WcagContrastReport {
    pub fg_hex: String,
    pub bg_hex: String,
    pub fg_luminance: f64,
    pub bg_luminance: f64,
    pub ratio: f64,
    pub passes_aa_large: bool,
    pub passes_aa_normal: bool,
    pub passes_aaa_large: bool,
    pub passes_aaa_normal: bool,
    pub level: WcagLevel,
    pub suggested_fg_hex: String,
}

/// Metadata for each quadrant of the 4-Up Variation Board.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VariationTileMeta {
    pub index: usize,
    pub label: String,
    pub rect: [u32; 4],
}

/// Output of [`generate_four_up_variation_board`].
#[derive(Clone, Debug)]
pub struct VariationBoardResult {
    pub board: RgbaBuffer,
    pub variants: Vec<VariationTileMeta>,
}

/// Exact W3C WCAG 2.1 sRGB channel linearization.
#[inline]
fn srgb_to_linear_wcag(c: f64) -> f64 {
    let clamped = c.clamp(0.0, 1.0);
    if clamped <= 0.04045 {
        clamped / 12.92
    } else {
        ((clamped + 0.055) / 1.055).powf(2.4)
    }
}

/// Exact W3C WCAG 2.1 relative luminance (`0.0` for `#000000`, `1.0` for `#FFFFFF`).
pub fn wcag_relative_luminance(rgb: [f32; 3]) -> f64 {
    let r = srgb_to_linear_wcag(f64::from(rgb[0]));
    let g = srgb_to_linear_wcag(f64::from(rgb[1]));
    let b = srgb_to_linear_wcag(f64::from(rgb[2]));
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// Exact W3C WCAG 2.1 contrast ratio (`1.0..=21.0`).
pub fn wcag_contrast_ratio(fg: [f32; 3], bg: [f32; 3]) -> f64 {
    let l1 = wcag_relative_luminance(fg);
    let l2 = wcag_relative_luminance(bg);
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

/// Suggest an accessible high-contrast foreground color (pure white or deep charcoal/black) for `bg`.
pub fn suggest_accessible_foreground(bg: [f32; 3]) -> [f32; 3] {
    let white = [1.0, 1.0, 1.0];
    let near_black = [0.06, 0.06, 0.08];
    if wcag_contrast_ratio(white, bg) >= wcag_contrast_ratio(near_black, bg) {
        white
    } else {
        near_black
    }
}

/// Run full WCAG 2.1 AA/AAA text legibility check for `(fg, bg)`.
pub fn check_wcag_contrast(fg: [f32; 3], bg: [f32; 3]) -> WcagContrastReport {
    let fg_l = wcag_relative_luminance(fg);
    let bg_l = wcag_relative_luminance(bg);
    let (hi, lo) = if fg_l >= bg_l { (fg_l, bg_l) } else { (bg_l, fg_l) };
    let ratio = (hi + 0.05) / (lo + 0.05);
    let passes_aa_large = ratio >= 3.0;
    let passes_aa_normal = ratio >= 4.5;
    let passes_aaa_large = ratio >= 4.5;
    let passes_aaa_normal = ratio >= 7.0;
    let level = if passes_aaa_normal {
        WcagLevel::Aaa
    } else if passes_aa_normal {
        WcagLevel::Aa
    } else if passes_aa_large {
        WcagLevel::AaLarge
    } else {
        WcagLevel::Fail
    };
    let suggested = suggest_accessible_foreground(bg);
    WcagContrastReport {
        fg_hex: format_hex_rgb(fg),
        bg_hex: format_hex_rgb(bg),
        fg_luminance: fg_l,
        bg_luminance: bg_l,
        ratio,
        passes_aa_large,
        passes_aa_normal,
        passes_aaa_large,
        passes_aaa_normal,
        level,
        suggested_fg_hex: format_hex_rgb(suggested),
    }
}

#[inline]
fn dist_sq_rgb(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dr = a[0] - b[0];
    let dg = a[1] - b[1];
    let db = a[2] - b[2];
    dr * dr + dg * dg + db * db
}

/// Extract up to `count` dominant colors (default `6`) via fast median-cut seeding + k-means refinement.
pub fn extract_palette(src: &RgbaBuffer, count: usize, sample_stride: usize) -> Vec<PaletteSwatch> {
    let k_target = count.clamp(1, 16);
    if src.is_empty() {
        return Vec::new();
    }
    let step = if sample_stride > 0 {
        sample_stride
    } else {
        // Automatically cap sample set to ~8,000 pixels for sub-millisecond weak-laptop speed!
        (((src.width * src.height) as f64 / 8192.0).sqrt().ceil() as usize).max(1)
    };

    let mut samples: Vec<[f32; 3]> = Vec::new();
    for y in (0..src.height).step_by(step) {
        let row = y * src.width;
        for x in (0..src.width).step_by(step) {
            let p = src.pixels[row + x];
            if p[3] > 0.15 {
                samples.push([p[0].clamp(0.0, 1.0), p[1].clamp(0.0, 1.0), p[2].clamp(0.0, 1.0)]);
            }
        }
    }
    if samples.is_empty() {
        return vec![PaletteSwatch { rgb: [0.0, 0.0, 0.0], hex: "#000000".into(), ratio: 1.0, luminance: 0.0 }];
    }

    // 1. Median-cut bucket splitting to initialize well-separated color centroids deterministically.
    let mut buckets: Vec<Vec<[f32; 3]>> = vec![samples.clone()];
    while buckets.len() < k_target {
        // Pick bucket with widest color channel range (weighted slightly by population).
        let mut best_bi = None;
        let mut best_score = 0.0f32;
        let mut best_axis = 0usize;
        for (bi, b) in buckets.iter().enumerate() {
            if b.len() < 2 {
                continue;
            }
            let mut min_c = [1.0f32; 3];
            let mut max_c = [0.0f32; 3];
            for &c in b {
                for ch in 0..3 {
                    min_c[ch] = min_c[ch].min(c[ch]);
                    max_c[ch] = max_c[ch].max(c[ch]);
                }
            }
            let mut axis = 0usize;
            let mut range = max_c[0] - min_c[0];
            for ch in 1..3 {
                let r = max_c[ch] - min_c[ch];
                if r > range {
                    range = r;
                    axis = ch;
                }
            }
            let score = range * (b.len() as f32).sqrt();
            if range > 1e-4 && score > best_score {
                best_score = score;
                best_bi = Some(bi);
                best_axis = axis;
            }
        }
        let Some(bi) = best_bi else { break };
        let mut bucket = buckets.swap_remove(bi);
        bucket.sort_by(|a, b| a[best_axis].total_cmp(&b[best_axis]));
        let mid = bucket.len() / 2;
        let right = bucket.split_off(mid);
        buckets.push(bucket);
        buckets.push(right);
    }

    let mut centroids: Vec<[f32; 3]> = buckets
        .iter()
        .filter(|b| !b.is_empty())
        .map(|b| {
            let mut sum = [0.0f64; 3];
            for &c in b {
                sum[0] += f64::from(c[0]);
                sum[1] += f64::from(c[1]);
                sum[2] += f64::from(c[2]);
            }
            let inv = 1.0 / b.len() as f64;
            [(sum[0] * inv) as f32, (sum[1] * inv) as f32, (sum[2] * inv) as f32]
        })
        .collect();

    // 2. Fast 6-iteration k-means refinement.
    let k = centroids.len();
    let mut counts = vec![0usize; k];
    for _ in 0..6 {
        let mut sums = vec![[0.0f64; 3]; k];
        counts.fill(0);
        for &s in &samples {
            let mut best_i = 0;
            let mut best_d = f32::MAX;
            for (ci, &c) in centroids.iter().enumerate() {
                let d = dist_sq_rgb(s, c);
                if d < best_d {
                    best_d = d;
                    best_i = ci;
                }
            }
            sums[best_i][0] += f64::from(s[0]);
            sums[best_i][1] += f64::from(s[1]);
            sums[best_i][2] += f64::from(s[2]);
            counts[best_i] += 1;
        }
        for ci in 0..k {
            if counts[ci] > 0 {
                let inv = 1.0 / counts[ci] as f64;
                centroids[ci] = [(sums[ci][0] * inv) as f32, (sums[ci][1] * inv) as f32, (sums[ci][2] * inv) as f32];
            }
        }
    }

    let total = samples.len().max(1) as f32;
    let mut swatches: Vec<PaletteSwatch> = centroids
        .into_iter()
        .zip(counts)
        .filter(|(_, c)| *c > 0)
        .map(|(rgb, c)| PaletteSwatch {
            rgb,
            hex: format_hex_rgb(rgb),
            ratio: c as f32 / total,
            luminance: luma(rgb),
        })
        .collect();
    swatches.sort_by(|a, b| b.ratio.total_cmp(&a.ratio));
    swatches
}

/// Generate a crisp 2×2 4-Up Variation Board comparing 4 automated color/tone treatments.
pub fn generate_four_up_variation_board(src: &RgbaBuffer, gutter_px: usize) -> VariationBoardResult {
    if src.is_empty() {
        return VariationBoardResult { board: src.clone(), variants: Vec::new() };
    }
    let w = src.width;
    let h = src.height;
    let gutter = gutter_px.min(w / 10).min(h / 10);
    let tile_w = ((w.saturating_sub(gutter * 3)) / 2).max(1);
    let tile_h = ((h.saturating_sub(gutter * 3)) / 2).max(1);

    let thumb = src.resize_bilinear(tile_w, tile_h);
    let palette = extract_palette(&thumb, 6, 1);

    // Pick darkest & brightest swatches from the extracted palette for the custom duotone variant.
    let darkest = palette
        .iter()
        .min_by(|a, b| a.luminance.total_cmp(&b.luminance))
        .map(|s| s.rgb)
        .unwrap_or([0.08, 0.06, 0.16]);
    let brightest = palette
        .iter()
        .max_by(|a, b| a.luminance.total_cmp(&b.luminance))
        .map(|s| s.rgb)
        .unwrap_or([0.96, 0.84, 0.56]);

    // Variant 0: Original Reference.
    let v0 = thumb.clone();
    // Variant 1: Warm Editorial Lift (warm highlights, cool shadows + slight contrast).
    let v1 = apply_gradient_map(
        &thumb,
        &GradientMapParams {
            stops: Vec::new(),
            preset: None,
            split_tone: Some(SplitToneParams { shadow_hue_deg: 215.0, shadow_sat: 0.40, highlight_hue_deg: 36.0, highlight_sat: 0.55, balance: 0.1 }),
            intensity: 0.9,
            preserve_luminance: false,
            dither: false,
        },
    );
    // Variant 2: Cool Studio / Cyber Teal-Magenta grade.
    let v2 = apply_gradient_map(
        &thumb,
        &GradientMapParams {
            stops: Vec::new(),
            preset: None,
            split_tone: Some(SplitToneParams { shadow_hue_deg: 265.0, shadow_sat: 0.55, highlight_hue_deg: 185.0, highlight_sat: 0.55, balance: -0.05 }),
            intensity: 0.95,
            preserve_luminance: false,
            dither: false,
        },
    );
    // Variant 3: High-Contrast Palette Duotone seeded directly from extracted dominant colors.
    let accent = [
        lerp(darkest[0], 0.08, 0.45),
        lerp(darkest[1], 0.06, 0.45),
        lerp(darkest[2], 0.14, 0.45),
    ];
    let pop = [
        lerp(brightest[0], 1.0, 0.35),
        lerp(brightest[1], 0.92, 0.35),
        lerp(brightest[2], 0.72, 0.35),
    ];
    let v3 = apply_gradient_map(
        &thumb,
        &GradientMapParams {
            stops: vec![GradientStop { pos: 0.0, color: accent }, GradientStop { pos: 1.0, color: pop }],
            preset: None,
            split_tone: None,
            intensity: 0.88,
            preserve_luminance: false,
            dither: true,
        },
    );

    let mut board = RgbaBuffer::filled(w, h, [0.07, 0.07, 0.09, 1.0]);
    let placements = [
        (0usize, "Original", gutter, gutter, &v0),
        (1usize, "Warm Editorial", gutter * 2 + tile_w, gutter, &v1),
        (2usize, "Cool Studio", gutter, gutter * 2 + tile_h, &v2),
        (3usize, "Palette Duotone", gutter * 2 + tile_w, gutter * 2 + tile_h, &v3),
    ];
    let mut variants = Vec::with_capacity(4);
    for (idx, label, ox, oy, tile) in placements {
        for ty in 0..tile.height {
            let dy = oy + ty;
            if dy >= h {
                break;
            }
            for tx in 0..tile.width {
                let dx = ox + tx;
                if dx >= w {
                    break;
                }
                board.set(dx, dy, tile.get(tx, ty));
            }
        }
        variants.push(VariationTileMeta {
            index: idx,
            label: label.to_string(),
            rect: [ox as u32, oy as u32, tile.width as u32, tile.height as u32],
        });
    }

    VariationBoardResult { board, variants }
}

/// Surface wrapper generating a 4-Up Variation Board as a new [`Surface`].
pub fn generate_four_up_board_surface(src: &Surface, rect: Rect, gutter_px: usize) -> Result<(Surface, Vec<VariationTileMeta>), AllocationError> {
    let buf = RgbaBuffer::from_surface(src, rect);
    let res = generate_four_up_variation_board(&buf, gutter_px);
    let surface = res.board.to_surface(src.format(), rect)?;
    Ok((surface, res.variants))
}

#[cfg(test)]
mod tests {
    use super::{WcagLevel, check_wcag_contrast, dist_sq_rgb, extract_palette, generate_four_up_variation_board};
    use crate::pro_photo::RgbaBuffer;

    #[test]
    fn wcag_contrast_ratios_match_exact_w3c_values() {
        // White on Black == exact 21.0:1 (AAA).
        let wb = check_wcag_contrast([1.0, 1.0, 1.0], [0.0, 0.0, 0.0]);
        assert!((wb.ratio - 21.0).abs() < 1e-6, "expected 21.0, got {}", wb.ratio);
        assert_eq!(wb.level, WcagLevel::Aaa);
        assert!(wb.passes_aa_normal && wb.passes_aaa_normal);

        // Identical colors == exact 1.0:1 (Fail).
        let same = check_wcag_contrast([0.5, 0.5, 0.5], [0.5, 0.5, 0.5]);
        assert!((same.ratio - 1.0).abs() < 1e-6);
        assert_eq!(same.level, WcagLevel::Fail);
        assert!(!same.passes_aa_large);

        // #767676 on #FFFFFF is the canonical W3C AA boundary (~4.54:1 -> AA, not AAA).
        let mid = 0x76 as f32 / 255.0;
        let aa = check_wcag_contrast([mid, mid, mid], [1.0, 1.0, 1.0]);
        assert!((aa.ratio - 4.54).abs() < 0.05, "expected ~4.54, got {}", aa.ratio);
        assert_eq!(aa.level, WcagLevel::Aa);
        assert!(aa.passes_aa_normal && !aa.passes_aaa_normal);
    }

    #[test]
    fn palette_extractor_recovers_six_distinct_colors_and_builds_four_up_board() {
        let mut src = RgbaBuffer::new(120, 80);
        let expected = [
            [0.95, 0.15, 0.15],
            [0.15, 0.85, 0.25],
            [0.15, 0.30, 0.95],
            [0.95, 0.85, 0.10],
            [0.85, 0.15, 0.85],
            [0.10, 0.85, 0.90],
        ];
        for y in 0..80 {
            for x in 0..120 {
                let band = (x / 20).min(5);
                let c = expected[band];
                src.set(x, y, [c[0], c[1], c[2], 1.0]);
            }
        }
        let palette = extract_palette(&src, 6, 1);
        assert_eq!(palette.len(), 6);
        let sum_ratio: f32 = palette.iter().map(|s| s.ratio).sum();
        assert!((sum_ratio - 1.0).abs() < 1e-3);
        for want in expected {
            assert!(
                palette.iter().any(|s| dist_sq_rgb(s.rgb, want) < 0.02),
                "missing expected swatch {want:?} from {palette:?}"
            );
        }

        let board = generate_four_up_variation_board(&src, 4);
        assert_eq!((board.board.width, board.board.height), (120, 80));
        assert_eq!(board.variants.len(), 4);
    }
}
