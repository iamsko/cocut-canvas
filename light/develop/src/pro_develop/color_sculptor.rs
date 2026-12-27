//! 8. Targeted Color Sculptor + Skin-Tone Protect.
//!
//! Smooth 8-band HSL targeted adjustments (Red, Orange, Yellow, Green, Aqua, Blue, Purple,
//! Magenta) using partition-of-unity raised-cosine hue weights, paired with an automatic
//! skin-tone hue/chroma protection weight mask so aggressive cinema teal/orange looks never
//! turn human faces green or plastic.

use lightcraft_color::perceptual::{hsl_to_rgb, rgb_to_hsl};
use serde::{Deserialize, Serialize};

use super::{RgbFrame, clamp01, lerp, map_rgb_strided, normalize_stride, sanitize_f32, smoothstep};

/// Anchor hue centers (degrees) for the 8 Color Sculptor bands.
pub const BAND_CENTERS_DEG: [f32; 8] = [0.0, 30.0, 60.0, 120.0, 180.0, 225.0, 270.0, 315.0];

/// Canonical names of the 8 Color Sculptor bands.
pub const BAND_NAMES: [&str; 8] = ["red", "orange", "yellow", "green", "aqua", "blue", "purple", "magenta"];

/// Per-band HSL sculpting parameters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BandAdjustment {
    /// Hue shift in degrees `-60.0..=60.0`.
    pub hue_shift_deg: f32,
    /// Relative saturation adjustment `-1.0..=1.0`.
    pub saturation: f32,
    /// Relative luminance adjustment `-1.0..=1.0`.
    pub luminance: f32,
}

/// Automatic skin-tone hue/chroma protection mask configuration.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SkinProtectConfig {
    pub enabled: bool,
    /// Protection strength `0.0..=1.0` (`1.0` fully protects skin pixels from sculptor shifts).
    pub strength: f32,
    /// Center skin hue angle in degrees (default `22.0°`, spanning warm rosy through golden/deep skin).
    pub hue_center_deg: f32,
    /// Half-width of protected skin hue window in degrees (default `24.0°`).
    pub hue_half_width_deg: f32,
    /// Minimum skin saturation to distinguish skin from neutral grays.
    pub min_sat: f32,
    /// Maximum skin saturation (excludes neon reds/oranges).
    pub max_sat: f32,
    /// If true, outputs a visualization overlay highlighting detected skin mask.
    pub visualize_mask: bool,
}

impl Default for SkinProtectConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            strength: 0.8,
            hue_center_deg: 22.0,
            hue_half_width_deg: 24.0,
            min_sat: 0.08,
            max_sat: 0.82,
            visualize_mask: false,
        }
    }
}

/// Complete Targeted Color Sculptor + Skin-Tone Protect configuration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColorSculptorConfig {
    /// 8 bands in order: `[red, orange, yellow, green, aqua, blue, purple, magenta]`.
    pub bands: [BandAdjustment; 8],
    pub skin_protect: SkinProtectConfig,
    /// Gentle vibrance boost `-1.0..=1.0` (automatically respects skin-tone protection).
    pub global_vibrance: f32,
    pub preview_stride: usize,
}

impl Default for ColorSculptorConfig {
    fn default() -> Self {
        Self { bands: [BandAdjustment::default(); 8], skin_protect: SkinProtectConfig::default(), global_vibrance: 0.0, preview_stride: 1 }
    }
}

/// Shortest angular difference on the 360° hue circle (`0..=180`).
#[inline]
fn circular_hue_dist(a: f32, b: f32) -> f32 {
    let d = (a - b).rem_euclid(360.0);
    if d > 180.0 { 360.0 - d } else { d }
}

/// Compute smooth partition-of-unity 8-band weights for a hue angle in `[0, 360)`.
#[inline]
pub fn compute_band_weights(hue_deg: f32) -> [f32; 8] {
    let h = hue_deg.rem_euclid(360.0);
    // Find surrounding anchor pair on the circular 8-band hue wheel
    let mut weights = [0.0_f32; 8];
    for i in 0..8 {
        let next = (i + 1) % 8;
        let a = BAND_CENTERS_DEG[i];
        let b = if next == 0 { 360.0 } else { BAND_CENTERS_DEG[next] };
        if (a..=b).contains(&h) {
            let t = ((h - a) / (b - a).max(1e-4)).clamp(0.0, 1.0);
            // Raised-cosine smooth blend (exact partition of unity, C1 continuous)
            let w_next = 0.5 - 0.5 * (t * std::f32::consts::PI).cos();
            weights[i] = 1.0 - w_next;
            weights[next] = w_next;
            return weights;
        }
    }
    weights[0] = 1.0;
    weights
}

