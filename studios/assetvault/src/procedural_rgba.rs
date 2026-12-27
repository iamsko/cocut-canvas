//! Deterministic procedural RGBA overlay and software-shaded 3D primitive generators.

use serde::{Deserialize, Serialize};

use crate::catalog::VaultError;

/// Shared parameters for procedural RGBA generation.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct OverlayParams {
    pub width: u32,
    pub height: u32,
    pub seed: u64,
    pub intensity: f32,
    pub progress: f32,
}

impl Default for OverlayParams {
    fn default() -> Self {
        Self { width: 320, height: 180, seed: 42, intensity: 0.85, progress: 0.45 }
    }
}

/// Built-in ray-marched / software-shaded 3D primitive presets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Primitive3DKind {
    BeveledCube,
    Torus,
    Pedestal,
    StudioBackdrop,
}

/// Dispatch any RGBA-capable vault asset ID to its procedural renderer.
pub fn render_asset_rgba(asset_id: &str, p: &OverlayParams) -> Result<Vec<u8>, VaultError> {
    let clamped = OverlayParams {
        width: p.width.clamp(32, 1920),
        height: p.height.clamp(32, 1080),
        seed: p.seed,
        intensity: p.intensity.clamp(0.05, 1.5),
        progress: p.progress.clamp(0.0, 1.0),
    };
    match asset_id {
        "burn.16mm_amber" => Ok(render_film_burn_rgba(&clamped, [1.0, 0.56, 0.14])),
        "burn.35mm_crimson" => Ok(render_film_burn_rgba(&clamped, [1.0, 0.24, 0.18])),
        "burn.golden_sweep" => Ok(render_film_burn_rgba(&clamped, [1.0, 0.78, 0.36])),
        "grain.kodak_halation" => Ok(render_halation_grain_rgba(&clamped, true)),
        "grain.fine_monochrome" => Ok(render_halation_grain_rgba(&clamped, false)),
        "paper.torn_archival" => Ok(render_torn_paper_rgba(&clamped, false)),
        "paper.masking_tape" => Ok(render_torn_paper_rgba(&clamped, true)),
        "lower.obsidian_cobalt" => Ok(render_lower_third_rgba(&clamped, [0x3B, 0x82, 0xF6])),
        "lower.editorial_ochre" => Ok(render_lower_third_rgba(&clamped, [0xD4, 0x9B, 0x4B])),
        "prim3d.beveled_cube" => Ok(render_primitive_3d_rgba(&clamped, Primitive3DKind::BeveledCube)),
        "prim3d.torus_ring" => Ok(render_primitive_3d_rgba(&clamped, Primitive3DKind::Torus)),
        "prim3d.pedestal" => Ok(render_primitive_3d_rgba(&clamped, Primitive3DKind::Pedestal)),
        "prim3d.studio_backdrop" => Ok(render_primitive_3d_rgba(&clamped, Primitive3DKind::StudioBackdrop)),
        other => Err(VaultError::UnsupportedOutput(other.into(), "rgba".into())),
    }
}

/// Generate a 16mm/35mm organic film burn overlay with alpha.
pub fn render_film_burn_rgba(p: &OverlayParams, tint: [f32; 3]) -> Vec<u8> {
    let mut out = vec![0u8; (p.width as usize) * (p.height as usize) * 4];
    let cx = p.width as f32 * (0.15 + 0.7 * p.progress);
    let cy = p.height as f32 * 0.42;
    let diag = ((p.width * p.width + p.height * p.height) as f32).sqrt().max(1.0);
    for y in 0..p.height {
        for x in 0..p.width {
            let nx = x as f32 / p.width as f32;
            let dx = x as f32 - cx;
            let dy = (y as f32 - cy) * 1.15;
            let d = (dx * dx + dy * dy).sqrt() / (diag * 0.55);
            let n = hash_noise_2d(x / 3, y / 3, p.seed);
            let core = (1.0 - d + (n - 0.5) * 0.28).max(0.0).powf(2.2);
            let edge = ((0.18 - nx).max(0.0) / 0.18).powf(1.8) * 0.65;
            let e = ((core + edge) * p.intensity).clamp(0.0, 1.0);
            let idx = ((y as usize) * (p.width as usize) + (x as usize)) * 4;
            out[idx] = to_u8((tint[0] * e + e * e * 0.35).min(1.0));
            out[idx + 1] = to_u8((tint[1] * e + e * e * 0.22).min(1.0));
            out[idx + 2] = to_u8((tint[2] * e + e * e * 0.08).min(1.0));
            out[idx + 3] = to_u8(e * 0.92);
        }
    }
    out
}

