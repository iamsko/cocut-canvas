//! 10. Isometric & Axonometric Projection Grid + One-Click Plane Snap:
//! Exact 30° isometric / dimetric / trimetric affine transforms (`IsoPlane`: `Left`, `Right`, `Top`)
//! snapping any 2D vector path onto 3D isometric faces + grid generator.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use super::geom2d::{Rect2D, Transform2D, Vec2D};

/// Axonometric projection family.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum AxonometricMode {
    /// Standard 30° / 30° isometric projection.
    Isometric,
    /// Dimetric projection with custom left/right ground angles (degrees).
    Dimetric { left_deg: f64, right_deg: f64 },
    /// Trimetric projection with independent left/right angles and per-axis foreshortening scales.
    Trimetric { left_deg: f64, right_deg: f64, scale_x: f64, scale_y: f64, scale_z: f64 },
}

/// Target 3D axonometric face plane for one-click snapping.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum IsoPlane {
    Top,
    Left,
    Right,
}

/// Basis vectors `(axis_x, axis_y, axis_z)` in 2D screen space (Y-down).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AxonometricBasis {
    pub x_axis: Vec2D,
    pub y_axis: Vec2D,
    pub z_axis: Vec2D,
}

/// Compute exact 2D screen-space basis vectors for `mode`.
pub fn basis_for_mode(mode: AxonometricMode) -> AxonometricBasis {
    let (left_deg, right_deg, sx, sy, sz) = match mode {
        AxonometricMode::Isometric => (30.0, 30.0, 1.0, 1.0, 1.0),
        AxonometricMode::Dimetric { left_deg, right_deg } => (left_deg.clamp(5.0, 75.0), right_deg.clamp(5.0, 75.0), 1.0, 1.0, 1.0),
        AxonometricMode::Trimetric { left_deg, right_deg, scale_x, scale_y, scale_z } => (
            left_deg.clamp(5.0, 75.0),
            right_deg.clamp(5.0, 75.0),
            scale_x.abs().clamp(0.1, 4.0),
            scale_y.abs().clamp(0.1, 4.0),
            scale_z.abs().clamp(0.1, 4.0),
        ),
    };
    let (sr, cr) = right_deg.to_radians().sin_cos();
    let (sl, cl) = left_deg.to_radians().sin_cos();
    // Right-downward X axis, left-downward Y axis, upward (-Y) Z axis.
    AxonometricBasis {
        x_axis: Vec2D::new(cr * sx, sr * sx),
        y_axis: Vec2D::new(-cl * sy, sl * sy),
        z_axis: Vec2D::new(0.0, -sz),
    }
}

/// Project a 3D point `(x, y, z)` onto 2D document coordinates around `origin`.
pub fn project_3d(mode: AxonometricMode, origin: Vec2D, x: f64, y: f64, z: f64) -> Vec2D {
    let b = basis_for_mode(mode);
    Vec2D::new(
        origin.x + b.x_axis.x * x + b.y_axis.x * y + b.z_axis.x * z,
        origin.y + b.x_axis.y * x + b.y_axis.y * y + b.z_axis.y * z,
    )
}

/// Exact 2D affine transform snapping flat 2D artwork (relative to `origin`) onto `plane`.
pub fn plane_transform(mode: AxonometricMode, plane: IsoPlane, origin: Vec2D) -> Transform2D {
    let b = basis_for_mode(mode);
    let (u_vec, v_vec) = match plane {
        IsoPlane::Top => (b.x_axis, b.y_axis),
        IsoPlane::Left => (b.x_axis, Vec2D::new(0.0, -b.z_axis.y)),
        IsoPlane::Right => (b.y_axis.scale(-1.0), Vec2D::new(0.0, -b.z_axis.y)),
    };
    let linear = Transform2D::new(u_vec.x, u_vec.y, v_vec.x, v_vec.y, 0.0, 0.0);
    Transform2D::translate(origin.x, origin.y)
        .then_from(linear)
        .then_from(Transform2D::translate(-origin.x, -origin.y))
}

/// Exact inverse affine transform mapping artwork on `plane` back to flat 2D space.
pub fn plane_inverse_transform(mode: AxonometricMode, plane: IsoPlane, origin: Vec2D) -> Option<Transform2D> {
    plane_transform(mode, plane, origin).inverse()
}

/// Snap a 2D polygon onto an isometric/axonometric plane.
pub fn snap_polygon_to_plane(poly: &[Vec2D], mode: AxonometricMode, plane: IsoPlane, origin: Vec2D) -> Vec<Vec2D> {
    let xf = plane_transform(mode, plane, origin);
    poly.iter().map(|&p| xf.apply(p)).collect()
}

/// Unsnap a projected polygon from `plane` back to flat 2D space.
pub fn unsnap_polygon_from_plane(poly: &[Vec2D], mode: AxonometricMode, plane: IsoPlane, origin: Vec2D) -> Option<Vec<Vec2D>> {
    let inv = plane_inverse_transform(mode, plane, origin)?;
    Some(poly.iter().map(|&p| inv.apply(p)).collect())
}

/// One line segment on an axonometric grid.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GridLine {
    pub start: Vec2D,
    pub end: Vec2D,
    pub axis: u8,
}

/// Generated axonometric grid lines and SVG path.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct IsoGrid {
    pub lines: Vec<GridLine>,
    pub svg_path: String,
}

/// Generate a crisp 3-axis isometric/axonometric grid covering `bounds` at `spacing`.
pub fn generate_iso_grid(mode: AxonometricMode, bounds: Rect2D, spacing: f64, origin: Vec2D) -> IsoGrid {
    let b = basis_for_mode(mode);
    let step = spacing.abs().max(4.0);
    let span = bounds.width.hypot(bounds.height).max(step * 4.0);
    let count = ((span / step).ceil() as i32).clamp(2, 64);

    let mut lines = Vec::new();
    let mut svg = String::new();

    // Axis 0: vertical lines
    for i in -count..=count {
        let x = origin.x + f64::from(i) * step * b.x_axis.x.abs().max(0.25);
        if x < bounds.x - step || x > bounds.max_x() + step {
            continue;
        }
        let s = Vec2D::new(x, bounds.y);
        let e = Vec2D::new(x, bounds.max_y());
        lines.push(GridLine { start: s, end: e, axis: 0 });
        let _ = write!(svg, "M{:.2} {:.2} L{:.2} {:.2} ", s.x, s.y, e.x, e.y);
    }

    // Axis 1 (along x_axis) and Axis 2 (along y_axis)
    for (axis_id, dir) in [(1u8, b.x_axis.normalized()), (2u8, b.y_axis.normalized())] {
        let perp = dir.perp_left();
        for i in -count..=count {
            let base = origin.add(perp.scale(f64::from(i) * step));
            let s = base.sub(dir.scale(span));
            let e = base.add(dir.scale(span));
            lines.push(GridLine { start: s, end: e, axis: axis_id });
            let _ = write!(svg, "M{:.2} {:.2} L{:.2} {:.2} ", s.x, s.y, e.x, e.y);
        }
    }

    IsoGrid { lines, svg_path: svg.trim_end().to_owned() }
}
