//! 3D Surface & Product Mockup Warp (extends [`crate::camera_3d`]).
//!
//! Wraps straight-alpha RGBA layers onto curved 3D cylinders (cans/bottles), curved displays,
//! 3D packaging boxes, perspective phone/laptop frames, and cloth/surface height-displacement maps
//! with directional Blinn-Phong specular sheen, diffuse studio lighting, and soft cast ground shadow.

use photocraft_geom::Rect;
use photocraft_raster::{AllocationError, Surface};
use serde::{Deserialize, Serialize};

use crate::camera_3d::Camera3DParams;
use crate::pro_photo::{RgbaBuffer, box_blur_f32_with_scratch, fbm_2d, lerp, smoothstep, source_over};

/// Hardware frame style for [`MockupSurfaceKind::DeviceFrame`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum DeviceFrameKind {
    #[default]
    Phone,
    Laptop,
}

/// Supported 3D product & surface mockup geometries.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum MockupSurfaceKind {
    /// Wrap onto a vertical 3D cylinder (soda can, bottle, mug).
    Cylinder {
        /// Front visible wrap angle in degrees (`30..=170`, default `130`).
        #[serde(default = "default_arc_deg")]
        arc_deg: f64,
        /// Cylinder width relative to canvas width (`0.3..=0.95`, default `0.72`).
        #[serde(default = "default_radius_ratio")]
        radius_ratio: f64,
        /// Vertical perspective curvature (bowing at top/bottom, `-0.2..=0.2`, default `0.06`).
        #[serde(default = "default_vertical_curve")]
        vertical_curve: f64,
    },
    /// Concave ultrawide / curved monitor display with optional bezel.
    CurvedDisplay {
        /// Horizontal depth curvature (`0.05..=0.6`, default `0.24`).
        #[serde(default = "default_curvature")]
        curvature: f64,
        /// Bezel border thickness in pixels (`0..=48`, default `10`).
        #[serde(default = "default_bezel_px")]
        bezel_px: f32,
    },
    /// 3D packaging box splitting artwork across a front face and angled side panel.
    BoxPackaging {
        /// Horizontal split of UV between front face and side face (`0.35..=0.85`, default `0.68`).
        #[serde(default = "default_split_ratio")]
        split_ratio: f64,
        /// Perspective slant angle of the side panel in degrees (`10..=60`, default `32`).
        #[serde(default = "default_side_angle")]
        side_angle_deg: f64,
        /// Vertical foreshortening taper on the side panel (`0.0..=0.25`, default `0.08`).
        #[serde(default = "default_top_fold")]
        top_fold: f64,
    },
    /// Perspective phone or laptop bezel frame with glossy screen reflection.
    DeviceFrame {
        #[serde(default)]
        device: DeviceFrameKind,
        /// Rounded outer bezel corner radius in pixels (`0..=64`, default `24`).
        #[serde(default = "default_corner_radius")]
        corner_radius: f32,
        /// Straight RGBA bezel chassis color.
        #[serde(default = "default_bezel_color")]
        bezel_color: [f32; 4],
    },
    /// Cloth / fabric or height-map displacement with shaded fold normals.
    ClothDisplace {
        /// Horizontal fold frequency across width (`0.5..=20.0`, default `3.5`).
        #[serde(default = "default_wave_freq")]
        wave_freq_x: f32,
        /// Vertical fold frequency across height (`0.5..=20.0`, default `2.2`).
        #[serde(default = "default_wave_freq_y")]
        wave_freq_y: f32,
        /// Displacement amplitude in pixels (`0.0..=64.0`, default `14.0`).
        #[serde(default = "default_amplitude")]
        amplitude_px: f32,
        /// Phase offset in radians.
        #[serde(default)]
        phase: f32,
        /// Optional external normalized height map (`width * height`, values `0..=1`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        custom_height: Option<Vec<f32>>,
    },
}

fn default_arc_deg() -> f64 { 130.0 }
fn default_radius_ratio() -> f64 { 0.72 }
fn default_vertical_curve() -> f64 { 0.06 }
fn default_curvature() -> f64 { 0.24 }
fn default_bezel_px() -> f32 { 10.0 }
fn default_split_ratio() -> f64 { 0.68 }
fn default_side_angle() -> f64 { 32.0 }
fn default_top_fold() -> f64 { 0.08 }
fn default_corner_radius() -> f32 { 24.0 }
fn default_bezel_color() -> [f32; 4] { [0.09, 0.10, 0.12, 1.0] }
fn default_wave_freq() -> f32 { 3.5 }
fn default_wave_freq_y() -> f32 { 2.2 }
fn default_amplitude() -> f32 { 14.0 }

