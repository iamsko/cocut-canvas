//! 4. Lens Distortion Correction, Chromatic Aberration, Auto-Upright & De-Haze.
//!
//! - Brown-Conrady radial distortion model (`k1`, `k2`, `k3`, optical center, auto-scale)
//! - Red/Blue lateral chromatic aberration shift correction
//! - Vertical/Horizontal keystone "Upright" homography straightening
//! - Dark-channel-prior Atmospheric De-Haze with sky protection

use serde::{Deserialize, Serialize};

use super::{RgbFrame, clamp01, lerp, normalize_stride, sanitize_f32, separable_box_blur_plane};

/// Brown-Conrady radial lens distortion parameters.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LensDistortionConfig {
    /// Quadratic barrel (<0) / pincushion (>0) distortion `-0.6..=0.6`.
    pub k1: f32,
    /// Quartic radial term `-0.4..=0.4`.
    pub k2: f32,
    /// Sextic radial term `-0.2..=0.2`.
    pub k3: f32,
    /// Optical center X in `[0..1]`.
    pub center_x: f32,
    /// Optical center Y in `[0..1]`.
    pub center_y: f32,
    /// Auto-scale to hide empty black edges after barrel/pincushion warp.
    pub auto_scale: bool,
}

impl Default for LensDistortionConfig {
    fn default() -> Self {
        Self { k1: 0.0, k2: 0.0, k3: 0.0, center_x: 0.5, center_y: 0.5, auto_scale: true }
    }
}

impl LensDistortionConfig {
    pub fn is_identity(&self) -> bool {
        self.k1.abs() < 1e-6 && self.k2.abs() < 1e-6 && self.k3.abs() < 1e-6
    }

    #[inline]
    fn radial_factor(&self, r2: f32) -> f32 {
        let r4 = r2 * r2;
        let r6 = r4 * r2;
        1.0 + self.k1 * r2 + self.k2 * r4 + self.k3 * r6
    }
}

/// Lateral chromatic aberration radial scale shift for Red and Blue channels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChromaticAberrationConfig {
    /// Red/Cyan lateral fringe shift `-0.05..=0.05`.
    pub red_cyan: f32,
    /// Blue/Yellow lateral fringe shift `-0.05..=0.05`.
    pub blue_yellow: f32,
}

impl ChromaticAberrationConfig {
    pub fn is_identity(&self) -> bool {
        self.red_cyan.abs() < 1e-6 && self.blue_yellow.abs() < 1e-6
    }
}

/// Perspective "Upright" homography straightening configuration.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UprightConfig {
    /// Vertical keystone tilt `-1.0..=1.0`.
    pub vertical: f32,
    /// Horizontal keystone tilt `-1.0..=1.0`.
    pub horizontal: f32,
    /// Fine horizon rotation in degrees `-45.0..=45.0`.
    pub rotate_deg: f32,
    /// Aspect squeeze `-1.0..=1.0`.
    pub aspect: f32,
    /// Zoom scale `0.5..=2.0`.
    pub scale: f32,
    /// Horizontal offset `-0.5..=0.5`.
    pub offset_x: f32,
    /// Vertical offset `-0.5..=0.5`.
    pub offset_y: f32,
}

impl Default for UprightConfig {
    fn default() -> Self {
        Self { vertical: 0.0, horizontal: 0.0, rotate_deg: 0.0, aspect: 0.0, scale: 1.0, offset_x: 0.0, offset_y: 0.0 }
    }
}

impl UprightConfig {
    pub fn is_identity(&self) -> bool {
        self.vertical.abs() < 1e-6
            && self.horizontal.abs() < 1e-6
            && self.rotate_deg.abs() < 1e-6
            && self.aspect.abs() < 1e-6
            && (self.scale - 1.0).abs() < 1e-6
            && self.offset_x.abs() < 1e-6
            && self.offset_y.abs() < 1e-6
    }

    /// Build the 3×3 inverse homography mapping normalized destination `[-1, 1]²` -> source `[-1, 1]²`.
    pub fn build_inverse_homography(&self) -> [[f32; 3]; 3] {
        let scale = sanitize_f32(self.scale, 1.0).clamp(0.5, 2.0);
        let inv_s = 1.0 / scale;
        let asp = sanitize_f32(self.aspect, 0.0).clamp(-1.0, 1.0);
        let sx = inv_s * (1.0 - asp * 0.25);
        let sy = inv_s * (1.0 + asp * 0.25);
        let rad = -sanitize_f32(self.rotate_deg, 0.0).clamp(-45.0, 45.0).to_radians();
        let (sin_a, cos_a) = rad.sin_cos();
        let tx = -sanitize_f32(self.offset_x, 0.0).clamp(-0.5, 0.5) * 2.0;
        let ty = -sanitize_f32(self.offset_y, 0.0).clamp(-0.5, 0.5) * 2.0;
        let pv = sanitize_f32(self.vertical, 0.0).clamp(-1.0, 1.0) * 0.35;
        let ph = sanitize_f32(self.horizontal, 0.0).clamp(-1.0, 1.0) * 0.35;

        // Combine projective keystone + rotation + scale + offset cleanly
        [
            [cos_a * sx, -sin_a * sx, tx],
            [sin_a * sy, cos_a * sy, ty],
            [ph, pv, 1.0],
        ]
    }
}

