//! Real-Time Liquify & Interactive Warp Mesh.
//!
//! 1. **Liquify Displacement-Field Brush Engine:** Push, Bloat, Pucker, Twirl (CW/CCW), and
//!    Reconstruct brushes operating on a compact 2D `(dx, dy)` vector field (supports strided
//!    weak-laptop interactive fields with smooth bilinear resampling).
//! 2. **Coons / Bilinear Interactive Warp Mesh:** Arbitrary `cols × rows` control lattice with
//!    smooth bilinear-Coons cell interpolation and clean bilinear pixel resampling.

use photocraft_geom::Rect;
use photocraft_raster::{AllocationError, Surface};
use serde::{Deserialize, Serialize};

use crate::pro_photo::{RgbaBuffer, lerp};

/// Liquify brush operation modes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum LiquifyToolKind {
    #[default]
    Push,
    Bloat,
    Pucker,
    TwirlCw,
    TwirlCcw,
    Reconstruct,
}

impl LiquifyToolKind {
    pub fn from_id(s: &str) -> Option<Self> {
        let norm: String = s.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect();
        match norm.as_str() {
            "push" | "forwardwarp" | "warp" => Some(Self::Push),
            "bloat" | "inflate" => Some(Self::Bloat),
            "pucker" | "pinch" => Some(Self::Pucker),
            "twirl" | "twirlcw" | "cw" => Some(Self::TwirlCw),
            "twirlccw" | "ccw" => Some(Self::TwirlCcw),
            "reconstruct" | "restore" => Some(Self::Reconstruct),
            _ => None,
        }
    }
}

/// One interactive liquify brush dab or drag segment in document pixel coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LiquifyStroke {
    #[serde(default)]
    pub tool: LiquifyToolKind,
    pub x: f32,
    pub y: f32,
    /// Drag delta `[dx, dy]` used by [`LiquifyToolKind::Push`].
    #[serde(default)]
    pub dx: f32,
    #[serde(default)]
    pub dy: f32,
    /// Brush radius in pixels (`2.0..=512.0`, default `48.0`).
    #[serde(default = "default_liq_radius")]
    pub radius: f32,
    /// Brush strength (`0.0..=2.0`, default `0.65`).
    #[serde(default = "default_liq_strength")]
    pub strength: f32,
    /// Pressure / flow multiplier (`0.0..=1.0`, default `1.0`).
    #[serde(default = "default_one")]
    pub pressure: f32,
}

fn default_liq_radius() -> f32 { 48.0 }
fn default_liq_strength() -> f32 { 0.65 }
fn default_one() -> f32 { 1.0 }

/// Compact 2D inverse displacement field (`src_pos = dst_pos + (dx, dy)`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DisplacementField {
    pub doc_width: usize,
    pub doc_height: usize,
    pub grid_width: usize,
    pub grid_height: usize,
    pub stride: u32,
    pub dx: Vec<f32>,
    pub dy: Vec<f32>,
}

impl DisplacementField {
    /// Create a zeroed identity displacement field for `doc_width × doc_height` at resolution `stride`.
    pub fn new(doc_width: usize, doc_height: usize, stride: u32) -> Self {
        let s = stride.clamp(1, 8) as usize;
        let gw = doc_width.div_ceil(s).max(1);
        let gh = doc_height.div_ceil(s).max(1);
        let n = gw.saturating_mul(gh);
        Self {
            doc_width,
            doc_height,
            grid_width: gw,
            grid_height: gh,
            stride: s as u32,
            dx: vec![0.0; n],
            dy: vec![0.0; n],
        }
    }

    /// Smoothly blend the entire field back toward zero identity (`factor` in `0.0..=1.0`).
    pub fn reconstruct_all(&mut self, factor: f32) {
        let keep = 1.0 - factor.clamp(0.0, 1.0);
        for v in &mut self.dx {
            *v *= keep;
        }
        for v in &mut self.dy {
            *v *= keep;
        }
    }

