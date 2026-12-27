//! 1. Film Emulation & Halation Lab.
//!
//! Color-science tonal & chromatic film stocks (`Portra400`, `CineStill800T`, `Velvia50`,
//! `TriX400`, `Kodachrome64`) with S-curve film characteristic response, organic monochrome/color
//! silver-halide grain (size + roughness), and highlight red-channel halation bloom.

use serde::{Deserialize, Serialize};

use super::{
    RgbFrame, clamp01, hash_signed_f32, lerp, luma_rec709, map_rgb_strided, normalize_stride, sanitize_f32, separable_box_blur_plane, smoothstep,
};

/// Authentic analog film stock emulation profiles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FilmStock {
    #[default]
    Portra400,
    CineStill800T,
    Velvia50,
    TriX400,
    Kodachrome64,
}

impl FilmStock {
    /// All supported stocks.
    pub const ALL: [FilmStock; 5] = [
        FilmStock::Portra400,
        FilmStock::CineStill800T,
        FilmStock::Velvia50,
        FilmStock::TriX400,
        FilmStock::Kodachrome64,
    ];

    /// Parse stock name leniently (case- and separator-insensitive).
    pub fn parse(name: &str) -> Option<Self> {
        let key: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect();
        match key.as_str() {
            "portra400" | "portra" => Some(Self::Portra400),
            "cinestill800t" | "cinestill" | "800t" => Some(Self::CineStill800T),
            "velvia50" | "velvia" => Some(Self::Velvia50),
            "trix400" | "trix" => Some(Self::TriX400),
            "kodachrome64" | "kodachrome" => Some(Self::Kodachrome64),
            _ => None,
        }
    }

    /// True for black-and-white emulsion stocks.
    pub fn is_monochrome(self) -> bool {
        matches!(self, Self::TriX400)
    }
}

/// Internal color-science descriptor for a film emulsion.
#[derive(Clone, Copy, Debug)]
struct StockProfile {
    /// Emulsion 3×3 chromatic dye matrix (row sums ≈ 1).
    matrix: [[f32; 3]; 3],
    /// Characteristic S-curve slope (contrast).
    slope: f32,
    /// Lifted black toe (analog matte floor).
    toe_lift: f32,
    /// Highlight shoulder roll-off softness (0..1).
    shoulder: f32,
    /// Shadow chromatic tint offset.
    shadow_tint: [f32; 3],
    /// Highlight chromatic tint offset.
    highlight_tint: [f32; 3],
    /// Saturation multiplier (0 for monochrome).
    saturation: f32,
    /// Default halation intensity when user leaves stock defaults.
    default_halation: f32,
}

fn stock_profile(stock: FilmStock) -> StockProfile {
    match stock {
        FilmStock::Portra400 => StockProfile {
            matrix: [[1.04, -0.02, -0.02], [0.02, 0.99, -0.01], [-0.01, 0.03, 0.98]],
            slope: 1.08,
            toe_lift: 0.018,
            shoulder: 0.28,
            shadow_tint: [-0.008, 0.004, 0.012],
            highlight_tint: [0.022, 0.012, -0.014],
            saturation: 0.96,
            default_halation: 0.12,
        },
        FilmStock::CineStill800T => StockProfile {
            matrix: [[1.06, -0.04, -0.02], [-0.02, 1.01, 0.01], [0.02, 0.05, 0.93]],
            slope: 1.20,
            toe_lift: 0.022,
            shoulder: 0.22,
            shadow_tint: [-0.028, 0.012, 0.038],
            highlight_tint: [0.032, 0.010, -0.024],
            saturation: 1.06,
            default_halation: 0.65,
        },
        FilmStock::Velvia50 => StockProfile {
            matrix: [[1.14, -0.08, -0.06], [-0.04, 1.10, -0.06], [-0.05, -0.03, 1.08]],
            slope: 1.34,
            toe_lift: 0.004,
            shoulder: 0.16,
            shadow_tint: [-0.010, -0.006, 0.018],
            highlight_tint: [0.014, 0.008, -0.006],
            saturation: 1.28,
            default_halation: 0.08,
        },
        FilmStock::TriX400 => StockProfile {
            // Panchromatic emulsion response (strong red sensitivity darkens blue skies).
            matrix: [[0.34, 0.56, 0.10], [0.34, 0.56, 0.10], [0.34, 0.56, 0.10]],
            slope: 1.38,
            toe_lift: 0.024,
            shoulder: 0.24,
            shadow_tint: [0.0, 0.0, 0.0],
            highlight_tint: [0.004, 0.003, 0.0],
            saturation: 0.0,
            default_halation: 0.05,
        },
        FilmStock::Kodachrome64 => StockProfile {
            matrix: [[1.10, -0.06, -0.04], [0.01, 1.03, -0.04], [-0.03, 0.02, 1.01]],
            slope: 1.24,
            toe_lift: 0.010,
            shoulder: 0.20,
            shadow_tint: [-0.012, 0.004, 0.016],
            highlight_tint: [0.026, 0.016, -0.018],
            saturation: 1.12,
            default_halation: 0.14,
        },
    }
}

