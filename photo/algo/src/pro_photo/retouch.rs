//! Frequency Separation & Fast Patch / Content-Aware Healing Brush.
//!
//! 1. **Frequency Separation:** 1-click split into a low-frequency tone/color layer (Gaussian or
//!    box blur) and a high-frequency linear-light detail layer (`0.5 + 0.5 * (src - low)`), with
//!    mathematically exact recombination (`low + 2 * high - 1`).
//! 2. **Fast Patch / Content-Aware Healing:** Multi-ring auto-matching source search + fast
//!    Gauss-Seidel Poisson seamless cloning solver that matches boundary illumination & color
//!    while transferring natural surrounding texture over blemishes/dust/objects.

use photocraft_geom::Rect;
use photocraft_raster::{AllocationError, Surface};
use serde::{Deserialize, Serialize};

use crate::pro_photo::{RgbaBuffer, box_blur_rgba, gaussian_approx_rgba, lerp, smoothstep};

/// Blur kernel used for the low-frequency tone layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum FreqBlurMode {
    #[default]
    GaussianApprox,
    Box,
}

/// Parameters for [`frequency_separate`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FreqSepParams {
    /// Separation blur radius in pixels (`1.0..=64.0`, default `6.0`).
    #[serde(default = "default_freq_radius")]
    pub radius_px: f32,
    #[serde(default)]
    pub blur_mode: FreqBlurMode,
    /// Weak-laptop preview stride (`1` = full res).
    #[serde(default = "default_stride")]
    pub preview_stride: u32,
}

fn default_freq_radius() -> f32 { 6.0 }
fn default_stride() -> u32 { 1 }

impl Default for FreqSepParams {
    fn default() -> Self {
        Self {
            radius_px: default_freq_radius(),
            blur_mode: FreqBlurMode::GaussianApprox,
            preview_stride: 1,
        }
    }
}

/// Output of [`frequency_separate`]: low-frequency color/tone + high-frequency linear-light detail.
#[derive(Clone, Debug)]
pub struct FrequencySplit {
    pub low: RgbaBuffer,
    pub high: RgbaBuffer,
}

/// Split `src` into low-frequency tone and high-frequency Linear-Light detail buffers.
///
/// The high-frequency channel encodes `0.5 + 0.5 * (src - low)`, matching Photoshop's
/// `Apply Image (Subtract, Scale 2, Offset 128)` + `Linear Light` blend mode workflow.
pub fn frequency_separate(src: &RgbaBuffer, params: &FreqSepParams) -> FrequencySplit {
    if src.is_empty() {
        return FrequencySplit { low: src.clone(), high: src.clone() };
    }
    let r = params.radius_px.clamp(0.5, 64.0);
    let stride = params.preview_stride.clamp(1, 8);
    let low = if stride > 1 {
        let small = src.downsample_strided(stride);
        let scaled_r = (r / stride as f32).max(0.5);
        let blurred = match params.blur_mode {
            FreqBlurMode::GaussianApprox => gaussian_approx_rgba(&small, scaled_r),
            FreqBlurMode::Box => box_blur_rgba(&small, scaled_r.round() as usize),
        };
        blurred.resize_bilinear(src.width, src.height)
    } else {
        match params.blur_mode {
            FreqBlurMode::GaussianApprox => gaussian_approx_rgba(src, r),
            FreqBlurMode::Box => box_blur_rgba(src, r.round() as usize),
        }
    };

    let mut high = RgbaBuffer::new(src.width, src.height);
    for i in 0..src.pixels.len() {
        let s = src.pixels[i];
        let l = low.pixels.get(i).copied().unwrap_or([0.0; 4]);
        high.pixels[i] = [
            (0.5 + 0.5 * (s[0] - l[0])).clamp(0.0, 1.0),
            (0.5 + 0.5 * (s[1] - l[1])).clamp(0.0, 1.0),
            (0.5 + 0.5 * (s[2] - l[2])).clamp(0.0, 1.0),
            s[3],
        ];
    }
    FrequencySplit { low, high }
}

