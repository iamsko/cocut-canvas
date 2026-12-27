//! 2. Local Linear, Radial, Luminance & Color-Range Masks.
//!
//! Composable non-destructive mask stack supporting `LinearGradient`, `RadialEllipse`,
//! `LuminanceRange`, and `ColorRange` with feathering, invert, ruby/custom mask overlay
//! visualization, and per-mask exposure / contrast / temperature / tint / saturation adjustments.

use lightcraft_color::perceptual::rgb_to_hsl;
use serde::{Deserialize, Serialize};

use super::{RgbFrame, clamp01, lerp, luma_rec709, map_rgb_strided, normalize_stride, sanitize_f32, smoothstep};

/// Geometry or range selector defining a local mask's spatial weight.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum LocalMaskShape {
    /// Directional linear gradient from `start` (weight 1) to `end` (weight 0) in normalized `[0..1]` coords.
    LinearGradient { start: [f32; 2], end: [f32; 2], feather: f32 },
    /// Rotated radial ellipse centered at `center` in normalized `[0..1]` coords.
    RadialEllipse { center: [f32; 2], radius_x: f32, radius_y: f32, angle_deg: f32, feather: f32 },
    /// Luminance range mask selecting pixels with Rec.709 luminance in `[min_luma, max_luma]`.
    LuminanceRange { min_luma: f32, max_luma: f32, feather: f32 },
    /// Hue/saturation range mask targeting a specific hue angle (degrees `0..360`).
    ColorRange { target_hue_deg: f32, hue_width_deg: f32, min_sat: f32, feather: f32 },
}

/// How multiple masks combine when computing composite coverage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MaskCombineOp {
    #[default]
    Add,
    Subtract,
    Intersect,
}

/// Per-mask non-destructive local grade adjustments.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalMaskAdjustments {
    /// Exposure shift in EV (`-4.0..=4.0`).
    pub exposure_ev: f32,
    /// Local midtone contrast (`-1.0..=1.0`).
    pub contrast: f32,
    /// Warm/cool temperature shift (`-1.0..=1.0`).
    pub temperature: f32,
    /// Green/magenta tint shift (`-1.0..=1.0`).
    pub tint: f32,
    /// Saturation shift (`-1.0..=1.0`).
    pub saturation: f32,
}

/// One non-destructive local adjustment mask.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalMask {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub invert: bool,
    pub opacity: f32,
    pub combine: MaskCombineOp,
    pub shape: LocalMaskShape,
    pub adjustments: LocalMaskAdjustments,
}

impl Default for LocalMask {
    fn default() -> Self {
        Self {
            id: "mask-1".into(),
            name: "Radial Mask".into(),
            enabled: true,
            invert: false,
            opacity: 1.0,
            combine: MaskCombineOp::Add,
            shape: LocalMaskShape::RadialEllipse { center: [0.5, 0.5], radius_x: 0.35, radius_y: 0.35, angle_deg: 0.0, feather: 0.4 },
            adjustments: LocalMaskAdjustments::default(),
        }
    }
}

/// Visualization settings for painting mask coverage as a translucent ruby/custom overlay.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MaskOverlayConfig {
    pub enabled: bool,
    pub color: [f32; 3],
    pub opacity: f32,
    pub active_mask_id: Option<String>,
}

impl Default for MaskOverlayConfig {
    fn default() -> Self {
        Self { enabled: false, color: [0.95, 0.14, 0.22], opacity: 0.45, active_mask_id: None }
    }
}

/// Composable stack of local masks with optional preview stride and overlay visualization.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalMaskStack {
    pub masks: Vec<LocalMask>,
    pub overlay: MaskOverlayConfig,
    pub preview_stride: usize,
}

impl Default for LocalMaskStack {
    fn default() -> Self {
        Self { masks: Vec::new(), overlay: MaskOverlayConfig::default(), preview_stride: 1 }
    }
}

/// Shortest angular distance between two hue angles in degrees (`0..=180`).
#[inline]
fn hue_distance_deg(a: f32, b: f32) -> f32 {
    let diff = (a - b).rem_euclid(360.0);
    if diff > 180.0 { 360.0 - diff } else { diff }
}