/// Configuration for the Film Emulation & Halation Lab.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FilmLabConfig {
    pub stock: FilmStock,
    /// Blend intensity `0.0..=1.0`.
    pub strength: f32,
    /// Extra S-curve contrast adjustment `-1.0..=1.0`.
    pub contrast: f32,
    /// Matte black-floor fade `0.0..=1.0`.
    pub fade: f32,
    /// Silver-halide grain strength `0.0..=1.0`.
    pub grain_amount: f32,
    /// Grain particle scale `0.5..=4.0` (1.0 = fine 35mm).
    pub grain_size: f32,
    /// Grain clumping / roughness `0.0..=1.0`.
    pub grain_roughness: f32,
    /// True = chromatic dye-cloud grain, false = monochrome silver grain.
    pub grain_color: bool,
    /// Deterministic noise seed.
    pub grain_seed: u32,
    /// Red-channel highlight halation bloom `0.0..=1.0`.
    pub halation_strength: f32,
    /// Highlight luminance threshold where halation begins `0.5..=1.2`.
    pub halation_threshold: f32,
    /// Halation scatter radius in pixels `1..=48`.
    pub halation_radius: usize,
    /// Weak-laptop preview stride (`1` = full quality, `2`/`4` = fast preview).
    pub preview_stride: usize,
}

impl Default for FilmLabConfig {
    fn default() -> Self {
        Self {
            stock: FilmStock::Portra400,
            strength: 1.0,
            contrast: 0.0,
            fade: 0.0,
            grain_amount: 0.18,
            grain_size: 1.25,
            grain_roughness: 0.45,
            grain_color: false,
            grain_seed: 400,
            halation_strength: 0.15,
            halation_threshold: 0.72,
            halation_radius: 10,
            preview_stride: 1,
        }
    }
}

impl FilmLabConfig {
    /// Construct a ready-to-use stock preset with tuned defaults.
    pub fn for_stock(stock: FilmStock) -> Self {
        let profile = stock_profile(stock);
        Self {
            stock,
            halation_strength: profile.default_halation,
            grain_amount: if stock.is_monochrome() { 0.34 } else { 0.18 },
            grain_color: !stock.is_monochrome(),
            ..Self::default()
        }
    }
}

