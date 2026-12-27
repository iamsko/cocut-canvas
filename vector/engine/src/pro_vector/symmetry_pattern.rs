//! 4. Live Symmetry, Radial Repeat & Seamless Pattern Studio:
//! Mirror across 1–16 radial/kaleidoscope axes (`SymmetryConfig`) and generate seamless
//! brick/hex/grid tileable pattern transforms.

use std::f64::consts::TAU;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use super::geom2d::{Transform2D, Vec2D, polygon_to_svg_d};

/// Radial / kaleidoscope symmetry configuration (1..=16 axes).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SymmetryConfig {
    pub center: Vec2D,
    /// Number of symmetry axes (`1..=16`).
    pub axes: u32,
    /// When `true`, mirrors every sector across its bisector (kaleidoscope);
    /// when `false`, performs pure radial rotational repeat.
    pub kaleidoscope: bool,
    /// Global axis rotation in degrees.
    pub rotation_deg: f64,
}

impl Default for SymmetryConfig {
    fn default() -> Self {
        Self { center: Vec2D::ZERO, axes: 6, kaleidoscope: true, rotation_deg: 0.0 }
    }
}

/// Generate all 2D affine transforms for `config` (including the identity original).
pub fn symmetry_transforms(config: &SymmetryConfig) -> Vec<Transform2D> {
    let axes = config.axes.clamp(1, 16);
    let base_rad = config.rotation_deg.to_radians();
    let to_origin = Transform2D::translate(-config.center.x, -config.center.y);
    let back = Transform2D::translate(config.center.x, config.center.y);

    if axes == 1 {
        let mut out = vec![Transform2D::IDENTITY];
        if config.kaleidoscope {
            let mirror = back.then_from(Transform2D::reflect_angle(base_rad)).then_from(to_origin);
            out.push(mirror);
        }
        return out;
    }

    let step = TAU / f64::from(axes);
    let mut out = Vec::with_capacity(if config.kaleidoscope { (axes as usize) * 2 } else { axes as usize });
    for i in 0..axes {
        let ang = step * f64::from(i);
        let rot = back.then_from(Transform2D::rotate(ang)).then_from(to_origin);
        out.push(rot);
        if config.kaleidoscope {
            let axis_ang = base_rad + ang * 0.5;
            let refl = back.then_from(Transform2D::reflect_angle(axis_ang)).then_from(to_origin);
            out.push(refl);
        }
    }
    out
}

/// Apply radial/kaleidoscope symmetry to a slice of polygons.
pub fn apply_symmetry(polygons: &[Vec<Vec2D>], config: &SymmetryConfig) -> Vec<Vec<Vec2D>> {
    let xforms = symmetry_transforms(config);
    let mut out = Vec::with_capacity(polygons.len() * xforms.len());
    for xf in &xforms {
        for poly in polygons {
            let mapped: Vec<Vec2D> = poly.iter().map(|&p| xf.apply(p)).collect();
            out.push(mapped);
        }
    }
    out
}

/// Seamless tileable pattern layout algorithm.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PatternLayout {
    Grid,
    BrickRow { offset_ratio: f64 },
    BrickColumn { offset_ratio: f64 },
    HexRow,
    HexColumn,
}

/// Seamless pattern studio configuration.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PatternConfig {
    pub tile_width: f64,
    pub tile_height: f64,
    pub cols: usize,
    pub rows: usize,
    pub layout: PatternLayout,
    pub scale: f64,
    pub rotation_deg: f64,
}

impl Default for PatternConfig {
    fn default() -> Self {
        Self {
            tile_width: 64.0,
            tile_height: 64.0,
            cols: 4,
            rows: 4,
            layout: PatternLayout::Grid,
            scale: 1.0,
            rotation_deg: 0.0,
        }
    }
}

/// Output of seamless pattern generation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PatternResult {
    pub transforms: Vec<Transform2D>,
    pub instances: Vec<Vec<Vec2D>>,
    pub svg_pattern_def: String,
}

/// Compute seamless tile transforms for `config`.
pub fn pattern_transforms(config: &PatternConfig) -> Vec<Transform2D> {
    let cols = config.cols.clamp(1, 64);
    let rows = config.rows.clamp(1, 64);
    let tw = config.tile_width.abs().max(1.0);
    let th = config.tile_height.abs().max(1.0);
    let scale = if config.scale.is_finite() && config.scale.abs() > 1e-4 { config.scale } else { 1.0 };
    let local = Transform2D::rotate(config.rotation_deg.to_radians()).then_from(Transform2D::scale(scale, scale));

    let mut out = Vec::with_capacity(cols * rows);
    for r in 0..rows {
        for c in 0..cols {
            let (dx, dy) = tile_offset(r, c, tw, th, config.layout);
            out.push(Transform2D::translate(dx, dy).then_from(local));
        }
    }
    out
}

fn tile_offset(row: usize, col: usize, tw: f64, th: f64, layout: PatternLayout) -> (f64, f64) {
    let rf = row as f64;
    let cf = col as f64;
    match layout {
        PatternLayout::Grid => (cf * tw, rf * th),
        PatternLayout::BrickRow { offset_ratio } => {
            let shift = if row % 2 == 1 { tw * offset_ratio.clamp(-1.0, 1.0) } else { 0.0 };
            (cf * tw + shift, rf * th)
        }
        PatternLayout::BrickColumn { offset_ratio } => {
            let shift = if col % 2 == 1 { th * offset_ratio.clamp(-1.0, 1.0) } else { 0.0 };
            (cf * tw, rf * th + shift)
        }
        PatternLayout::HexRow => {
            let shift = if row % 2 == 1 { tw * 0.5 } else { 0.0 };
            (cf * tw + shift, rf * th * 0.75)
        }
        PatternLayout::HexColumn => {
            let shift = if col % 2 == 1 { th * 0.5 } else { 0.0 };
            (cf * tw * 0.75, rf * th + shift)
        }
    }
}

/// Generate tiled polygons and a standalone SVG `<pattern>` definition.
pub fn generate_pattern(tile_polygons: &[Vec<Vec2D>], config: &PatternConfig, pattern_id: &str) -> PatternResult {
    let transforms = pattern_transforms(config);
    let mut instances = Vec::with_capacity(transforms.len() * tile_polygons.len());
    for xf in &transforms {
        for poly in tile_polygons {
            instances.push(poly.iter().map(|&p| xf.apply(p)).collect());
        }
    }

    let tw = config.tile_width.abs().max(1.0);
    let th = config.tile_height.abs().max(1.0);
    let safe_id = if pattern_id.trim().is_empty() { "cocut-pattern" } else { pattern_id.trim() };
    let mut svg = String::new();
    let _ = write!(svg, "<pattern id=\"{safe_id}\" width=\"{tw:.2}\" height=\"{th:.2}\" patternUnits=\"userSpaceOnUse\">");
    for poly in tile_polygons {
        let d = polygon_to_svg_d(poly, true);
        let _ = write!(svg, "<path d=\"{d}\"/>");
    }
    svg.push_str("</pattern>");

    PatternResult { transforms, instances, svg_pattern_def: svg }
}