/// Evaluate raw weight in `[0.0, 1.0]` for a [`LocalMaskShape`] at normalized `(u, v)` and pixel `rgb`.
#[inline]
pub fn evaluate_shape_weight(shape: &LocalMaskShape, u: f32, v: f32, rgb: [f32; 3]) -> f32 {
    match *shape {
        LocalMaskShape::LinearGradient { start, end, feather } => {
            let dx = end[0] - start[0];
            let dy = end[1] - start[1];
            let len_sq = dx * dx + dy * dy;
            if len_sq < 1e-8 {
                return 0.5;
            }
            let t = ((u - start[0]) * dx + (v - start[1]) * dy) / len_sq;
            let f = clamp01(feather).max(0.02);
            let half = f * 0.5;
            1.0 - smoothstep(0.5 - half, 0.5 + half, t)
        }
        LocalMaskShape::RadialEllipse { center, radius_x, radius_y, angle_deg, feather } => {
            let rx = sanitize_f32(radius_x, 0.3).abs().max(1e-4);
            let ry = sanitize_f32(radius_y, 0.3).abs().max(1e-4);
            let rad = sanitize_f32(angle_deg, 0.0).to_radians();
            let (sin_a, cos_a) = rad.sin_cos();
            let px = u - center[0];
            let py = v - center[1];
            let lx = (px * cos_a + py * sin_a) / rx;
            let ly = (-px * sin_a + py * cos_a) / ry;
            let dist = lx.hypot(ly);
            let f = clamp01(feather);
            let inner = (1.0 - f).clamp(0.0, 0.999);
            1.0 - smoothstep(inner, 1.0, dist)
        }
        LocalMaskShape::LuminanceRange { min_luma, max_luma, feather } => {
            let y = luma_rec709(rgb);
            let lo = clamp01(min_luma.min(max_luma));
            let hi = clamp01(min_luma.max(max_luma));
            let f = clamp01(feather).max(0.01) * 0.35;
            let up = smoothstep(lo - f, lo + f, y);
            let dn = 1.0 - smoothstep(hi - f, hi + f, y);
            clamp01(up * dn)
        }
        LocalMaskShape::ColorRange { target_hue_deg, hue_width_deg, min_sat, feather } => {
            let hsl = rgb_to_hsl([clamp01(rgb[0]), clamp01(rgb[1]), clamp01(rgb[2])]);
            let dist = hue_distance_deg(hsl[0], target_hue_deg);
            let half = sanitize_f32(hue_width_deg, 30.0).clamp(2.0, 180.0);
            let f = clamp01(feather).max(0.05) * half;
            let hue_w = 1.0 - smoothstep((half - f).max(0.0), half + f, dist);
            let sat_lo = clamp01(min_sat);
            let sat_w = smoothstep(sat_lo * 0.5, (sat_lo + 0.1).min(1.0), hsl[1]);
            clamp01(hue_w * sat_w)
        }
    }
}

/// Evaluate one mask's effective opacity weight at `(u, v, rgb)` including invert & opacity.
#[inline]
pub fn evaluate_mask_weight(mask: &LocalMask, u: f32, v: f32, rgb: [f32; 3]) -> f32 {
    if !mask.enabled {
        return 0.0;
    }
    let raw = evaluate_shape_weight(&mask.shape, u, v, rgb);
    let oriented = if mask.invert { 1.0 - raw } else { raw };
    clamp01(oriented * clamp01(mask.opacity))
}