/// Dark-channel-prior Atmospheric De-Haze configuration.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DehazeConfig {
    /// Positive removes haze (`0..1`), negative adds creative atmospheric fog (`-1..0`).
    pub strength: f32,
    /// Local dark-channel patch radius in pixels (`1..=15`).
    pub patch_radius: usize,
    /// Haze removal factor `omega` (`0.5..=0.98`, classic He et al. = 0.95).
    pub omega: f32,
    /// Lower transmission bound `t0` (`0.08..=0.4`) preventing noise amplification.
    pub min_transmission: f32,
    /// Smoothly attenuate dehazing in bright sky regions (`0.0..=1.0`).
    pub sky_protect: f32,
}

impl Default for DehazeConfig {
    fn default() -> Self {
        Self { strength: 0.0, patch_radius: 5, omega: 0.92, min_transmission: 0.15, sky_protect: 0.35 }
    }
}

/// Combined Lens Distortion + Lateral CA + Upright Homography + Dark-Channel De-Haze config.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LensUprightDehazeConfig {
    pub distortion: LensDistortionConfig,
    pub ca: ChromaticAberrationConfig,
    pub upright: UprightConfig,
    pub dehaze: DehazeConfig,
    pub preview_stride: usize,
}

/// Fast 2D separable sliding-window minimum filter (dark channel computation).
fn separable_min_filter(src: &[f32], width: usize, height: usize, radius: usize) -> Vec<f32> {
    let len = width.saturating_mul(height);
    if len == 0 || src.len() < len || radius == 0 {
        return src.get(..len).unwrap_or(&[]).to_vec();
    }
    let r = radius.min(15);
    let mut horiz = vec![0.0_f32; len];
    let mut out = vec![0.0_f32; len];

    for y in 0..height {
        let row = y * width;
        for x in 0..width {
            let x0 = x.saturating_sub(r);
            let x1 = (x + r).min(width - 1);
            let mut m = f32::INFINITY;
            for sx in x0..=x1 {
                m = m.min(src[row + sx]);
            }
            horiz[row + x] = m;
        }
    }
    for y in 0..height {
        let y0 = y.saturating_sub(r);
        let y1 = (y + r).min(height - 1);
        for x in 0..width {
            let mut m = f32::INFINITY;
            for sy in y0..=y1 {
                m = m.min(horiz[sy * width + x]);
            }
            out[y * width + x] = m;
        }
    }
    out
}

/// Estimate global atmospheric light `A` from the brightest pixels of the dark channel.
fn estimate_atmospheric_light(frame: &RgbFrame, dark: &[f32]) -> [f32; 3] {
    if frame.pixels.is_empty() || dark.is_empty() {
        return [0.95, 0.95, 0.95];
    }
    // Sample up to ~2048 evenly spaced pixels for O(1) bounded atmospheric light estimation.
    let step = (dark.len() / 2048).max(1);
    let mut best_idx = 0usize;
    let mut best_val = -1.0_f32;
    let mut i = 0;
    while i < dark.len() {
        if dark[i] > best_val {
            best_val = dark[i];
            best_idx = i;
        }
        i += step;
    }
    let px = frame.pixels.get(best_idx).copied().unwrap_or([0.95; 3]);
    [px[0].clamp(0.65, 0.99), px[1].clamp(0.65, 0.99), px[2].clamp(0.65, 0.99)]
}

