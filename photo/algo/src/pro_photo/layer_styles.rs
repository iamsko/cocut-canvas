//! Non-Destructive Layer Styles Stack.
//!
//! Editable SDF + separable-blur layer effects engine:
//! - **Bevel & Emboss** (heightfield normals from exact linear-time EDT)
//! - **Multi-Stroke Outlines** (arbitrary ordered stack of Outside / Inside / Center strokes)
//! - **Inner & Outer Glow** (separable Gaussian-approx glow with spread/choke)
//! - **Long 3D Directional Drop Shadow** (extruded directional shadow with smooth tail fade)
//! - **Frosted Glassmorphism** (blurred backdrop + translucent frost tint + crisp specular border + micro-grain)
//! - **Halftone / Risograph Print Textures** (angled dot screen & 2-ink misregistered Risograph)

use photocraft_geom::Rect;
use photocraft_raster::{AllocationError, Surface};
use serde::{Deserialize, Serialize};

use crate::pro_photo::{
    RgbaBuffer, euclidean_distance_field, gaussian_approx_f32, gaussian_approx_rgba, hash2d_f32, lerp, luma, smoothstep, source_over,
};

/// Stroke placement relative to the layer silhouette edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum StrokePosition {
    #[default]
    Outside,
    Inside,
    Center,
}

/// One outline pass in the Multi-Stroke stack.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct StrokeStyle {
    #[serde(default = "default_stroke_width")]
    pub width_px: f32,
    #[serde(default = "default_white")]
    pub color: [f32; 4],
    #[serde(default)]
    pub position: StrokePosition,
    #[serde(default = "default_one")]
    pub opacity: f32,
}

fn default_stroke_width() -> f32 { 4.0 }
fn default_white() -> [f32; 4] { [1.0, 1.0, 1.0, 1.0] }
fn default_one() -> f32 { 1.0 }

impl Default for StrokeStyle {
    fn default() -> Self {
        Self { width_px: 4.0, color: [1.0, 1.0, 1.0, 1.0], position: StrokePosition::Outside, opacity: 1.0 }
    }
}

/// SDF-driven Bevel & Emboss parameters.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct BevelEmbossStyle {
    #[serde(default = "default_bevel_size")]
    pub size_px: f32,
    #[serde(default = "default_bevel_depth")]
    pub depth: f32,
    #[serde(default = "default_bevel_angle")]
    pub angle_deg: f32,
    #[serde(default = "default_bevel_alt")]
    pub altitude_deg: f32,
    #[serde(default = "default_white")]
    pub highlight_color: [f32; 4],
    #[serde(default = "default_black_shadow")]
    pub shadow_color: [f32; 4],
}

fn default_bevel_size() -> f32 { 8.0 }
fn default_bevel_depth() -> f32 { 0.85 }
fn default_bevel_angle() -> f32 { 135.0 }
fn default_bevel_alt() -> f32 { 38.0 }
fn default_black_shadow() -> [f32; 4] { [0.0, 0.0, 0.0, 0.65] }

impl Default for BevelEmbossStyle {
    fn default() -> Self {
        Self {
            size_px: default_bevel_size(),
            depth: default_bevel_depth(),
            angle_deg: default_bevel_angle(),
            altitude_deg: default_bevel_alt(),
            highlight_color: [1.0, 1.0, 1.0, 0.78],
            shadow_color: default_black_shadow(),
        }
    }
}

/// Inner or Outer Glow style parameters.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GlowStyle {
    #[serde(default = "default_glow_radius")]
    pub radius_px: f32,
    #[serde(default = "default_glow_color")]
    pub color: [f32; 4],
    #[serde(default = "default_glow_opacity")]
    pub opacity: f32,
    /// Spread/choke boost (`0.0..=1.0`, default `0.25`).
    #[serde(default = "default_glow_spread")]
    pub spread: f32,
}

fn default_glow_radius() -> f32 { 12.0 }
fn default_glow_color() -> [f32; 4] { [0.25, 0.85, 1.0, 1.0] }
fn default_glow_opacity() -> f32 { 0.80 }
fn default_glow_spread() -> f32 { 0.25 }