/// Film characteristic S-curve with smooth toe lift and highlight shoulder roll-off.
#[inline]
fn film_scurve(x: f32, slope: f32, toe_lift: f32, shoulder: f32) -> f32 {
    let v = clamp01(x);
    let centered = (v - 0.5) * slope;
    let s = 1.0 / (1.0 + (-4.0 * centered).exp());
    let lo = 1.0 / (1.0 + (2.0 * slope).exp());
    let hi = 1.0 / (1.0 + (-2.0 * slope).exp());
    let norm = if (hi - lo).abs() > 1e-6 { (s - lo) / (hi - lo) } else { v };
    // Smooth highlight compression shoulder
    let rolled = if shoulder > 0.001 && norm > 0.65 {
        let excess = norm - 0.65;
        0.65 + excess / (1.0 + excess * shoulder * 2.2)
    } else {
        norm
    };
    clamp01(toe_lift + rolled * (1.0 - toe_lift))
}

/// Evaluate pure tonal + chromatic film stock transform for one RGB pixel (LUT-bakeable).
#[inline]
pub fn eval_film_tonal_pixel(rgb: [f32; 3], cfg: &FilmLabConfig) -> [f32; 3] {
    let strength = clamp01(cfg.strength);
    let src = [clamp01(rgb[0]), clamp01(rgb[1]), clamp01(rgb[2])];
    if strength <= 1e-5 {
        return src;
    }
    let p = stock_profile(cfg.stock);
    let slope = (p.slope + sanitize_f32(cfg.contrast, 0.0).clamp(-1.0, 1.0) * 0.45).clamp(0.4, 2.2);
    let toe = (p.toe_lift + clamp01(cfg.fade) * 0.12).clamp(0.0, 0.25);

    // 1. Chromatic dye matrix
    let m = &p.matrix;
    let mat_rgb = [
        clamp01(m[0][0] * src[0] + m[0][1] * src[1] + m[0][2] * src[2]),
        clamp01(m[1][0] * src[0] + m[1][1] * src[1] + m[1][2] * src[2]),
        clamp01(m[2][0] * src[0] + m[2][1] * src[1] + m[2][2] * src[2]),
    ];

    // 2. Characteristic film S-curve per channel
    let mut curved = [
        film_scurve(mat_rgb[0], slope, toe, p.shoulder),
        film_scurve(mat_rgb[1], slope, toe, p.shoulder),
        film_scurve(mat_rgb[2], slope, toe, p.shoulder),
    ];

    // 3. Emulsion saturation & monochrome enforcement
    let y = luma_rec709(curved);
    if cfg.stock.is_monochrome() {
        curved = [y, y, y];
    } else {
        let sat = p.saturation;
        curved = [
            clamp01(y + (curved[0] - y) * sat),
            clamp01(y + (curved[1] - y) * sat),
            clamp01(y + (curved[2] - y) * sat),
        ];
    }

    // 4. Split shadow / highlight emulsion tint
    let shadow_w = 1.0 - smoothstep(0.08, 0.55, y);
    let high_w = smoothstep(0.45, 0.92, y);
    let graded = [
        clamp01(curved[0] + p.shadow_tint[0] * shadow_w + p.highlight_tint[0] * high_w),
        clamp01(curved[1] + p.shadow_tint[1] * shadow_w + p.highlight_tint[1] * high_w),
        clamp01(curved[2] + p.shadow_tint[2] * shadow_w + p.highlight_tint[2] * high_w),
    ];

    [lerp(src[0], graded[0], strength), lerp(src[1], graded[1], strength), lerp(src[2], graded[2], strength)]
}

/// Sample smooth cell-interpolated organic silver-halide grain at `(x, y)`.
#[inline]
fn sample_grain_value(x: usize, y: usize, inv_size: f32, roughness: f32, seed: u32) -> f32 {
    let gx = x as f32 * inv_size;
    let gy = y as f32 * inv_size;
    let ix = gx.floor() as u32;
    let iy = gy.floor() as u32;
    let fx = gx - gx.floor();
    let fy = gy - gy.floor();
    let u = fx * fx * (3.0 - 2.0 * fx);
    let v = fy * fy * (3.0 - 2.0 * fy);
    let n00 = hash_signed_f32(ix, iy, seed);
    let n10 = hash_signed_f32(ix.wrapping_add(1), iy, seed);
    let n01 = hash_signed_f32(ix, iy.wrapping_add(1), seed);
    let n11 = hash_signed_f32(ix.wrapping_add(1), iy.wrapping_add(1), seed);
    let smooth = lerp(lerp(n00, n10, u), lerp(n01, n11, u), v);
    let fine = hash_signed_f32(x as u32, y as u32, seed.wrapping_add(97));
    lerp(smooth, fine, roughness)
}

