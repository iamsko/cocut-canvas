//! Procedural Studio Materials & Textures (zero downloads, pure Rust).
//!
//! Generates deterministic studio RGBA textures and overlays:
//! - **Brushed Metal** (anisotropic directional micro-grooves + brushed highlight)
//! - **Liquid Chrome** (domain-warped FBM metallic reflection bands)
//! - **Holographic Foil** (rainbow spectral iridescence interference sheen)
//! - **Crumpled Paper** (multi-scale Worley/ridge angular creases + warm paper grain)
//! - **Plastic Wrap Sheen** (high-gloss curved highlight ripples)
//! - **Bayer Ordered Stipple/Dither** (4×4 and 8×8 Bayer matrix quantization)
//! - **Floyd-Steinberg Error-Diffusion Stipple/Dither** (optional serpentine scanning)
//! - **Organic Film Grain** (clumped luminance-weighted monochrome or color silver-halide grain)

use photocraft_geom::Rect;
use photocraft_raster::{AllocationError, Surface};
use serde::{Deserialize, Serialize};

use crate::pro_photo::{RgbaBuffer, fbm_2d, hash2d_f32, hsv_to_rgb, lerp, luma, smoothstep, value_noise_2d};

/// Procedural material / texture generator mode.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ProceduralMaterialKind {
    BrushedMetal {
        #[serde(default = "default_metal_angle")]
        angle_deg: f32,
        #[serde(default = "default_streak_scale")]
        streak_scale: f32,
        #[serde(default = "default_roughness")]
        roughness: f32,
        #[serde(default = "default_metal_col")]
        base_color: [f32; 3],
    },
    LiquidChrome {
        #[serde(default = "default_chrome_scale")]
        wave_scale: f32,
        #[serde(default = "default_chrome_distort")]
        distortion: f32,
        #[serde(default = "default_chrome_tint")]
        tint: [f32; 3],
    },
    HolographicFoil {
        #[serde(default = "default_holo_freq")]
        frequency: f32,
        #[serde(default = "default_holo_irid")]
        iridescence: f32,
        #[serde(default = "default_holo_angle")]
        angle_deg: f32,
    },
    CrumpledPaper {
        #[serde(default = "default_paper_scale")]
        crease_scale: f32,
        #[serde(default = "default_paper_contrast")]
        contrast: f32,
        #[serde(default = "default_paper_col")]
        base_color: [f32; 3],
    },
    PlasticWrap {
        #[serde(default = "default_plastic_scale")]
        highlight_scale: f32,
        #[serde(default = "default_plastic_gloss")]
        gloss: f32,
    },
    BayerDither {
        /// Quantization levels per channel (`2..=16`, default `4`).
        #[serde(default = "default_dither_levels")]
        levels: u8,
        /// Matrix size (`4` or `8`, default `8`).
        #[serde(default = "default_bayer_size")]
        matrix_size: u8,
    },
    FloydSteinbergDither {
        /// Quantization levels per channel (`2..=16`, default `4`).
        #[serde(default = "default_dither_levels")]
        levels: u8,
        #[serde(default = "default_true")]
        serpentine: bool,
    },
    FilmGrain {
        #[serde(default = "default_grain_amount")]
        amount: f32,
        #[serde(default = "default_grain_size")]
        size_px: f32,
        #[serde(default = "default_true")]
        monochromatic: bool,
        #[serde(default)]
        warmth: f32,
    },
}

fn default_metal_angle() -> f32 { 0.0 }
fn default_streak_scale() -> f32 { 28.0 }
fn default_roughness() -> f32 { 0.35 }
fn default_metal_col() -> [f32; 3] { [0.74, 0.77, 0.81] }
fn default_chrome_scale() -> f32 { 4.2 }
fn default_chrome_distort() -> f32 { 1.4 }
fn default_chrome_tint() -> [f32; 3] { [0.88, 0.92, 0.98] }
fn default_holo_freq() -> f32 { 3.2 }
fn default_holo_irid() -> f32 { 0.88 }
fn default_holo_angle() -> f32 { 35.0 }
fn default_paper_scale() -> f32 { 6.5 }
fn default_paper_contrast() -> f32 { 0.55 }
fn default_paper_col() -> [f32; 3] { [0.95, 0.93, 0.89] }
fn default_plastic_scale() -> f32 { 5.5 }
fn default_plastic_gloss() -> f32 { 0.82 }
fn default_dither_levels() -> u8 { 4 }
fn default_bayer_size() -> u8 { 8 }
fn default_true() -> bool { true }
fn default_grain_amount() -> f32 { 0.18 }
fn default_grain_size() -> f32 { 1.5 }