impl Default for MockupSurfaceKind {
    fn default() -> Self {
        Self::Cylinder {
            arc_deg: default_arc_deg(),
            radius_ratio: default_radius_ratio(),
            vertical_curve: default_vertical_curve(),
        }
    }
}

/// Complete parameters for 3D product & surface mockup rendering.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mockup3DParams {
    #[serde(default)]
    pub surface: MockupSurfaceKind,
    /// Optional 3D camera perspective applied via [`Camera3DParams`].
    #[serde(default)]
    pub camera: Camera3DParams,
    /// Directional studio key-light azimuth in degrees (`-180..=180`, default `-35`).
    #[serde(default = "default_light_az")]
    pub light_azimuth_deg: f32,
    /// Directional studio key-light elevation in degrees (`5..=85`, default `42`).
    #[serde(default = "default_light_el")]
    pub light_elevation_deg: f32,
    /// Directional specular sheen intensity (`0.0..=1.5`, default `0.38`).
    #[serde(default = "default_spec_str")]
    pub specular_strength: f32,
    /// Blinn-Phong specular exponent (`4.0..=128.0`, default `32.0`).
    #[serde(default = "default_spec_shine")]
    pub specular_shininess: f32,
    /// Ambient fill light floor (`0.1..=1.0`, default `0.42`).
    #[serde(default = "default_ambient")]
    pub ambient: f32,
    /// Composite a soft cast ground shadow behind the warped mockup.
    #[serde(default = "default_true")]
    pub cast_shadow: bool,
    /// Ground shadow opacity (`0.0..=1.0`, default `0.32`).
    #[serde(default = "default_shadow_opacity")]
    pub shadow_opacity: f32,
    /// Ground shadow blur radius in pixels (`1..=48`, default `12`).
    #[serde(default = "default_shadow_blur")]
    pub shadow_blur_px: u32,
    /// Ground shadow `[dx, dy]` offset in pixels.
    #[serde(default = "default_shadow_offset")]
    pub shadow_offset: [i32; 2],
    /// Weak-laptop interactive preview stride (`1` = full res, `2`/`4` = fast preview).
    #[serde(default = "default_stride")]
    pub preview_stride: u32,
}

fn default_light_az() -> f32 { -35.0 }
fn default_light_el() -> f32 { 42.0 }
fn default_spec_str() -> f32 { 0.38 }
fn default_spec_shine() -> f32 { 32.0 }
fn default_ambient() -> f32 { 0.42 }
fn default_true() -> bool { true }
fn default_shadow_opacity() -> f32 { 0.32 }
fn default_shadow_blur() -> u32 { 12 }
fn default_shadow_offset() -> [i32; 2] { [10, 18] }
fn default_stride() -> u32 { 1 }

impl Default for Mockup3DParams {
    fn default() -> Self {
        Self {
            surface: MockupSurfaceKind::default(),
            camera: Camera3DParams::default(),
            light_azimuth_deg: default_light_az(),
            light_elevation_deg: default_light_el(),
            specular_strength: default_spec_str(),
            specular_shininess: default_spec_shine(),
            ambient: default_ambient(),
            cast_shadow: true,
            shadow_opacity: default_shadow_opacity(),
            shadow_blur_px: default_shadow_blur(),
            shadow_offset: default_shadow_offset(),
            preview_stride: 1,
        }
    }
}

#[inline]
fn normalize3(v: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len <= 1e-7 { [0.0, 0.0, 1.0] } else { [v[0] / len, v[1] / len, v[2] / len] }
}

#[inline]
fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn light_dir(azimuth_deg: f32, elevation_deg: f32) -> [f32; 3] {
    let az = azimuth_deg.to_radians();
    let el = elevation_deg.clamp(5.0, 89.0).to_radians();
    let ce = el.cos();
    normalize3([az.sin() * ce, -az.cos() * ce * 0.65, el.sin()])
}

