//! 3. 3-Way Color Grading Wheels + RGB Primary Calibration.
//!
//! Smooth Shadows / Midtones / Highlights lift-gamma-gain color wheels with luminance balance
//! plus a white-preserving 3×3 RGB primary hue/saturation calibration matrix.

use serde::{Deserialize, Serialize};

use super::{RgbFrame, clamp01, luma_rec709, map_rgb_strided, normalize_stride, sanitize_f32};

/// A single color grading wheel (hue angle, saturation radius, luminance offset).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColorWheel {
    /// Wheel angle in degrees `0..360`.
    pub hue_deg: f32,
    /// Wheel distance from neutral center `0.0..=1.0`.
    pub saturation: f32,
    /// Wheel luminance push `-1.0..=1.0`.
    pub luminance: f32,
}

impl ColorWheel {
    /// True if this wheel has zero chromatic and luminance effect.
    #[inline]
    pub fn is_neutral(&self) -> bool {
        self.saturation.abs() < 1e-5 && self.luminance.abs() < 1e-5
    }

    /// Convert wheel polar `(hue_deg, saturation)` to a zero-sum RGB tint offset.
    #[inline]
    pub fn to_rgb_offset(&self) -> [f32; 3] {
        let sat = clamp01(self.saturation);
        if sat <= 1e-5 {
            return [0.0; 3];
        }
        let rad = sanitize_f32(self.hue_deg, 0.0).to_radians();
        // Smooth trigonometric hue wheel: 0° = Red, 120° = Green, 240° = Blue
        let r = rad.cos();
        let g = (rad - std::f32::consts::TAU / 3.0).cos();
        let b = (rad + std::f32::consts::TAU / 3.0).cos();
        let mean = (r + g + b) / 3.0;
        [(r - mean) * sat, (g - mean) * sat, (b - mean) * sat]
    }
}

/// 3×3 RGB Primary Calibration parameters (hue rotation & saturation scale per primary + shadow tint).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RgbPrimaryCalibration {
    /// Green (`-1.0`) to Magenta (`+1.0`) tint in deep shadows.
    pub shadows_tint: f32,
    /// Red primary hue shift `-1.0..=1.0` (towards magenta or orange/yellow).
    pub red_hue: f32,
    /// Red primary saturation `-1.0..=1.0`.
    pub red_sat: f32,
    /// Green primary hue shift `-1.0..=1.0`.
    pub green_hue: f32,
    /// Green primary saturation `-1.0..=1.0`.
    pub green_sat: f32,
    /// Blue primary hue shift `-1.0..=1.0`.
    pub blue_hue: f32,
    /// Blue primary saturation `-1.0..=1.0`.
    pub blue_sat: f32,
}

impl RgbPrimaryCalibration {
    /// True if calibration is strictly identity.
    pub fn is_identity(&self) -> bool {
        self.shadows_tint.abs() < 1e-5
            && self.red_hue.abs() < 1e-5
            && self.red_sat.abs() < 1e-5
            && self.green_hue.abs() < 1e-5
            && self.green_sat.abs() < 1e-5
            && self.blue_hue.abs() < 1e-5
            && self.blue_sat.abs() < 1e-5
    }

    /// Build a white-preserving (`row sum == 1.0`) 3×3 RGB calibration matrix.
    pub fn build_calibration_matrix(&self) -> [[f32; 3]; 3] {
        let rh = sanitize_f32(self.red_hue, 0.0).clamp(-1.0, 1.0) * 0.28;
        let gh = sanitize_f32(self.green_hue, 0.0).clamp(-1.0, 1.0) * 0.28;
        let bh = sanitize_f32(self.blue_hue, 0.0).clamp(-1.0, 1.0) * 0.28;

        let rs = 1.0 + sanitize_f32(self.red_sat, 0.0).clamp(-1.0, 1.0) * 0.35;
        let gs = 1.0 + sanitize_f32(self.green_sat, 0.0).clamp(-1.0, 1.0) * 0.35;
        let bs = 1.0 + sanitize_f32(self.blue_sat, 0.0).clamp(-1.0, 1.0) * 0.35;

        // Each column is the transformed primary vector; normalize rows to preserve D65 neutral white `[1,1,1]`.
        let raw = [
            [rs, -gh * 0.65 + (1.0 - gs) * 0.22, bh * 0.65 + (1.0 - bs) * 0.22],
            [rh * 0.65 + (1.0 - rs) * 0.22, gs, -bh * 0.65 + (1.0 - bs) * 0.22],
            [-rh * 0.65 + (1.0 - rs) * 0.22, gh * 0.65 + (1.0 - gs) * 0.22, bs],
        ];

        let mut out = [[0.0_f32; 3]; 3];
        for r in 0..3 {
            let sum = raw[r][0] + raw[r][1] + raw[r][2];
            if sum.abs() > 1e-5 {
                let inv = 1.0 / sum;
                out[r] = [raw[r][0] * inv, raw[r][1] * inv, raw[r][2] * inv];
            } else {
                out[r][r] = 1.0;
            }
        }
        out
    }
}