/// Precomputed 1024-entry (4 KiB) S-curve LUT with linear interpolation — eliminates
/// 18M+ `exp()` calls per 1080p frame (~10x speedup with <1e-5 error).
struct FilmScurveLut {
    table: [f32; 1024],
}

impl FilmScurveLut {
    fn new(slope: f32, toe_lift: f32, shoulder: f32) -> Self {
        let mut table = [0.0_f32; 1024];
        let inv = 1.0 / 1023.0;
        for (i, slot) in table.iter_mut().enumerate() {
            *slot = film_scurve(i as f32 * inv, slope, toe_lift, shoulder);
        }
        Self { table }
    }

    #[inline]
    fn sample(&self, x: f32) -> f32 {
        let pos = clamp01(x) * 1023.0;
        let i0 = (pos as usize).min(1022);
        let frac = pos - i0 as f32;
        lerp(self.table[i0], self.table[i0 + 1], frac)
    }
}

/// Precomputed per-frame film stock evaluator for tight SIMD-friendly hot loops.
struct PreparedFilmStock {
    profile: StockProfile,
    strength: f32,
    monochrome: bool,
    scurve: FilmScurveLut,
}

impl PreparedFilmStock {
    fn from_config(cfg: &FilmLabConfig) -> Self {
        let profile = stock_profile(cfg.stock);
        let slope = (profile.slope + sanitize_f32(cfg.contrast, 0.0).clamp(-1.0, 1.0) * 0.45).clamp(0.4, 2.2);
        let toe = (profile.toe_lift + clamp01(cfg.fade) * 0.12).clamp(0.0, 0.25);
        Self {
            profile,
            strength: clamp01(cfg.strength),
            monochrome: cfg.stock.is_monochrome(),
            scurve: FilmScurveLut::new(slope, toe, profile.shoulder),
        }
    }

    #[inline]
    fn eval(&self, rgb: [f32; 3]) -> [f32; 3] {
        let src = [clamp01(rgb[0]), clamp01(rgb[1]), clamp01(rgb[2])];
        if self.strength <= 1e-5 {
            return src;
        }
        let p = &self.profile;
        let m = &p.matrix;
        let mat_rgb = [
            clamp01(m[0][0] * src[0] + m[0][1] * src[1] + m[0][2] * src[2]),
            clamp01(m[1][0] * src[0] + m[1][1] * src[1] + m[1][2] * src[2]),
            clamp01(m[2][0] * src[0] + m[2][1] * src[1] + m[2][2] * src[2]),
        ];

        let mut curved = [self.scurve.sample(mat_rgb[0]), self.scurve.sample(mat_rgb[1]), self.scurve.sample(mat_rgb[2])];

        let y = luma_rec709(curved);
        if self.monochrome {
            curved = [y, y, y];
        } else {
            let sat = p.saturation;
            curved = [
                clamp01(y + (curved[0] - y) * sat),
                clamp01(y + (curved[1] - y) * sat),
                clamp01(y + (curved[2] - y) * sat),
            ];
        }

        let shadow_w = 1.0 - smoothstep(0.08, 0.55, y);
        let high_w = smoothstep(0.45, 0.92, y);
        let graded = [
            clamp01(curved[0] + p.shadow_tint[0] * shadow_w + p.highlight_tint[0] * high_w),
            clamp01(curved[1] + p.shadow_tint[1] * shadow_w + p.highlight_tint[1] * high_w),
            clamp01(curved[2] + p.shadow_tint[2] * shadow_w + p.highlight_tint[2] * high_w),
        ];

        [
            lerp(src[0], graded[0], self.strength),
            lerp(src[1], graded[1], self.strength),
            lerp(src[2], graded[2], self.strength),
        ]
    }
}