/// Apply local grade adjustments to one pixel weighted by `w` in `[0.0, 1.0]`.
#[inline]
pub fn apply_local_adjustments_pixel(rgb: [f32; 3], adj: &LocalMaskAdjustments, weight: f32) -> [f32; 3] {
    let w = clamp01(weight);
    if w <= 1e-5 {
        return rgb;
    }
    let ev = sanitize_f32(adj.exposure_ev, 0.0).clamp(-4.0, 4.0);
    let gain = 2.0_f32.powf(ev);
    let temp = sanitize_f32(adj.temperature, 0.0).clamp(-1.0, 1.0);
    let tint = sanitize_f32(adj.tint, 0.0).clamp(-1.0, 1.0);
    let contrast = sanitize_f32(adj.contrast, 0.0).clamp(-1.0, 1.0);
    let sat = 1.0 + sanitize_f32(adj.saturation, 0.0).clamp(-1.0, 1.0);

    // Exposure + warm/cool temperature & green/magenta tint
    let r_gain = gain * (1.0 + temp * 0.22 + tint * 0.08);
    let g_gain = gain * (1.0 - tint * 0.14);
    let b_gain = gain * (1.0 - temp * 0.22 + tint * 0.08);

    let mut graded = [clamp01(rgb[0] * r_gain), clamp01(rgb[1] * g_gain), clamp01(rgb[2] * b_gain)];

    // Contrast around 0.5 pivot
    if contrast.abs() > 1e-5 {
        let c_scale = 1.0 + contrast * 0.85;
        graded = [
            clamp01((graded[0] - 0.5) * c_scale + 0.5),
            clamp01((graded[1] - 0.5) * c_scale + 0.5),
            clamp01((graded[2] - 0.5) * c_scale + 0.5),
        ];
    }

    // Saturation around Rec.709 luminance
    if (sat - 1.0).abs() > 1e-5 {
        let y = luma_rec709(graded);
        graded = [
            clamp01(y + (graded[0] - y) * sat),
            clamp01(y + (graded[1] - y) * sat),
            clamp01(y + (graded[2] - y) * sat),
        ];
    }

    [lerp(rgb[0], graded[0], w), lerp(rgb[1], graded[1], w), lerp(rgb[2], graded[2], w)]
}

/// Compute a scalar mask coverage plane (`width * height`) for a single mask.
pub fn compute_mask_plane(frame: &RgbFrame, mask: &LocalMask) -> Vec<f32> {
    if frame.is_empty() {
        return Vec::new();
    }
    let inv_w = 1.0 / frame.width.max(1) as f32;
    let inv_h = 1.0 / frame.height.max(1) as f32;
    let mut plane = Vec::with_capacity(frame.pixels.len());
    for y in 0..frame.height {
        let v = (y as f32 + 0.5) * inv_h;
        let row = y * frame.width;
        for x in 0..frame.width {
            let u = (x as f32 + 0.5) * inv_w;
            let px = frame.pixels.get(row + x).copied().unwrap_or([0.0; 3]);
            plane.push(evaluate_mask_weight(mask, u, v, px));
        }
    }
    plane
}

/// Render a standalone ruby/custom overlay preview showing `mask` over `frame`.
pub fn render_mask_overlay(frame: &RgbFrame, mask: &LocalMask, color: [f32; 3], opacity: f32) -> RgbFrame {
    let mut out = frame.clone();
    if out.is_empty() {
        return out;
    }
    let inv_w = 1.0 / out.width.max(1) as f32;
    let inv_h = 1.0 / out.height.max(1) as f32;
    let alpha = clamp01(opacity);
    map_rgb_strided(&mut out, 1, |x, y, px| {
        let w = evaluate_mask_weight(mask, (x as f32 + 0.5) * inv_w, (y as f32 + 0.5) * inv_h, px) * alpha;
        [lerp(px[0], color[0], w), lerp(px[1], color[1], w), lerp(px[2], color[2], w)]
    });
    out
}

/// Precomputed per-mask shape constants hoisted outside the pixel loop (zero per-pixel `sin_cos`).
enum PreparedShape {
    Linear { start: [f32; 2], dx_inv: f32, dy_inv: f32, e0: f32, e1: f32, degenerate: bool },
    Radial { center: [f32; 2], inv_rx: f32, inv_ry: f32, sin_a: f32, cos_a: f32, inner: f32 },
    Luminance { lo: f32, hi: f32, f: f32 },
    Color { target_hue: f32, e0: f32, e1: f32, sat_e0: f32, sat_e1: f32 },
}