/// Precomputed per-frame lighting context (avoids 2M+ per-pixel `sqrt`s and parameter clones).
#[derive(Clone, Copy)]
struct ShadeCtx {
    ldir: [f32; 3],
    half_vec: [f32; 3],
    ambient: f32,
    spec_strength: f32,
    spec_shininess: f32,
}

impl ShadeCtx {
    fn from_params(params: &Mockup3DParams) -> Self {
        let ldir = light_dir(params.light_azimuth_deg, params.light_elevation_deg);
        let half_vec = normalize3([ldir[0], ldir[1], ldir[2] + 1.0]);
        Self {
            ldir,
            half_vec,
            ambient: params.ambient.clamp(0.05, 1.0),
            spec_strength: params.specular_strength.clamp(0.0, 1.5),
            spec_shininess: params.specular_shininess.clamp(2.0, 128.0),
        }
    }
}

/// Apply studio diffuse + Blinn-Phong specular shading to a sampled pixel given surface normal `n`.
#[inline]
fn shade_pixel(rgba: [f32; 4], normal: [f32; 3], shade: ShadeCtx) -> [f32; 4] {
    if rgba[3] <= 1e-6 {
        return [0.0; 4];
    }
    let n = normalize3(normal);
    let ndl = dot3(n, shade.ldir).max(0.0);
    let diff = shade.ambient + (1.0 - shade.ambient) * (0.25 + 0.85 * ndl);
    let spec = dot3(n, shade.half_vec).max(0.0).powf(shade.spec_shininess) * shade.spec_strength;
    [
        (rgba[0] * diff + spec).clamp(0.0, 1.0),
        (rgba[1] * diff + spec).clamp(0.0, 1.0),
        (rgba[2] * diff + spec).clamp(0.0, 1.0),
        rgba[3].clamp(0.0, 1.0),
    ]
}

/// Signed distance from point `(px, py)` to a rounded rectangle centered at `(0, 0)` with half-size `(hx, hy)` and radius `r`.
#[inline]
fn rounded_rect_sdf(px: f32, py: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let rr = r.clamp(0.0, hx.min(hy));
    let qx = px.abs() - (hx - rr);
    let qy = py.abs() - (hy - rr);
    let outside = qx.max(0.0).hypot(qy.max(0.0));
    let inside = qx.max(qy).min(0.0);
    outside + inside - rr
}

/// Render the 3D mockup warp on an [`RgbaBuffer`].
pub fn render_mockup_3d(src: &RgbaBuffer, params: &Mockup3DParams) -> RgbaBuffer {
    if src.is_empty() {
        return src.clone();
    }
    let stride = params.preview_stride.clamp(1, 8);
    if stride > 1 {
        let small = src.downsample_strided(stride);
        let mut small_params = params.clone();
        small_params.preview_stride = 1;
        small_params.shadow_blur_px = (params.shadow_blur_px / stride).max(1);
        small_params.shadow_offset = [params.shadow_offset[0] / stride as i32, params.shadow_offset[1] / stride as i32];
        let rendered = render_mockup_3d_full(&small, &small_params);
        return rendered.resize_bilinear(src.width, src.height);
    }
    render_mockup_3d_full(src, params)
}