/// Complete 3-Way Color Grading Wheels + RGB Primary Calibration configuration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColorWheelsConfig {
    pub shadows: ColorWheel,
    pub midtones: ColorWheel,
    pub highlights: ColorWheel,
    pub global: ColorWheel,
    /// Shifts the shadow/highlight transition pivot (`-1.0..=1.0`, `0.0` = balanced).
    pub balance: f32,
    /// Controls smoothness/overlap of the 3 tonal zones (`0.0..=1.0`, default `0.5`).
    pub blending: f32,
    pub calibration: RgbPrimaryCalibration,
    pub preview_stride: usize,
}

impl Default for ColorWheelsConfig {
    fn default() -> Self {
        Self {
            shadows: ColorWheel::default(),
            midtones: ColorWheel::default(),
            highlights: ColorWheel::default(),
            global: ColorWheel::default(),
            balance: 0.0,
            blending: 0.5,
            calibration: RgbPrimaryCalibration::default(),
            preview_stride: 1,
        }
    }
}

/// Precomputed per-frame wheel coefficients for tight SIMD-friendly inner loops.
struct PreparedWheels {
    cal_mat: [[f32; 3]; 3],
    has_cal: bool,
    shadows_tint: f32,
    lift: [f32; 3],
    gamma_off: [f32; 3],
    gain: [f32; 3],
    global_off: [f32; 3],
    pivot: f32,
    sharpness: f32,
}

impl PreparedWheels {
    fn from_config(cfg: &ColorWheelsConfig) -> Self {
        let s_rgb = cfg.shadows.to_rgb_offset();
        let s_lum = sanitize_f32(cfg.shadows.luminance, 0.0).clamp(-1.0, 1.0) * 0.25;
        let m_rgb = cfg.midtones.to_rgb_offset();
        let m_lum = sanitize_f32(cfg.midtones.luminance, 0.0).clamp(-1.0, 1.0) * 0.35;
        let h_rgb = cfg.highlights.to_rgb_offset();
        let h_lum = sanitize_f32(cfg.highlights.luminance, 0.0).clamp(-1.0, 1.0) * 0.35;
        let g_rgb = cfg.global.to_rgb_offset();
        let g_lum = sanitize_f32(cfg.global.luminance, 0.0).clamp(-1.0, 1.0) * 0.25;

        let balance = sanitize_f32(cfg.balance, 0.0).clamp(-1.0, 1.0);
        let blending = clamp01(cfg.blending);

        Self {
            cal_mat: cfg.calibration.build_calibration_matrix(),
            has_cal: !cfg.calibration.is_identity(),
            shadows_tint: sanitize_f32(cfg.calibration.shadows_tint, 0.0).clamp(-1.0, 1.0),
            lift: [s_rgb[0] * 0.30 + s_lum, s_rgb[1] * 0.30 + s_lum, s_rgb[2] * 0.30 + s_lum],
            gamma_off: [m_rgb[0] * 0.40 + m_lum, m_rgb[1] * 0.40 + m_lum, m_rgb[2] * 0.40 + m_lum],
            gain: [1.0 + h_rgb[0] * 0.45 + h_lum, 1.0 + h_rgb[1] * 0.45 + h_lum, 1.0 + h_rgb[2] * 0.45 + h_lum],
            global_off: [g_rgb[0] * 0.28 + g_lum, g_rgb[1] * 0.28 + g_lum, g_rgb[2] * 0.28 + g_lum],
            pivot: (0.5 - balance * 0.22).clamp(0.18, 0.82),
            sharpness: 1.0 + (1.0 - blending) * 1.6,
        }
    }