/// Apply Dark-Channel-Prior Atmospheric De-Haze in place.
pub fn apply_dehaze(frame: &mut RgbFrame, cfg: &DehazeConfig, stride: usize) {
    let strength = sanitize_f32(cfg.strength, 0.0).clamp(-1.0, 1.0);
    if frame.is_empty() || strength.abs() < 1e-4 {
        return;
    }
    let s = normalize_stride(stride);
    let reduced = frame.downsample_stride(s);
    let rw = reduced.width;
    let rh = reduced.height;

    let min_rgb: Vec<f32> = reduced.pixels.iter().map(|p| p[0].min(p[1]).min(p[2])).collect();
    let patch_r = (cfg.patch_radius / s).clamp(1, 15);
    let dark = separable_min_filter(&min_rgb, rw, rh, patch_r);
    let atmo = estimate_atmospheric_light(&reduced, &dark);

    let omega = sanitize_f32(cfg.omega, 0.92).clamp(0.4, 0.98);
    let t0 = sanitize_f32(cfg.min_transmission, 0.15).clamp(0.08, 0.5);
    let sky_prot = clamp01(cfg.sky_protect);

    // Normalized dark channel relative to atmospheric light -> raw transmission -> smooth refinement
    let norm_min: Vec<f32> = reduced
        .pixels
        .iter()
        .map(|p| (p[0] / atmo[0]).min(p[1] / atmo[1]).min(p[2] / atmo[2]))
        .collect();
    let norm_dark = separable_min_filter(&norm_min, rw, rh, patch_r);
    let raw_t: Vec<f32> = norm_dark.iter().map(|&d| (1.0 - omega * d).clamp(t0, 1.0)).collect();
    let smooth_t = separable_box_blur_plane(&raw_t, rw, rh, (patch_r * 2).min(24));

    let w = frame.width;
    for y in 0..frame.height {
        let ry = (y / s).min(rh.saturating_sub(1));
        let row = y * w;
        let t_row = ry * rw;
        for x in 0..w {
            let rx = (x / s).min(rw.saturating_sub(1));
            let t = smooth_t.get(t_row + rx).copied().unwrap_or(1.0).max(t0);
            if let Some(px) = frame.pixels.get_mut(row + x) {
                if strength > 0.0 {
                    // Sky protection reduces aggressiveness where pixel is already close to atmospheric light
                    let sky_diff = (px[0] - atmo[0]).abs() + (px[1] - atmo[1]).abs() + (px[2] - atmo[2]).abs();
                    let eff_t = lerp(t, 1.0, sky_prot * (1.0 - (sky_diff * 2.5).clamp(0.0, 1.0)));
                    let inv_t = 1.0 / eff_t.max(t0);
                    let rec = [
                        clamp01((px[0] - atmo[0]) * inv_t + atmo[0]),
                        clamp01((px[1] - atmo[1]) * inv_t + atmo[1]),
                        clamp01((px[2] - atmo[2]) * inv_t + atmo[2]),
                    ];
                    px[0] = lerp(px[0], rec[0], strength);
                    px[1] = lerp(px[1], rec[1], strength);
                    px[2] = lerp(px[2], rec[2], strength);
                } else {
                    // Negative dehaze: add soft atmospheric haze veil
                    let fog = -strength * 0.65;
                    px[0] = clamp01(lerp(px[0], atmo[0], fog));
                    px[1] = clamp01(lerp(px[1], atmo[1], fog));
                    px[2] = clamp01(lerp(px[2], atmo[2], fog));
                }
            }
        }
    }
}

/// Apply combined Upright Homography + Brown-Conrady Lens Distortion + Lateral CA + De-Haze.
pub fn apply_lens_upright_dehaze(src: &RgbFrame, cfg: &LensUprightDehazeConfig) -> RgbFrame {
    if src.is_empty() {
        return src.clone();
    }
    let stride = normalize_stride(cfg.preview_stride);
    let geom_identity = cfg.distortion.is_identity() && cfg.ca.is_identity() && cfg.upright.is_identity();

    let mut out = if geom_identity {
        src.clone()
    } else {
        warp_lens_and_upright(src, &cfg.distortion, &cfg.ca, &cfg.upright, stride)
    };

    apply_dehaze(&mut out, &cfg.dehaze, stride);
    out
}