impl Default for ProceduralMaterialKind {
    fn default() -> Self {
        Self::BrushedMetal {
            angle_deg: default_metal_angle(),
            streak_scale: default_streak_scale(),
            roughness: default_roughness(),
            base_color: default_metal_col(),
        }
    }
}

/// Complete parameters for [`generate_material`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProceduralMaterialParams {
    #[serde(default)]
    pub kind: ProceduralMaterialKind,
    #[serde(default = "default_seed")]
    pub seed: u32,
    #[serde(default = "default_one")]
    pub opacity: f32,
    /// When `true` and `source` is provided, blends/applies the texture onto `source`.
    #[serde(default)]
    pub blend_with_source: bool,
    /// Weak-laptop interactive preview stride (`1` = full res).
    #[serde(default = "default_stride")]
    pub preview_stride: u32,
}

fn default_seed() -> u32 { 1337 }
fn default_one() -> f32 { 1.0 }
fn default_stride() -> u32 { 1 }

impl Default for ProceduralMaterialParams {
    fn default() -> Self {
        Self {
            kind: ProceduralMaterialKind::default(),
            seed: default_seed(),
            opacity: 1.0,
            blend_with_source: false,
            preview_stride: 1,
        }
    }
}

const BAYER_4X4: [u8; 16] = [
    0, 8, 2, 10,
    12, 4, 14, 6,
    3, 11, 1, 9,
    15, 7, 13, 5,
];

const BAYER_8X8: [u8; 64] = [
    0, 32, 8, 40, 2, 34, 10, 42,
    48, 16, 56, 24, 50, 18, 58, 26,
    12, 44, 4, 36, 14, 46, 6, 38,
    60, 28, 52, 20, 62, 30, 54, 22,
    3, 35, 11, 43, 1, 33, 9, 41,
    51, 19, 59, 27, 49, 17, 57, 25,
    15, 47, 7, 39, 13, 45, 5, 37,
    63, 31, 55, 23, 61, 29, 53, 21,
];

/// Fast 2D Worley-like cellular ridge distance returning crisp angular paper crease height in `0..=1`.
fn cellular_crease(x: f32, y: f32, seed: u32) -> f32 {
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;
    let mut d1 = f32::MAX;
    let mut d2 = f32::MAX;
    for oy in -1..=1 {
        for ox in -1..=1 {
            let cx = ix.wrapping_add(ox);
            let cy = iy.wrapping_add(oy);
            let px = cx as f32 + hash2d_f32(cx, cy, seed);
            let py = cy as f32 + hash2d_f32(cx, cy, seed.wrapping_add(599));
            let d = (x - px).hypot(y - py);
            if d < d1 {
                d2 = d1;
                d1 = d;
            } else if d < d2 {
                d2 = d;
            }
        }
    }
    (d2 - d1).clamp(0.0, 1.0)
}

/// Generate a procedural studio material or apply a procedural texture/dither/grain onto `source`.
pub fn generate_material(width: usize, height: usize, params: &ProceduralMaterialParams, source: Option<&RgbaBuffer>) -> RgbaBuffer {
    if width == 0 || height == 0 {
        return RgbaBuffer::new(width, height);
    }
    let stride = params.preview_stride.clamp(1, 8);
    if stride > 1 && !matches!(params.kind, ProceduralMaterialKind::BayerDither { .. } | ProceduralMaterialKind::FloydSteinbergDither { .. }) {
        let sw = width.div_ceil(stride as usize).max(1);
        let sh = height.div_ceil(stride as usize).max(1);
        let small_src = source.map(|s| s.downsample_strided(stride));
        let mut sp = *params;
        sp.preview_stride = 1;
        let small_out = generate_material_full(sw, sh, &sp, small_src.as_ref());
        return small_out.resize_bilinear(width, height);
    }
    generate_material_full(width, height, params, source)
}

