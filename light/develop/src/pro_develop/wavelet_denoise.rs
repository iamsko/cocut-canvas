//! 7. Wavelet Multi-Scale Denoise & Micro-Contrast Lab.
//!
//! Fast 3-level à-trous wavelet transform (separable 5-tap B3-spline kernel `[1,4,6,4,1]/16`
//! at steps 1, 2, 4) in Rec.709 YCbCr space separating luminance/chroma noise from edge detail,
//! plus halo-free Micro-Contrast (scale 1), Structure (scale 2), and Clarity (scale 3) shaping.

use serde::{Deserialize, Serialize};

use super::{RgbFrame, clamp01, normalize_stride, sanitize_f32};

/// Configuration for the 3-level à-trous Wavelet Denoise & Micro-Contrast Lab.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WaveletConfig {
    /// Luminance noise suppression `0.0..=1.0`.
    pub luma_denoise: f32,
    /// Chroma (Cb/Cr) color-speckle suppression `0.0..=1.0`.
    pub chroma_denoise: f32,
    /// Edge preservation weight `0.0..=1.0` (higher keeps fine detail sharper).
    pub edge_preserve: f32,
    /// Scale-1 fine micro-contrast (`-1.0..=1.0`).
    pub micro_contrast: f32,
    /// Scale-2 mid-frequency structure (`-1.0..=1.0`).
    pub structure: f32,
    /// Scale-3 broad local clarity (`-1.0..=1.0`).
    pub clarity: f32,
    /// Halo protection roll-off `0.0..=1.0` preventing ringing along high-contrast edges.
    pub halo_protect: f32,
    /// Weak-laptop preview stride (`1` = full resolution, `2`/`4` = 4×/16× faster preview).
    pub preview_stride: usize,
}

impl Default for WaveletConfig {
    fn default() -> Self {
        Self {
            luma_denoise: 0.0,
            chroma_denoise: 0.0,
            edge_preserve: 0.65,
            micro_contrast: 0.0,
            structure: 0.0,
            clarity: 0.0,
            halo_protect: 0.6,
            preview_stride: 1,
        }
    }
}

impl WaveletConfig {
    pub fn is_identity(&self) -> bool {
        self.luma_denoise.abs() < 1e-5
            && self.chroma_denoise.abs() < 1e-5
            && self.micro_contrast.abs() < 1e-5
            && self.structure.abs() < 1e-5
            && self.clarity.abs() < 1e-5
    }
}

/// Convert RGB -> Rec.709 YCbCr (`Y in [0..1]`, `Cb, Cr in [-0.5..0.5]`).
#[inline]
fn rgb_to_ycbcr(c: [f32; 3]) -> [f32; 3] {
    let r = clamp01(c[0]);
    let g = clamp01(c[1]);
    let b = clamp01(c[2]);
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let cb = (b - y) * 0.538_909_25;
    let cr = (r - y) * 0.635_001_27;
    [y, cb, cr]
}

/// Convert Rec.709 YCbCr -> RGB clamped to `[0..1]`.
#[inline]
fn ycbcr_to_rgb(ycc: [f32; 3]) -> [f32; 3] {
    let y = ycc[0];
    let cb = ycc[1];
    let cr = ycc[2];
    let r = y + 1.5748 * cr;
    let g = y - 0.187_324_27 * cb - 0.468_124_27 * cr;
    let b = y + 1.8556 * cb;
    [clamp01(r), clamp01(g), clamp01(b)]
}

/// One separable 5-tap B3-spline à-trous wavelet blur pass `[1, 4, 6, 4, 1] / 16` with stride `step`.
fn atrous_blur_plane(src: &[f32], scratch: &mut [f32], dst: &mut [f32], width: usize, height: usize, step: usize) {
    let s1 = step as isize;
    let s2 = (step * 2) as isize;
    let max_x = width.saturating_sub(1) as isize;
    let max_y = height.saturating_sub(1) as isize;
    const INV16: f32 = 1.0 / 16.0;

    // Horizontal pass
    for y in 0..height {
        let row = y * width;
        for x in 0..width {
            let ix = x as isize;
            let x_m2 = (ix - s2).clamp(0, max_x) as usize;
            let x_m1 = (ix - s1).clamp(0, max_x) as usize;
            let x_p1 = (ix + s1).clamp(0, max_x) as usize;
            let x_p2 = (ix + s2).clamp(0, max_x) as usize;
            let sum = src[row + x_m2] + 4.0 * src[row + x_m1] + 6.0 * src[row + x] + 4.0 * src[row + x_p1] + src[row + x_p2];
            scratch[row + x] = sum * INV16;
        }
    }

    // Vertical pass
    for y in 0..height {
        let iy = y as isize;
        let ym2 = (iy - s2).clamp(0, max_y) as usize * width;
        let ym1 = (iy - s1).clamp(0, max_y) as usize * width;
        let y0 = y * width;
        let yp1 = (iy + s1).clamp(0, max_y) as usize * width;
        let yp2 = (iy + s2).clamp(0, max_y) as usize * width;
        for x in 0..width {
            let sum = scratch[ym2 + x] + 4.0 * scratch[ym1 + x] + 6.0 * scratch[y0 + x] + 4.0 * scratch[yp1 + x] + scratch[yp2 + x];
            dst[y0 + x] = sum * INV16;
        }
    }
}