impl PreparedShape {
    fn from_shape(shape: &LocalMaskShape) -> Self {
        match *shape {
            LocalMaskShape::LinearGradient { start, end, feather } => {
                let dx = end[0] - start[0];
                let dy = end[1] - start[1];
                let len_sq = dx * dx + dy * dy;
                let half = clamp01(feather).max(0.02) * 0.5;
                if len_sq < 1e-8 {
                    Self::Linear { start, dx_inv: 0.0, dy_inv: 0.0, e0: 0.5 - half, e1: 0.5 + half, degenerate: true }
                } else {
                    Self::Linear { start, dx_inv: dx / len_sq, dy_inv: dy / len_sq, e0: 0.5 - half, e1: 0.5 + half, degenerate: false }
                }
            }
            LocalMaskShape::RadialEllipse { center, radius_x, radius_y, angle_deg, feather } => {
                let inv_rx = 1.0 / sanitize_f32(radius_x, 0.3).abs().max(1e-4);
                let inv_ry = 1.0 / sanitize_f32(radius_y, 0.3).abs().max(1e-4);
                let (sin_a, cos_a) = sanitize_f32(angle_deg, 0.0).to_radians().sin_cos();
                let inner = (1.0 - clamp01(feather)).clamp(0.0, 0.999);
                Self::Radial { center, inv_rx, inv_ry, sin_a, cos_a, inner }
            }
            LocalMaskShape::LuminanceRange { min_luma, max_luma, feather } => Self::Luminance {
                lo: clamp01(min_luma.min(max_luma)),
                hi: clamp01(min_luma.max(max_luma)),
                f: clamp01(feather).max(0.01) * 0.35,
            },
            LocalMaskShape::ColorRange { target_hue_deg, hue_width_deg, min_sat, feather } => {
                let half = sanitize_f32(hue_width_deg, 30.0).clamp(2.0, 180.0);
                let f = clamp01(feather).max(0.05) * half;
                let sat_lo = clamp01(min_sat);
                Self::Color {
                    target_hue: target_hue_deg,
                    e0: (half - f).max(0.0),
                    e1: half + f,
                    sat_e0: sat_lo * 0.5,
                    sat_e1: (sat_lo + 0.1).min(1.0),
                }
            }
        }
    }

    #[inline]
    fn weight(&self, u: f32, v: f32, rgb: [f32; 3]) -> f32 {
        match *self {
            Self::Linear { start, dx_inv, dy_inv, e0, e1, degenerate } => {
                if degenerate {
                    return 0.5;
                }
                let t = (u - start[0]) * dx_inv + (v - start[1]) * dy_inv;
                1.0 - smoothstep(e0, e1, t)
            }
            Self::Radial { center, inv_rx, inv_ry, sin_a, cos_a, inner } => {
                let px = u - center[0];
                let py = v - center[1];
                let lx = (px * cos_a + py * sin_a) * inv_rx;
                let ly = (-px * sin_a + py * cos_a) * inv_ry;
                1.0 - smoothstep(inner, 1.0, lx.hypot(ly))
            }
            Self::Luminance { lo, hi, f } => {
                let y = luma_rec709(rgb);
                clamp01(smoothstep(lo - f, lo + f, y) * (1.0 - smoothstep(hi - f, hi + f, y)))
            }
            Self::Color { target_hue, e0, e1, sat_e0, sat_e1 } => {
                let hsl = rgb_to_hsl([clamp01(rgb[0]), clamp01(rgb[1]), clamp01(rgb[2])]);
                let hue_w = 1.0 - smoothstep(e0, e1, hue_distance_deg(hsl[0], target_hue));
                let sat_w = smoothstep(sat_e0, sat_e1, hsl[1]);
                clamp01(hue_w * sat_w)
            }
        }
    }
}

/// Precomputed per-mask adjustments hoisted outside the pixel loop (zero per-pixel `powf`).
struct PreparedMask<'a> {
    id: &'a str,
    invert: bool,
    opacity: f32,
    combine: MaskCombineOp,
    shape: PreparedShape,
    r_gain: f32,
    g_gain: f32,
    b_gain: f32,
    c_scale: f32,
    has_contrast: bool,
    sat: f32,
    has_sat: bool,
}