impl Default for GlowStyle {
    fn default() -> Self {
        Self { radius_px: 12.0, color: default_glow_color(), opacity: 0.80, spread: 0.25 }
    }
}

/// Long 3D Directional Drop Shadow parameters.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LongShadowStyle {
    #[serde(default = "default_ls_len")]
    pub length_px: u32,
    #[serde(default = "default_ls_angle")]
    pub angle_deg: f32,
    #[serde(default = "default_ls_color")]
    pub color: [f32; 3],
    #[serde(default = "default_ls_op")]
    pub opacity: f32,
    /// Fade factor at the far tail of the shadow (`0.0` = full fade out, `1.0` = solid block).
    #[serde(default = "default_ls_fade")]
    pub fade_end: f32,
}

fn default_ls_len() -> u32 { 36 }
fn default_ls_angle() -> f32 { 45.0 }
fn default_ls_color() -> [f32; 3] { [0.05, 0.06, 0.12] }
fn default_ls_op() -> f32 { 0.65 }
fn default_ls_fade() -> f32 { 0.0 }

impl Default for LongShadowStyle {
    fn default() -> Self {
        Self { length_px: 36, angle_deg: 45.0, color: default_ls_color(), opacity: 0.65, fade_end: 0.0 }
    }
}

/// Frosted Glassmorphism backdrop blur + translucent glass border.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GlassmorphismStyle {
    #[serde(default = "default_glass_blur")]
    pub blur_px: f32,
    #[serde(default = "default_glass_tint")]
    pub tint_color: [f32; 3],
    #[serde(default = "default_glass_tint_op")]
    pub tint_opacity: f32,
    #[serde(default = "default_glass_border")]
    pub border_opacity: f32,
    #[serde(default = "default_glass_noise")]
    pub frost_noise: f32,
}

fn default_glass_blur() -> f32 { 10.0 }
fn default_glass_tint() -> [f32; 3] { [0.95, 0.97, 1.0] }
fn default_glass_tint_op() -> f32 { 0.24 }
fn default_glass_border() -> f32 { 0.48 }
fn default_glass_noise() -> f32 { 0.04 }

impl Default for GlassmorphismStyle {
    fn default() -> Self {
        Self {
            blur_px: 10.0,
            tint_color: default_glass_tint(),
            tint_opacity: 0.24,
            border_opacity: 0.48,
            frost_noise: 0.04,
        }
    }
}

/// Print texture overlay: Halftone dot screen or 2-ink Risograph print.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PrintTextureStyle {
    Halftone {
        #[serde(default = "default_ht_dot")]
        dot_size_px: f32,
        #[serde(default = "default_ht_angle")]
        angle_deg: f32,
        #[serde(default = "default_ht_contrast")]
        contrast: f32,
    },
    Risograph {
        #[serde(default = "default_riso_a")]
        ink_a: [f32; 3],
        #[serde(default = "default_riso_b")]
        ink_b: [f32; 3],
        #[serde(default = "default_riso_off")]
        offset_px: f32,
        #[serde(default = "default_riso_grain")]
        grain: f32,
    },
}

fn default_ht_dot() -> f32 { 6.0 }
fn default_ht_angle() -> f32 { 45.0 }
fn default_ht_contrast() -> f32 { 0.75 }
fn default_riso_a() -> [f32; 3] { [0.96, 0.22, 0.42] }
fn default_riso_b() -> [f32; 3] { [0.10, 0.45, 0.92] }
fn default_riso_off() -> f32 { 2.5 }
fn default_riso_grain() -> f32 { 0.14 }

