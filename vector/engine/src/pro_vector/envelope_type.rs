//! 5. Variable Font Axes & Envelope Text Warp:
//! Variable-axis parameter model (`weight`, `width`, `slant`, `optical_size`) + parametric
//! envelope warp deformations (`Arc`, `Flag`, `Wave`, `Bulge`, `Fish`, `PerspectiveQuad`)
//! mapping glyphs/paths cleanly.

use std::f64::consts::{PI, TAU};

use serde::{Deserialize, Serialize};

use super::geom2d::{Rect2D, Vec2D, polygon_to_svg_d};

/// OpenType-style variable font axis values.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct VariableFontAxes {
    /// `wght`: `100.0..=900.0` (400 = Regular).
    pub weight: f64,
    /// `wdth`: `50.0..=200.0` (100 = Normal).
    pub width: f64,
    /// `slnt`: `-20.0..=20.0` degrees (0 = Upright).
    pub slant: f64,
    /// `opsz`: `6.0..=144.0` points (14 = Text).
    pub optical_size: f64,
}

impl Default for VariableFontAxes {
    fn default() -> Self {
        Self { weight: 400.0, width: 100.0, slant: 0.0, optical_size: 14.0 }
    }
}

impl VariableFontAxes {
    /// Clamp every axis to valid OpenType variation ranges.
    pub fn clamped(self) -> Self {
        Self {
            weight: self.weight.clamp(100.0, 900.0),
            width: self.width.clamp(50.0, 200.0),
            slant: self.slant.clamp(-20.0, 20.0),
            optical_size: self.optical_size.clamp(6.0, 144.0),
        }
    }

    /// Derived horizontal scale factor from `wdth`.
    pub fn width_scale(self) -> f64 {
        self.clamped().width / 100.0
    }

    /// Derived horizontal shear tangent from `slnt` (negative slant leans top right in Y-down).
    pub fn slant_shear(self) -> f64 {
        (-self.clamped().slant).to_radians().tan()
    }

    /// Derived normalized stem bolding factor (`-0.75..=1.25`).
    pub fn stem_delta(self) -> f64 {
        (self.clamped().weight - 400.0) / 400.0
    }

    /// Derived optical tracking / contrast compensation factor.
    pub fn optical_contrast(self) -> f64 {
        let o = self.clamped().optical_size;
        (o / 14.0).ln().clamp(-1.0, 2.5)
    }

    /// Map a point inside `bounds` through the variable-font width, slant, and optical-size adjustments.
    pub fn apply_to_point(self, p: Vec2D, bounds: Rect2D) -> Vec2D {
        let c = bounds.center();
        let rel_x = p.x - c.x;
        let rel_y = p.y - c.y;
        let sx = self.width_scale();
        let shear = self.slant_shear();
        // Optical size gently opens smaller sizes horizontally for legibility.
        let opsz_wide = 1.0 - 0.03 * self.optical_contrast().clamp(-1.0, 1.0);
        let nx = c.x + rel_x * sx * opsz_wide + rel_y * shear;
        let ny = c.y + rel_y;
        Vec2D::new(nx, ny)
    }
}

/// Parametric envelope warp presets.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum EnvelopePreset {
    Arc { bend: f64 },
    Flag { amplitude: f64, cycles: f64 },
    Wave { amplitude: f64, cycles: f64 },
    Bulge { bend: f64 },
    Fish { bend: f64 },
    PerspectiveQuad { top_left: Vec2D, top_right: Vec2D, bottom_right: Vec2D, bottom_left: Vec2D },
}

/// Full configuration for envelope text/path warping.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct EnvelopeWarpConfig {
    pub preset: EnvelopePreset,
    /// Horizontal perspective/taper distortion (`-1.0..=1.0`).
    pub horizontal_distortion: f64,
    /// Vertical perspective/taper distortion (`-1.0..=1.0`).
    pub vertical_distortion: f64,
    /// Subdivisions per straight edge before warping (`1..=16`).
    pub subdivide_steps: usize,
}

impl Default for EnvelopeWarpConfig {
    fn default() -> Self {
        Self {
            preset: EnvelopePreset::Arc { bend: 0.35 },
            horizontal_distortion: 0.0,
            vertical_distortion: 0.0,
            subdivide_steps: 6,
        }
    }
}

/// Warped output polygons and SVG path data.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EnvelopeWarpResult {
    pub polygons: Vec<Vec<Vec2D>>,
    pub svg_paths: Vec<String>,
    pub bounds: Rect2D,
}

/// Bilinearly / projectively map normalized `(u, v) in [0, 1]^2` into a quad.
fn map_perspective_quad(u: f64, v: f64, tl: Vec2D, tr: Vec2D, br: Vec2D, bl: Vec2D) -> Vec2D {
    let top = tl.lerp(tr, u);
    let bot = bl.lerp(br, u);
    top.lerp(bot, v)
}