fn render_mockup_3d_full(src: &RgbaBuffer, params: &Mockup3DParams) -> RgbaBuffer {
    let w = src.width;
    let h = src.height;
    let wf = w as f32;
    let hf = h as f32;
    let shade = ShadeCtx::from_params(params);

    // Optional inverse camera homography from `camera_3d.rs` so users can orbit/tilt any mockup!
    let cam = Camera3DParams { shadow_lift: false, ..params.camera.clamped() };
    let inv_cam = if cam.is_identity() { None } else { cam.inverse_homography(w as f64, h as f64) };

    // Precompute procedural cloth height map once (avoids 4x redundant FBM evaluations per pixel).
    let precomputed_cloth: Option<Vec<f32>> = match &params.surface {
        MockupSurfaceKind::ClothDisplace { wave_freq_x, wave_freq_y, phase, custom_height, .. }
            if custom_height.as_ref().is_none_or(|m| m.len() < w * h) =>
        {
            let mut hmap = vec![0.0f32; w * h];
            let inv_w = 1.0 / wf.max(1.0);
            let inv_h = 1.0 / hf.max(1.0);
            for y in 0..h {
                let v = (y as f32 + 0.5) * inv_h;
                let row = y * w;
                for x in 0..w {
                    let u = (x as f32 + 0.5) * inv_w;
                    let w1 = (u * *wave_freq_x * std::f32::consts::TAU + *phase + v * 1.4).sin() * 0.5 + 0.5;
                    let w2 = (v * *wave_freq_y * std::f32::consts::TAU + *phase * 0.7 - u * 1.8).cos() * 0.5 + 0.5;
                    let noise = fbm_2d(u * 4.5, v * 4.5, 9137, 3);
                    hmap[row + x] = (w1 * 0.45 + w2 * 0.35 + noise * 0.20).clamp(0.0, 1.0);
                }
            }
            Some(hmap)
        }
        _ => None,
    };

    let mut out = RgbaBuffer::new(w, h);

    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            // Map destination pixel through inverse 3D camera if active.
            let (mx, my) = if let Some(inv) = inv_cam {
                let hw = inv.w(x as f64 + 0.5, y as f64 + 0.5);
                if !hw.is_finite() || hw <= 0.05 {
                    continue;
                }
                let (ux, uy) = inv.apply(x as f64 + 0.5, y as f64 + 0.5);
                if !ux.is_finite() || !uy.is_finite() {
                    continue;
                }
                (ux as f32, uy as f32)
            } else {
                (x as f32 + 0.5, y as f32 + 0.5)
            };

            let px = match &params.surface {
                MockupSurfaceKind::Cylinder { arc_deg, radius_ratio, vertical_curve } => {
                    sample_cylinder(src, mx, my, wf, hf, *arc_deg, *radius_ratio, *vertical_curve, shade)
                }
                MockupSurfaceKind::CurvedDisplay { curvature, bezel_px } => {
                    sample_curved_display(src, mx, my, wf, hf, *curvature, *bezel_px, shade)
                }
                MockupSurfaceKind::BoxPackaging { split_ratio, side_angle_deg, top_fold } => {
                    sample_box_packaging(src, mx, my, wf, hf, *split_ratio, *side_angle_deg, *top_fold, shade)
                }
                MockupSurfaceKind::DeviceFrame { device, corner_radius, bezel_color } => {
                    sample_device_frame(src, mx, my, wf, hf, *device, *corner_radius, *bezel_color, shade)
                }
                MockupSurfaceKind::ClothDisplace { amplitude_px, custom_height, .. } => {
                    let hmap: &[f32] = match precomputed_cloth.as_deref() {
                        Some(m) => m,
                        None => custom_height.as_deref().unwrap_or(&[]),
                    };
                    sample_cloth_displace(src, mx, my, wf, hf, *amplitude_px, hmap, shade)
                }
            };
            if let Some(slot) = out.pixels.get_mut(row + x) {
                *slot = px;
            }
        }
    }

    if params.cast_shadow && params.shadow_opacity > 1e-4 {
        apply_cast_shadow(&mut out, params);
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn sample_cylinder(
    src: &RgbaBuffer,
    mx: f32,
    my: f32,
    wf: f32,
    hf: f32,
    arc_deg: f64,
    radius_ratio: f64,
    vertical_curve: f64,
    shade: ShadeCtx,
) -> [f32; 4] {
    let rad_ratio = radius_ratio.clamp(0.25, 0.98) as f32;
    let half_cyl_w = wf * rad_ratio * 0.5;
    let nx = (mx - wf * 0.5) / half_cyl_w.max(1.0);
    if nx.abs() > 1.0 {
        return [0.0; 4];
    }
    let nz = (1.0 - nx * nx).max(0.0).sqrt();
    let theta = nx.asin();
    let half_arc = (arc_deg.clamp(30.0, 175.0).to_radians() as f32) * 0.5;
    let u = 0.5 + theta / (2.0 * half_arc).max(1e-4);

    // Subtle vertical perspective curve (top/bottom bow forward at center nz=1).
    let bow = (vertical_curve.clamp(-0.25, 0.25) as f32) * (1.0 - nz) * hf;
    let top_margin = hf * 0.08 + bow;
    let bot_margin = hf * 0.92 - bow;
    let v = (my - top_margin) / (bot_margin - top_margin).max(1.0);
    if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
        return [0.0; 4];
    }

    // Soft anti-aliased edge along cylinder silhouette.
    let edge_aa = smoothstep(1.0, 0.96, nx.abs());
    let mut c = src.sample_bilinear(u * (wf - 1.0), v * (hf - 1.0));
    c[3] *= edge_aa;
    let normal = [nx, -0.08 * (v - 0.5), nz];
    shade_pixel(c, normal, shade)
}