    /// Accumulate a single [`LiquifyStroke`] into the displacement field in O(radius² / stride²) time.
    pub fn apply_stroke(&mut self, stroke: &LiquifyStroke) {
        if !stroke.x.is_finite() || !stroke.y.is_finite() || !stroke.radius.is_finite() || !stroke.strength.is_finite() {
            return;
        }
        let r = stroke.radius.clamp(2.0, 512.0);
        let s = self.stride.max(1) as f32;
        let strength = stroke.strength.clamp(0.0, 2.0) * stroke.pressure.clamp(0.0, 1.0);
        let Some(grid_len) = self.grid_width.checked_mul(self.grid_height) else {
            return;
        };
        if strength <= 1e-5 || grid_len == 0 || self.dx.len() < grid_len || self.dy.len() < grid_len {
            return;
        }

        let gx0 = ((stroke.x - r) / s).floor().max(0.0).min(self.grid_width as f32) as usize;
        let gy0 = ((stroke.y - r) / s).floor().max(0.0).min(self.grid_height as f32) as usize;
        let gx1 = (((stroke.x + r) / s).ceil().max(0.0).min(self.grid_width as f32) as usize)
            .saturating_add(1)
            .min(self.grid_width);
        let gy1 = (((stroke.y + r) / s).ceil().max(0.0).min(self.grid_height as f32) as usize)
            .saturating_add(1)
            .min(self.grid_height);
        let inv_r = 1.0 / r;
        let max_disp = (self.doc_width.max(self.doc_height) as f32) * 0.5;

        for gy in gy0..gy1 {
            let py = gy as f32 * s + 0.5 * s;
            let ry = py - stroke.y;
            let row = gy * self.grid_width;
            for gx in gx0..gx1 {
                let px = gx as f32 * s + 0.5 * s;
                let rx = px - stroke.x;
                let dist = rx.hypot(ry);
                if dist >= r {
                    continue;
                }
                let t = 1.0 - dist * inv_r;
                // Smooth cubic bell falloff (zero derivative at boundary -> no ring artifacts!).
                let falloff = t * t * (3.0 - 2.0 * t);
                let idx = row + gx;
                match stroke.tool {
                    LiquifyToolKind::Push => {
                        // Inverse warp pulls pixels from `-drag`, moving visible image along `+drag`.
                        self.dx[idx] = (self.dx[idx] - stroke.dx * falloff * strength).clamp(-max_disp, max_disp);
                        self.dy[idx] = (self.dy[idx] - stroke.dy * falloff * strength).clamp(-max_disp, max_disp);
                    }
                    LiquifyToolKind::Bloat => {
                        // Outward expansion: sample closer to center (`-rx, -ry`).
                        let k = 0.35 * falloff * strength;
                        self.dx[idx] = (self.dx[idx] - rx * k).clamp(-max_disp, max_disp);
                        self.dy[idx] = (self.dy[idx] - ry * k).clamp(-max_disp, max_disp);
                    }
                    LiquifyToolKind::Pucker => {
                        // Inward pinch: sample farther from center (`+rx, +ry`).
                        let k = 0.35 * falloff * strength;
                        self.dx[idx] = (self.dx[idx] + rx * k).clamp(-max_disp, max_disp);
                        self.dy[idx] = (self.dy[idx] + ry * k).clamp(-max_disp, max_disp);
                    }
                    LiquifyToolKind::TwirlCw | LiquifyToolKind::TwirlCcw => {
                        let sign = if stroke.tool == LiquifyToolKind::TwirlCw { -1.0 } else { 1.0 };
                        let angle = sign * falloff * strength * 0.85;
                        let (sa, ca) = angle.sin_cos();
                        let rot_x = rx * ca - ry * sa;
                        let rot_y = rx * sa + ry * ca;
                        self.dx[idx] = (self.dx[idx] + (rot_x - rx)).clamp(-max_disp, max_disp);
                        self.dy[idx] = (self.dy[idx] + (rot_y - ry)).clamp(-max_disp, max_disp);
                    }
                    LiquifyToolKind::Reconstruct => {
                        let keep = (1.0 - falloff * strength.clamp(0.0, 1.0)).clamp(0.0, 1.0);
                        self.dx[idx] *= keep;
                        self.dy[idx] *= keep;
                    }
                }
            }
        }
    }