impl<'a> PreparedMask<'a> {
    fn from_mask(m: &'a LocalMask) -> Self {
        let ev = sanitize_f32(m.adjustments.exposure_ev, 0.0).clamp(-4.0, 4.0);
        let gain = 2.0_f32.powf(ev);
        let temp = sanitize_f32(m.adjustments.temperature, 0.0).clamp(-1.0, 1.0);
        let tint = sanitize_f32(m.adjustments.tint, 0.0).clamp(-1.0, 1.0);
        let contrast = sanitize_f32(m.adjustments.contrast, 0.0).clamp(-1.0, 1.0);
        let sat = 1.0 + sanitize_f32(m.adjustments.saturation, 0.0).clamp(-1.0, 1.0);
        Self {
            id: m.id.as_str(),
            invert: m.invert,
            opacity: clamp01(m.opacity),
            combine: m.combine,
            shape: PreparedShape::from_shape(&m.shape),
            r_gain: gain * (1.0 + temp * 0.22 + tint * 0.08),
            g_gain: gain * (1.0 - tint * 0.14),
            b_gain: gain * (1.0 - temp * 0.22 + tint * 0.08),
            c_scale: 1.0 + contrast * 0.85,
            has_contrast: contrast.abs() > 1e-5,
            sat,
            has_sat: (sat - 1.0).abs() > 1e-5,
        }
    }

    #[inline]
    fn eval(&self, u: f32, v: f32, rgb: [f32; 3]) -> (f32, [f32; 3]) {
        let raw = self.shape.weight(u, v, rgb);
        let oriented = if self.invert { 1.0 - raw } else { raw };
        let w = clamp01(oriented * self.opacity);
        if w <= 1e-5 {
            return (0.0, rgb);
        }
        let mut graded = [clamp01(rgb[0] * self.r_gain), clamp01(rgb[1] * self.g_gain), clamp01(rgb[2] * self.b_gain)];
        if self.has_contrast {
            graded = [
                clamp01((graded[0] - 0.5) * self.c_scale + 0.5),
                clamp01((graded[1] - 0.5) * self.c_scale + 0.5),
                clamp01((graded[2] - 0.5) * self.c_scale + 0.5),
            ];
        }
        if self.has_sat {
            let y = luma_rec709(graded);
            graded = [
                clamp01(y + (graded[0] - y) * self.sat),
                clamp01(y + (graded[1] - y) * self.sat),
                clamp01(y + (graded[2] - y) * self.sat),
            ];
        }
        (w, [lerp(rgb[0], graded[0], w), lerp(rgb[1], graded[1], w), lerp(rgb[2], graded[2], w)])
    }
}