/// Evaluate the warped 2D position of a normalized `(u, v)` coordinate within `bounds`.
pub fn warp_uv(u: f64, v: f64, bounds: Rect2D, config: &EnvelopeWarpConfig) -> Vec2D {
    let u = u.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    let hd = config.horizontal_distortion.clamp(-0.9, 0.9);
    let vd = config.vertical_distortion.clamp(-0.9, 0.9);

    // Pre-apply horizontal/vertical taper distortions cleanly around center.
    let v_scaled = 0.5 + (v - 0.5) * (1.0 + hd * (2.0 * u - 1.0));
    let u_scaled = 0.5 + (u - 0.5) * (1.0 + vd * (2.0 * v - 1.0));

    let base_x = bounds.x + u_scaled * bounds.width;
    let base_y = bounds.y + v_scaled * bounds.height;
    let w = bounds.width.max(1.0);
    let h = bounds.height.max(1.0);
    let s = 2.0 * u_scaled - 1.0; // -1..1
    let t = 2.0 * v_scaled - 1.0; // -1..1

    match config.preset {
        EnvelopePreset::Arc { bend } => {
            let b = bend.clamp(-1.0, 1.0);
            let lift = -b * h * (1.0 - s * s);
            Vec2D::new(base_x, base_y + lift)
        }
        EnvelopePreset::Flag { amplitude, cycles } => {
            let amp = amplitude.clamp(-1.0, 1.0) * h * 0.5;
            let cyc = cycles.clamp(0.25, 4.0);
            let dy = amp * (u_scaled * TAU * cyc).sin();
            Vec2D::new(base_x, base_y + dy)
        }
        EnvelopePreset::Wave { amplitude, cycles } => {
            let amp = amplitude.clamp(-1.0, 1.0) * h * 0.5;
            let cyc = cycles.clamp(0.25, 4.0);
            let dy = amp * (u_scaled * TAU * cyc).sin() * (1.0 - 0.25 * t.abs());
            let dx = amp * 0.25 * (v_scaled * PI).sin();
            Vec2D::new(base_x + dx, base_y + dy)
        }
        EnvelopePreset::Bulge { bend } => {
            let b = bend.clamp(-1.0, 1.0);
            let envelope = 1.0 + b * (1.0 - s * s);
            let cy = bounds.y + h * 0.5;
            let dy = (base_y - cy) * envelope;
            Vec2D::new(base_x, cy + dy)
        }
        EnvelopePreset::Fish { bend } => {
            let b = bend.clamp(-1.0, 1.0);
            let envelope = 1.0 + b * (u_scaled * TAU).sin();
            let cy = bounds.y + h * 0.5;
            let dy = (base_y - cy) * envelope;
            let dx = (base_x - (bounds.x + w * 0.5)) * (1.0 + 0.1 * b * (1.0 - t * t));
            Vec2D::new(bounds.x + w * 0.5 + dx, cy + dy)
        }
        EnvelopePreset::PerspectiveQuad { top_left, top_right, bottom_right, bottom_left } => {
            map_perspective_quad(u_scaled, v_scaled, top_left, top_right, bottom_right, bottom_left)
        }
    }
}

fn subdivide_polygon(poly: &[Vec2D], steps: usize, closed: bool) -> Vec<Vec2D> {
    let n = poly.len();
    if n < 2 || steps <= 1 {
        return poly.to_vec();
    }
    let edge_count = if closed { n } else { n - 1 };
    let mut out = Vec::with_capacity(edge_count * steps + 1);
    for i in 0..edge_count {
        let a = poly[i];
        let b = poly[(i + 1) % n];
        for s in 0..steps {
            let t = (s as f64) / (steps as f64);
            out.push(a.lerp(b, t));
        }
    }
    if !closed {
        if let Some(&last) = poly.last() {
            out.push(last);
        }
    }
    out
}

/// Apply variable font axes and envelope warp to a collection of glyph/vector polygons.
pub fn warp_polygons(
    polygons: &[Vec<Vec2D>],
    axes: VariableFontAxes,
    config: &EnvelopeWarpConfig,
    closed: bool,
) -> EnvelopeWarpResult {
    let all_src: Vec<Vec2D> = polygons.iter().flat_map(|p| p.iter().copied()).collect();
    let src_bounds = Rect2D::from_points(&all_src);
    let steps = config.subdivide_steps.clamp(1, 16);

    let mut axes_polys = Vec::with_capacity(polygons.len());
    for poly in polygons {
        let sub = subdivide_polygon(poly, steps, closed);
        let mapped: Vec<Vec2D> = sub.into_iter().map(|p| axes.apply_to_point(p, src_bounds)).collect();
        axes_polys.push(mapped);
    }

    let all_axes: Vec<Vec2D> = axes_polys.iter().flat_map(|p| p.iter().copied()).collect();
    let warp_bounds = Rect2D::from_points(&all_axes);
    let inv_w = if warp_bounds.width.abs() > 1e-9 { 1.0 / warp_bounds.width } else { 0.0 };
    let inv_h = if warp_bounds.height.abs() > 1e-9 { 1.0 / warp_bounds.height } else { 0.0 };

    let mut out_polys = Vec::with_capacity(axes_polys.len());
    let mut svg_paths = Vec::with_capacity(axes_polys.len());
    for poly in &axes_polys {
        let warped: Vec<Vec2D> = poly
            .iter()
            .map(|p| {
                let u = (p.x - warp_bounds.x) * inv_w;
                let v = (p.y - warp_bounds.y) * inv_h;
                warp_uv(u, v, warp_bounds, config)
            })
            .collect();
        svg_paths.push(polygon_to_svg_d(&warped, closed));
        out_polys.push(warped);
    }

    let all_out: Vec<Vec2D> = out_polys.iter().flat_map(|p| p.iter().copied()).collect();
    let bounds = Rect2D::from_points(&all_out);
    EnvelopeWarpResult { polygons: out_polys, svg_paths, bounds }
}