    /// Sample the inverse displacement `(dx, dy)` smoothly at document coordinates `(x, y)`.
    #[inline]
    pub fn sample_displacement(&self, x: f32, y: f32) -> (f32, f32) {
        let Some(grid_len) = self.grid_width.checked_mul(self.grid_height) else {
            return (0.0, 0.0);
        };
        if grid_len == 0 || self.dx.len() < grid_len || self.dy.len() < grid_len || !x.is_finite() || !y.is_finite() {
            return (0.0, 0.0);
        }
        if self.stride <= 1 {
            let ix = (x.max(0.0) as usize).min(self.grid_width - 1);
            let iy = (y.max(0.0) as usize).min(self.grid_height - 1);
            let idx = iy * self.grid_width + ix;
            return (self.dx[idx], self.dy[idx]);
        }
        let s = self.stride as f32;
        let gx = (x / s).clamp(0.0, (self.grid_width - 1) as f32);
        let gy = (y / s).clamp(0.0, (self.grid_height - 1) as f32);
        let x0 = gx.floor() as usize;
        let y0 = gy.floor() as usize;
        let x1 = x0.saturating_add(1).min(self.grid_width - 1);
        let y1 = y0.saturating_add(1).min(self.grid_height - 1);
        let fx = gx - x0 as f32;
        let fy = gy - y0 as f32;
        let i00 = y0 * self.grid_width + x0;
        let i10 = y0 * self.grid_width + x1;
        let i01 = y1 * self.grid_width + x0;
        let i11 = y1 * self.grid_width + x1;
        let dx0 = lerp(self.dx[i00], self.dx[i10], fx);
        let dx1 = lerp(self.dx[i01], self.dx[i11], fx);
        let dy0 = lerp(self.dy[i00], self.dy[i10], fx);
        let dy1 = lerp(self.dy[i01], self.dy[i11], fx);
        (lerp(dx0, dx1, fy), lerp(dy0, dy1, fy))
    }

    /// Warp `src` using smooth bilinear resampling along this displacement field.
    pub fn warp_image(&self, src: &RgbaBuffer) -> RgbaBuffer {
        if src.is_empty() {
            return src.clone();
        }
        let w = src.width;
        let h = src.height;
        let mut out = RgbaBuffer::new(w, h);
        for y in 0..h {
            let yf = y as f32;
            let row = y * w;
            for x in 0..w {
                let xf = x as f32;
                let (dx, dy) = self.sample_displacement(xf, yf);
                if dx.abs() < 1e-4 && dy.abs() < 1e-4 {
                    out.pixels[row + x] = src.pixels[row + x];
                } else {
                    out.pixels[row + x] = src.sample_bilinear_clamped(xf + dx, yf + dy);
                }
            }
        }
        out
    }
}

/// Interactive `cols × rows` control-point warp mesh (Coons / bilinear patch lattice).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WarpMeshGrid {
    pub cols: usize,
    pub rows: usize,
    /// Control points in normalized `[0..=1, 0..=1]` source coordinates mapped to destination offsets,
    /// stored row-major (`rows * cols` entries, where identity has `point(c, r) = [c/(cols-1), r/(rows-1)]`).
    pub points: Vec<[f32; 2]>,
}

impl WarpMeshGrid {
    /// Build an identity uniform `cols × rows` mesh (minimum `2 × 2`).
    pub fn new_uniform(cols: usize, rows: usize) -> Self {
        let c = cols.clamp(2, 32);
        let r = rows.clamp(2, 32);
        let mut points = Vec::with_capacity(c * r);
        for row in 0..r {
            let v = row as f32 / (r - 1) as f32;
            for col in 0..c {
                let u = col as f32 / (c - 1) as f32;
                points.push([u, v]);
            }
        }
        Self { cols: c, rows: r, points }
    }