    #[inline]
    fn eval(&self, rgb: [f32; 3]) -> [f32; 3] {
        let mut c = [clamp01(rgb[0]), clamp01(rgb[1]), clamp01(rgb[2])];

        // 1. RGB Primary Calibration matrix + shadow green/magenta tint
        if self.has_cal {
            let m = &self.cal_mat;
            let lum = luma_rec709(c);
            let st_w = (1.0 - lum).clamp(0.0, 1.0).powi(2) * self.shadows_tint * 0.08;
            c = [
                clamp01(m[0][0] * c[0] + m[0][1] * c[1] + m[0][2] * c[2] + st_w),
                clamp01(m[1][0] * c[0] + m[1][1] * c[1] + m[1][2] * c[2] - st_w * 1.2),
                clamp01(m[2][0] * c[0] + m[2][1] * c[1] + m[2][2] * c[2] + st_w),
            ];
        }

        // 2. Smooth 3-way Lift / Gamma / Gain weighting with balance pivot & blending
        let y = luma_rec709(c);
        let w_s = (1.0 - (y / self.pivot).min(1.0)).powf(self.sharpness);
        let w_h = ((y - self.pivot).max(0.0) / (1.0 - self.pivot).max(1e-4)).powf(self.sharpness);
        let w_m = (1.0 - w_s - w_h).clamp(0.0, 1.0);

        let mut out = [0.0_f32; 3];
        for i in 0..3 {
            let v = c[i];
            // Lift affects shadows smoothly without hard floor clipping
            let lifted = v + self.lift[i] * w_s * (1.0 - v * 0.5);
            // Midtone power/offset curve
            let mid = lifted + self.gamma_off[i] * w_m * (4.0 * v * (1.0 - v));
            // Highlight multiplicative gain blended smoothly
            let gained = mid * (1.0 + (self.gain[i] - 1.0) * w_h);
            // Global offset
            out[i] = clamp01(gained + self.global_off[i]);
        }
        out
    }
}

/// Evaluate 3-Way Color Wheels + Calibration on a single pixel (LUT-bakeable).
#[inline]
pub fn eval_color_wheels_pixel(rgb: [f32; 3], cfg: &ColorWheelsConfig) -> [f32; 3] {
    PreparedWheels::from_config(cfg).eval(rgb)
}

/// Apply 3-Way Color Wheels + RGB Primary Calibration in place across `frame`.
pub fn apply_color_wheels(frame: &mut RgbFrame, cfg: &ColorWheelsConfig) {
    if frame.is_empty() {
        return;
    }
    let prepared = PreparedWheels::from_config(cfg);
    let stride = normalize_stride(cfg.preview_stride);
    map_rgb_strided(frame, stride, |_, _, px| prepared.eval(px));
}

#[cfg(test)]
mod tests {
    use super::{ColorWheel, ColorWheelsConfig, RgbPrimaryCalibration, apply_color_wheels, eval_color_wheels_pixel};
    use crate::pro_develop::RgbFrame;

    #[test]
    fn calibration_matrix_preserves_neutral_white() {
        let cal = RgbPrimaryCalibration {
            shadows_tint: 0.0,
            red_hue: 0.6,
            red_sat: 0.4,
            green_hue: -0.5,
            green_sat: 0.3,
            blue_hue: -0.7,
            blue_sat: 0.5,
        };
        let m = cal.build_calibration_matrix();
        for row in m {
            let sum = row[0] + row[1] + row[2];
            assert!((sum - 1.0).abs() < 1e-5, "calibration must preserve neutral white: row sum {sum}");
        }
    }

    #[test]
    fn shadow_wheel_tints_darks_and_highlight_wheel_tints_brights() {
        let cfg = ColorWheelsConfig {
            shadows: ColorWheel { hue_deg: 240.0, saturation: 0.8, luminance: 0.0 },
            highlights: ColorWheel { hue_deg: 30.0, saturation: 0.8, luminance: 0.0 },
            ..ColorWheelsConfig::default()
        };
        let dark = eval_color_wheels_pixel([0.12, 0.12, 0.12], &cfg);
        assert!(dark[2] > dark[0] + 0.05, "shadows should shift blue: {dark:?}");

        let bright = eval_color_wheels_pixel([0.82, 0.82, 0.82], &cfg);
        assert!(bright[0] > bright[2] + 0.05, "highlights should shift warm: {bright:?}");

        let mut frame = RgbFrame::filled(16, 16, [0.5, 0.5, 0.5]);
        apply_color_wheels(&mut frame, &ColorWheelsConfig::default());
        assert!((frame.pixels[0][0] - 0.5).abs() < 1e-5);
    }
}