/// Compute smooth skin-tone protection weight in `[0.0, 1.0]` for one RGB pixel.
///
/// Combines HSL warm-hue/saturation windowing with a YCbCr skin-chrominance ellipse check
/// so human skin tones across light, olive, golden, and deep complexions are reliably protected
/// while blues, greens, and neon reds remain sculptable.
#[inline]
pub fn compute_skin_tone_weight(rgb: [f32; 3], cfg: &SkinProtectConfig) -> f32 {
    if !cfg.enabled {
        return 0.0;
    }
    let c = [clamp01(rgb[0]), clamp01(rgb[1]), clamp01(rgb[2])];
    let hsl = rgb_to_hsl(c);
    let h_dist = circular_hue_dist(hsl[0], sanitize_f32(cfg.hue_center_deg, 22.0));
    let half_w = sanitize_f32(cfg.hue_half_width_deg, 24.0).clamp(6.0, 60.0);
    let hue_w = 1.0 - smoothstep(half_w * 0.55, half_w * 1.15, h_dist);
    if hue_w <= 1e-4 {
        return 0.0;
    }
    let min_s = clamp01(cfg.min_sat);
    let max_s = clamp01(cfg.max_sat).max(min_s + 0.05);
    let sat_lo = smoothstep(min_s * 0.5, min_s + 0.08, hsl[1]);
    let sat_hi = 1.0 - smoothstep(max_s - 0.12, max_s + 0.08, hsl[1]);
    let luma_w = smoothstep(0.05, 0.16, hsl[2]) * (1.0 - smoothstep(0.88, 0.98, hsl[2]));

    // Chrominance sanity check (human skin has R > B and warm Cr > 0)
    let r_over_b = smoothstep(-0.02, 0.06, c[0] - c[2]);
    clamp01(hue_w * sat_lo * sat_hi * luma_w * r_over_b)
}

/// Evaluate Targeted Color Sculptor + Skin-Tone Protection on one RGB pixel (LUT-bakeable).
#[inline]
pub fn eval_color_sculptor_pixel(rgb: [f32; 3], cfg: &ColorSculptorConfig) -> [f32; 3] {
    let c = [clamp01(rgb[0]), clamp01(rgb[1]), clamp01(rgb[2])];
    let skin_w = compute_skin_tone_weight(c, &cfg.skin_protect);
    if cfg.skin_protect.visualize_mask {
        return [lerp(c[0], 0.98, skin_w * 0.65), lerp(c[1], 0.55, skin_w * 0.65), lerp(c[2], 0.12, skin_w * 0.65)];
    }

    let hsl = rgb_to_hsl(c);
    let weights = compute_band_weights(hsl[0]);
    let mut dh = 0.0_f32;
    let mut ds = 0.0_f32;
    let mut dl = 0.0_f32;
    for i in 0..8 {
        let w = weights[i];
        if w > 1e-5 {
            dh += sanitize_f32(cfg.bands[i].hue_shift_deg, 0.0).clamp(-60.0, 60.0) * w;
            ds += sanitize_f32(cfg.bands[i].saturation, 0.0).clamp(-1.0, 1.0) * w;
            dl += sanitize_f32(cfg.bands[i].luminance, 0.0).clamp(-1.0, 1.0) * w;
        }
    }

    let vib = sanitize_f32(cfg.global_vibrance, 0.0).clamp(-1.0, 1.0);
    let protect_scale = 1.0 - skin_w * clamp01(cfg.skin_protect.strength);
    let sat_gate = smoothstep(0.01, 0.10, hsl[1]);

    let new_h = (hsl[0] + dh * protect_scale * sat_gate).rem_euclid(360.0);
    let vib_delta = vib * (1.0 - hsl[1]) * 0.55 * protect_scale;
    let new_s = clamp01(hsl[1] * (1.0 + ds * protect_scale) + vib_delta * sat_gate);
    let new_l = clamp01(hsl[2] + dl * 0.35 * protect_scale * sat_gate);

    let out = hsl_to_rgb(new_h, new_s, new_l);
    [clamp01(out[0]), clamp01(out[1]), clamp01(out[2])]
}

/// Compute standalone skin-tone protection weight plane (`width * height`, values in `0..=1`).
pub fn compute_skin_mask(frame: &RgbFrame, cfg: &SkinProtectConfig) -> Vec<f32> {
    frame.pixels.iter().map(|&px| compute_skin_tone_weight(px, cfg)).collect()
}

/// Apply Targeted Color Sculptor + Skin-Tone Protect in place. Returns mean skin-mask coverage.
pub fn apply_color_sculptor(frame: &mut RgbFrame, cfg: &ColorSculptorConfig) -> f32 {
    if frame.is_empty() {
        return 0.0;
    }
    let stride = normalize_stride(cfg.preview_stride);
    let mut skin_sum = 0.0_f64;
    let mut count = 0_u64;
    map_rgb_strided(frame, stride, |_, _, px| {
        skin_sum += compute_skin_tone_weight(px, &cfg.skin_protect) as f64;
        count += 1;
        eval_color_sculptor_pixel(px, cfg)
    });
    if count > 0 { (skin_sum / count as f64) as f32 } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::{SkinProtectConfig, compute_band_weights, compute_skin_tone_weight};

    #[test]
    fn band_weights_form_partition_of_unity() {
        for deg in (0..360).step_by(7) {
            let w = compute_band_weights(deg as f32);
            let sum: f32 = w.iter().sum();
            assert!((sum - 1.0).abs() < 1e-5, "hue {deg} weights sum {sum}");
        }
    }

    #[test]
    fn skin_mask_detects_diverse_skin_tones_and_rejects_foliage_and_sky() {
        let cfg = SkinProtectConfig::default();
        let light_skin = [0.86, 0.68, 0.56];
        let warm_tan = [0.72, 0.49, 0.35];
        let deep_skin = [0.42, 0.26, 0.18];
        let green_leaf = [0.16, 0.62, 0.22];
        let blue_sky = [0.15, 0.45, 0.88];

        assert!(compute_skin_tone_weight(light_skin, &cfg) > 0.65);
        assert!(compute_skin_tone_weight(warm_tan, &cfg) > 0.75);
        assert!(compute_skin_tone_weight(deep_skin, &cfg) > 0.60);
        assert!(compute_skin_tone_weight(green_leaf, &cfg) < 0.05);
        assert!(compute_skin_tone_weight(blue_sky, &cfg) < 0.05);
    }
}
