//! Vanishing-Point Perspective Plane Painting, Stamping & Cloning.
//!
//! Defines 1-, 2-, and 3-point perspective planes via 4-corner quads (`[TL, TR, BR, BL]`) and
//! exact projective homographies (`crate::transform::Homography`), letting users and AI agents
//! stamp graphics, paint perspective-foreshortened brush strokes, or clone texture seamlessly
//! across tilted walls, floors, screens, and product surfaces.

use photocraft_geom::Rect;
use photocraft_raster::{AllocationError, Surface};
use serde::{Deserialize, Serialize};

use crate::pro_photo::{RgbaBuffer, smoothstep, source_over};
use crate::transform::Homography;

/// Perspective system classification for a plane or multi-plane scene.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum PerspectiveMode {
    OnePoint,
    #[default]
    TwoPoint,
    ThreePoint,
}

impl PerspectiveMode {
    pub fn from_id(s: &str) -> Option<Self> {
        let norm: String = s.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect();
        match norm.as_str() {
            "1" | "1pt" | "onepoint" => Some(Self::OnePoint),
            "2" | "2pt" | "twopoint" => Some(Self::TwoPoint),
            "3" | "3pt" | "threepoint" => Some(Self::ThreePoint),
            _ => None,
        }
    }
}

/// 4-corner perspective plane in document pixel space (`[TL, TR, BR, BL]`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PerspectivePlane {
    #[serde(default = "default_plane_name")]
    pub name: String,
    pub corners: [[f64; 2]; 4],
    #[serde(default)]
    pub mode: PerspectiveMode,
}

fn default_plane_name() -> String { "Wall Plane".to_string() }

impl PerspectivePlane {
    /// Forward homography mapping normalized plane UV `[0..1] × [0..1]` -> document pixels `(x, y)`.
    pub fn plane_to_doc(&self) -> Option<Homography> {
        let h = Homography::rect_to_quad([0.0, 0.0, 1.0, 1.0], self.corners)?;
        let _ = h.inverse()?;
        Some(h)
    }

    /// Inverse homography mapping document pixels `(x, y)` -> normalized plane UV `(u, v)`.
    pub fn doc_to_plane(&self) -> Option<Homography> {
        self.plane_to_doc()?.inverse()
    }

    /// Project a plane UV point `(u, v)` into document pixel coordinates.
    pub fn project_uv(&self, u: f64, v: f64) -> Option<[f64; 2]> {
        let h = self.plane_to_doc()?;
        let w = h.w(u, v);
        if !w.is_finite() || w.abs() < 1e-9 {
            return None;
        }
        let (x, y) = h.apply(u, v);
        if x.is_finite() && y.is_finite() { Some([x, y]) } else { None }
    }

    /// Unproject a document pixel `(x, y)` back into plane UV `(u, v)`.
    pub fn unproject_doc(&self, x: f64, y: f64) -> Option<[f64; 2]> {
        let inv = self.doc_to_plane()?;
        let w = inv.w(x, y);
        if !w.is_finite() || w.abs() < 1e-9 {
            return None;
        }
        let (u, v) = inv.apply(x, y);
        if u.is_finite() && v.is_finite() { Some([u, v]) } else { None }
    }

    /// Compute `(horizontal_vp, vertical_vp)` from intersections of opposite quad edges.
    /// Returns `None` for an axis when opposite edges are parallel (vanishing point at infinity).
    pub fn vanishing_points(&self) -> (Option<[f64; 2]>, Option<[f64; 2]>) {
        let [tl, tr, br, bl] = self.corners;
        let vp_h = intersect_lines(tl, tr, bl, br);
        let vp_v = intersect_lines(tl, bl, tr, br);
        (vp_h, vp_v)
    }