#[allow(clippy::too_many_arguments)]
fn sample_curved_display(
    src: &RgbaBuffer,
    mx: f32,
    my: f32,
    wf: f32,
    hf: f32,
    curvature: f64,
    bezel_px: f32,
    shade: ShadeCtx,
) -> [f32; 4] {
    let curv = curvature.clamp(0.0, 0.7) as f32;
    let pad_x = wf * 0.07;
    let pad_y = hf * 0.10;
    let bx = bezel_px.clamp(0.0, 48.0);
    let nx = ((mx - wf * 0.5) / (wf * 0.5 - pad_x).max(1.0)).clamp(-2.0, 2.0);
    if nx.abs() > 1.0 {
        return [0.0; 4];
    }
    // Concave display curves toward viewer at edges, squeezing vertical height slightly at center.
    let edge_factor = 1.0 - curv * 0.16 * (1.0 - nx * nx);
    let half_h = (hf * 0.5 - pad_y) * edge_factor;
    let ny = (my - hf * 0.5) / half_h.max(1.0);
    if ny.abs() > 1.0 {
        return [0.0; 4];
    }
    // Concave normal points slightly inward toward the center.
    let normal = normalize3([-nx * curv * 1.4, ny * 0.05, 1.0]);

    let inner_x = (wf * 0.5 - pad_x - bx).max(1.0) / (wf * 0.5 - pad_x).max(1.0);
    let inner_y = (half_h - bx).max(1.0) / half_h.max(1.0);
    if nx.abs() > inner_x || ny.abs() > inner_y {
        let bezel_col = [0.08, 0.09, 0.11, 1.0];
        return shade_pixel(bezel_col, normal, shade);
    }

    // Nonlinear horizontal UV warp matching concave cylindrical projection.
    let ux = nx / inner_x;
    let uy = ny / inner_y;
    let curved_u = 0.5 + 0.5 * (ux * (1.0 - curv * 0.15 * (1.0 - ux * ux)));
    let curved_v = 0.5 + 0.5 * uy;
    let base = src.sample_bilinear(curved_u * (wf - 1.0), curved_v * (hf - 1.0));
    let mut shaded = shade_pixel(base, normal, shade);
    // Subtle diagonal display glass sheen.
    let sheen = smoothstep(0.55, 0.95, 1.0 - (ux * 0.7 + uy * 0.55 - 0.15).abs()) * 0.09 * shade.spec_strength;
    shaded[0] = (shaded[0] + sheen).clamp(0.0, 1.0);
    shaded[1] = (shaded[1] + sheen).clamp(0.0, 1.0);
    shaded[2] = (shaded[2] + sheen).clamp(0.0, 1.0);
    shaded
}

#[allow(clippy::too_many_arguments)]
fn sample_box_packaging(
    src: &RgbaBuffer,
    mx: f32,
    my: f32,
    wf: f32,
    hf: f32,
    split_ratio: f64,
    side_angle_deg: f64,
    top_fold: f64,
    shade: ShadeCtx,
) -> [f32; 4] {
    let split = split_ratio.clamp(0.3, 0.88) as f32;
    let taper = top_fold.clamp(0.0, 0.25) as f32;
    let left_x = wf * 0.12;
    let spine_x = left_x + wf * 0.76 * split;
    let right_x = wf * 0.88;
    let top_y = hf * 0.12;
    let bot_y = hf * 0.88;

    if mx < left_x || mx > right_x {
        return [0.0; 4];
    }

    if mx <= spine_x {
        // Front face with slight counter-taper toward left edge.
        let t = (mx - left_x) / (spine_x - left_x).max(1.0);
        let y0 = lerp(top_y + hf * taper * 0.35, top_y, t);
        let y1 = lerp(bot_y - hf * taper * 0.35, bot_y, t);
        if my < y0 || my > y1 {
            return [0.0; 4];
        }
        let u = t * split;
        let v = (my - y0) / (y1 - y0).max(1.0);
        let c = src.sample_bilinear(u * (wf - 1.0), v * (hf - 1.0));
        let mut shaded = shade_pixel(c, [-0.12, 0.0, 0.99], shade);
        // Subtle crisp highlight on the front-to-side box crease.
        let crease = smoothstep(3.0, 0.0, (spine_x - mx).abs()) * 0.12;
        shaded[0] = (shaded[0] + crease).clamp(0.0, 1.0);
        shaded[1] = (shaded[1] + crease).clamp(0.0, 1.0);
        shaded[2] = (shaded[2] + crease).clamp(0.0, 1.0);
        shaded
    } else {
        // Angled side panel receding away from viewer.
        let t = (mx - spine_x) / (right_x - spine_x).max(1.0);
        let y0 = lerp(top_y, top_y + hf * taper, t);
        let y1 = lerp(bot_y, bot_y - hf * taper, t);
        if my < y0 || my > y1 {
            return [0.0; 4];
        }
        let u = split + t * (1.0 - split);
        let v = (my - y0) / (y1 - y0).max(1.0);
        let c = src.sample_bilinear(u * (wf - 1.0), v * (hf - 1.0));
        let angle = side_angle_deg.clamp(10.0, 75.0).to_radians() as f32;
        let side_normal = [angle.sin(), 0.0, angle.cos()];
        // Slightly darker ambient on side face to reinforce 3D box corner separation (Copy, zero heap clone).
        let side_shade = ShadeCtx { ambient: (shade.ambient * 0.78).clamp(0.05, 1.0), ..shade };
        shade_pixel(c, side_normal, side_shade)
    }
}