/// Editable non-destructive stack of studio layer styles.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LayerStyleStack {
    #[serde(default)]
    pub bevel_emboss: Option<BevelEmbossStyle>,
    #[serde(default)]
    pub strokes: Vec<StrokeStyle>,
    #[serde(default)]
    pub inner_glow: Option<GlowStyle>,
    #[serde(default)]
    pub outer_glow: Option<GlowStyle>,
    #[serde(default)]
    pub long_shadow: Option<LongShadowStyle>,
    #[serde(default)]
    pub glassmorphism: Option<GlassmorphismStyle>,
    #[serde(default)]
    pub print_texture: Option<PrintTextureStyle>,
    /// Weak-laptop interactive preview stride (`1` = full res).
    #[serde(default = "default_stride")]
    pub preview_stride: u32,
}

fn default_stride() -> u32 { 1 }

/// Apply an entire [`LayerStyleStack`] cleanly onto `layer` (with optional `backdrop` for glassmorphism).
pub fn apply_layer_styles(layer: &RgbaBuffer, backdrop: Option<&RgbaBuffer>, stack: &LayerStyleStack) -> RgbaBuffer {
    if layer.is_empty() {
        return layer.clone();
    }
    let stride = stack.preview_stride.clamp(1, 8);
    if stride > 1 {
        let small = layer.downsample_strided(stride);
        let small_bg = backdrop.map(|b| b.downsample_strided(stride));
        let mut st = stack.clone();
        st.preview_stride = 1;
        let rendered = apply_layer_styles_full(&small, small_bg.as_ref(), &st);
        return rendered.resize_bilinear(layer.width, layer.height);
    }
    apply_layer_styles_full(layer, backdrop, stack)
}