    /// Document-space integer bounding box clamped to `[0, doc_w) × [0, doc_h)`.
    pub fn doc_bounds(&self, doc_w: usize, doc_h: usize) -> (usize, usize, usize, usize) {
        let mut x0 = f64::MAX;
        let mut y0 = f64::MAX;
        let mut x1 = f64::MIN;
        let mut y1 = f64::MIN;
        for [cx, cy] in self.corners {
            x0 = x0.min(cx);
            y0 = y0.min(cy);
            x1 = x1.max(cx);
            y1 = y1.max(cy);
        }
        let ix0 = x0.floor().max(0.0).min(doc_w as f64) as usize;
        let iy0 = y0.floor().max(0.0).min(doc_h as f64) as usize;
        let ix1 = x1.ceil().max(0.0).min(doc_w as f64) as usize;
        let iy1 = y1.ceil().max(0.0).min(doc_h as f64) as usize;
        (ix0, iy0, ix1, iy1)
    }
}

/// Line-line intersection between `(p1 -> p2)` and `(p3 -> p4)`.
fn intersect_lines(p1: [f64; 2], p2: [f64; 2], p3: [f64; 2], p4: [f64; 2]) -> Option<[f64; 2]> {
    let x1 = p1[0];
    let y1 = p1[1];
    let x2 = p2[0];
    let y2 = p2[1];
    let x3 = p3[0];
    let y3 = p3[1];
    let x4 = p4[0];
    let y4 = p4[1];
    let denom = (x1 - x2) * (y3 - y4) - (y1 - y2) * (x3 - x4);
    if !denom.is_finite() || denom.abs() < 1e-6 {
        return None;
    }
    let det12 = x1 * y2 - y1 * x2;
    let det34 = x3 * y4 - y3 * x4;
    let px = (det12 * (x3 - x4) - (x1 - x2) * det34) / denom;
    let py = (det12 * (y3 - y4) - (y1 - y2) * det34) / denom;
    if px.is_finite() && py.is_finite() { Some([px, py]) } else { None }
}

/// Perspective-space brush dab specified in normalized plane UV coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlaneBrushStroke {
    pub u: f64,
    pub v: f64,
    /// Radius in plane UV space (`0.005..=0.5`, automatically foreshortens with perspective!).
    pub radius_uv: f64,
    pub color: [f32; 4],
    #[serde(default = "default_hardness")]
    pub hardness: f32,
}

fn default_hardness() -> f32 { 0.75 }

/// Stamp/paste `graphic` onto `canvas` inside `plane` at normalized plane rectangle `uv_rect` (`[u0, v0, u1, v1]`).
pub fn stamp_onto_perspective_plane(
    canvas: &RgbaBuffer,
    graphic: &RgbaBuffer,
    plane: &PerspectivePlane,
    uv_rect: [f64; 4],
    opacity: f32,
) -> RgbaBuffer {
    if canvas.is_empty() || graphic.is_empty() {
        return canvas.clone();
    }
    let Some(inv) = plane.doc_to_plane() else {
        return canvas.clone();
    };
    let [u0, v0, u1, v1] = uv_rect;
    let du = (u1 - u0).max(1e-6);
    let dv = (v1 - v0).max(1e-6);
    let op = opacity.clamp(0.0, 1.0);
    let gw = (graphic.width.saturating_sub(1)) as f32;
    let gh = (graphic.height.saturating_sub(1)) as f32;

    let mut out = canvas.clone();
    let (bx0, by0, bx1, by1) = plane.doc_bounds(canvas.width, canvas.height);

    for y in by0..by1 {
        let yf = y as f64 + 0.5;
        let row = y * canvas.width;
        for x in bx0..bx1 {
            let xf = x as f64 + 0.5;
            let hw = inv.w(xf, yf);
            if !hw.is_finite() || hw.abs() < 1e-7 {
                continue;
            }
            let (u, v) = inv.apply(xf, yf);
            if u < u0 || u > u1 || v < v0 || v > v1 {
                continue;
            }
            let lu = ((u - u0) / du) as f32;
            let lv = ((v - v0) / dv) as f32;
            let mut fg = graphic.sample_bilinear(lu * gw, lv * gh);
            fg[3] *= op;
            if fg[3] > 1e-5 {
                out.pixels[row + x] = source_over(fg, out.pixels[row + x]);
            }
        }
    }
    out
}