/// Recombine a [`FrequencySplit`] using exact Linear-Light arithmetic (`low + 2*high - 1`).
pub fn recombine_frequency_separation(low: &RgbaBuffer, high: &RgbaBuffer) -> RgbaBuffer {
    let w = low.width.min(high.width);
    let h = low.height.min(high.height);
    let mut out = RgbaBuffer::new(w, h);
    for y in 0..h {
        let l_row = y * low.width;
        let h_row = y * high.width;
        let o_row = y * w;
        for x in 0..w {
            let l = low.pixels[l_row + x];
            let hi = high.pixels[h_row + x];
            out.pixels[o_row + x] = [
                (l[0] + 2.0 * hi[0] - 1.0).clamp(0.0, 1.0),
                (l[1] + 2.0 * hi[1] - 1.0).clamp(0.0, 1.0),
                (l[2] + 2.0 * hi[2] - 1.0).clamp(0.0, 1.0),
                hi[3].clamp(0.0, 1.0),
            ];
        }
    }
    out
}

/// Parameters for [`heal_patch`] (fast multi-ring content-aware / Poisson-guided patch healing).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HealPatchParams {
    pub target_x: f32,
    pub target_y: f32,
    /// Patch radius in pixels (`2.0..=256.0`, default `18.0`).
    #[serde(default = "default_heal_radius")]
    pub radius_px: f32,
    /// Optional explicit `[dx, dy]` offset to source patch; `None` runs automatic multi-ring match.
    #[serde(default)]
    pub source_offset: Option<[f32; 2]>,
    /// Soft edge feather fraction (`0.05..=1.0`, default `0.35`).
    #[serde(default = "default_heal_feather")]
    pub feather: f32,
    /// Poisson seamless boundary-matching iterations (`4..=64`, default `24`).
    #[serde(default = "default_poisson_iters")]
    pub poisson_iterations: u32,
    /// Preserve source micro-texture (`0.0..=1.0`, default `0.90`).
    #[serde(default = "default_texture_preserve")]
    pub texture_preserve: f32,
}

fn default_heal_radius() -> f32 { 18.0 }
fn default_heal_feather() -> f32 { 0.35 }
fn default_poisson_iters() -> u32 { 24 }
fn default_texture_preserve() -> f32 { 0.90 }

impl Default for HealPatchParams {
    fn default() -> Self {
        Self {
            target_x: 0.0,
            target_y: 0.0,
            radius_px: default_heal_radius(),
            source_offset: None,
            feather: default_heal_feather(),
            poisson_iterations: default_poisson_iters(),
            texture_preserve: default_texture_preserve(),
        }
    }
}

/// Result metadata returned alongside the healed [`RgbaBuffer`].
#[derive(Clone, Debug)]
pub struct HealPatchResult {
    pub image: RgbaBuffer,
    pub chosen_source: [f32; 2],
    pub healed_pixels: usize,
}

/// Find the lowest-seam-error source offset around `(tx, ty)` across two surrounding rings.
fn auto_find_source_offset(src: &RgbaBuffer, tx: f32, ty: f32, radius: f32) -> [f32; 2] {
    let w = src.width as f32;
    let h = src.height as f32;
    let ring_samples = 12usize;
    let mut best_off = [radius * 2.2, 0.0];
    let mut best_err = f32::MAX;

    for ring_mult in [2.15f32, 3.1f32] {
        let dist = (radius * ring_mult).max(radius + 4.0);
        for k in 0..16usize {
            let ang = (k as f32 / 16.0) * std::f32::consts::TAU;
            let ox = ang.cos() * dist;
            let oy = ang.sin() * dist;
            let sx = tx + ox;
            let sy = ty + oy;
            if sx < radius || sy < radius || sx >= w - radius || sy >= h - radius {
                continue;
            }
            // Compare target outer boundary ring against candidate patch outer boundary ring.
            let mut err = 0.0f32;
            for j in 0..ring_samples {
                let a = (j as f32 / ring_samples as f32) * std::f32::consts::TAU;
                let rx = a.cos() * (radius + 1.5);
                let ry = a.sin() * (radius + 1.5);
                let tp = src.sample_bilinear_clamped(tx + rx, ty + ry);
                let sp = src.sample_bilinear_clamped(sx + rx, sy + ry);
                let dr = tp[0] - sp[0];
                let dg = tp[1] - sp[1];
                let db = tp[2] - sp[2];
                err += dr * dr + dg * dg + db * db;
            }
            if err < best_err {
                best_err = err;
                best_off = [ox, oy];
            }
        }
    }
    best_off
}

