//! 3D Product Commercial Studio — analytic SDF ray-marched software-shaded 3D stage
//! (bottle, smartphone slab, packaging box, pedestal) with glossy floor reflection,
//! dual rim lights, and orbital commercial camera sweeps.

use serde::{Deserialize, Serialize};

use crate::canvas::RgbaImage;

/// Built-in hero product geometry models for commercial shots.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProductModel {
    #[default]
    Bottle,
    SmartphoneSlab,
    PackagingBox,
    Pedestal,
}

/// Orbital commercial camera choreography preset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CameraSweep {
    #[default]
    Orbit360,
    HeroPushIn,
    LowAngleReveal,
    TopDownTurntable,
}

/// Full configuration for rendering one 3D product stage frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StageSpec {
    pub model: ProductModel,
    pub sweep: CameraSweep,
    pub progress_01: f32,
    pub width: u32,
    pub height: u32,
    pub product_rgb: [u8; 3],
    pub accent_rgb: [u8; 3],
    pub background_rgb: [u8; 3],
    pub rim_left_rgb: [u8; 3],
    pub rim_right_rgb: [u8; 3],
    pub roughness: f32,
    pub floor_reflectivity: f32,
}

impl Default for StageSpec {
    fn default() -> Self {
        Self {
            model: ProductModel::Bottle,
            sweep: CameraSweep::HeroPushIn,
            progress_01: 0.35,
            width: 320,
            height: 200,
            product_rgb: [0x26, 0x35, 0x4A],
            accent_rgb: [0xD4, 0x9B, 0x4B],
            background_rgb: [0x0E, 0x10, 0x15],
            rim_left_rgb: [0x5A, 0x9B, 0xEE],
            rim_right_rgb: [0xF2, 0xA8, 0x5C],
            roughness: 0.24,
            floor_reflectivity: 0.38,
        }
    }
}

#[derive(Clone, Copy)]
struct Vec3 {
    x: f32,
    y: f32,
    z: f32,
}