fn generate_material_full(width: usize, height: usize, params: &ProceduralMaterialParams, source: Option<&RgbaBuffer>) -> RgbaBuffer {
    let wf = width.max(1) as f32;
    let hf = height.max(1) as f32;
    let op = params.opacity.clamp(0.0, 1.0);
    let seed = params.seed;

    // Special full-buffer pass for Floyd-Steinberg error diffusion.
    if let ProceduralMaterialKind::FloydSteinbergDither { levels, serpentine } = params.kind {
        let base = match source {
            Some(s) if s.width == width && s.height == height => s.clone(),
            Some(s) => s.resize_bilinear(width, height),
            None => {
                // Smooth diagonal test gradient when no source image is supplied.
                let mut grad = RgbaBuffer::new(width, height);
                for y in 0..height {
                    for x in 0..width {
                        let t = (x as f32 / wf * 0.7 + y as f32 / hf * 0.3).clamp(0.0, 1.0);
                        grad.set(x, y, [t, t, t, 1.0]);
                    }
                }
                grad
            }
        };
        return floyd_steinberg_dither(&base, levels, serpentine, op);
    }

    let mut out = RgbaBuffer::new(width, height);
    for y in 0..height {
        let v = y as f32 / hf;
        let row = y * width;
        for x in 0..width {
            let u = x as f32 / wf;
            let src_px = source.map(|s| s.get(x, y));

            let generated = match params.kind {
                ProceduralMaterialKind::BrushedMetal { angle_deg, streak_scale, roughness, base_color } => {
                    let (sa, ca) = angle_deg.to_radians().sin_cos();
                    let rx = u * ca - v * sa;
                    let ry = u * sa + v * ca;
                    let sc = streak_scale.clamp(2.0, 200.0);
                    let rgh = roughness.clamp(0.05, 1.0);
                    let fine = value_noise_2d(rx * sc * 0.25, ry * sc * 6.5, seed);
                    let broad = value_noise_2d(rx * 2.5, ry * sc * 1.4, seed.wrapping_add(31));
                    let sheen = 0.72 + 0.32 * (rx * std::f32::consts::PI).sin().abs();
                    let streak = lerp(1.0, 0.75 + 0.5 * (fine * 0.65 + broad * 0.35), rgh);
                    let m = sheen * streak;
                    [(base_color[0] * m).clamp(0.0, 1.0), (base_color[1] * m).clamp(0.0, 1.0), (base_color[2] * m).clamp(0.0, 1.0), 1.0]
                }
                ProceduralMaterialKind::LiquidChrome { wave_scale, distortion, tint } => {
                    let sc = wave_scale.clamp(0.5, 32.0);
                    let dist = distortion.clamp(0.0, 4.0);
                    let wx = fbm_2d(u * sc, v * sc, seed, 3);
                    let wy = fbm_2d(u * sc + 5.2, v * sc + 1.3, seed.wrapping_add(73), 3);
                    let f = fbm_2d(u * sc + wx * dist, v * sc + wy * dist, seed.wrapping_add(191), 4);
                    // Metallic environment-reflection contour bands.
                    let band = (f * 8.0 * std::f32::consts::PI).sin() * 0.5 + 0.5;
                    let chrome = (0.12 + 0.88 * band.powf(0.75) * (0.65 + 0.35 * f)).clamp(0.0, 1.0);
                    [(chrome * tint[0]).clamp(0.0, 1.0), (chrome * tint[1]).clamp(0.0, 1.0), (chrome * tint[2]).clamp(0.0, 1.0), 1.0]
                }
                ProceduralMaterialKind::HolographicFoil { frequency, iridescence, angle_deg } => {
                    let freq = frequency.clamp(0.5, 24.0);
                    let irid = iridescence.clamp(0.0, 1.0);
                    let (sa, ca) = angle_deg.to_radians().sin_cos();
                    let proj = u * ca + v * sa;
                    let warp = fbm_2d(u * freq * 1.4, v * freq * 1.4, seed, 3);
                    let hue = (proj * 360.0 * freq * 0.6 + warp * 290.0).rem_euclid(360.0);
                    let spec = smoothstep(0.35, 0.95, (proj * freq * 4.0 + warp * 5.0).sin() * 0.5 + 0.5);
                    let rgb = hsv_to_rgb(hue, 0.72 * irid, 0.72 + 0.28 * spec);
                    [rgb[0], rgb[1], rgb[2], 1.0]
                }
                ProceduralMaterialKind::CrumpledPaper { crease_scale, contrast, base_color } => {
                    let sc = crease_scale.clamp(1.0, 32.0);
                    let c1 = cellular_crease(u * sc, v * sc, seed);
                    let c2 = cellular_crease(u * sc * 2.1 + 3.7, v * sc * 2.1 - 1.9, seed.wrapping_add(211));
                    let fiber = (hash2d_f32(x as i32, y as i32, seed.wrapping_add(881)) - 0.5) * 0.05;
                    let ridge = smoothstep(0.0, 0.35, c1 * 0.65 + c2 * 0.35);
                    let shade = lerp(1.0, 0.55 + 0.45 * ridge, contrast.clamp(0.0, 1.0)) + fiber;
                    [
                        (base_color[0] * shade).clamp(0.0, 1.0),
                        (base_color[1] * shade).clamp(0.0, 1.0),
                        (base_color[2] * shade).clamp(0.0, 1.0),
                        1.0,
                    ]
                }
                ProceduralMaterialKind::PlasticWrap { highlight_scale, gloss } => {
                    let sc = highlight_scale.clamp(1.0, 32.0);
                    let eps = 0.008;
                    let h0 = fbm_2d(u * sc, v * sc, seed, 4);
                    let hx = fbm_2d((u + eps) * sc, v * sc, seed, 4);
                    let hy = fbm_2d(u * sc, (v + eps) * sc, seed, 4);
                    let gx = (hx - h0) * 18.0;
                    let gy = (hy - h0) * 18.0;
                    let inv = 1.0 / (gx * gx + gy * gy + 1.0).sqrt();
                    let spec = ((-gx * 0.45 - gy * 0.55 + 0.70) * inv).max(0.0).powf(18.0) * gloss.clamp(0.0, 1.5);
                    let sheen = (0.08 + spec * 0.92).clamp(0.0, 1.0);
                    if let Some(sp) = src_px
                        && params.blend_with_source
                    {
                        [
                            (sp[0] + spec * 0.85 * op).clamp(0.0, 1.0),
                            (sp[1] + spec * 0.85 * op).clamp(0.0, 1.0),
                            (sp[2] + spec * 0.85 * op).clamp(0.0, 1.0),
                            sp[3],
                        ]
                    } else {
                        [sheen, sheen, (sheen * 1.04).clamp(0.0, 1.0), (0.25 + spec * 0.75).clamp(0.0, 1.0)]
                    }
                }
                ProceduralMaterialKind::BayerDither { levels, matrix_size } => {
                    let lv = levels.clamp(2, 16) as f32;
                    let threshold = if matrix_size <= 4 {
                        f32::from(BAYER_4X4[(y & 3) * 4 + (x & 3)]) / 16.0 - 0.5
                    } else {
                        f32::from(BAYER_8X8[(y & 7) * 8 + (x & 7)]) / 64.0 - 0.5
                    };
                    let base = src_px.unwrap_or_else(|| {
                        let t = (u * 0.7 + v * 0.3).clamp(0.0, 1.0);
                        [t, t, t, 1.0]
                    });
                    let step = 1.0 / (lv - 1.0);
                    let q = |c: f32| ((c + threshold * step).clamp(0.0, 1.0) * (lv - 1.0)).round() * step;
                    [q(base[0]), q(base[1]), q(base[2]), base[3]]
                }
                ProceduralMaterialKind::FilmGrain { amount, size_px, monochromatic, warmth } => {
                    let amt = amount.clamp(0.0, 1.0);
                    let sz = size_px.clamp(0.75, 6.0);
                    let gx = (x as f32 / sz).floor() as i32;
                    let gy = (y as f32 / sz).floor() as i32;
                    let n1 = (hash2d_f32(gx, gy, seed) + hash2d_f32(gx, gy, seed.wrapping_add(17))) - 1.0;
                    let (nr, ng, nb) = if monochromatic {
                        (n1, n1, n1)
                    } else {
                        let n2 = (hash2d_f32(gx, gy, seed.wrapping_add(97)) + hash2d_f32(gx, gy, seed.wrapping_add(131))) - 1.0;
                        let n3 = (hash2d_f32(gx, gy, seed.wrapping_add(233)) + hash2d_f32(gx, gy, seed.wrapping_add(311))) - 1.0;
                        (n1, n2, n3)
                    };
                    let w_shift = warmth.clamp(-0.5, 0.5) * 0.08;
                    if let Some(sp) = src_px {
                        // Organic midtone-peaked silver-halide grain response.
                        let lum = luma([sp[0], sp[1], sp[2]]);
                        let mid = 1.0 - (2.0 * lum - 1.0).powi(2) * 0.55;
                        let s = amt * mid;
                        [
                            (sp[0] + nr * s + w_shift).clamp(0.0, 1.0),
                            (sp[1] + ng * s).clamp(0.0, 1.0),
                            (sp[2] + nb * s - w_shift).clamp(0.0, 1.0),
                            sp[3],
                        ]
                    } else {
                        [
                            (0.5 + nr * amt + w_shift).clamp(0.0, 1.0),
                            (0.5 + ng * amt).clamp(0.0, 1.0),
                            (0.5 + nb * amt - w_shift).clamp(0.0, 1.0),
                            1.0,
                        ]
                    }
                }
                ProceduralMaterialKind::FloydSteinbergDither { .. } => [0.0; 4],
            };

            let final_px = if params.blend_with_source
                && !matches!(
                    params.kind,
                    ProceduralMaterialKind::PlasticWrap { .. }
                        | ProceduralMaterialKind::BayerDither { .. }
                        | ProceduralMaterialKind::FilmGrain { .. }
                )
                && let Some(sp) = src_px
            {
                // Soft-light / overlay blend onto source pixels at `op`.
                [
                    lerp(sp[0], overlay_channel(sp[0], generated[0]), op).clamp(0.0, 1.0),
                    lerp(sp[1], overlay_channel(sp[1], generated[1]), op).clamp(0.0, 1.0),
                    lerp(sp[2], overlay_channel(sp[2], generated[2]), op).clamp(0.0, 1.0),
                    sp[3],
                ]
            } else if let Some(sp) = src_px
                && matches!(params.kind, ProceduralMaterialKind::BayerDither { .. } | ProceduralMaterialKind::FilmGrain { .. })
            {
                [lerp(sp[0], generated[0], op), lerp(sp[1], generated[1], op), lerp(sp[2], generated[2], op), sp[3]]
            } else {
                [generated[0], generated[1], generated[2], (generated[3] * op).clamp(0.0, 1.0)]
            };
            out.pixels[row + x] = final_px;
        }
    }
    out
}