/// Single-pass geometric resample combining Upright homography, Brown-Conrady radial warp, and lateral CA.
fn warp_lens_and_upright(
    src: &RgbFrame,
    dist: &LensDistortionConfig,
    ca: &ChromaticAberrationConfig,
    upright: &UprightConfig,
    stride: usize,
) -> RgbFrame {
    let w = src.width;
    let h = src.height;
    let wf = w as f32;
    let hf = h as f32;
    let inv_h = upright.build_inverse_homography();
    let cx = clamp01(dist.center_x);
    let cy = clamp01(dist.center_y);
    let edge_scale = if dist.auto_scale && !dist.is_identity() {
        // Fit corner radius so black borders stay hidden
        let f_corner = dist.radial_factor(0.5);
        if f_corner > 0.2 { 1.0 / f_corner.max(1.0) } else { 1.0 }
    } else {
        1.0
    };
    let ca_r = 1.0 + sanitize_f32(ca.red_cyan, 0.0).clamp(-0.05, 0.05);
    let ca_b = 1.0 + sanitize_f32(ca.blue_yellow, 0.0).clamp(-0.05, 0.05);
    let has_ca = !ca.is_identity();

    let mut out = RgbFrame::new(w, h);
    let mut y = 0;
    while y < h {
        let y_end = (y + stride).min(h);
        let ndy = ((y as f32 + 0.5) / hf) * 2.0 - 1.0;
        let mut x = 0;
        while x < w {
            let x_end = (x + stride).min(w);
            let ndx = ((x as f32 + 0.5) / wf) * 2.0 - 1.0;

            // 1. Inverse Upright homography
            let denom = inv_h[2][0] * ndx + inv_h[2][1] * ndy + inv_h[2][2];
            let inv_d = if denom.abs() > 1e-5 { 1.0 / denom } else { 1.0 };
            let hx = (inv_h[0][0] * ndx + inv_h[0][1] * ndy + inv_h[0][2]) * inv_d;
            let hy = (inv_h[1][0] * ndx + inv_h[1][1] * ndy + inv_h[1][2]) * inv_d;

            // Convert back to [0..1] around optical center
            let ux = (hx * 0.5 + 0.5 - cx) * edge_scale;
            let uy = (hy * 0.5 + 0.5 - cy) * edge_scale;
            let r2 = ux * ux + uy * uy;
            let rf = dist.radial_factor(r2);

            let gx = (cx + ux * rf) * wf;
            let gy = (cy + uy * rf) * hf;

            let pixel = if has_ca {
                let rx = (cx + ux * rf * ca_r) * wf;
                let ry = (cy + uy * rf * ca_r) * hf;
                let bx = (cx + ux * rf * ca_b) * wf;
                let by = (cy + uy * rf * ca_b) * hf;
                let pr = src.sample_bilinear(rx, ry);
                let pg = src.sample_bilinear(gx, gy);
                let pb = src.sample_bilinear(bx, by);
                [clamp01(pr[0]), clamp01(pg[1]), clamp01(pb[2])]
            } else {
                let p = src.sample_bilinear(gx, gy);
                [clamp01(p[0]), clamp01(p[1]), clamp01(p[2])]
            };

            for by in y..y_end {
                let row = by * w;
                for bx in x..x_end {
                    if let Some(dst) = out.pixels.get_mut(row + bx) {
                        *dst = pixel;
                    }
                }
            }
            x += stride;
        }
        y += stride;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{
        ChromaticAberrationConfig, DehazeConfig, LensDistortionConfig, LensUprightDehazeConfig, UprightConfig, apply_dehaze,
        apply_lens_upright_dehaze,
    };
    use crate::pro_develop::RgbFrame;

    #[test]
    fn dehaze_increases_contrast_on_hazy_scene() {
        // Simulated hazy image: true contrast compressed towards atmospheric white [0.85, 0.88, 0.92]
        let mut frame = RgbFrame::from_fn(48, 32, |x, y| {
            let base = if (x / 8 + y / 8) % 2 == 0 { [0.15, 0.25, 0.20] } else { [0.65, 0.55, 0.45] };
            let haze = 0.6;
            [base[0] * (1.0 - haze) + 0.88 * haze, base[1] * (1.0 - haze) + 0.90 * haze, base[2] * (1.0 - haze) + 0.92 * haze]
        });
        let before_spread = (frame.get_clamped(2, 2)[0] - frame.get_clamped(10, 2)[0]).abs();
        apply_dehaze(&mut frame, &DehazeConfig { strength: 0.85, patch_radius: 3, ..DehazeConfig::default() }, 1);
        let after_spread = (frame.get_clamped(2, 2)[0] - frame.get_clamped(10, 2)[0]).abs();
        assert!(after_spread > before_spread * 1.15, "dehaze should restore contrast: before={before_spread}, after={after_spread}");
    }

    #[test]
    fn lens_distortion_ca_and_upright_homography_produce_bounded_frame() {
        let src = RgbFrame::from_fn(40, 30, |x, y| [x as f32 / 39.0, y as f32 / 29.0, 0.5]);
        let cfg = LensUprightDehazeConfig {
            distortion: LensDistortionConfig { k1: -0.18, k2: 0.04, ..LensDistortionConfig::default() },
            ca: ChromaticAberrationConfig { red_cyan: 0.012, blue_yellow: -0.01 },
            upright: UprightConfig { vertical: 0.25, rotate_deg: 2.5, scale: 1.05, ..UprightConfig::default() },
            dehaze: DehazeConfig { strength: 0.2, ..DehazeConfig::default() },
            preview_stride: 1,
        };
        let out = apply_lens_upright_dehaze(&src, &cfg);
        assert_eq!((out.width, out.height), (40, 30));
        assert!(out.pixels.iter().all(|p| p.iter().all(|c| c.is_finite() && (0.0..=1.0).contains(c))));
    }
}
