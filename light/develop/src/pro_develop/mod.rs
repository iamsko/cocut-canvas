//! Studio-level Pro Develop (RAW / Photography) processing modules.
//!
//! All 11 modules are implemented in pure, zero-`unsafe`, weak-laptop-optimized Rust with tight
//! linear/sRGB loops and optional `preview_stride` support for fast interactive previews.

pub mod atmosphere;
pub mod color_sculptor;
pub mod color_wheels;
pub mod cull_batch;
pub mod film_lab;
pub mod gallery_frame;
pub mod lens_upright;
pub mod local_masks;
pub mod lut_export;
pub mod preset_recipes;
pub mod wavelet_denoise;

use lightcraft_color::transfer::{decode_srgb8, encode_srgb8, linear_to_srgb, srgb_to_linear};
use serde::{Deserialize, Serialize};

/// Linear or display-referred 3-channel float image (`[R, G, B]`, row-major).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RgbFrame {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<[f32; 3]>,
}

impl RgbFrame {
    /// Create a zero-initialized frame.
    pub fn new(width: usize, height: usize) -> Self {
        let len = width.saturating_mul(height);
        Self { width, height, pixels: vec![[0.0; 3]; len] }
    }

    /// Create a frame filled with a single RGB color.
    pub fn filled(width: usize, height: usize, color: [f32; 3]) -> Self {
        let len = width.saturating_mul(height);
        Self { width, height, pixels: vec![color; len] }
    }

    /// Build a frame by evaluating `f(x, y)` for every pixel.
    pub fn from_fn(width: usize, height: usize, mut f: impl FnMut(usize, usize) -> [f32; 3]) -> Self {
        let len = width.saturating_mul(height);
        let mut pixels = Vec::with_capacity(len);
        for y in 0..height {
            for x in 0..width {
                pixels.push(f(x, y));
            }
        }
        Self { width, height, pixels }
    }