/// Generate a Kodak-style halation bloom + fine monochrome grain plate.
pub fn render_halation_grain_rgba(p: &OverlayParams, with_halation: bool) -> Vec<u8> {
    let mut out = vec![0u8; (p.width as usize) * (p.height as usize) * 4];
    let cx = p.width as f32 * 0.5;
    let cy = p.height as f32 * 0.48;
    let rad = p.width.min(p.height) as f32 * 0.45;
    for y in 0..p.height {
        for x in 0..p.width {
            let grain = (hash_noise_2d(x, y, p.seed) - 0.5) * 0.22 * p.intensity;
            let dist = (((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt() / rad.max(1.0)).min(2.0);
            let halo = if with_halation {
                (1.0 - (dist - 0.55).abs() * 1.4).max(0.0).powf(2.0) * 0.52 * p.intensity
            } else {
                0.0
            };
            let base = 0.08 + grain;
            let idx = ((y as usize) * (p.width as usize) + (x as usize)) * 4;
            out[idx] = to_u8((base + halo * 1.0).clamp(0.0, 1.0));
            out[idx + 1] = to_u8((base + halo * 0.28).clamp(0.0, 1.0));
            out[idx + 2] = to_u8((base + halo * 0.12).clamp(0.0, 1.0));
            out[idx + 3] = to_u8((0.26 + halo * 0.65 + grain.abs()).clamp(0.0, 1.0));
        }
    }
    out
}

/// Generate a torn archival paper edge plate, optionally with masking tape.
pub fn render_torn_paper_rgba(p: &OverlayParams, with_tape: bool) -> Vec<u8> {
    let mut out = vec![0u8; (p.width as usize) * (p.height as usize) * 4];
    for y in 0..p.height {
        let ny = y as f32 / p.height as f32;
        let tear_l = 0.08 + (hash_noise_1d(y / 2, p.seed) - 0.5) * 0.07;
        let tear_r = 0.92 + (hash_noise_1d(y / 2, p.seed.wrapping_add(99)) - 0.5) * 0.07;
        for x in 0..p.width {
            let nx = x as f32 / p.width as f32;
            let idx = ((y as usize) * (p.width as usize) + (x as usize)) * 4;
            let inside = nx >= tear_l && nx <= tear_r && ny >= 0.10 && ny <= 0.90;
            if inside {
                let fiber = (hash_noise_2d(x, y, p.seed) - 0.5) * 0.08;
                out[idx] = to_u8((0.94 + fiber).clamp(0.0, 1.0));
                out[idx + 1] = to_u8((0.91 + fiber).clamp(0.0, 1.0));
                out[idx + 2] = to_u8((0.84 + fiber).clamp(0.0, 1.0));
                out[idx + 3] = 255;
            }
            if with_tape && is_tape_strip(nx, ny) {
                out[idx] = 228;
                out[idx + 1] = 216;
                out[idx + 2] = 178;
                out[idx + 3] = 192;
            }
        }
    }
    out
}

fn is_tape_strip(nx: f32, ny: f32) -> bool {
    let top_left = (nx - 0.14) * 0.7 + (ny - 0.10) * 0.7;
    let across = -(nx - 0.14) * 0.7 + (ny - 0.10) * 0.7;
    top_left.abs() < 0.032 && across.abs() < 0.11
}

/// Generate a crisp quiet-luxury lower-third overlay plate.
pub fn render_lower_third_rgba(p: &OverlayParams, accent_rgb: [u8; 3]) -> Vec<u8> {
    let mut out = vec![0u8; (p.width as usize) * (p.height as usize) * 4];
    let x0 = (p.width as f32 * 0.06) as u32;
    let x1 = (p.width as f32 * (0.06 + 0.52 * (0.3 + 0.7 * p.progress))) as u32;
    let y0 = (p.height as f32 * 0.70) as u32;
    let y1 = (p.height as f32 * 0.89) as u32;
    let bar_w = (p.width / 80).max(3);
    for y in y0..y1.min(p.height) {
        for x in x0..x1.min(p.width) {
            let idx = ((y as usize) * (p.width as usize) + (x as usize)) * 4;
            if x < x0 + bar_w {
                out[idx..idx + 4].copy_from_slice(&[accent_rgb[0], accent_rgb[1], accent_rgb[2], 255]);
            } else {
                out[idx..idx + 4].copy_from_slice(&[0x0F, 0x12, 0x18, 224]);
            }
        }
    }
    out
}

/// Render a software ray-marched 3D primitive with studio dual rim lighting.
pub fn render_primitive_3d_rgba(p: &OverlayParams, kind: Primitive3DKind) -> Vec<u8> {
    if kind == Primitive3DKind::StudioBackdrop {
        return render_backdrop_sweep(p);
    }
    let mut out = vec![0u8; (p.width as usize) * (p.height as usize) * 4];
    let aspect = p.width as f32 / p.height.max(1) as f32;
    let angle = p.progress * std::f32::consts::TAU * 0.35 + 0.45;
    for y in 0..p.height {
        let uv_y = 1.0 - (y as f32 + 0.5) / p.height as f32 * 2.0;
        for x in 0..p.width {
            let uv_x = ((x as f32 + 0.5) / p.width as f32 * 2.0 - 1.0) * aspect;
            let ro = [0.0f32, 0.35, 3.2];
            let rd = normalize3([uv_x * 0.58, uv_y * 0.58 - 0.08, -1.0]);
            if let Some(rgb) = march_primitive(kind, ro, rd, angle) {
                let idx = ((y as usize) * (p.width as usize) + (x as usize)) * 4;
                out[idx] = to_u8(rgb[0]);
                out[idx + 1] = to_u8(rgb[1]);
                out[idx + 2] = to_u8(rgb[2]);
                out[idx + 3] = 255;
            }
        }
    }
    out
}

fn render_backdrop_sweep(p: &OverlayParams) -> Vec<u8> {
    let mut out = vec![0u8; (p.width as usize) * (p.height as usize) * 4];
    for y in 0..p.height {
        let ny = y as f32 / p.height.max(1) as f32;
        for x in 0..p.width {
            let nx = x as f32 / p.width.max(1) as f32;
            let spot = (1.0 - ((nx - 0.5).powi(2) * 2.6 + (ny - 0.55).powi(2) * 2.0).sqrt()).max(0.0);
            let curve = 0.06 + ny * 0.08 + spot.powf(2.0) * 0.22 * p.intensity;
            let idx = ((y as usize) * (p.width as usize) + (x as usize)) * 4;
            out[idx] = to_u8(curve * 0.90);
            out[idx + 1] = to_u8(curve * 0.96);
            out[idx + 2] = to_u8((curve * 1.12).min(1.0));
            out[idx + 3] = 255;
        }
    }
    out
}

fn march_primitive(kind: Primitive3DKind, ro: [f32; 3], rd: [f32; 3], angle: f32) -> Option<[f32; 3]> {
    let mut t = 0.1f32;
    for _ in 0..42 {
        let pt = [ro[0] + rd[0] * t, ro[1] + rd[1] * t, ro[2] + rd[2] * t];
        let d = sdf_primitive(kind, rotate_y(pt, angle));
        if d < 0.003 {
            let n = estimate_normal(kind, pt, angle);
            return Some(shade_obsidian_studio(n, rd));
        }
        t += d.max(0.01);
        if t > 8.0 {
            break;
        }
    }
    None
}

fn sdf_primitive(kind: Primitive3DKind, pt: [f32; 3]) -> f32 {
    match kind {
        Primitive3DKind::BeveledCube => {
            let q = [pt[0].abs() - 0.62, pt[1].abs() - 0.62, pt[2].abs() - 0.62];
            let outside = (q[0].max(0.0).powi(2) + q[1].max(0.0).powi(2) + q[2].max(0.0).powi(2)).sqrt();
            outside + q[0].max(q[1].max(q[2])).min(0.0) - 0.10
        }
        Primitive3DKind::Torus => {
            let qx = (pt[0] * pt[0] + pt[1] * pt[1]).sqrt() - 0.72;
            (qx * qx + pt[2] * pt[2]).sqrt() - 0.24
        }
        Primitive3DKind::Pedestal | Primitive3DKind::StudioBackdrop => {
            let r = (pt[0] * pt[0] + pt[2] * pt[2]).sqrt();
            let top = (r - 0.85).max(pt[1].abs() - 0.26);
            let base = (r - 1.05).max((pt[1] + 0.36).abs() - 0.14);
            top.min(base)
        }
    }
}

fn estimate_normal(kind: Primitive3DKind, pt: [f32; 3], angle: f32) -> [f32; 3] {
    let e = 0.004;
    let dx = sdf_primitive(kind, rotate_y([pt[0] + e, pt[1], pt[2]], angle))
        - sdf_primitive(kind, rotate_y([pt[0] - e, pt[1], pt[2]], angle));
    let dy = sdf_primitive(kind, rotate_y([pt[0], pt[1] + e, pt[2]], angle))
        - sdf_primitive(kind, rotate_y([pt[0], pt[1] - e, pt[2]], angle));
    let dz = sdf_primitive(kind, rotate_y([pt[0], pt[1], pt[2] + e], angle))
        - sdf_primitive(kind, rotate_y([pt[0], pt[1], pt[2] - e], angle));
    normalize3([dx, dy, dz])
}

fn shade_obsidian_studio(n: [f32; 3], rd: [f32; 3]) -> [f32; 3] {
    let key = dot3(n, normalize3([0.65, 0.72, 0.45])).max(0.0);
    let rim = (1.0 - dot3(n, [-rd[0], -rd[1], -rd[2]]).max(0.0)).powf(3.0);
    let base = 0.08 + key * 0.42;
    [
        (base + rim * 0.26).clamp(0.0, 1.0),
        (base * 1.04 + rim * 0.48).clamp(0.0, 1.0),
        (base * 1.12 + rim * 0.85).clamp(0.0, 1.0),
    ]
}

fn rotate_y(p: [f32; 3], a: f32) -> [f32; 3] {
    let (s, c) = a.sin_cos();
    [p[0] * c + p[2] * s, p[1], -p[0] * s + p[2] * c]
}

fn normalize3(v: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-6);
    [v[0] / len, v[1] / len, v[2] / len]
}

#[inline]
fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn hash_noise_1d(x: u32, seed: u64) -> f32 {
    let mut h = (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ seed;
    h = (h ^ (h >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((h ^ (h >> 31)) as f32) / (u64::MAX as f32)
}

fn hash_noise_2d(x: u32, y: u32, seed: u64) -> f32 {
    hash_noise_1d(x.wrapping_mul(374_761_393).wrapping_add(y.wrapping_mul(668_265_263)), seed)
}

#[inline]
fn to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}