/// Paint perspective-foreshortened circular strokes directly on `plane`.
pub fn paint_on_perspective_plane(canvas: &RgbaBuffer, plane: &PerspectivePlane, strokes: &[PlaneBrushStroke]) -> RgbaBuffer {
    if canvas.is_empty() || strokes.is_empty() {
        return canvas.clone();
    }
    let Some(inv) = plane.doc_to_plane() else {
        return canvas.clone();
    };
    let mut out = canvas.clone();
    let (bx0, by0, bx1, by1) = plane.doc_bounds(canvas.width, canvas.height);

    for y in by0..by1 {
        let yf = y as f64 + 0.5;
        let row = y * canvas.width;
        for x in bx0..bx1 {
            let xf = x as f64 + 0.5;
            let hw = inv.w(xf, yf);
            if !hw.is_finite() || hw.abs() < 1e-7 {
                continue;
            }
            let (u, v) = inv.apply(xf, yf);
            if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
                continue;
            }
            for st in strokes {
                let r = st.radius_uv.max(1e-4);
                let d = (u - st.u).hypot(v - st.v);
                if d <= r {
                    let hard = st.hardness.clamp(0.05, 0.99);
                    let edge = 1.0 - smoothstep(hard, 1.0, (d / r) as f32);
                    let fg = [st.color[0], st.color[1], st.color[2], (st.color[3] * edge).clamp(0.0, 1.0)];
                    if fg[3] > 1e-5 {
                        out.pixels[row + x] = source_over(fg, out.pixels[row + x]);
                    }
                }
            }
        }
    }
    out
}

/// Perspective-aware clone stamp: copies pixels from `src_uv` to `dst_uv` on `plane` with automatic
/// projective perspective scaling (smaller when cloning further toward the vanishing point!).
pub fn clone_on_perspective_plane(
    canvas: &RgbaBuffer,
    plane: &PerspectivePlane,
    src_uv: [f64; 2],
    dst_uv: [f64; 2],
    radius_uv: f64,
    opacity: f32,
) -> RgbaBuffer {
    if canvas.is_empty() {
        return canvas.clone();
    }
    let (Some(fwd), Some(inv)) = (plane.plane_to_doc(), plane.doc_to_plane()) else {
        return canvas.clone();
    };
    let r = radius_uv.clamp(0.005, 0.5);
    let op = opacity.clamp(0.0, 1.0);
    let mut out = canvas.clone();
    let (bx0, by0, bx1, by1) = plane.doc_bounds(canvas.width, canvas.height);

    for y in by0..by1 {
        let yf = y as f64 + 0.5;
        let row = y * canvas.width;
        for x in bx0..bx1 {
            let xf = x as f64 + 0.5;
            let hw = inv.w(xf, yf);
            if !hw.is_finite() || hw.abs() < 1e-7 {
                continue;
            }
            let (u, v) = inv.apply(xf, yf);
            let du = u - dst_uv[0];
            let dv = v - dst_uv[1];
            let dist = du.hypot(dv);
            if dist > r {
                continue;
            }
            let su = src_uv[0] + du;
            let sv = src_uv[1] + dv;
            if !(0.0..=1.0).contains(&su) || !(0.0..=1.0).contains(&sv) {
                continue;
            }
            let sw = fwd.w(su, sv);
            if !sw.is_finite() || sw.abs() < 1e-7 {
                continue;
            }
            let (sx, sy) = fwd.apply(su, sv);
            let mut sampled = canvas.sample_bilinear(sx as f32 - 0.5, sy as f32 - 0.5);
            let feather = 1.0 - smoothstep(0.65, 1.0, (dist / r) as f32);
            sampled[3] *= feather * op;
            if sampled[3] > 1e-5 {
                out.pixels[row + x] = source_over(sampled, out.pixels[row + x]);
            }
        }
    }
    out
}