/// Edge-preserving wavelet detail shaping: soft-threshold shrinkage + halo-protected contrast boost.
#[inline]
fn shape_detail(detail: f32, threshold: f32, edge_preserve: f32, gain: f32, halo_protect: f32) -> f32 {
    let abs_d = detail.abs();
    // 1. Edge-preserving soft denoise shrinkage
    let denoised = if threshold > 1e-6 {
        let edge_factor = (abs_d / (threshold * (1.0 + edge_preserve * 3.0))).clamp(0.0, 1.0);
        let soft = (abs_d - threshold * (1.0 - edge_factor * edge_preserve)).max(0.0);
        detail.signum() * soft
    } else {
        detail
    };

    // 2. Halo-free multi-scale contrast shaping
    if gain.abs() < 1e-5 {
        return denoised;
    }
    let scale = 1.0 + gain;
    let boosted = denoised * scale;
    if halo_protect > 1e-4 && gain > 0.0 {
        // Compress large edge spikes smoothly to prevent bright/dark halos
        let limit = 0.18 / (0.3 + halo_protect);
        let mag = boosted.abs();
        let compressed = (limit * mag) / (limit + mag);
        let blend = (mag / (limit + 1e-5)).clamp(0.0, 1.0) * halo_protect;
        denoised.signum() * (mag * (1.0 - blend) + compressed * blend)
    } else {
        boosted
    }
}

/// Reusable scratch buffers shared across Y, Cb, and Cr planes (saves ~66 MiB at 1080p).
struct WaveletScratch {
    current: Vec<f32>,
    scratch: Vec<f32>,
    smooth: Vec<f32>,
    accum_detail: Vec<f32>,
}

impl WaveletScratch {
    fn new(len: usize) -> Self {
        Self {
            current: vec![0.0_f32; len],
            scratch: vec![0.0_f32; len],
            smooth: vec![0.0_f32; len],
            accum_detail: vec![0.0_f32; len],
        }
    }
}

/// Wavelet shaping parameters for one channel plane.
struct PlaneShapeParams {
    width: usize,
    height: usize,
    thresholds: [f32; 3],
    gains: [f32; 3],
    edge_preserve: f32,
    halo_protect: f32,
}

/// Process a single scalar plane through 3 à-trous wavelet levels (`steps = [1, 2, 4]`),
/// reusing `ws` scratch buffers with zero per-channel allocations.
fn process_plane_3level(plane: &mut [f32], params: &PlaneShapeParams, ws: &mut WaveletScratch) {
    let len = params.width.saturating_mul(params.height);
    if len == 0 || plane.len() < len {
        return;
    }
    ws.current[..len].copy_from_slice(&plane[..len]);
    ws.accum_detail[..len].fill(0.0);

    for (level, step) in [1usize, 2, 4].into_iter().enumerate() {
        atrous_blur_plane(&ws.current, &mut ws.scratch, &mut ws.smooth, params.width, params.height, step);
        let thr = params.thresholds[level];
        let gain = params.gains[level];
        for i in 0..len {
            let d = ws.current[i] - ws.smooth[i];
            ws.accum_detail[i] += shape_detail(d, thr, params.edge_preserve, gain, params.halo_protect);
        }
        std::mem::swap(&mut ws.current, &mut ws.smooth);
    }

    for i in 0..len {
        plane[i] = ws.current[i] + ws.accum_detail[i];
    }
}

