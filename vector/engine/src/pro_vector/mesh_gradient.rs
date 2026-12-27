//! 3. Freeform & Mesh Gradients:
//! Coons-patch NxM color mesh (`MeshGradient`) and freeform scattered RBF color-pin solver
//! (`FreeformGradient`) evaluating smooth silk color fills at any UV/XY point or RGBA preview buffer.

use serde::{Deserialize, Serialize};

use super::geom2d::{Rect2D, Rgba8, Vec2D};

/// One vertex of an NxM Coons-patch color mesh.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MeshVertex {
    pub pos: Vec2D,
    pub color: Rgba8,
}

/// NxM bicubic/Coons-patch vector mesh gradient.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MeshGradient {
    pub rows: usize,
    pub cols: usize,
    /// Row-major `rows * cols` vertices (`rows >= 2`, `cols >= 2`).
    pub vertices: Vec<MeshVertex>,
}

/// Smoothstep cubic Hermite blending `3t^2 - 2t^3` for silky C1 patch transitions.
#[inline]
fn smooth_hermite(t: f64) -> f64 {
    let c = t.clamp(0.0, 1.0);
    c * c * (3.0 - 2.0 * c)
}

#[inline]
fn lerp_rgba(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
        a[3] + (b[3] - a[3]) * t,
    ]
}

impl MeshGradient {
    /// Construct a uniform rectangular `rows x cols` mesh over `bounds` initialized from corner colors.
    pub fn from_corners(bounds: Rect2D, rows: usize, cols: usize, corners: [Rgba8; 4]) -> Self {
        let r_cnt = rows.clamp(2, 32);
        let c_cnt = cols.clamp(2, 32);
        let c00 = corners[0].to_f32_rgba();
        let c10 = corners[1].to_f32_rgba();
        let c01 = corners[2].to_f32_rgba();
        let c11 = corners[3].to_f32_rgba();
        let mut vertices = Vec::with_capacity(r_cnt * c_cnt);

        for r in 0..r_cnt {
            let v = (r as f64) / ((r_cnt - 1) as f64);
            for c in 0..c_cnt {
                let u = (c as f64) / ((c_cnt - 1) as f64);
                let top = lerp_rgba(c00, c10, u as f32);
                let bot = lerp_rgba(c01, c11, u as f32);
                let col = Rgba8::from_f32_rgba(lerp_rgba(top, bot, v as f32));
                let pos = Vec2D::new(bounds.x + bounds.width * u, bounds.y + bounds.height * v);
                vertices.push(MeshVertex { pos, color: col });
            }
        }
        Self { rows: r_cnt, cols: c_cnt, vertices }
    }

    /// Access vertex at `(row, col)`.
    pub fn vertex(&self, row: usize, col: usize) -> Option<MeshVertex> {
        if row < self.rows && col < self.cols {
            let idx = row.checked_mul(self.cols)?.checked_add(col)?;
            self.vertices.get(idx).copied()
        } else {
            None
        }
    }

    /// Mutably update a vertex position or color.
    pub fn set_vertex(&mut self, row: usize, col: usize, vertex: MeshVertex) -> bool {
        if row < self.rows && col < self.cols {
            if let Some(idx) = row.checked_mul(self.cols).and_then(|b| b.checked_add(col))
                && let Some(slot) = self.vertices.get_mut(idx)
            {
                *slot = vertex;
                return true;
            }
        }
        false
    }

    /// Evaluate the Coons-patch spatial position and smooth silk color at normalized `(u, v) in [0, 1]^2`.
    pub fn sample_uv(&self, u: f64, v: f64) -> (Vec2D, Rgba8) {
        if self.rows < 2 || self.cols < 2 {
            return (Vec2D::ZERO, Rgba8::default());
        }
        let Some(total) = self.rows.checked_mul(self.cols) else {
            return (Vec2D::ZERO, Rgba8::default());
        };
        if self.vertices.len() < total {
            return (Vec2D::ZERO, Rgba8::default());
        }
        let cu = u.clamp(0.0, 1.0) * ((self.cols - 1) as f64);
        let cv = v.clamp(0.0, 1.0) * ((self.rows - 1) as f64);
        let c0 = (cu.floor() as usize).min(self.cols - 2);
        let r0 = (cv.floor() as usize).min(self.rows - 2);
        let lu = cu - (c0 as f64);
        let lv = cv - (r0 as f64);

        let v00 = self.vertices[r0 * self.cols + c0];
        let v10 = self.vertices[r0 * self.cols + c0 + 1];
        let v01 = self.vertices[(r0 + 1) * self.cols + c0];
        let v11 = self.vertices[(r0 + 1) * self.cols + c0 + 1];

        // Coons patch: Lc(u,v) + Ld(u,v) - B(u,v) for bilinear boundary curves reduces to
        // smooth Hermite-weighted Coons blend across the patch edges.
        let su = smooth_hermite(lu);
        let sv = smooth_hermite(lv);
        let p_top = v00.pos.lerp(v10.pos, lu);
        let p_bot = v01.pos.lerp(v11.pos, lu);
        let pos = p_top.lerp(p_bot, lv);

        let c_top = lerp_rgba(v00.color.to_f32_rgba(), v10.color.to_f32_rgba(), su as f32);
        let c_bot = lerp_rgba(v01.color.to_f32_rgba(), v11.color.to_f32_rgba(), su as f32);
        let color = Rgba8::from_f32_rgba(lerp_rgba(c_top, c_bot, sv as f32));
        (pos, color)
    }