fn apply_layer_styles_full(layer: &RgbaBuffer, backdrop: Option<&RgbaBuffer>, stack: &LayerStyleStack) -> RgbaBuffer {
    let w = layer.width;
    let h = layer.height;
    let n = w * h;

    let alpha: Vec<f32> = layer.pixels.iter().map(|p| p[3].clamp(0.0, 1.0)).collect();
    let need_sdf = stack.bevel_emboss.is_some() || !stack.strokes.is_empty() || stack.glassmorphism.is_some();

    let (dist_out, dist_in) = if need_sdf {
        let mask_in: Vec<bool> = alpha.iter().map(|&a| a >= 0.5).collect();
        let mask_out: Vec<bool> = mask_in.iter().map(|&b| !b).collect();
        (euclidean_distance_field(&mask_in, w, h), euclidean_distance_field(&mask_out, w, h))
    } else {
        (Vec::new(), Vec::new())
    };

    // Accumulate behind-layer effects (Long 3D Shadow -> Outer Glow -> Outside Strokes).
    let mut behind = RgbaBuffer::new(w, h);

    // 1. Long 3D Directional Drop Shadow.
    if let Some(ls) = stack.long_shadow {
        let len = ls.length_px.clamp(1, 256) as i32;
        let rad = ls.angle_deg.to_radians();
        let dx = rad.cos();
        let dy = rad.sin();
        let op = ls.opacity.clamp(0.0, 1.0);
        let fade_end = ls.fade_end.clamp(0.0, 1.0);
        for y in 0..h {
            let row = y * w;
            for x in 0..w {
                let mut max_a = 0.0f32;
                // Sample along reverse shadow ray; adaptive step keeps 1080p weak-laptop fast.
                let step = if len > 64 { 2 } else { 1 };
                let mut d = step;
                while d <= len {
                    let sx = (x as f32 - dx * d as f32).round() as isize;
                    let sy = (y as f32 - dy * d as f32).round() as isize;
                    if sx < 0 || sy < 0 || sx >= w as isize || sy >= h as isize {
                        break;
                    }
                    let src_a = alpha[sy as usize * w + sx as usize];
                    if src_a > 0.02 {
                        let t = d as f32 / len as f32;
                        let att = lerp(1.0, fade_end, t);
                        max_a = max_a.max(src_a * att);
                        if max_a >= 0.99 {
                            break;
                        }
                    }
                    d += step;
                }
                if max_a > 1e-4 {
                    behind.pixels[row + x] = source_over([ls.color[0], ls.color[1], ls.color[2], (max_a * op).clamp(0.0, 1.0)], behind.pixels[row + x]);
                }
            }
        }
    }

    // 2. Outer Glow.
    if let Some(og) = stack.outer_glow {
        let blurred = gaussian_approx_f32(&alpha, w, h, og.radius_px.clamp(0.5, 64.0) * 0.5);
        let spread = 1.0 + og.spread.clamp(0.0, 1.0) * 2.5;
        let op = og.opacity.clamp(0.0, 1.0) * og.color[3].clamp(0.0, 1.0);
        for i in 0..n {
            let ga = (blurred[i] * spread * op).clamp(0.0, 1.0);
            if ga > 1e-4 {
                behind.pixels[i] = source_over([og.color[0], og.color[1], og.color[2], ga], behind.pixels[i]);
            }
        }
    }

    // 3. Outside strokes (rendered farthest-first so multi-stroke stacks layer cleanly!).
    let mut outside_offset = 0.0f32;
    for st in &stack.strokes {
        if st.position != StrokePosition::Outside || st.width_px <= 0.0 {
            continue;
        }
        let w_end = outside_offset + st.width_px;
        let op = st.opacity.clamp(0.0, 1.0) * st.color[3].clamp(0.0, 1.0);
        for i in 0..n {
            let d = dist_out[i];
            if d > outside_offset - 0.5 && d <= w_end + 0.75 {
                let cov_in = smoothstep(outside_offset - 0.5, outside_offset + 0.5, d);
                let cov_out = smoothstep(w_end + 0.75, w_end - 0.5, d);
                let sa = (cov_in * cov_out * op).clamp(0.0, 1.0);
                if sa > 1e-4 {
                    behind.pixels[i] = source_over([st.color[0], st.color[1], st.color[2], sa], behind.pixels[i]);
                }
            }
        }
        outside_offset = w_end;
    }

    // Prepare styled foreground layer (Glassmorphism -> Layer Fill -> Print Texture -> Bevel -> Inner Glow -> Inside/Center Strokes).
    let mut fg = layer.clone();

    // 4. Frosted Glassmorphism (blurs backdrop inside layer alpha, adds translucent frost + specular rim).
    if let Some(glass) = stack.glassmorphism {
        let blurred_bg = match backdrop {
            Some(bg) if bg.width == w && bg.height == h => gaussian_approx_rgba(bg, glass.blur_px.clamp(0.5, 48.0)),
            Some(bg) => gaussian_approx_rgba(&bg.resize_bilinear(w, h), glass.blur_px.clamp(0.5, 48.0)),
            None => gaussian_approx_rgba(layer, glass.blur_px.clamp(0.5, 48.0)),
        };
        let tint_op = glass.tint_opacity.clamp(0.0, 1.0);
        let border_op = glass.border_opacity.clamp(0.0, 1.0);
        let noise_amt = glass.frost_noise.clamp(0.0, 0.35);
        for y in 0..h {
            let row = y * w;
            for x in 0..w {
                let i = row + x;
                let a = alpha[i];
                if a <= 1e-4 {
                    continue;
                }
                let bgp = blurred_bg.pixels[i];
                let grain = (hash2d_f32(x as i32, y as i32, 4219) - 0.5) * noise_amt;
                let mut col = [
                    (lerp(bgp[0], glass.tint_color[0], tint_op) + grain).clamp(0.0, 1.0),
                    (lerp(bgp[1], glass.tint_color[1], tint_op) + grain).clamp(0.0, 1.0),
                    (lerp(bgp[2], glass.tint_color[2], tint_op) + grain).clamp(0.0, 1.0),
                    a,
                ];
                // Subtle specular frosted glass edge within 2.5px of interior boundary.
                let edge = smoothstep(2.8, 0.5, dist_in[i]) * border_op;
                if edge > 1e-4 {
                    col[0] = (col[0] + edge * (1.0 - col[0])).clamp(0.0, 1.0);
                    col[1] = (col[1] + edge * (1.0 - col[1])).clamp(0.0, 1.0);
                    col[2] = (col[2] + edge * (1.0 - col[2])).clamp(0.0, 1.0);
                }
                fg.pixels[i] = col;
            }
        }
    }

    // 5. Print Texture (Halftone or Risograph).
    if let Some(pt) = stack.print_texture {
        match pt {
            PrintTextureStyle::Halftone { dot_size_px, angle_deg, contrast } => {
                let cell = dot_size_px.clamp(2.0, 32.0);
                let (sa, ca) = angle_deg.to_radians().sin_cos();
                let k = contrast.clamp(0.0, 1.0);
                for y in 0..h {
                    let row = y * w;
                    for x in 0..w {
                        let i = row + x;
                        let p = fg.pixels[i];
                        if p[3] <= 1e-4 {
                            continue;
                        }
                        let rx = (x as f32 * ca - y as f32 * sa) / cell;
                        let ry = (x as f32 * sa + y as f32 * ca) / cell;
                        let fx = rx - rx.floor() - 0.5;
                        let fy = ry - ry.floor() - 0.5;
                        let d = fx.hypot(fy) * 1.414;
                        let lum = luma([p[0], p[1], p[2]]);
                        let dot = smoothstep(d - 0.08, d + 0.08, lum);
                        let shade = lerp(1.0, 0.25 + 0.75 * dot, k);
                        fg.pixels[i] = [(p[0] * shade).clamp(0.0, 1.0), (p[1] * shade).clamp(0.0, 1.0), (p[2] * shade).clamp(0.0, 1.0), p[3]];
                    }
                }
            }
            PrintTextureStyle::Risograph { ink_a, ink_b, offset_px, grain } => {
                let snap = fg.clone();
                let off = offset_px.clamp(-12.0, 12.0);
                let g_amt = grain.clamp(0.0, 0.5);
                for y in 0..h {
                    let row = y * w;
                    for x in 0..w {
                        let i = row + x;
                        let p = snap.pixels[i];
                        if p[3] <= 1e-4 {
                            continue;
                        }
                        let pb = snap.sample_bilinear_clamped(x as f32 + off, y as f32 - off * 0.6);
                        let lum_a = 1.0 - luma([p[0], p[1], p[2]]);
                        let lum_b = 1.0 - luma([pb[0], pb[1], pb[2]]);
                        let noise = (hash2d_f32(x as i32, y as i32, 7717) - 0.5) * g_amt;
                        let paper = [0.96, 0.94, 0.89];
                        // Multiply two Risograph soy inks onto warm cream paper.
                        let mut out_rgb = paper;
                        for c in 0..3 {
                            let ia = lerp(1.0, ink_a[c], (lum_a + noise).clamp(0.0, 1.0));
                            let ib = lerp(1.0, ink_b[c], (lum_b - noise * 0.5).clamp(0.0, 1.0));
                            out_rgb[c] = (paper[c] * ia * ib).clamp(0.0, 1.0);
                        }
                        fg.pixels[i] = [out_rgb[0], out_rgb[1], out_rgb[2], p[3]];
                    }
                }
            }
        }
    }

    // 6. Bevel & Emboss (heightfield from clamped interior EDT).
    if let Some(bev) = stack.bevel_emboss {
        let size = bev.size_px.clamp(1.0, 64.0);
        let depth = bev.depth.clamp(0.0, 3.0);
        let az = bev.angle_deg.to_radians();
        let alt = bev.altitude_deg.clamp(5.0, 85.0).to_radians();
        let lx = az.cos() * alt.cos();
        let ly = -az.sin() * alt.cos();
        let lz = alt.sin();
        let height_at = |x: usize, y: usize| -> f32 { (dist_in[y * w + x] / size).clamp(0.0, 1.0) };

        for y in 0..h {
            let ym = y.saturating_sub(1);
            let yp = (y + 1).min(h - 1);
            let row = y * w;
            for x in 0..w {
                let i = row + x;
                if alpha[i] <= 0.05 || dist_in[i] > size + 1.0 {
                    continue;
                }
                let xm = x.saturating_sub(1);
                let xp = (x + 1).min(w - 1);
                let gx = (height_at(xp, y) - height_at(xm, y)) * depth * 3.0;
                let gy = (height_at(x, yp) - height_at(x, ym)) * depth * 3.0;
                let inv_len = 1.0 / (gx * gx + gy * gy + 1.0).sqrt();
                let nx = -gx * inv_len;
                let ny = -gy * inv_len;
                let nz = inv_len;
                let dot = nx * lx + ny * ly + nz * lz;
                let flat_dot = lz;
                let delta = dot - flat_dot;
                let p = fg.pixels[i];
                if delta > 0.0 {
                    let t = (delta * 1.4 * bev.highlight_color[3]).clamp(0.0, 1.0);
                    fg.pixels[i] = [
                        lerp(p[0], bev.highlight_color[0], t),
                        lerp(p[1], bev.highlight_color[1], t),
                        lerp(p[2], bev.highlight_color[2], t),
                        p[3],
                    ];
                } else {
                    let t = (-delta * 1.4 * bev.shadow_color[3]).clamp(0.0, 1.0);
                    fg.pixels[i] = [
                        lerp(p[0], bev.shadow_color[0], t),
                        lerp(p[1], bev.shadow_color[1], t),
                        lerp(p[2], bev.shadow_color[2], t),
                        p[3],
                    ];
                }
            }
        }
    }

    // 7. Inner Glow (inverted alpha blur masked by layer alpha).
    if let Some(ig) = stack.inner_glow {
        let inv_alpha: Vec<f32> = alpha.iter().map(|&a| 1.0 - a).collect();
        let blurred = gaussian_approx_f32(&inv_alpha, w, h, ig.radius_px.clamp(0.5, 64.0) * 0.5);
        let choke = 1.0 + ig.spread.clamp(0.0, 1.0) * 2.5;
        let op = ig.opacity.clamp(0.0, 1.0) * ig.color[3].clamp(0.0, 1.0);
        for i in 0..n {
            if alpha[i] <= 1e-4 {
                continue;
            }
            let ga = (blurred[i] * choke * op).clamp(0.0, 1.0);
            if ga > 1e-4 {
                let p = fg.pixels[i];
                fg.pixels[i] = [
                    lerp(p[0], ig.color[0], ga),
                    lerp(p[1], ig.color[1], ga),
                    lerp(p[2], ig.color[2], ga),
                    p[3],
                ];
            }
        }
    }

    // Composite FG over Behind, then apply Inside & Center strokes on top.
    let mut out = RgbaBuffer::new(w, h);
    for i in 0..n {
        out.pixels[i] = source_over(fg.pixels[i], behind.pixels[i]);
    }

    let mut inside_offset = 0.0f32;
    for st in &stack.strokes {
        if st.width_px <= 0.0 {
            continue;
        }
        let op = st.opacity.clamp(0.0, 1.0) * st.color[3].clamp(0.0, 1.0);
        match st.position {
            StrokePosition::Inside => {
                let w_end = inside_offset + st.width_px;
                for i in 0..n {
                    let d = dist_in[i];
                    if alpha[i] > 0.05 && d > inside_offset - 0.5 && d <= w_end + 0.75 {
                        let cov_in = smoothstep(inside_offset - 0.5, inside_offset + 0.5, d);
                        let cov_out = smoothstep(w_end + 0.75, w_end - 0.5, d);
                        let sa = (cov_in * cov_out * op * alpha[i]).clamp(0.0, 1.0);
                        if sa > 1e-4 {
                            out.pixels[i] = source_over([st.color[0], st.color[1], st.color[2], sa], out.pixels[i]);
                        }
                    }
                }
                inside_offset = w_end;
            }
            StrokePosition::Center => {
                let half = st.width_px * 0.5;
                for i in 0..n {
                    let sd = dist_out[i].max(dist_in[i]);
                    if sd <= half + 0.75 {
                        let sa = (smoothstep(half + 0.75, half - 0.5, sd) * op).clamp(0.0, 1.0);
                        if sa > 1e-4 {
                            out.pixels[i] = source_over([st.color[0], st.color[1], st.color[2], sa], out.pixels[i]);
                        }
                    }
                }
            }
            StrokePosition::Outside => {}
        }
    }

    out
}