/// Apply 3-level à-trous Wavelet Multi-Scale Denoise & Micro-Contrast directly on `buf` in place.
fn apply_wavelet_in_place(buf: &mut RgbFrame, cfg: &WaveletConfig) {
    let w = buf.width;
    let h = buf.height;
    let len = w.saturating_mul(h);

    let mut y_plane = Vec::with_capacity(len);
    let mut cb_plane = Vec::with_capacity(len);
    let mut cr_plane = Vec::with_capacity(len);
    for px in &buf.pixels {
        let ycc = rgb_to_ycbcr(*px);
        y_plane.push(ycc[0]);
        cb_plane.push(ycc[1]);
        cr_plane.push(ycc[2]);
    }

    let luma_n = clamp01(cfg.luma_denoise);
    let chroma_n = clamp01(cfg.chroma_denoise);
    let edge_p = clamp01(cfg.edge_preserve);
    let halo_p = clamp01(cfg.halo_protect);

    let luma_thrs = [luma_n * 0.055, luma_n * 0.032, luma_n * 0.015];
    let luma_gains = [
        sanitize_f32(cfg.micro_contrast, 0.0).clamp(-1.0, 1.0) * 0.85,
        sanitize_f32(cfg.structure, 0.0).clamp(-1.0, 1.0) * 0.75,
        sanitize_f32(cfg.clarity, 0.0).clamp(-1.0, 1.0) * 0.65,
    ];
    let chroma_thrs = [chroma_n * 0.085, chroma_n * 0.065, chroma_n * 0.040];

    let mut ws = WaveletScratch::new(len);
    if luma_n > 1e-5 || luma_gains.iter().any(|g| g.abs() > 1e-5) {
        let lp = PlaneShapeParams { width: w, height: h, thresholds: luma_thrs, gains: luma_gains, edge_preserve: edge_p, halo_protect: halo_p };
        process_plane_3level(&mut y_plane, &lp, &mut ws);
    }
    if chroma_n > 1e-5 {
        let cp = PlaneShapeParams { width: w, height: h, thresholds: chroma_thrs, gains: [0.0; 3], edge_preserve: edge_p * 0.5, halo_protect: 0.0 };
        process_plane_3level(&mut cb_plane, &cp, &mut ws);
        process_plane_3level(&mut cr_plane, &cp, &mut ws);
    }

    for i in 0..len {
        buf.pixels[i] = ycbcr_to_rgb([y_plane[i], cb_plane[i], cr_plane[i]]);
    }
}

/// Apply 3-level à-trous Wavelet Multi-Scale Denoise & Micro-Contrast to `frame` in place.
pub fn apply_wavelet_denoise(frame: &mut RgbFrame, cfg: &WaveletConfig) {
    if frame.is_empty() || cfg.is_identity() {
        return;
    }
    let stride = normalize_stride(cfg.preview_stride);
    if stride == 1 {
        apply_wavelet_in_place(frame, cfg);
    } else {
        let mut reduced = frame.downsample_stride(stride);
        apply_wavelet_in_place(&mut reduced, cfg);
        frame.write_upsampled_stride(&reduced, stride);
    }
}

#[cfg(test)]
mod tests {
    use super::{WaveletConfig, apply_wavelet_denoise};
    use crate::pro_develop::{RgbFrame, hash_signed_f32};

    #[test]
    fn wavelet_denoise_reduces_high_freq_noise_while_keeping_step_edge() {
        let mut noisy = RgbFrame::from_fn(48, 32, |x, y| {
            let base = if x < 24 { 0.25 } else { 0.75 };
            let n = hash_signed_f32(x as u32, y as u32, 7) * 0.04;
            let cn = hash_signed_f32(x as u32, y as u32, 19) * 0.05;
            [(base + n + cn).clamp(0.0, 1.0), (base + n).clamp(0.0, 1.0), (base + n - cn).clamp(0.0, 1.0)]
        });
        let measure_flat_var = |f: &RgbFrame| -> f32 {
            let mut sum = 0.0;
            for y in 4..28 {
                for x in 2..18 {
                    let p = f.get_clamped(x, y);
                    sum += (p[0] - 0.25).powi(2) + (p[0] - p[2]).powi(2);
                }
            }
            sum
        };
        let var_before = measure_flat_var(&noisy);
        apply_wavelet_denoise(
            &mut noisy,
            &WaveletConfig { luma_denoise: 0.8, chroma_denoise: 0.9, edge_preserve: 0.8, ..WaveletConfig::default() },
        );
        let var_after = measure_flat_var(&noisy);
        assert!(var_after < var_before * 0.45, "noise variance should drop strongly: before={var_before}, after={var_after}");
        // Step edge contrast remains strong
        assert!(noisy.get_clamped(30, 16)[1] - noisy.get_clamped(10, 16)[1] > 0.42);
    }
}