/// Heal a blemish/patch at `(target_x, target_y)` using multi-ring auto-matching + Poisson seamless blending.
pub fn heal_patch(src: &RgbaBuffer, params: &HealPatchParams) -> HealPatchResult {
    if src.is_empty() {
        return HealPatchResult { image: src.clone(), chosen_source: [0.0, 0.0], healed_pixels: 0 };
    }
    let w = src.width;
    let h = src.height;
    let r = params.radius_px.clamp(2.0, 256.0);
    let tx = params.target_x.clamp(0.0, (w - 1) as f32);
    let ty = params.target_y.clamp(0.0, (h - 1) as f32);
    let off = params.source_offset.unwrap_or_else(|| auto_find_source_offset(src, tx, ty, r));
    let sx_center = (tx + off[0]).clamp(0.0, (w - 1) as f32);
    let sy_center = (ty + off[1]).clamp(0.0, (h - 1) as f32);

    // Local bounding box covering target circle + 1px Dirichlet boundary ring.
    let bx0 = (tx - r - 2.0).floor().max(0.0) as usize;
    let by0 = (ty - r - 2.0).floor().max(0.0) as usize;
    let bx1 = ((tx + r + 3.0).ceil() as usize).min(w);
    let by1 = ((ty + r + 3.0).ceil() as usize).min(h);
    let bw = bx1.saturating_sub(bx0);
    let bh = by1.saturating_sub(by0);
    if bw < 3 || bh < 3 {
        return HealPatchResult { image: src.clone(), chosen_source: [sx_center, sy_center], healed_pixels: 0 };
    }

    let n = bw * bh;
    let mut inside = vec![false; n];
    let mut target_rgb = vec![[0.0f32; 3]; n];
    let mut source_rgb = vec![[0.0f32; 3]; n];
    let mut solved = vec![[0.0f32; 3]; n];
    let r2 = r * r;
    let mut healed_count = 0usize;

    for ly in 0..bh {
        let gy = by0 + ly;
        let dy = gy as f32 + 0.5 - ty;
        for lx in 0..bw {
            let gx = bx0 + lx;
            let dx = gx as f32 + 0.5 - tx;
            let idx = ly * bw + lx;
            let tp = src.get(gx, gy);
            let sp = src.sample_bilinear_clamped(sx_center + dx, sy_center + dy);
            target_rgb[idx] = [tp[0], tp[1], tp[2]];
            source_rgb[idx] = [sp[0], sp[1], sp[2]];
            let is_in = lx > 0 && ly > 0 && lx + 1 < bw && ly + 1 < bh && (dx * dx + dy * dy <= r2);
            inside[idx] = is_in;
            if is_in {
                healed_count += 1;
                solved[idx] = source_rgb[idx];
            } else {
                solved[idx] = target_rgb[idx];
            }
        }
    }

    // Precompute source Laplacian (guidance field) for seamless Poisson membrane blending.
    let tex_w = params.texture_preserve.clamp(0.0, 1.0);
    let mut div = vec![[0.0f32; 3]; n];
    for ly in 1..bh - 1 {
        for lx in 1..bw - 1 {
            let idx = ly * bw + lx;
            if !inside[idx] {
                continue;
            }
            let s0 = source_rgb[idx];
            let sl = source_rgb[idx - 1];
            let sr = source_rgb[idx + 1];
            let su = source_rgb[idx - bw];
            let sd = source_rgb[idx + bw];
            for c in 0..3 {
                div[idx][c] = tex_w * (4.0 * s0[c] - sl[c] - sr[c] - su[c] - sd[c]);
            }
        }
    }

    // Fast in-place Red-Black / Gauss-Seidel SOR Poisson solver (converges rapidly in ~24 passes).
    let iters = params.poisson_iterations.clamp(4, 64);
    let omega = 1.45f32;
    for _ in 0..iters {
        for ly in 1..bh - 1 {
            for lx in 1..bw - 1 {
                let idx = ly * bw + lx;
                if !inside[idx] {
                    continue;
                }
                let l = solved[idx - 1];
                let ri = solved[idx + 1];
                let u = solved[idx - bw];
                let d = solved[idx + bw];
                let g = div[idx];
                for c in 0..3 {
                    let gs = 0.25 * (l[c] + ri[c] + u[c] + d[c] + g[c]);
                    solved[idx][c] = (solved[idx][c] + omega * (gs - solved[idx][c])).clamp(0.0, 1.0);
                }
            }
        }
    }

    let mut out = src.clone();
    let feather_inner = r * (1.0 - params.feather.clamp(0.05, 1.0));
    for ly in 1..bh - 1 {
        let gy = by0 + ly;
        let dy = gy as f32 + 0.5 - ty;
        for lx in 1..bw - 1 {
            let idx = ly * bw + lx;
            if !inside[idx] {
                continue;
            }
            let gx = bx0 + lx;
            let dx = gx as f32 + 0.5 - tx;
            let dist = dx.hypot(dy);
            let blend = 1.0 - smoothstep(feather_inner, r, dist);
            let orig = src.get(gx, gy);
            let s = solved[idx];
            out.set(
                gx,
                gy,
                [
                    lerp(orig[0], s[0], blend).clamp(0.0, 1.0),
                    lerp(orig[1], s[1], blend).clamp(0.0, 1.0),
                    lerp(orig[2], s[2], blend).clamp(0.0, 1.0),
                    orig[3],
                ],
            );
        }
    }

    HealPatchResult {
        image: out,
        chosen_source: [sx_center, sy_center],
        healed_pixels: healed_count,
    }
}