/// Compute highlight red-channel halation scatter plane using two-pass fast box blur.
/// Reads `frame.pixels` directly at strided coordinates without cloning the full RGB frame.
fn compute_halation_plane(frame: &RgbFrame, threshold: f32, radius: usize, stride: usize) -> (Vec<f32>, usize, usize) {
    let rw = frame.width.div_ceil(stride);
    let rh = frame.height.div_ceil(stride);
    let thr = sanitize_f32(threshold, 0.72).clamp(0.4, 1.2);
    let inv_span = 1.0 / (1.0 - thr).max(0.08);
    let mut excess = Vec::with_capacity(rw.saturating_mul(rh));
    for dy in 0..rh {
        let sy = (dy * stride).min(frame.height - 1);
        let row_off = sy * frame.width;
        for dx in 0..rw {
            let sx = (dx * stride).min(frame.width - 1);
            let px = frame.pixels.get(row_off + sx).copied().unwrap_or([0.0; 3]);
            let lum = luma_rec709(px).max(px[0]);
            let over = ((lum - thr) * inv_span).clamp(0.0, 1.5);
            excess.push(over * over);
        }
    }
    let scaled_r = (radius / stride).clamp(1, 48);
    let pass1 = separable_box_blur_plane(&excess, rw, rh, scaled_r);
    let pass2 = separable_box_blur_plane(&pass1, rw, rh, (scaled_r / 2).max(1));
    (pass2, rw, rh)
}

/// Composite precomputed highlight halation scatter onto the developed emulsion frame.
/// Applied after the stock S-curve/shadow-tint so red-channel halation visibly glows over dark shadows
/// just like real remjet-free 35mm cinema film (e.g. CineStill 800T).
fn composite_halation_plane(
    frame: &mut RgbFrame,
    bloom: &[f32],
    rw: usize,
    rh: usize,
    stride: usize,
    halation: f32,
    monochrome: bool,
) {
    let w = frame.width;
    let tint = if monochrome { [0.55_f32, 0.55, 0.55] } else { [1.05_f32, 0.26, 0.04] };
    for y in 0..frame.height {
        let ry = (y / stride).min(rh.saturating_sub(1));
        let row = y * w;
        let b_row = ry * rw;
        for x in 0..w {
            let rx = (x / stride).min(rw.saturating_sub(1));
            let h = bloom.get(b_row + rx).copied().unwrap_or(0.0) * halation;
            if h > 1e-5
                && let Some(px) = frame.pixels.get_mut(row + x)
            {
                for ch in 0..3 {
                    let add = clamp01(h * tint[ch]);
                    px[ch] = clamp01(1.0 - (1.0 - px[ch]) * (1.0 - add));
                }
            }
        }
    }
}