impl Vec3 {
    const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }
    fn add(self, o: Self) -> Self {
        Self::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
    fn sub(self, o: Self) -> Self {
        Self::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
    fn mul(self, s: f32) -> Self {
        Self::new(self.x * s, self.y * s, self.z * s)
    }
    fn dot(self, o: Self) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    fn cross(self, o: Self) -> Self {
        Self::new(self.y * o.z - self.z * o.y, self.z * o.x - self.x * o.z, self.x * o.y - self.y * o.x)
    }
    fn len(self) -> f32 {
        self.dot(self).sqrt()
    }
    fn norm(self) -> Self {
        let l = self.len().max(1e-6);
        self.mul(1.0 / l)
    }
}

struct CameraRig {
    origin: Vec3,
    forward: Vec3,
    right: Vec3,
    up: Vec3,
}

fn build_camera(sweep: CameraSweep, progress_01: f32) -> CameraRig {
    let t = progress_01.clamp(0.0, 1.0);
    let tau = std::f32::consts::TAU;
    let (yaw, height, dist, target_y) = match sweep {
        CameraSweep::Orbit360 => (t * tau, 1.35, 4.1, 0.9),
        CameraSweep::HeroPushIn => (-0.55 + t * 1.1, 1.15 + t * 0.25, 4.8 - t * 1.35, 0.95),
        CameraSweep::LowAngleReveal => (-0.4 + t * 0.8, 0.42 + t * 0.95, 3.8, 0.95),
        CameraSweep::TopDownTurntable => (t * tau, 3.25, 2.8, 0.7),
    };
    let origin = Vec3::new(yaw.sin() * dist, height, yaw.cos() * dist);
    let target = Vec3::new(0.0, target_y, 0.0);
    let forward = target.sub(origin).norm();
    let right = forward.cross(Vec3::new(0.0, 1.0, 0.0)).norm();
    let up = right.cross(forward).norm();
    CameraRig { origin, forward, right, up }
}

/// Ray-march and shade one commercial product stage frame into RGBA8.
pub fn render_product_stage(spec: &StageSpec) -> RgbaImage {
    let w = spec.width.clamp(64, 960);
    let h = spec.height.clamp(64, 640);
    let cam = build_camera(spec.sweep, spec.progress_01);
    let aspect = w as f32 / h as f32;
    let mut pixels = vec![0u8; (w as usize) * (h as usize) * 4];

    for py in 0..h {
        let ny = 1.0 - (py as f32 + 0.5) / h as f32 * 2.0;
        for px in 0..w {
            let nx = ((px as f32 + 0.5) / w as f32 * 2.0 - 1.0) * aspect;
            let dir = cam.forward.mul(1.85).add(cam.right.mul(nx)).add(cam.up.mul(ny)).norm();
            let col = trace_primary(cam.origin, dir, spec);
            let vig = (1.0 - (nx * nx * 0.08 + ny * ny * 0.14)).clamp(0.62, 1.0);
            let idx = ((py as usize) * (w as usize) + (px as usize)) * 4;
            pixels[idx] = to_srgb_byte(col.x * vig);
            pixels[idx + 1] = to_srgb_byte(col.y * vig);
            pixels[idx + 2] = to_srgb_byte(col.z * vig);
            pixels[idx + 3] = 255;
        }
    }
    RgbaImage { width: w, height: h, pixels }
}

fn trace_primary(ro: Vec3, rd: Vec3, spec: &StageSpec) -> Vec3 {
    let prod_hit = march_product(ro, rd, spec.model);
    let floor_t = if rd.y < -1e-4 { (-ro.y) / rd.y } else { -1.0 };
    let hit_floor = floor_t > 0.0 && floor_t < 24.0 && prod_hit.is_none_or(|(pt, _)| floor_t < pt);

    if let Some((t, mat)) = prod_hit && !hit_floor {
        let p = ro.add(rd.mul(t));
        let n = calc_normal(p, spec.model);
        return shade_product(p, n, rd.mul(-1.0), mat, spec);
    }
    if hit_floor {
        let p = ro.add(rd.mul(floor_t));
        return shade_floor(p, rd, spec);
    }
    studio_backdrop(rd, spec)
}

fn shade_floor(p: Vec3, rd: Vec3, spec: &StageSpec) -> Vec3 {
    let dist_fade = (1.0 - (p.x * p.x + p.z * p.z).sqrt() / 11.0).clamp(0.0, 1.0);
    let shadow = soft_shadow(p.add(Vec3::new(0.0, 0.02, 0.0)), Vec3::new(-0.45, 0.78, 0.42).norm(), spec.model);
    let base_rgb = rgb_to_lin(spec.background_rgb).mul(0.8 + dist_fade * 0.45).mul(0.38 + shadow * 0.62);

    let refl_dir = Vec3::new(rd.x, -rd.y, rd.z).norm();
    let refl = match march_product(p.add(Vec3::new(0.0, 0.02, 0.0)), refl_dir, spec.model) {
        Some((rt, rmat)) => {
            let rp = p.add(refl_dir.mul(rt));
            let rn = calc_normal(rp, spec.model);
            shade_product(rp, rn, refl_dir.mul(-1.0), rmat, spec)
        }
        None => studio_backdrop(refl_dir, spec).mul(0.55),
    };
    let k = (spec.floor_reflectivity.clamp(0.0, 0.85) * dist_fade).clamp(0.0, 0.85);
    base_rgb.mul(1.0 - k).add(refl.mul(k))
}

fn shade_product(p: Vec3, n: Vec3, v: Vec3, mat: u8, spec: &StageSpec) -> Vec3 {
    let base = if mat == 1 { rgb_to_lin(spec.accent_rgb) } else { rgb_to_lin(spec.product_rgb) };
    let key_dir = Vec3::new(-0.55, 0.75, 0.42).norm();
    let rim_l = Vec3::new(-0.85, 0.25, -0.5).norm();
    let rim_r = Vec3::new(0.88, 0.32, -0.45).norm();
    let rough = spec.roughness.clamp(0.08, 0.95);
    let shininess = 2.0 / (rough * rough).max(0.02);

    let diff = n.dot(key_dir).max(0.0);
    let h_vec = key_dir.add(v).norm();
    let spec_term = n.dot(h_vec).max(0.0).powf(shininess.min(96.0));
    let fresnel = (1.0 - n.dot(v).max(0.0)).powf(3.5);
    let rim_l_col = rgb_to_lin(spec.rim_left_rgb).mul(n.dot(rim_l).max(0.0) * 0.7 + fresnel * 0.45);
    let rim_r_col = rgb_to_lin(spec.rim_right_rgb).mul(n.dot(rim_r).max(0.0) * 0.85 + fresnel * 0.55);
    let band = if p.y > 0.7 && p.y < 0.76 && mat == 0 { 0.08 } else { 0.0 };

    base.mul(0.22 + diff * 0.78 + band)
        .add(Vec3::new(1.0, 0.98, 0.94).mul(spec_term * (0.45 + f32::from(mat) * 0.35)))
        .add(rim_l_col.mul(0.62))
        .add(rim_r_col.mul(0.62))
}

fn studio_backdrop(rd: Vec3, spec: &StageSpec) -> Vec3 {
    let bg = rgb_to_lin(spec.background_rgb);
    let h = (rd.y * 0.5 + 0.5).clamp(0.0, 1.0);
    let glow = (1.0 - (rd.x * rd.x * 1.4 + (rd.y - 0.1) * (rd.y - 0.1) * 4.0)).clamp(0.0, 1.0);
    bg.mul(0.65 + (1.0 - h) * 0.5).add(rgb_to_lin(spec.rim_left_rgb).mul(glow * 0.09))
}

fn march_product(ro: Vec3, rd: Vec3, model: ProductModel) -> Option<(f32, u8)> {
    let mut t = 0.04f32;
    for _ in 0..56 {
        let p = ro.add(rd.mul(t));
        let (d, mat) = map_scene(p, model);
        if d < 0.0025 {
            return Some((t, mat));
        }
        t += d.max(0.015);
        if t > 18.0 {
            break;
        }
    }
    None
}

fn soft_shadow(ro: Vec3, rd: Vec3, model: ProductModel) -> f32 {
    let mut res = 1.0f32;
    let mut t = 0.06f32;
    for _ in 0..18 {
        let (d, _) = map_scene(ro.add(rd.mul(t)), model);
        if d < 0.003 {
            return 0.18;
        }
        res = res.min((6.0 * d / t).clamp(0.18, 1.0));
        t += d.clamp(0.05, 0.45);
    }
    res
}

fn calc_normal(p: Vec3, model: ProductModel) -> Vec3 {
    let e = 0.0035;
    let dx = map_scene(p.add(Vec3::new(e, 0.0, 0.0)), model).0 - map_scene(p.sub(Vec3::new(e, 0.0, 0.0)), model).0;
    let dy = map_scene(p.add(Vec3::new(0.0, e, 0.0)), model).0 - map_scene(p.sub(Vec3::new(0.0, e, 0.0)), model).0;
    let dz = map_scene(p.add(Vec3::new(0.0, 0.0, e)), model).0 - map_scene(p.sub(Vec3::new(0.0, 0.0, e)), model).0;
    Vec3::new(dx, dy, dz).norm()
}

fn map_scene(p: Vec3, model: ProductModel) -> (f32, u8) {
    match model {
        ProductModel::Bottle => {
            let body = sd_cylinder(p.sub(Vec3::new(0.0, 0.72, 0.0)), 0.46, 0.68) - 0.06;
            let neck = sd_cylinder(p.sub(Vec3::new(0.0, 1.56, 0.0)), 0.18, 0.24) - 0.02;
            let cap = sd_cylinder(p.sub(Vec3::new(0.0, 1.88, 0.0)), 0.22, 0.14) - 0.02;
            let body_d = smin(body, neck, 0.18);
            if cap < body_d { (cap, 1) } else { (body_d, 0) }
        }
        ProductModel::SmartphoneSlab => {
            let slab = sd_box(p.sub(Vec3::new(0.0, 0.96, 0.0)), Vec3::new(0.48, 0.92, 0.055)) - 0.05;
            let cam_bump = sd_box(p.sub(Vec3::new(-0.22, 1.52, -0.09)), Vec3::new(0.16, 0.18, 0.03)) - 0.02;
            if cam_bump < slab { (cam_bump, 1) } else { (slab, 0) }
        }
        ProductModel::PackagingBox => {
            let outer = sd_box(p.sub(Vec3::new(0.0, 0.85, 0.0)), Vec3::new(0.68, 0.82, 0.48)) - 0.04;
            let ribbon = sd_box(p.sub(Vec3::new(0.0, 0.85, 0.0)), Vec3::new(0.12, 0.84, 0.50)) - 0.015;
            if ribbon < outer { (ribbon, 1) } else { (outer, 0) }
        }
        ProductModel::Pedestal => {
            let base = sd_cylinder(p.sub(Vec3::new(0.0, 0.34, 0.0)), 0.88, 0.32) - 0.04;
            let top = sd_cylinder(p.sub(Vec3::new(0.0, 0.72, 0.0)), 0.62, 0.08) - 0.02;
            let orb = p.sub(Vec3::new(0.0, 1.32, 0.0)).len() - 0.38;
            let ped = base.min(top);
            if orb < ped { (orb, 1) } else { (ped, 0) }
        }
    }
}

fn sd_box(p: Vec3, b: Vec3) -> f32 {
    let qx = p.x.abs() - b.x;
    let qy = p.y.abs() - b.y;
    let qz = p.z.abs() - b.z;
    let out = Vec3::new(qx.max(0.0), qy.max(0.0), qz.max(0.0)).len();
    out + qx.max(qy.max(qz)).min(0.0)
}

fn sd_cylinder(p: Vec3, r: f32, half_h: f32) -> f32 {
    let dx = (p.x * p.x + p.z * p.z).sqrt() - r;
    let dy = p.y.abs() - half_h;
    dx.max(dy).min(0.0) + (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt()
}

fn smin(a: f32, b: f32, k: f32) -> f32 {
    let h = (0.5 + 0.5 * (b - a) / k).clamp(0.0, 1.0);
    b * (1.0 - h) + a * h - k * h * (1.0 - h)
}

fn rgb_to_lin(rgb: [u8; 3]) -> Vec3 {
    Vec3::new(
        (f32::from(rgb[0]) / 255.0).powf(2.2),
        (f32::from(rgb[1]) / 255.0).powf(2.2),
        (f32::from(rgb[2]) / 255.0).powf(2.2),
    )
}

fn to_srgb_byte(linear: f32) -> u8 {
    let x = linear.max(0.0);
    let mapped = (x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14);
    let srgb = mapped.clamp(0.0, 1.0).powf(1.0 / 2.2);
    (srgb * 255.0).round() as u8
}