#[inline]
fn overlay_channel(base: f32, blend: f32) -> f32 {
    if base < 0.5 { 2.0 * base * blend } else { 1.0 - 2.0 * (1.0 - base) * (1.0 - blend) }
}

fn floyd_steinberg_dither(src: &RgbaBuffer, levels: u8, serpentine: bool, opacity: f32) -> RgbaBuffer {
    let w = src.width;
    let h = src.height;
    let lv = (levels.clamp(2, 16) - 1) as f32;
    let inv_lv = 1.0 / lv;
    let mut work: Vec<[f32; 3]> = src.pixels.iter().map(|p| [p[0], p[1], p[2]]).collect();
    let mut out = src.clone();

    for y in 0..h {
        let rev = serpentine && (y & 1 == 1);
        for step in 0..w {
            let x = if rev { w - 1 - step } else { step };
            let idx = y * w + x;
            let old = work[idx];
            let new_c = [
                (old[0].clamp(0.0, 1.0) * lv).round() * inv_lv,
                (old[1].clamp(0.0, 1.0) * lv).round() * inv_lv,
                (old[2].clamp(0.0, 1.0) * lv).round() * inv_lv,
            ];
            let orig = src.pixels[idx];
            out.pixels[idx] = [
                lerp(orig[0], new_c[0], opacity).clamp(0.0, 1.0),
                lerp(orig[1], new_c[1], opacity).clamp(0.0, 1.0),
                lerp(orig[2], new_c[2], opacity).clamp(0.0, 1.0),
                orig[3],
            ];
            let err = [old[0] - new_c[0], old[1] - new_c[1], old[2] - new_c[2]];
            let dir: isize = if rev { -1 } else { 1 };
            let mut push = |nx: isize, ny: usize, weight: f32| {
                if nx >= 0 && (nx as usize) < w && ny < h {
                    let ni = ny * w + nx as usize;
                    work[ni][0] += err[0] * weight;
                    work[ni][1] += err[1] * weight;
                    work[ni][2] += err[2] * weight;
                }
            };
            push(x as isize + dir, y, 7.0 / 16.0);
            if y + 1 < h {
                push(x as isize - dir, y + 1, 3.0 / 16.0);
                push(x as isize, y + 1, 5.0 / 16.0);
                push(x as isize + dir, y + 1, 1.0 / 16.0);
            }
        }
    }
    out
}