/// Surface wrapper for [`apply_layer_styles`].
pub fn apply_layer_styles_surface(
    layer: &Surface,
    backdrop: Option<&Surface>,
    rect: Rect,
    stack: &LayerStyleStack,
) -> Result<Surface, AllocationError> {
    let lbuf = RgbaBuffer::from_surface(layer, rect);
    let bbuf = backdrop.map(|b| RgbaBuffer::from_surface(b, rect));
    let out = apply_layer_styles(&lbuf, bbuf.as_ref(), stack);
    out.to_surface(layer.format(), rect)
}

#[cfg(test)]
mod tests {
    use super::{
        BevelEmbossStyle, GlassmorphismStyle, GlowStyle, LayerStyleStack, LongShadowStyle, PrintTextureStyle, StrokePosition, StrokeStyle,
        apply_layer_styles,
    };
    use crate::pro_photo::RgbaBuffer;

    #[test]
    fn multi_stroke_bevel_glow_and_long_shadow_expand_coverage_cleanly() {
        let mut layer = RgbaBuffer::new(96, 96);
        for y in 28..68 {
            for x in 28..68 {
                layer.set(x, y, [0.22, 0.52, 0.92, 1.0]);
            }
        }
        let stack = LayerStyleStack {
            bevel_emboss: Some(BevelEmbossStyle::default()),
            strokes: vec![
                StrokeStyle { width_px: 3.0, color: [1.0, 1.0, 1.0, 1.0], position: StrokePosition::Outside, opacity: 1.0 },
                StrokeStyle { width_px: 2.0, color: [1.0, 0.2, 0.4, 1.0], position: StrokePosition::Outside, opacity: 1.0 },
            ],
            inner_glow: Some(GlowStyle::default()),
            outer_glow: Some(GlowStyle { radius_px: 8.0, color: [0.3, 0.9, 1.0, 1.0], opacity: 0.7, spread: 0.2 }),
            long_shadow: Some(LongShadowStyle { length_px: 16, angle_deg: 45.0, ..Default::default() }),
            glassmorphism: None,
            print_texture: Some(PrintTextureStyle::Halftone { dot_size_px: 5.0, angle_deg: 45.0, contrast: 0.5 }),
            preview_stride: 1,
        };
        let out = apply_layer_styles(&layer, None, &stack);
        // Outside stroke pixel (x=26, y=48) is white.
        let s1 = out.get(26, 48);
        assert!(s1[3] > 0.8 && s1[0] > 0.7, "first outside stroke expected: {s1:?}");
        // Long shadow reaches bottom-right of square at (76, 76).
        let sh = out.get(76, 76);
        assert!(sh[3] > 0.1, "long shadow expected at bottom-right: {sh:?}");
    }

    #[test]
    fn glassmorphism_and_risograph_render_finite_pixels() {
        let mut layer = RgbaBuffer::new(64, 64);
        for y in 12..52 {
            for x in 12..52 {
                layer.set(x, y, [0.8, 0.3, 0.4, 1.0]);
            }
        }
        let backdrop = RgbaBuffer::filled(64, 64, [0.15, 0.7, 0.45, 1.0]);
        let glass = apply_layer_styles(
            &layer,
            Some(&backdrop),
            &LayerStyleStack { glassmorphism: Some(GlassmorphismStyle::default()), ..Default::default() },
        );
        assert!(glass.get(32, 32)[1] > 0.6);

        let riso = apply_layer_styles(
            &layer,
            None,
            &LayerStyleStack {
                print_texture: Some(PrintTextureStyle::Risograph {
                    ink_a: [0.95, 0.2, 0.4],
                    ink_b: [0.1, 0.4, 0.9],
                    offset_px: 2.0,
                    grain: 0.1,
                }),
                ..Default::default()
            },
        );
        assert!(riso.pixels.iter().all(|p| p.iter().all(|v| v.is_finite())));
    }
}