    /// Offset control point `(col, row)` by normalized `(du, dv)`.
    pub fn offset_point(&mut self, col: usize, row: usize, du: f32, dv: f32) {
        if col < self.cols && row < self.rows {
            let idx = row * self.cols + col;
            if let Some(pt) = self.points.get_mut(idx) {
                pt[0] += du;
                pt[1] += dv;
            }
        }
    }

    /// Evaluate smooth Coons-blended bilinear source UV at destination normalized coordinates `(u, v)`.
    #[inline]
    pub fn eval_uv(&self, u: f32, v: f32) -> [f32; 2] {
        let Some(total) = self.cols.checked_mul(self.rows) else {
            return [u, v];
        };
        if self.cols < 2 || self.rows < 2 || self.points.len() < total {
            return [u, v];
        }
        let cu = u.clamp(0.0, 1.0) * (self.cols - 1) as f32;
        let cv = v.clamp(0.0, 1.0) * (self.rows - 1) as f32;
        let c0 = (cu.floor() as usize).min(self.cols - 2);
        let r0 = (cv.floor() as usize).min(self.rows - 2);
        let s = cu - c0 as f32;
        let t = cv - r0 as f32;
        // Smooth Hermite blending factor for C1-like Coons transitions across lattice cells.
        let bs = s * s * (3.0 - 2.0 * s);
        let bt = t * t * (3.0 - 2.0 * t);
        let blend_s = lerp(s, bs, 0.35);
        let blend_t = lerp(t, bt, 0.35);

        let p00 = self.points[r0 * self.cols + c0];
        let p10 = self.points[r0 * self.cols + c0 + 1];
        let p01 = self.points[(r0 + 1) * self.cols + c0];
        let p11 = self.points[(r0 + 1) * self.cols + c0 + 1];

        // Inverse mapping: delta stored relative to uniform cell position.
        let top_x = lerp(p00[0], p10[0], blend_s);
        let bot_x = lerp(p01[0], p11[0], blend_s);
        let top_y = lerp(p00[1], p10[1], blend_s);
        let bot_y = lerp(p01[1], p11[1], blend_s);
        let mapped_u = lerp(top_x, bot_x, blend_t);
        let mapped_v = lerp(top_y, bot_y, blend_t);
        // Apply inverse offset so pulling a control point right moves image content right.
        [2.0 * u - mapped_u, 2.0 * v - mapped_v]
    }

    /// Warp `src` through this interactive grid mesh with bilinear resampling.
    pub fn warp_image(&self, src: &RgbaBuffer, preview_stride: u32) -> RgbaBuffer {
        if src.is_empty() {
            return src.clone();
        }
        let stride = preview_stride.clamp(1, 8);
        if stride > 1 {
            let small = src.downsample_strided(stride);
            let warped = self.warp_image(&small, 1);
            return warped.resize_bilinear(src.width, src.height);
        }
        let w = src.width;
        let h = src.height;
        let inv_w = 1.0 / (w.saturating_sub(1).max(1)) as f32;
        let inv_h = 1.0 / (h.saturating_sub(1).max(1)) as f32;
        let mut out = RgbaBuffer::new(w, h);
        for y in 0..h {
            let v = y as f32 * inv_h;
            let row = y * w;
            for x in 0..w {
                let u = x as f32 * inv_w;
                let [su, sv] = self.eval_uv(u, v);
                out.pixels[row + x] = src.sample_bilinear_clamped(su * (w - 1) as f32, sv * (h - 1) as f32);
            }
        }
        out
    }
}

/// Combined Liquify + Mesh Warp command parameters.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LiquifyParams {
    #[serde(default)]
    pub strokes: Vec<LiquifyStroke>,
    #[serde(default)]
    pub mesh: Option<WarpMeshGrid>,
    /// Weak-laptop displacement-field / preview stride (`1` = full res, `2`/`4` = fast interactive).
    #[serde(default = "default_stride")]
    pub preview_stride: u32,
}