    /// True if dimensions are empty or pixel buffer is shorter than `width * height`.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0 || self.pixels.len() < self.width.saturating_mul(self.height)
    }

    /// Read pixel `(x, y)` with safe clamped coordinates.
    #[inline]
    pub fn get_clamped(&self, x: isize, y: isize) -> [f32; 3] {
        if self.is_empty() {
            return [0.0; 3];
        }
        let max_x = (self.width - 1) as isize;
        let max_y = (self.height - 1) as isize;
        let cx = x.clamp(0, max_x) as usize;
        let cy = y.clamp(0, max_y) as usize;
        self.pixels.get(cy * self.width + cx).copied().unwrap_or([0.0; 3])
    }

    /// Write pixel `(x, y)` if in bounds.
    #[inline]
    pub fn set(&mut self, x: usize, y: usize, rgb: [f32; 3]) {
        if x < self.width && y < self.height {
            let idx = y * self.width + x;
            if let Some(slot) = self.pixels.get_mut(idx) {
                *slot = rgb;
            }
        }
    }

    /// Bilinear sample at continuous pixel coordinates (pixel centers at `+0.5`).
    #[inline]
    pub fn sample_bilinear(&self, x: f32, y: f32) -> [f32; 3] {
        if self.is_empty() {
            return [0.0; 3];
        }
        let fx = if x.is_finite() { x.clamp(-1.0, self.width as f32 + 1.0) - 0.5 } else { 0.0 };
        let fy = if y.is_finite() { y.clamp(-1.0, self.height as f32 + 1.0) - 0.5 } else { 0.0 };
        let x0 = fx.floor();
        let y0 = fy.floor();
        let tx = fx - x0;
        let ty = fy - y0;
        let ix = x0 as isize;
        let iy = y0 as isize;
        let a = self.get_clamped(ix, iy);
        let b = self.get_clamped(ix + 1, iy);
        let c = self.get_clamped(ix, iy + 1);
        let d = self.get_clamped(ix + 1, iy + 1);
        [
            lerp(lerp(a[0], b[0], tx), lerp(c[0], d[0], tx), ty),
            lerp(lerp(a[1], b[1], tx), lerp(c[1], d[1], tx), ty),
            lerp(lerp(a[2], b[2], tx), lerp(c[2], d[2], tx), ty),
        ]
    }

    /// Convert linear float frame to packed 8-bit sRGB RGBA bytes.
    pub fn to_srgb_rgba8(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.pixels.len().saturating_mul(4));
        for px in &self.pixels {
            out.push(encode_srgb8(sanitize_f32(px[0], 0.0)));
            out.push(encode_srgb8(sanitize_f32(px[1], 0.0)));
            out.push(encode_srgb8(sanitize_f32(px[2], 0.0)));
            out.push(255);
        }
        out
    }

    /// Decode packed 8-bit sRGB RGBA bytes into a linear float frame.
    pub fn from_srgb_rgba8(width: usize, height: usize, bytes: &[u8]) -> Option<Self> {
        let count = width.checked_mul(height)?;
        let expected = count.checked_mul(4)?;
        if bytes.len() != expected {
            return None;
        }
        let mut pixels = Vec::with_capacity(count);
        for chunk in bytes.chunks_exact(4) {
            pixels.push([decode_srgb8(chunk[0]), decode_srgb8(chunk[1]), decode_srgb8(chunk[2])]);
        }
        Some(Self { width, height, pixels })
    }

    /// Downsample by an integer stride (`stride >= 1`) for weak-laptop preview acceleration.
    pub fn downsample_stride(&self, stride: usize) -> Self {
        let s = normalize_stride(stride);
        if s == 1 || self.is_empty() {
            return self.clone();
        }
        let dw = self.width.div_ceil(s);
        let dh = self.height.div_ceil(s);
        let mut out = Vec::with_capacity(dw.saturating_mul(dh));
        for dy in 0..dh {
            let sy = (dy * s).min(self.height - 1);
            let row_off = sy * self.width;
            for dx in 0..dw {
                let sx = (dx * s).min(self.width - 1);
                out.push(self.pixels.get(row_off + sx).copied().unwrap_or([0.0; 3]));
            }
        }
        Self { width: dw, height: dh, pixels: out }
    }

    /// Write a strided reduced frame back onto `self` by replicating each reduced pixel into its
    /// `stride × stride` block (ultra-fast O(N) cache-friendly write).
    pub fn write_upsampled_stride(&mut self, reduced: &Self, stride: usize) {
        let s = normalize_stride(stride);
        if s == 1 {
            if reduced.width == self.width && reduced.height == self.height && reduced.pixels.len() == self.pixels.len() {
                self.pixels.copy_from_slice(&reduced.pixels);
            }
            return;
        }
        if self.is_empty() || reduced.is_empty() {
            return;
        }
        for y in 0..self.height {
            let ry = (y / s).min(reduced.height - 1);
            let dst_row = y * self.width;
            let src_row = ry * reduced.width;
            for x in 0..self.width {
                let rx = (x / s).min(reduced.width - 1);
                if let (Some(dst), Some(src)) = (self.pixels.get_mut(dst_row + x), reduced.pixels.get(src_row + rx)) {
                    *dst = *src;
                }
            }
        }
    }

    /// Downsample smoothly to fit within `max_edge` on the longest side (box/bilinear).
    pub fn fit_within(&self, max_edge: usize) -> Self {
        if self.is_empty() || max_edge == 0 {
            return Self::new(0, 0);
        }
        let long = self.width.max(self.height);
        if long <= max_edge {
            return self.clone();
        }
        let scale = max_edge as f32 / long as f32;
        let tw = ((self.width as f32 * scale).round() as usize).max(1);
        let th = ((self.height as f32 * scale).round() as usize).max(1);
        let rx = self.width as f32 / tw as f32;
        let ry = self.height as f32 / th as f32;
        Self::from_fn(tw, th, |x, y| self.sample_bilinear((x as f32 + 0.5) * rx, (y as f32 + 0.5) * ry))
    }

    /// Mean RGB across all pixels (useful for diagnostics, telemetry & verification).
    pub fn mean_rgb(&self) -> [f32; 3] {
        if self.pixels.is_empty() {
            return [0.0; 3];
        }
        let mut acc = [0.0_f64; 3];
        for px in &self.pixels {
            acc[0] += sanitize_f32(px[0], 0.0) as f64;
            acc[1] += sanitize_f32(px[1], 0.0) as f64;
            acc[2] += sanitize_f32(px[2], 0.0) as f64;
        }
        let inv = 1.0 / self.pixels.len() as f64;
        [(acc[0] * inv) as f32, (acc[1] * inv) as f32, (acc[2] * inv) as f32]
    }
}