#[allow(clippy::too_many_arguments)]
fn sample_device_frame(
    src: &RgbaBuffer,
    mx: f32,
    my: f32,
    wf: f32,
    hf: f32,
    device: DeviceFrameKind,
    corner_radius: f32,
    bezel_color: [f32; 4],
    shade: ShadeCtx,
) -> [f32; 4] {
    let cx = mx - wf * 0.5;
    let cy = my - hf * 0.5;

    match device {
        DeviceFrameKind::Phone => {
            let hx = wf * 0.34;
            let hy = hf * 0.44;
            let r = corner_radius.clamp(4.0, hx.min(hy) * 0.45);
            let outer_d = rounded_rect_sdf(cx, cy, hx, hy, r);
            if outer_d > 1.0 {
                return [0.0; 4];
            }
            let bezel = (wf.min(hf) * 0.032).clamp(4.0, 22.0);
            let inner_d = rounded_rect_sdf(cx, cy, (hx - bezel).max(2.0), (hy - bezel).max(2.0), (r - bezel * 0.6).max(2.0));
            let aa = smoothstep(1.0, -0.5, outer_d);
            if inner_d > 0.0 {
                let mut col = bezel_color;
                col[3] *= aa;
                let rim = smoothstep(2.5, 0.0, outer_d.abs()) * 0.18;
                let n = normalize3([cx / hx.max(1.0) * 0.35, cy / hy.max(1.0) * 0.25, 1.0]);
                let mut s = shade_pixel(col, n, shade);
                s[0] = (s[0] + rim).clamp(0.0, 1.0);
                s[1] = (s[1] + rim).clamp(0.0, 1.0);
                s[2] = (s[2] + rim).clamp(0.0, 1.0);
                return s;
            }
            // Dynamic island / camera notch near top center.
            let notch_d = rounded_rect_sdf(cx, cy + hy - bezel - hf * 0.025, hx * 0.20, hf * 0.012, hf * 0.010);
            if notch_d < 0.0 {
                return [0.04, 0.04, 0.05, aa];
            }
            let u = (cx / (hx - bezel).max(1.0)) * 0.5 + 0.5;
            let v = (cy / (hy - bezel).max(1.0)) * 0.5 + 0.5;
            let mut px = src.sample_bilinear(u * (wf - 1.0), v * (hf - 1.0));
            let glass = smoothstep(0.6, 1.0, 1.0 - (u * 0.8 + v * 0.5 - 0.35).abs()) * 0.12 * shade.spec_strength;
            px[0] = (px[0] + glass).clamp(0.0, 1.0);
            px[1] = (px[1] + glass).clamp(0.0, 1.0);
            px[2] = (px[2] + glass).clamp(0.0, 1.0);
            px[3] *= aa;
            px
        }
        DeviceFrameKind::Laptop => {
            // Lid screen area + slim metallic keyboard deck lip below.
            let lid_hx = wf * 0.39;
            let lid_hy = hf * 0.31;
            let lid_cy = cy + hf * 0.06;
            let r = (corner_radius * 0.55).clamp(4.0, 24.0);
            let outer_d = rounded_rect_sdf(cx, lid_cy, lid_hx, lid_hy, r);
            if outer_d <= 1.0 {
                let bezel = (wf.min(hf) * 0.028).clamp(4.0, 18.0);
                let inner_d = rounded_rect_sdf(cx, lid_cy, (lid_hx - bezel).max(2.0), (lid_hy - bezel).max(2.0), 2.0);
                let aa = smoothstep(1.0, -0.5, outer_d);
                if inner_d > 0.0 {
                    let mut col = bezel_color;
                    col[3] *= aa;
                    return shade_pixel(col, [0.0, -0.1, 1.0], shade);
                }
                let u = (cx / (lid_hx - bezel).max(1.0)) * 0.5 + 0.5;
                let v = (lid_cy / (lid_hy - bezel).max(1.0)) * 0.5 + 0.5;
                let mut px = src.sample_bilinear(u * (wf - 1.0), v * (hf - 1.0));
                let glass = smoothstep(0.6, 1.0, 1.0 - (u * 0.7 - v * 0.4 - 0.1).abs()) * 0.10 * shade.spec_strength;
                px[0] = (px[0] + glass).clamp(0.0, 1.0);
                px[1] = (px[1] + glass).clamp(0.0, 1.0);
                px[2] = (px[2] + glass).clamp(0.0, 1.0);
                px[3] *= aa;
                return px;
            }
            // Aluminum laptop base deck below screen.
            let base_y = cy - (lid_hy - hf * 0.06 + hf * 0.032);
            let base_hx = wf * 0.46;
            let base_hy = hf * 0.030;
            let base_d = rounded_rect_sdf(cx, base_y, base_hx, base_hy, base_hy * 0.6);
            if base_d <= 1.0 {
                let aa = smoothstep(1.0, -0.5, base_d);
                let deck_col = [0.68, 0.70, 0.74, aa];
                return shade_pixel(deck_col, [cx / base_hx * 0.15, -0.45, 0.88], shade);
            }
            [0.0; 4]
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn sample_cloth_displace(
    src: &RgbaBuffer,
    mx: f32,
    my: f32,
    wf: f32,
    hf: f32,
    amplitude_px: f32,
    height_map: &[f32],
    shade: ShadeCtx,
) -> [f32; 4] {
    if mx < 0.0 || my < 0.0 || mx >= wf || my >= hf {
        return [0.0; 4];
    }
    let w = src.width;
    let h = src.height;
    let height_at = |px: f32, py: f32| -> f32 {
        let ix = (px.round() as isize).clamp(0, (w - 1) as isize) as usize;
        let iy = (py.round() as isize).clamp(0, (h - 1) as isize) as usize;
        height_map.get(iy * w + ix).copied().unwrap_or(0.5)
    };

    let eps = 1.5;
    let h_l = height_at(mx - eps, my);
    let h_r = height_at(mx + eps, my);
    let h_u = height_at(mx, my - eps);
    let h_d = height_at(mx, my + eps);
    let gx = (h_r - h_l) / (2.0 * eps);
    let gy = (h_d - h_u) / (2.0 * eps);
    let amp = amplitude_px.clamp(0.0, 96.0);
    let sx = mx - gx * amp * 18.0;
    let sy = my - gy * amp * 18.0;
    let c = src.sample_bilinear(sx, sy);
    let normal = normalize3([-gx * amp * 1.6, -gy * amp * 1.6, 1.0]);
    shade_pixel(c, normal, shade)
}

fn apply_cast_shadow(buf: &mut RgbaBuffer, params: &Mockup3DParams) {
    let w = buf.width;
    let h = buf.height;
    let [dx, dy] = params.shadow_offset;
    let blur = params.shadow_blur_px.clamp(1, 48) as usize;
    let opacity = params.shadow_opacity.clamp(0.0, 1.0);
    let mut alpha = vec![0.0f32; w * h];
    for y in 0..h {
        let sy = y as isize - dy as isize;
        if sy < 0 || sy >= h as isize {
            continue;
        }
        let row = y * w;
        let srow = sy as usize * w;
        for x in 0..w {
            let sx = x as isize - dx as isize;
            if sx < 0 || sx >= w as isize {
                continue;
            }
            alpha[row + x] = buf.pixels[srow + sx as usize][3];
        }
    }
    let mut tmp = vec![0.0f32; w * h];
    let mut horiz = vec![0.0f32; w * h];
    let mut col_sum = vec![0.0f32; w];
    box_blur_f32_with_scratch(&alpha, &mut tmp, &mut horiz, &mut col_sum, w, h, blur);
    box_blur_f32_with_scratch(&tmp, &mut alpha, &mut horiz, &mut col_sum, w, h, blur);

    for i in 0..w * h {
        let sa = (alpha[i] * opacity).clamp(0.0, 1.0);
        if sa > 1e-5 {
            buf.pixels[i] = source_over(buf.pixels[i], [0.0, 0.0, 0.0, sa]);
        }
    }
}

/// Convenience wrapper applying [`render_mockup_3d`] directly to a tiled [`Surface`].
pub fn render_mockup_3d_surface(src: &Surface, rect: Rect, params: &Mockup3DParams) -> Result<Surface, AllocationError> {
    let buf = RgbaBuffer::from_surface(src, rect);
    let out = render_mockup_3d(&buf, params);
    out.to_surface(src.format(), rect)
}

#[cfg(test)]
mod tests {
    use super::{DeviceFrameKind, Mockup3DParams, MockupSurfaceKind, render_mockup_3d};
    use crate::camera_3d::Camera3DParams;
    use crate::pro_photo::RgbaBuffer;

    fn test_graphic(w: usize, h: usize) -> RgbaBuffer {
        let mut buf = RgbaBuffer::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let checker = ((x / 16 + y / 16) % 2 == 0) as u8 as f32;
                buf.set(x, y, [0.2 + 0.7 * checker, 0.35, 0.85 - 0.5 * checker, 1.0]);
            }
        }
        buf
    }

    #[test]
    fn cylinder_curved_box_device_and_cloth_produce_valid_shaded_mockups() {
        let src = test_graphic(96, 96);
        let modes = [
            MockupSurfaceKind::Cylinder { arc_deg: 130.0, radius_ratio: 0.72, vertical_curve: 0.06 },
            MockupSurfaceKind::CurvedDisplay { curvature: 0.25, bezel_px: 6.0 },
            MockupSurfaceKind::BoxPackaging { split_ratio: 0.65, side_angle_deg: 34.0, top_fold: 0.08 },
            MockupSurfaceKind::DeviceFrame { device: DeviceFrameKind::Phone, corner_radius: 16.0, bezel_color: [0.08, 0.09, 0.11, 1.0] },
            MockupSurfaceKind::DeviceFrame { device: DeviceFrameKind::Laptop, corner_radius: 12.0, bezel_color: [0.1, 0.1, 0.12, 1.0] },
            MockupSurfaceKind::ClothDisplace { wave_freq_x: 3.0, wave_freq_y: 2.0, amplitude_px: 10.0, phase: 0.4, custom_height: None },
        ];
        for mode in modes {
            let params = Mockup3DParams {
                surface: mode,
                camera: Camera3DParams { yaw_deg: -10.0, pitch_deg: 6.0, distance: 1.08, ..Default::default() },
                cast_shadow: true,
                ..Default::default()
            };
            let out = render_mockup_3d(&src, &params);
            assert_eq!((out.width, out.height), (96, 96));
            let center = out.get(48, 48);
            assert!(center[3] > 0.5, "center should be covered: {center:?}");
            assert!(out.pixels.iter().all(|p| p.iter().all(|v| v.is_finite() && *v >= 0.0 && *v <= 1.0)));
        }
    }

    #[test]
    fn weak_laptop_1080p_mockup_warp_stress_with_preview_stride() {
        let src = test_graphic(1920, 1080);
        let params = Mockup3DParams {
            surface: MockupSurfaceKind::Cylinder { arc_deg: 135.0, radius_ratio: 0.70, vertical_curve: 0.05 },
            camera: Camera3DParams { pitch_deg: 12.0, yaw_deg: -18.0, distance: 1.12, ..Default::default() },
            cast_shadow: true,
            preview_stride: 2,
            ..Default::default()
        };
        let out = render_mockup_3d(&src, &params);
        assert_eq!((out.width, out.height), (1920, 1080));
        assert!(out.get(960, 540)[3] > 0.8);
        assert!(out.get(4, 4)[3] < 0.05);
    }
}