/// Surface wrapper for [`generate_material`].
pub fn generate_material_surface(
    source: Option<&Surface>,
    fmt: photocraft_color::PixelFormat,
    rect: Rect,
    params: &ProceduralMaterialParams,
) -> Result<Surface, AllocationError> {
    let w = rect.width() as usize;
    let h = rect.height() as usize;
    let sbuf = source.map(|s| RgbaBuffer::from_surface(s, rect));
    let out = generate_material(w, h, params, sbuf.as_ref());
    out.to_surface(fmt, rect)
}

#[cfg(test)]
mod tests {
    use super::{ProceduralMaterialKind, ProceduralMaterialParams, generate_material};
    use crate::pro_photo::RgbaBuffer;

    #[test]
    fn all_eight_procedural_materials_render_clean_finite_pixels() {
        let src = RgbaBuffer::filled(64, 64, [0.45, 0.52, 0.60, 1.0]);
        let kinds = [
            ProceduralMaterialKind::BrushedMetal { angle_deg: 15.0, streak_scale: 24.0, roughness: 0.4, base_color: [0.75, 0.78, 0.82] },
            ProceduralMaterialKind::LiquidChrome { wave_scale: 4.0, distortion: 1.5, tint: [0.9, 0.94, 1.0] },
            ProceduralMaterialKind::HolographicFoil { frequency: 3.0, iridescence: 0.9, angle_deg: 30.0 },
            ProceduralMaterialKind::CrumpledPaper { crease_scale: 6.0, contrast: 0.6, base_color: [0.95, 0.92, 0.88] },
            ProceduralMaterialKind::PlasticWrap { highlight_scale: 5.0, gloss: 0.85 },
            ProceduralMaterialKind::BayerDither { levels: 3, matrix_size: 8 },
            ProceduralMaterialKind::FloydSteinbergDither { levels: 3, serpentine: true },
            ProceduralMaterialKind::FilmGrain { amount: 0.2, size_px: 1.5, monochromatic: false, warmth: 0.1 },
        ];
        for kind in kinds {
            let out = generate_material(
                64,
                64,
                &ProceduralMaterialParams { kind, seed: 42, opacity: 1.0, blend_with_source: true, preview_stride: 1 },
                Some(&src),
            );
            assert_eq!((out.width, out.height), (64, 64));
            assert!(out.pixels.iter().all(|p| p.iter().all(|v| v.is_finite() && *v >= 0.0 && *v <= 1.0)));
        }
    }
}