/// Surface wrapper stamping a source surface onto a destination surface via [`PerspectivePlane`].
pub fn stamp_surface_onto_plane(
    canvas: &Surface,
    graphic: &Surface,
    rect: Rect,
    plane: &PerspectivePlane,
    uv_rect: [f64; 4],
    opacity: f32,
) -> Result<Surface, AllocationError> {
    let cbuf = RgbaBuffer::from_surface(canvas, rect);
    let gbuf = RgbaBuffer::from_surface(graphic, rect);
    let out = stamp_onto_perspective_plane(&cbuf, &gbuf, plane, uv_rect, opacity);
    out.to_surface(canvas.format(), rect)
}

#[cfg(test)]
mod tests {
    use super::{
        PerspectiveMode, PerspectivePlane, PlaneBrushStroke, clone_on_perspective_plane, paint_on_perspective_plane,
        stamp_onto_perspective_plane,
    };
    use crate::pro_photo::RgbaBuffer;

    #[test]
    fn perspective_plane_homography_round_trips_and_computes_vanishing_point() {
        // Receding wall on the right: left edge tall (y=10..110), right edge shorter (y=35..85).
        let plane = PerspectivePlane {
            name: "Right Wall".into(),
            corners: [[10.0, 10.0], [110.0, 35.0], [110.0, 85.0], [10.0, 110.0]],
            mode: PerspectiveMode::OnePoint,
        };
        let (vp_h, vp_v) = plane.vanishing_points();
        assert!(vp_h.is_some(), "receding horizontal edges must converge to a vanishing point");
        if let Some([vx, vy]) = vp_h {
            assert!((vx - 210.0).abs() < 1e-3 && (vy - 60.0).abs() < 1e-3, "expected VP (210, 60), got ({vx}, {vy})");
        }
        assert!(vp_v.is_none(), "parallel vertical edges have VP at infinity");

        let pt = plane.project_uv(0.4, 0.6);
        assert!(pt.is_some());
        if let Some([x, y]) = pt {
            let back = plane.unproject_doc(x, y);
            assert!(back.is_some());
            if let Some([u, v]) = back {
                assert!((u - 0.4).abs() < 1e-5 && (v - 0.6).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn stamp_paint_and_clone_modify_pixels_inside_perspective_quad() {
        let plane = PerspectivePlane {
            name: "Wall".into(),
            corners: [[16.0, 12.0], [112.0, 28.0], [112.0, 96.0], [16.0, 112.0]],
            mode: PerspectiveMode::TwoPoint,
        };
        let canvas = RgbaBuffer::filled(128, 128, [0.15, 0.15, 0.18, 1.0]);
        let stamp = RgbaBuffer::filled(32, 32, [0.95, 0.25, 0.15, 1.0]);
        let stamped = stamp_onto_perspective_plane(&canvas, &stamp, &plane, [0.1, 0.1, 0.5, 0.5], 1.0);
        // Outside plane stays dark grey; inside stamp UV becomes bright red.
        assert!(stamped.get(4, 4)[0] < 0.2);
        if let Some([sx, sy]) = plane.project_uv(0.3, 0.3) {
            assert!(stamped.get(sx as usize, sy as usize)[0] > 0.85);
        }

        // Paint blue dot in UV (0.75, 0.75), then clone red stamp onto (0.75, 0.3).
        let painted = paint_on_perspective_plane(
            &stamped,
            &plane,
            &[PlaneBrushStroke { u: 0.75, v: 0.75, radius_uv: 0.12, color: [0.1, 0.4, 0.95, 1.0], hardness: 0.8 }],
        );
        if let Some([bx, by]) = plane.project_uv(0.75, 0.75) {
            assert!(painted.get(bx as usize, by as usize)[2] > 0.8);
        }
        let cloned = clone_on_perspective_plane(&painted, &plane, [0.3, 0.3], [0.75, 0.3], 0.12, 1.0);
        if let Some([cx, cy]) = plane.project_uv(0.75, 0.3) {
            assert!(cloned.get(cx as usize, cy as usize)[0] > 0.8);
        }
    }
}