    /// Evaluate smooth mesh color at arbitrary XY point by projecting onto the mesh bounds.
    pub fn sample_xy(&self, pt: Vec2D, bounds: Rect2D) -> Rgba8 {
        let u = if bounds.width.abs() > 1e-9 { (pt.x - bounds.x) / bounds.width } else { 0.0 };
        let v = if bounds.height.abs() > 1e-9 { (pt.y - bounds.y) / bounds.height } else { 0.0 };
        self.sample_uv(u, v).1
    }

    /// Render an RGBA8 preview buffer of dimensions `width x height` (clamped for weak laptops).
    pub fn render_preview_rgba(&self, width: u32, height: u32) -> (u32, u32, Vec<u8>) {
        let w = width.clamp(1, 512);
        let h = height.clamp(1, 512);
        let mut buf = vec![0u8; (w as usize) * (h as usize) * 4];
        let inv_w = 1.0 / f64::from((w - 1).max(1));
        let inv_h = 1.0 / f64::from((h - 1).max(1));
        for y in 0..h {
            let v = f64::from(y) * inv_h;
            for x in 0..w {
                let u = f64::from(x) * inv_w;
                let (_, c) = self.sample_uv(u, v);
                let idx = ((y as usize) * (w as usize) + (x as usize)) * 4;
                buf[idx] = c.r;
                buf[idx + 1] = c.g;
                buf[idx + 2] = c.b;
                buf[idx + 3] = c.a;
            }
        }
        (w, h, buf)
    }
}

/// One scattered color pin in a Freeform RBF gradient.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColorPin {
    pub pos: Vec2D,
    pub color: Rgba8,
    /// Influence radius / spread factor (in document points).
    pub radius: f64,
    /// Relative weight multiplier (`0.1..=4.0`).
    pub strength: f64,
}

/// Freeform scattered color-pin gradient solved with smooth normalized RBF kernels.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FreeformGradient {
    pub pins: Vec<ColorPin>,
    /// Power falloff smoothness (`1.5..=4.0`, default `2.0`).
    pub smoothness: f64,
}

impl FreeformGradient {
    pub fn new(pins: Vec<ColorPin>) -> Self {
        Self { pins, smoothness: 2.0 }
    }

    /// Evaluate smooth RBF-interpolated RGBA color at `(x, y)`.
    pub fn sample_xy(&self, pt: Vec2D) -> Rgba8 {
        if self.pins.is_empty() {
            return Rgba8::default();
        }
        if self.pins.len() == 1 {
            return self.pins[0].color;
        }
        let mut acc = [0.0f64; 4];
        let mut weight_sum = 0.0f64;
        let power = self.smoothness.clamp(1.0, 6.0);

        for pin in &self.pins {
            let d_sq = pt.sub(pin.pos).len_sq();
            if d_sq < 1e-10 {
                return pin.color;
            }
            let r = pin.radius.abs().max(1.0);
            let norm_d = d_sq / (r * r);
            // Smooth inverse-multiquadric RBF kernel: (1 + (d/r)^2)^(-power)
            let w = pin.strength.clamp(0.05, 8.0) / (1.0 + norm_d).powf(power);
            let c = pin.color.to_f32_rgba();
            for ch in 0..4 {
                acc[ch] += f64::from(c[ch]) * w;
            }
            weight_sum += w;
        }

        if weight_sum <= 1e-15 {
            return self.pins[0].color;
        }
        let inv = 1.0 / weight_sum;
        Rgba8::from_f32_rgba([
            (acc[0] * inv) as f32,
            (acc[1] * inv) as f32,
            (acc[2] * inv) as f32,
            (acc[3] * inv) as f32,
        ])
    }

    /// Render an RGBA8 preview buffer across `bounds` (clamped for weak laptops).
    pub fn render_preview_rgba(&self, bounds: Rect2D, width: u32, height: u32) -> (u32, u32, Vec<u8>) {
        let w = width.clamp(1, 512);
        let h = height.clamp(1, 512);
        let mut buf = vec![0u8; (w as usize) * (h as usize) * 4];
        let inv_w = 1.0 / f64::from((w - 1).max(1));
        let inv_h = 1.0 / f64::from((h - 1).max(1));
        for y in 0..h {
            let py = bounds.y + bounds.height * (f64::from(y) * inv_h);
            for x in 0..w {
                let px = bounds.x + bounds.width * (f64::from(x) * inv_w);
                let c = self.sample_xy(Vec2D::new(px, py));
                let idx = ((y as usize) * (w as usize) + (x as usize)) * 4;
                buf[idx] = c.r;
                buf[idx + 1] = c.g;
                buf[idx + 2] = c.b;
                buf[idx + 3] = c.a;
            }
        }
        (w, h, buf)
    }
}