/// Surface wrapper for [`frequency_separate`].
pub fn frequency_separate_surface(src: &Surface, rect: Rect, params: &FreqSepParams) -> Result<(Surface, Surface), AllocationError> {
    let buf = RgbaBuffer::from_surface(src, rect);
    let split = frequency_separate(&buf, params);
    let low_s = split.low.to_surface(src.format(), rect)?;
    let high_s = split.high.to_surface(src.format(), rect)?;
    Ok((low_s, high_s))
}

/// Surface wrapper for [`heal_patch`].
pub fn heal_patch_surface(src: &Surface, rect: Rect, params: &HealPatchParams) -> Result<(Surface, HealPatchResult), AllocationError> {
    let buf = RgbaBuffer::from_surface(src, rect);
    let res = heal_patch(&buf, params);
    let surface = res.image.to_surface(src.format(), rect)?;
    Ok((surface, res))
}

#[cfg(test)]
mod tests {
    use super::{FreqBlurMode, FreqSepParams, HealPatchParams, frequency_separate, heal_patch, recombine_frequency_separation};
    use crate::pro_photo::RgbaBuffer;

    #[test]
    fn frequency_separation_round_trip_is_exact() {
        let (w, h) = (128, 96);
        let mut src = RgbaBuffer::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let r = (x as f32 / w as f32).clamp(0.05, 0.95);
                let g = (y as f32 / h as f32).clamp(0.05, 0.95);
                let detail = if (x + y) % 5 == 0 { 0.12 } else { -0.06 };
                src.set(x, y, [(r + detail).clamp(0.05, 0.95), (g - detail).clamp(0.05, 0.95), 0.5, 1.0]);
            }
        }
        let split = frequency_separate(&src, &FreqSepParams { radius_px: 5.0, blur_mode: FreqBlurMode::GaussianApprox, preview_stride: 1 });
        let recombined = recombine_frequency_separation(&split.low, &split.high);
        let mut max_err = 0.0f32;
        for (a, b) in src.pixels.iter().zip(recombined.pixels.iter()) {
            for c in 0..4 {
                max_err = max_err.max((a[c] - b[c]).abs());
            }
        }
        assert!(max_err < 1e-4, "frequency separation round-trip error too large: {max_err}");
    }

    #[test]
    fn heal_patch_removes_dark_blemish_smoothly_on_gradient_skin() {
        let (w, h) = (96, 96);
        let mut src = RgbaBuffer::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let g = 0.60 + 0.25 * (x as f32 / w as f32);
                src.set(x, y, [g, g * 0.78, g * 0.65, 1.0]);
            }
        }
        // Paint a dark circular blemish at (48, 48).
        for y in 42..54 {
            for x in 42..54 {
                if ((x as f32 - 48.0).powi(2) + (y as f32 - 48.0).powi(2)).sqrt() <= 5.0 {
                    src.set(x, y, [0.12, 0.08, 0.08, 1.0]);
                }
            }
        }
        let before = src.get(48, 48)[0];
        let res = heal_patch(
            &src,
            &HealPatchParams {
                target_x: 48.0,
                target_y: 48.0,
                radius_px: 10.0,
                source_offset: None,
                feather: 0.3,
                poisson_iterations: 28,
                texture_preserve: 0.9,
            },
        );
        let after = res.image.get(48, 48)[0];
        assert!(res.healed_pixels > 100);
        assert!(before < 0.2 && after > 0.60, "expected blemish healed from {before} to ~0.72, got {after}");
    }
}