/// Apply all enabled masks in `stack` non-destructively (and optional mask overlay) to `frame`.
/// Returns mean mask coverage across the frame (`0.0..=1.0`).
pub fn apply_local_masks(frame: &mut RgbFrame, stack: &LocalMaskStack) -> f32 {
    if frame.is_empty() || stack.masks.is_empty() {
        return 0.0;
    }
    let prepared: Vec<PreparedMask<'_>> = stack.masks.iter().filter(|m| m.enabled).map(PreparedMask::from_mask).collect();
    if prepared.is_empty() {
        return 0.0;
    }
    let stride = normalize_stride(stack.preview_stride);
    let inv_w = 1.0 / frame.width.max(1) as f32;
    let inv_h = 1.0 / frame.height.max(1) as f32;
    let overlay_on = stack.overlay.enabled;
    let overlay_alpha = clamp01(stack.overlay.opacity);
    let overlay_color = stack.overlay.color;
    let active_id = stack.overlay.active_mask_id.as_deref();

    let mut coverage_sum = 0.0_f64;
    let mut sampled_count = 0_u64;

    map_rgb_strided(frame, stride, |x, y, src| {
        let u = (x as f32 + 0.5) * inv_w;
        let v = (y as f32 + 0.5) * inv_h;
        let mut cur = src;
        let mut overlay_w = 0.0_f32;
        let mut combined_w = 0.0_f32;

        for mask in &prepared {
            let (w, next) = mask.eval(u, v, cur);
            combined_w = match mask.combine {
                MaskCombineOp::Add => (combined_w + w).min(1.0),
                MaskCombineOp::Subtract => (combined_w - w).max(0.0),
                MaskCombineOp::Intersect => combined_w.min(w),
            };
            cur = next;
            if overlay_on && (active_id.is_none() || active_id == Some(mask.id)) {
                overlay_w = overlay_w.max(w);
            }
        }

        coverage_sum += combined_w as f64;
        sampled_count += 1;

        if overlay_on && overlay_w > 1e-4 {
            let a = overlay_w * overlay_alpha;
            [lerp(cur[0], overlay_color[0], a), lerp(cur[1], overlay_color[1], a), lerp(cur[2], overlay_color[2], a)]
        } else {
            cur
        }
    });

    if sampled_count > 0 { (coverage_sum / sampled_count as f64) as f32 } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::{
        LocalMask, LocalMaskAdjustments, LocalMaskShape, LocalMaskStack, MaskOverlayConfig, apply_local_masks, evaluate_mask_weight,
        render_mask_overlay,
    };
    use crate::pro_develop::RgbFrame;

    #[test]
    fn linear_radial_luma_and_color_masks_behave_as_expected() {
        let lin = LocalMask {
            shape: LocalMaskShape::LinearGradient { start: [0.0, 0.5], end: [1.0, 0.5], feather: 0.4 },
            ..LocalMask::default()
        };
        assert!(evaluate_mask_weight(&lin, 0.05, 0.5, [0.5; 3]) > 0.9);
        assert!(evaluate_mask_weight(&lin, 0.95, 0.5, [0.5; 3]) < 0.1);

        let mut inv = lin.clone();
        inv.invert = true;
        assert!(evaluate_mask_weight(&inv, 0.95, 0.5, [0.5; 3]) > 0.9);

        let luma = LocalMask {
            shape: LocalMaskShape::LuminanceRange { min_luma: 0.6, max_luma: 1.0, feather: 0.2 },
            ..LocalMask::default()
        };
        assert!(evaluate_mask_weight(&luma, 0.5, 0.5, [0.85, 0.85, 0.85]) > 0.8);
        assert!(evaluate_mask_weight(&luma, 0.5, 0.5, [0.1, 0.1, 0.1]) < 0.1);

        let blue_range = LocalMask {
            shape: LocalMaskShape::ColorRange { target_hue_deg: 220.0, hue_width_deg: 35.0, min_sat: 0.2, feather: 0.3 },
            ..LocalMask::default()
        };
        assert!(evaluate_mask_weight(&blue_range, 0.5, 0.5, [0.1, 0.35, 0.85]) > 0.7);
        assert!(evaluate_mask_weight(&blue_range, 0.5, 0.5, [0.85, 0.15, 0.1]) < 0.05);
    }

    #[test]
    fn radial_mask_brightens_center_and_overlay_tints_ruby() {
        let mut frame = RgbFrame::filled(32, 32, [0.3, 0.3, 0.3]);
        let mask = LocalMask {
            id: "rad".into(),
            shape: LocalMaskShape::RadialEllipse { center: [0.5, 0.5], radius_x: 0.25, radius_y: 0.25, angle_deg: 0.0, feather: 0.3 },
            adjustments: LocalMaskAdjustments { exposure_ev: 1.0, ..LocalMaskAdjustments::default() },
            ..LocalMask::default()
        };
        let stack = LocalMaskStack {
            masks: vec![mask.clone()],
            overlay: MaskOverlayConfig { enabled: false, ..MaskOverlayConfig::default() },
            preview_stride: 1,
        };
        let cov = apply_local_masks(&mut frame, &stack);
        assert!(cov > 0.05 && cov < 0.5);
        assert!(frame.get_clamped(16, 16)[0] > frame.get_clamped(0, 0)[0] + 0.15);

        let ov = render_mask_overlay(&frame, &mask, [1.0, 0.0, 0.0], 0.5);
        assert!(ov.get_clamped(16, 16)[0] > ov.get_clamped(16, 16)[1]);
    }
}