/// Normalize preview stride to a safe positive step (`>= 1`).
#[inline]
pub fn normalize_stride(stride: usize) -> usize {
    stride.max(1)
}

/// Sanitize a float: non-finite values fall back to `fallback`.
#[inline]
pub fn sanitize_f32(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v } else { fallback }
}

/// Clamp a float cleanly into `[0.0, 1.0]`, replacing NaN with `0.0`.
#[inline]
pub fn clamp01(v: f32) -> f32 {
    if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }
}

/// Linear interpolation `a + (b - a) * t`.
#[inline]
pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Smooth cubic Hermite step between `edge0` and `edge1`.
#[inline]
pub fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let span = edge1 - edge0;
    if span.abs() < 1e-6 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = clamp01((x - edge0) / span);
    t * t * (3.0 - 2.0 * t)
}

/// Rec.709 / sRGB luminance.
#[inline]
pub fn luma_rec709(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// Convert display sRGB `[0..1]` triplet to linear light.
#[inline]
pub fn srgb_rgb_to_linear(c: [f32; 3]) -> [f32; 3] {
    [srgb_to_linear(clamp01(c[0])), srgb_to_linear(clamp01(c[1])), srgb_to_linear(clamp01(c[2]))]
}

/// Convert linear light triplet to display sRGB `[0..1]`.
#[inline]
pub fn linear_rgb_to_srgb(c: [f32; 3]) -> [f32; 3] {
    [linear_to_srgb(clamp01(c[0])), linear_to_srgb(clamp01(c[1])), linear_to_srgb(clamp01(c[2]))]
}

/// Deterministic fast hash producing a uniform float in `[-1.0, 1.0]` (zero heap, no PRNG state).
#[inline]
pub fn hash_signed_f32(x: u32, y: u32, seed: u32) -> f32 {
    let mut h = x.wrapping_mul(0x9e37_79b1) ^ y.wrapping_mul(0x85eb_ca77) ^ seed.wrapping_mul(0xc2b2_ae3d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297a_2d39);
    h ^= h >> 15;
    let unit = (h >> 8) as f32 * (1.0 / 16_777_216.0);
    unit * 2.0 - 1.0
}

/// Apply an in-place per-pixel RGB closure across a frame with optional weak-laptop preview stride.
pub fn map_rgb_strided(frame: &mut RgbFrame, stride: usize, mut f: impl FnMut(usize, usize, [f32; 3]) -> [f32; 3]) {
    if frame.is_empty() {
        return;
    }
    let s = normalize_stride(stride);
    let w = frame.width;
    let h = frame.height;
    if s == 1 {
        for y in 0..h {
            let row = y * w;
            for x in 0..w {
                if let Some(px) = frame.pixels.get_mut(row + x) {
                    *px = f(x, y, *px);
                }
            }
        }
        return;
    }
    let mut y = 0;
    while y < h {
        let y_end = (y + s).min(h);
        let mut x = 0;
        while x < w {
            let x_end = (x + s).min(w);
            let sample = frame.pixels.get(y * w + x).copied().unwrap_or([0.0; 3]);
            let out = f(x, y, sample);
            for by in y..y_end {
                let row = by * w;
                for bx in x..x_end {
                    if let Some(dst) = frame.pixels.get_mut(row + bx) {
                        *dst = out;
                    }
                }
            }
            x += s;
        }
        y += s;
    }
}

/// Fast O(1)-per-pixel separable box blur on a scalar plane (horizontal + vertical sliding window).
pub fn separable_box_blur_plane(src: &[f32], width: usize, height: usize, radius: usize) -> Vec<f32> {
    let len = width.saturating_mul(height);
    if len == 0 || src.len() < len || radius == 0 {
        return src.get(..len).unwrap_or(&[]).to_vec();
    }
    let mut temp = vec![0.0_f32; len];
    let mut out = vec![0.0_f32; len];
    let r = radius.min(width.max(height));
    let inv_w = 1.0 / (2 * r + 1) as f32;

    for y in 0..height {
        let row = y * width;
        let first = src[row];
        let mut acc = first * (r + 1) as f32;
        for dx in 1..=r {
            acc += src[row + dx.min(width - 1)];
        }
        for x in 0..width {
            temp[row + x] = acc * inv_w;
            let add_x = (x + r + 1).min(width - 1);
            let sub_x = x.saturating_sub(r);
            acc += src[row + add_x] - src[row + sub_x];
        }
    }

    // Row-major vertical sliding window using a `width`-element accumulator (L1-cache sequential).
    let mut col_acc = vec![0.0_f32; width];
    let r_plus_1 = (r + 1) as f32;
    for x in 0..width {
        col_acc[x] = temp[x] * r_plus_1;
    }
    for dy in 1..=r {
        let src_row = &temp[dy.min(height - 1) * width..dy.min(height - 1) * width + width];
        for x in 0..width {
            col_acc[x] += src_row[x];
        }
    }
    for y in 0..height {
        let out_row = &mut out[y * width..y * width + width];
        let add_y = (y + r + 1).min(height - 1);
        let sub_y = y.saturating_sub(r);
        let add_row = &temp[add_y * width..add_y * width + width];
        let sub_row = &temp[sub_y * width..sub_y * width + width];
        for x in 0..width {
            out_row[x] = col_acc[x] * inv_w;
            col_acc[x] += add_row[x] - sub_row[x];
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::atmosphere::{AtmosphereConfig, DepthMistConfig, GoldenHourConfig, SunGlowConfig, apply_atmosphere};
    use super::color_sculptor::{BandAdjustment, ColorSculptorConfig, SkinProtectConfig, apply_color_sculptor, compute_skin_tone_weight};
    use super::color_wheels::{ColorWheel, ColorWheelsConfig, eval_color_wheels_pixel};
    use super::film_lab::{FilmLabConfig, FilmStock, apply_film_lab};
    use super::lut_export::{Lut3D, LutInterpolation};
    use super::preset_recipes::{CoreToneParams, ProDevelopRecipe, builtin_preset_recipes, generate_preset_strip};
    use super::wavelet_denoise::{WaveletConfig, apply_wavelet_denoise};
    use super::{RgbFrame, clamp01};

    /// Stress test: 33³ `.cube` LUT export -> parse -> sample round-trip accuracy.
    #[test]
    fn stress_cube_33_roundtrip_accuracy() {
        let wheels = ColorWheelsConfig {
            shadows: ColorWheel { hue_deg: 215.0, saturation: 0.25, luminance: -0.05 },
            midtones: ColorWheel { hue_deg: 35.0, saturation: 0.12, luminance: 0.04 },
            highlights: ColorWheel { hue_deg: 45.0, saturation: 0.20, luminance: 0.05 },
            ..ColorWheelsConfig::default()
        };
        let lut_res = Lut3D::bake_from_fn("Studio Grade 33", 33, |rgb| eval_color_wheels_pixel(rgb, &wheels));
        assert!(lut_res.is_ok());
        if let Ok(lut) = lut_res {
            assert_eq!(lut.table.len(), 33 * 33 * 33);
            let cube_text = lut.to_cube_string();
            assert!(cube_text.contains("LUT_3D_SIZE 33"));
            let parsed_res = Lut3D::parse_cube(&cube_text);
            assert!(parsed_res.is_ok());
            if let Ok(parsed) = parsed_res {
                assert_eq!(parsed.size, 33);
                assert_eq!(parsed.table.len(), 35_937);
                let probes = [
                    [0.05, 0.08, 0.12],
                    [0.25, 0.45, 0.70],
                    [0.50, 0.50, 0.50],
                    [0.82, 0.62, 0.48],
                    [0.95, 0.92, 0.88],
                ];
                for p in probes {
                    let exact = eval_color_wheels_pixel(p, &wheels);
                    let tri = parsed.sample(p, LutInterpolation::Trilinear);
                    let tet = parsed.sample(p, LutInterpolation::Tetrahedral);
                    for c in 0..3 {
                        assert!((tri[c] - exact[c]).abs() < 0.01, "trilinear err on {p:?}");
                        assert!((tet[c] - exact[c]).abs() < 0.01, "tetrahedral err on {p:?}");
                    }
                }
            }
        }
    }

    /// Stress test: 1080p wavelet denoise & film halation bounds and stability.
    #[test]
    fn stress_1080p_wavelet_and_film_halation_bounds() {
        let mut frame = RgbFrame::from_fn(1920, 1080, |x, y| {
            let u = x as f32 / 1920.0;
            let v = y as f32 / 1080.0;
            let spark = if x > 940 && x < 980 && y > 520 && y < 560 { 0.98 } else { 0.0 };
            let noise = if (x ^ y) & 1 == 0 { 0.04 } else { -0.04 };
            [clamp01(u * 0.7 + spark + noise), clamp01(v * 0.6 + spark * 0.8), clamp01(0.25 + (1.0 - u) * 0.4)]
        });

        let wcfg = WaveletConfig {
            luma_denoise: 0.45,
            chroma_denoise: 0.6,
            micro_contrast: 0.25,
            structure: 0.2,
            clarity: 0.15,
            preview_stride: 2,
            ..WaveletConfig::default()
        };
        apply_wavelet_denoise(&mut frame, &wcfg);

        let fcfg = FilmLabConfig {
            stock: FilmStock::CineStill800T,
            strength: 0.9,
            grain_amount: 0.25,
            halation_strength: 0.8,
            halation_radius: 12,
            preview_stride: 2,
            ..FilmLabConfig::default()
        };
        apply_film_lab(&mut frame, &fcfg);

        assert_eq!(frame.pixels.len(), 1920 * 1080);
        for px in frame.pixels.iter().step_by(97) {
            for c in *px {
                assert!(c.is_finite() && (0.0..=1.0).contains(&c), "out of bounds pixel {px:?}");
            }
        }
    }

    /// Verification: Skin-tone protection preserves face hues under aggressive teal/orange sculpting.
    #[test]
    fn verify_skin_tone_protection_under_teal_orange() {
        let skin = [0.78_f32, 0.56, 0.44];
        let sky = [0.18_f32, 0.48, 0.82];
        let protect = SkinProtectConfig { enabled: true, strength: 0.95, ..SkinProtectConfig::default() };
        let skin_w = compute_skin_tone_weight(skin, &protect);
        let sky_w = compute_skin_tone_weight(sky, &protect);
        assert!(skin_w > 0.7, "expected high skin weight, got {skin_w}");
        assert!(sky_w < 0.15, "expected low sky weight, got {sky_w}");

        let mut bands = [BandAdjustment::default(); 8];
        // Aggressive shift on Orange band (index 1) and Blue band (index 5)
        bands[1] = BandAdjustment { hue_shift_deg: 55.0, saturation: 0.8, luminance: 0.0 };
        bands[5] = BandAdjustment { hue_shift_deg: -35.0, saturation: 0.6, luminance: -0.1 };

        let mut unprotected = RgbFrame { width: 2, height: 1, pixels: vec![skin, sky] };
        let mut protected = unprotected.clone();
        apply_color_sculptor(
            &mut unprotected,
            &ColorSculptorConfig { bands, skin_protect: SkinProtectConfig { enabled: false, ..protect }, ..ColorSculptorConfig::default() },
        );
        apply_color_sculptor(&mut protected, &ColorSculptorConfig { bands, skin_protect: protect, ..ColorSculptorConfig::default() });

        let diff_unprot = (unprotected.pixels[0][0] - skin[0]).abs()
            + (unprotected.pixels[0][1] - skin[1]).abs()
            + (unprotected.pixels[0][2] - skin[2]).abs();
        let diff_prot = (protected.pixels[0][0] - skin[0]).abs()
            + (protected.pixels[0][1] - skin[1]).abs()
            + (protected.pixels[0][2] - skin[2]).abs();
        assert!(diff_prot < diff_unprot * 0.25, "skin protection failed: prot={diff_prot}, unprot={diff_unprot}");

        // Sky should still receive the teal/orange grade nearly untouched by skin protection
        let sky_diff_between = (protected.pixels[1][0] - unprotected.pixels[1][0]).abs()
            + (protected.pixels[1][1] - unprotected.pixels[1][1]).abs()
            + (protected.pixels[1][2] - unprotected.pixels[1][2]).abs();
        assert!(sky_diff_between < 0.05, "sky should not be blocked by skin protect: {sky_diff_between}");
    }

    /// Verification: Full `.xmp` sidecar round-trip + fast thumbnail preset strip generation.
    #[test]
    fn verify_xmp_roundtrip_and_preset_strip() {
        let mut recipe = ProDevelopRecipe {
            id: "studio-golden-film".into(),
            name: "Golden Cinema & Mist".into(),
            category: "Cinema".into(),
            core: CoreToneParams {
                exposure: 0.45,
                contrast: 18.0,
                highlights: -25.0,
                shadows: 30.0,
                temp: 6200.0,
                tint: 4.0,
                clarity: 12.0,
                vibrance: 15.0,
                dehaze: 8.0,
                ..CoreToneParams::default()
            },
            film: Some(FilmLabConfig { stock: FilmStock::Portra400, strength: 0.75, ..FilmLabConfig::default() }),
            atmosphere: Some(AtmosphereConfig {
                sun_glow: SunGlowConfig { enabled: true, intensity: 0.6, ..SunGlowConfig::default() },
                golden_hour: GoldenHourConfig { enabled: true, strength: 0.5, ..GoldenHourConfig::default() },
                depth_mist: DepthMistConfig { enabled: true, density: 0.25, ..DepthMistConfig::default() },
                preview_stride: 1,
            }),
            ..ProDevelopRecipe::default()
        };
        let xmp = recipe.to_xmp_sidecar();
        assert!(xmp.contains("crs:Exposure2012=\"0.45\""));
        assert!(xmp.contains("cocut:ProRecipe="));
        let parsed = ProDevelopRecipe::from_xmp_sidecar(&xmp);
        assert!(parsed.is_ok());
        if let Ok(back) = parsed {
            assert_eq!(back.id, recipe.id);
            assert!((back.core.exposure - 0.45).abs() < 1e-4);
            assert_eq!(back.film.as_ref().map(|f| f.stock), Some(FilmStock::Portra400));
            assert!(back.atmosphere.as_ref().is_some_and(|a| a.sun_glow.enabled));
        }

        // Fast thumbnail strip preview
        let src = RgbFrame::from_fn(256, 144, |x, y| [x as f32 / 255.0, y as f32 / 143.0, 0.4]);
        let mut builtins = builtin_preset_recipes();
        recipe.gallery_frame = None;
        builtins.push(recipe);
        let strip = generate_preset_strip(&src, &builtins, 48);
        assert_eq!(strip.len(), builtins.len());
        for item in &strip {
            assert!(item.thumbnail.width <= 48 && item.thumbnail.height <= 48);
            assert!(!item.thumbnail.is_empty());
        }
        let mut atmo_frame = src.clone();
        if let Some(atmo) = builtins.last().and_then(|r| r.atmosphere.as_ref()) {
            apply_atmosphere(&mut atmo_frame, atmo);
        }
        assert!(atmo_frame.mean_rgb()[0] >= src.mean_rgb()[0]);
    }
}