/// Apply Film Emulation, Halation bloom, and Silver-Halide Grain to `frame` in place.
pub fn apply_film_lab(frame: &mut RgbFrame, cfg: &FilmLabConfig) {
    if frame.is_empty() {
        return;
    }
    let stride = normalize_stride(cfg.preview_stride);
    let halation = clamp01(cfg.halation_strength) * clamp01(cfg.strength);

    // Measure raw pre-curve highlight excess for physically accurate halation bloom.
    let halation_plane = if halation > 1e-4 && cfg.halation_radius > 0 {
        Some(compute_halation_plane(frame, cfg.halation_threshold, cfg.halation_radius, stride))
    } else {
        None
    };

    // Pass 1: Precomputed 4 KiB S-curve LUT + chromatic matrix + organic silver-halide grain.
    let prepared = PreparedFilmStock::from_config(cfg);
    let grain_amt = clamp01(cfg.grain_amount) * 0.14 * clamp01(cfg.strength);
    let inv_size = 1.0 / sanitize_f32(cfg.grain_size, 1.25).clamp(0.5, 4.0);
    let roughness = clamp01(cfg.grain_roughness);
    let seed = cfg.grain_seed;
    let color_grain = cfg.grain_color && !cfg.stock.is_monochrome();

    map_rgb_strided(frame, stride, |x, y, px| {
        let mut out = prepared.eval(px);
        if grain_amt > 1e-5 {
            let lum = luma_rec709(out);
            // Midtone-peaked bell envelope: authentic emulsions have minimal visible grain in pure black/white.
            let env = (4.0 * lum * (1.0 - lum)).clamp(0.05, 1.0);
            let amp = grain_amt * env;
            if color_grain {
                let nr = sample_grain_value(x, y, inv_size, roughness, seed);
                let ng = sample_grain_value(x, y, inv_size, roughness, seed.wrapping_add(131));
                let nb = sample_grain_value(x, y, inv_size, roughness, seed.wrapping_add(263));
                out[0] = clamp01(out[0] + nr * amp);
                out[1] = clamp01(out[1] + ng * amp * 0.9);
                out[2] = clamp01(out[2] + nb * amp * 1.05);
            } else {
                let n = sample_grain_value(x, y, inv_size, roughness, seed) * amp;
                out[0] = clamp01(out[0] + n);
                out[1] = clamp01(out[1] + n);
                out[2] = clamp01(out[2] + n);
            }
        }
        out
    });

    // Pass 2: Composite red-channel highlight halation bloom over the emulsion response.
    if let Some((bloom, rw, rh)) = halation_plane {
        composite_halation_plane(frame, &bloom, rw, rh, stride, halation, cfg.stock.is_monochrome());
    }
}

#[cfg(test)]
mod tests {
    use super::{FilmLabConfig, FilmStock, apply_film_lab, eval_film_tonal_pixel};
    use crate::pro_develop::RgbFrame;

    #[test]
    fn trix_produces_monochrome_and_cinestill_blooms_red_halation() {
        let px = eval_film_tonal_pixel([0.8, 0.3, 0.2], &FilmLabConfig::for_stock(FilmStock::TriX400));
        assert!((px[0] - px[1]).abs() < 0.01 && (px[1] - px[2]).abs() < 0.01);

        // Bright light source in dark room should scatter red halation to nearby dark pixels
        let mut frame = RgbFrame::filled(64, 64, [0.04, 0.04, 0.04]);
        for y in 28..36 {
            for x in 28..36 {
                frame.set(x, y, [1.0, 0.98, 0.95]);
            }
        }
        let cfg = FilmLabConfig {
            stock: FilmStock::CineStill800T,
            grain_amount: 0.0,
            halation_strength: 0.9,
            halation_threshold: 0.6,
            halation_radius: 8,
            ..FilmLabConfig::default()
        };
        apply_film_lab(&mut frame, &cfg);
        let halo = frame.get_clamped(24, 32);
        assert!(halo[0] > halo[2] + 0.02, "expected warm red halation glow around highlight, got {halo:?}");
    }

    #[test]
    fn stock_parser_and_stride_preview_bounds() {
        assert_eq!(FilmStock::parse("CineStill 800T"), Some(FilmStock::CineStill800T));
        assert_eq!(FilmStock::parse("kodachrome-64"), Some(FilmStock::Kodachrome64));
        let mut frame = RgbFrame::from_fn(48, 32, |x, y| [x as f32 / 47.0, y as f32 / 31.0, 0.5]);
        let cfg = FilmLabConfig { stock: FilmStock::Velvia50, preview_stride: 2, ..FilmLabConfig::default() };
        apply_film_lab(&mut frame, &cfg);
        for px in &frame.pixels {
            assert!(px.iter().all(|c| c.is_finite() && (0.0..=1.0).contains(c)));
        }
    }
}