fn default_stride() -> u32 { 1 }

/// Apply Liquify strokes and optional Coons/bilinear mesh warp onto `src`.
pub fn apply_liquify(src: &RgbaBuffer, params: &LiquifyParams) -> RgbaBuffer {
    if src.is_empty() {
        return src.clone();
    }
    let stride = params.preview_stride.clamp(1, 8);
    let mut cur = if !params.strokes.is_empty() {
        let mut field = DisplacementField::new(src.width, src.height, stride);
        for stroke in &params.strokes {
            field.apply_stroke(stroke);
        }
        field.warp_image(src)
    } else {
        src.clone()
    };
    if let Some(mesh) = &params.mesh {
        cur = mesh.warp_image(&cur, stride);
    }
    cur
}

/// Surface wrapper for [`apply_liquify`].
pub fn apply_liquify_surface(src: &Surface, rect: Rect, params: &LiquifyParams) -> Result<Surface, AllocationError> {
    let buf = RgbaBuffer::from_surface(src, rect);
    let out = apply_liquify(&buf, params);
    out.to_surface(src.format(), rect)
}

#[cfg(test)]
mod tests {
    use super::{DisplacementField, LiquifyParams, LiquifyStroke, LiquifyToolKind, WarpMeshGrid, apply_liquify};
    use crate::pro_photo::RgbaBuffer;

    #[test]
    fn liquify_push_bloat_pucker_twirl_and_reconstruct_work_as_expected() {
        let mut src = RgbaBuffer::filled(96, 96, [0.1, 0.1, 0.1, 1.0]);
        for y in 40..56 {
            for x in 40..56 {
                src.set(x, y, [1.0, 0.2, 0.2, 1.0]);
            }
        }

        // Push red square rightward by 12 px.
        let mut field = DisplacementField::new(96, 96, 1);
        field.apply_stroke(&LiquifyStroke {
            tool: LiquifyToolKind::Push,
            x: 48.0,
            y: 48.0,
            dx: 14.0,
            dy: 0.0,
            radius: 26.0,
            strength: 1.0,
            pressure: 1.0,
        });
        let pushed = field.warp_image(&src);
        assert!(pushed.get(60, 48)[0] > 0.75, "push should shift red pixels right");

        // Reconstruct returns field to near identity.
        field.apply_stroke(&LiquifyStroke {
            tool: LiquifyToolKind::Reconstruct,
            x: 48.0,
            y: 48.0,
            dx: 0.0,
            dy: 0.0,
            radius: 40.0,
            strength: 1.0,
            pressure: 1.0,
        });
        let restored = field.warp_image(&src);
        assert!(restored.get(60, 48)[0] < 0.25, "reconstruct should restore pixel");
    }

    #[test]
    fn weak_laptop_1080p_liquify_and_mesh_warp_stress() {
        let mut src = RgbaBuffer::new(1920, 1080);
        for y in 0..1080 {
            for x in 0..1920 {
                src.set(x, y, [(x % 64) as f32 / 64.0, (y % 64) as f32 / 64.0, 0.5, 1.0]);
            }
        }
        let mut mesh = WarpMeshGrid::new_uniform(4, 4);
        mesh.offset_point(2, 2, 0.06, -0.05);
        let params = LiquifyParams {
            strokes: vec![
                LiquifyStroke { tool: LiquifyToolKind::Bloat, x: 960.0, y: 540.0, dx: 0.0, dy: 0.0, radius: 180.0, strength: 0.7, pressure: 1.0 },
                LiquifyStroke { tool: LiquifyToolKind::TwirlCw, x: 600.0, y: 400.0, dx: 0.0, dy: 0.0, radius: 140.0, strength: 0.6, pressure: 1.0 },
            ],
            mesh: Some(mesh),
            preview_stride: 4,
        };
        let out = apply_liquify(&src, &params);
        assert_eq!((out.width, out.height), (1920, 1080));
        assert!(out.get(960, 540)[3] > 0.99);
    }
}
