//! 11. Variable-Width Tapered Strokes, Live Corner Rounding & Stacked Offset Paths:
//! Arc-length width profile envelopes (pinch/swell/calligraphy taper), per-vertex circular
//! fillet & chamfer rounding, and miter/round/bevel multi-layer Offset Paths (sticker/esports outlines).

use std::f64::consts::PI;

use serde::{Deserialize, Serialize};

use super::geom2d::{Rgba8, Vec2D, polygon_signed_area, polygon_to_svg_d};

/// Parametric arc-length width profile for variable-width tapered strokes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum WidthProfileKind {
    Uniform,
    TaperBoth,
    TaperStart,
    TaperEnd,
    Pinch { min_factor: f64 },
    Swell { max_factor: f64 },
    Calligraphy { angle_deg: f64, flatness: f64 },
    Custom { stops: Vec<(f64, f64)> },
}

/// Evaluate relative width multiplier in `0.0..=3.0` at normalized arc length `t in [0, 1]`.
pub fn evaluate_width_profile(profile: &WidthProfileKind, t: f64, tangent: Vec2D) -> f64 {
    let s = t.clamp(0.0, 1.0);
    match profile {
        WidthProfileKind::Uniform => 1.0,
        WidthProfileKind::TaperBoth => (s * PI).sin().max(0.04),
        WidthProfileKind::TaperStart => (s * PI * 0.5).sin().max(0.04),
        WidthProfileKind::TaperEnd => ((1.0 - s) * PI * 0.5).sin().max(0.04),
        WidthProfileKind::Pinch { min_factor } => {
            let m = min_factor.clamp(0.05, 1.0);
            1.0 - (1.0 - m) * (s * PI).sin()
        }
        WidthProfileKind::Swell { max_factor } => {
            let m = max_factor.clamp(1.0, 3.0);
            1.0 + (m - 1.0) * (s * PI).sin()
        }
        WidthProfileKind::Calligraphy { angle_deg, flatness } => {
            let nib = Vec2D::new(angle_deg.to_radians().cos(), angle_deg.to_radians().sin());
            let perp = tangent.normalized().perp_left();
            let align = perp.dot(nib).abs();
            let flat = flatness.clamp(0.05, 1.0);
            flat + (1.0 - flat) * align
        }
        WidthProfileKind::Custom { stops } => sample_custom_stops(stops, s),
    }
}

fn sample_custom_stops(stops: &[(f64, f64)], s: f64) -> f64 {
    if stops.is_empty() {
        return 1.0;
    }
    let mut sorted = stops.to_vec();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    if s <= sorted[0].0 {
        return sorted[0].1.clamp(0.0, 4.0);
    }
    for w in sorted.windows(2) {
        if s <= w[1].0 {
            let span = (w[1].0 - w[0].0).max(1e-9);
            let frac = (s - w[0].0) / span;
            return (w[0].1 + (w[1].1 - w[0].1) * frac).clamp(0.0, 4.0);
        }
    }
    sorted.last().map_or(1.0, |v| v.1.clamp(0.0, 4.0))
}

fn arc_lengths(pts: &[Vec2D]) -> Vec<f64> {
    let mut acc = Vec::with_capacity(pts.len());
    let mut total = 0.0;
    for (i, &p) in pts.iter().enumerate() {
        if i > 0 {
            total += pts[i - 1].dist(p);
        }
        acc.push(total);
    }
    acc
}

/// Expand a center polyline into a closed variable-width tapered stroke outline polygon.
pub fn expand_tapered_stroke(centerline: &[Vec2D], base_width: f64, profile: &WidthProfileKind) -> Vec<Vec2D> {
    let n = centerline.len();
    if n < 2 {
        return Vec::new();
    }
    let half_base = base_width.abs().max(0.2) * 0.5;
    let lengths = arc_lengths(centerline);
    let total_len = lengths.last().copied().unwrap_or(1.0).max(1e-6);

    let mut left_rail = Vec::with_capacity(n);
    let mut right_rail = Vec::with_capacity(n);

    for i in 0..n {
        let tan = if i == 0 {
            centerline[1].sub(centerline[0]).normalized()
        } else if i + 1 == n {
            centerline[n - 1].sub(centerline[n - 2]).normalized()
        } else {
            let t0 = centerline[i].sub(centerline[i - 1]).normalized();
            let t1 = centerline[i + 1].sub(centerline[i]).normalized();
            let avg = t0.add(t1);
            if avg.len() > 1e-6 { avg.normalized() } else { t1 }
        };
        let norm = tan.perp_left();
        let s = lengths[i] / total_len;
        let hw = half_base * evaluate_width_profile(profile, s, tan);
        left_rail.push(centerline[i].add(norm.scale(hw)));
        right_rail.push(centerline[i].sub(norm.scale(hw)));
    }

    right_rail.reverse();
    left_rail.extend(right_rail);
    left_rail
}

/// Live corner rounding style.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CornerMode {
    Fillet { radius: f64, segments: usize },
    Chamfer { distance: f64 },
    InvertedFillet { radius: f64, segments: usize },
}

struct CornerArcSpec {
    corner: Vec2D,
    p_start: Vec2D,
    p_end: Vec2D,
    radius: f64,
    segs: usize,
    inverted: bool,
}

fn emit_arc_points(out: &mut Vec<Vec2D>, center: Vec2D, p_start: Vec2D, p_end: Vec2D, radius: f64, segs: usize) {
    let a0 = (p_start.y - center.y).atan2(p_start.x - center.x);
    let a1 = (p_end.y - center.y).atan2(p_end.x - center.x);
    let mut da = a1 - a0;
    while da > PI {
        da -= 2.0 * PI;
    }
    while da < -PI {
        da += 2.0 * PI;
    }
    for k in 0..=segs {
        let ang = a0 + da * (k as f64) / (segs as f64);
        out.push(Vec2D::new(center.x + radius * ang.cos(), center.y + radius * ang.sin()));
    }
}

fn emit_corner_arc(out: &mut Vec<Vec2D>, spec: CornerArcSpec) {
    if spec.inverted {
        let r_inv = spec.corner.dist(spec.p_start).max(1e-6);
        emit_arc_points(out, spec.corner, spec.p_start, spec.p_end, r_inv, spec.segs);
        return;
    }
    let u_s = spec.p_start.sub(spec.corner).normalized();
    let u_e = spec.p_end.sub(spec.corner).normalized();
    let bisector = u_s.add(u_e).normalized();
    let sin_half = u_s.dot(bisector).clamp(-1.0, 1.0).acos().sin().max(1e-5);
    let center = spec.corner.add(bisector.scale(spec.radius / sin_half));
    emit_arc_points(out, center, spec.p_start, spec.p_end, spec.radius, spec.segs);
}

fn append_rounded_corner(out: &mut Vec<Vec2D>, prev: Vec2D, curr: Vec2D, next: Vec2D, mode: CornerMode, requested: f64) {
    let v_in = prev.sub(curr);
    let v_out = next.sub(curr);
    let len_in = v_in.len();
    let len_out = v_out.len();
    if len_in < 1e-6 || len_out < 1e-6 || requested <= 1e-5 {
        out.push(curr);
        return;
    }
    let u_in = v_in.scale(1.0 / len_in);
    let u_out = v_out.scale(1.0 / len_out);
    let half_tan = (u_in.dot(u_out).clamp(-0.999_999, 0.999_999).acos() * 0.5).tan();
    if half_tan.abs() < 1e-5 {
        out.push(curr);
        return;
    }
    let max_trim = 0.48 * len_in.min(len_out);
    match mode {
        CornerMode::Chamfer { .. } => {
            let d = requested.min(max_trim);
            out.push(curr.add(u_in.scale(d)));
            out.push(curr.add(u_out.scale(d)));
        }
        CornerMode::Fillet { segments, .. } | CornerMode::InvertedFillet { segments, .. } => {
            let trim = (requested / half_tan).min(max_trim);
            let spec = CornerArcSpec {
                corner: curr,
                p_start: curr.add(u_in.scale(trim)),
                p_end: curr.add(u_out.scale(trim)),
                radius: trim * half_tan,
                segs: segments.clamp(2, 24),
                inverted: matches!(mode, CornerMode::InvertedFillet { .. }),
            };
            emit_corner_arc(out, spec);
        }
    }
}

/// Round corners of a closed polygon with optional per-vertex radius overrides.
pub fn round_polygon_corners(poly: &[Vec2D], mode: CornerMode, per_vertex_radii: Option<&[f64]>) -> Vec<Vec2D> {
    let n = poly.len();
    if n < 3 {
        return poly.to_vec();
    }
    let default_r = match mode {
        CornerMode::Fillet { radius, .. } | CornerMode::InvertedFillet { radius, .. } => radius,
        CornerMode::Chamfer { distance } => distance,
    };
    let mut out = Vec::with_capacity(n * 4);
    for i in 0..n {
        let req = per_vertex_radii.and_then(|arr| arr.get(i).copied()).unwrap_or(default_r).max(0.0);
        append_rounded_corner(&mut out, poly[(i + n - 1) % n], poly[i], poly[(i + 1) % n], mode, req);
    }
    out
}

/// Join style for offset paths.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum OffsetJoin {
    Miter { limit: f64 },
    Round { segments: usize },
    Bevel,
}

/// Layer specification for stacked sticker / esports outlines.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct OffsetLayerSpec {
    pub distance: f64,
    pub join: OffsetJoin,
    pub color: Rgba8,
}

/// One generated offset shell layer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OffsetLayerResult {
    pub distance: f64,
    pub color: Rgba8,
    pub polygon: Vec<Vec2D>,
    pub svg_path: String,
}

fn emit_offset_vertex(out: &mut Vec<Vec2D>, prev: Vec2D, curr: Vec2D, next: Vec2D, distance: f64, orient: f64, join: OffsetJoin) {
    let n0 = curr.sub(prev).normalized().perp_left().scale(orient);
    let n1 = next.sub(curr).normalized().perp_left().scale(orient);
    let p0 = curr.add(n0.scale(distance));
    let p1 = curr.add(n1.scale(distance));
    let bisector = n0.add(n1);
    let b_len = bisector.len();
    if b_len < 1e-6 {
        out.push(p0);
        out.push(p1);
        return;
    }
    let b_unit = bisector.scale(1.0 / b_len);
    let miter_len = distance / b_unit.dot(n0).clamp(0.1, 1.0);
    match join {
        OffsetJoin::Miter { limit } if miter_len.abs() <= limit.max(1.0) * distance.abs() => {
            out.push(curr.add(b_unit.scale(miter_len)));
        }
        OffsetJoin::Miter { .. } | OffsetJoin::Bevel => {
            out.push(p0);
            out.push(p1);
        }
        OffsetJoin::Round { segments } => {
            emit_arc_points(out, curr, p0, p1, distance.abs(), segments.clamp(2, 16));
        }
    }
}

/// Offset a closed simple polygon outward (`distance > 0`) or inward (`distance < 0`).
pub fn offset_polygon(poly: &[Vec2D], distance: f64, join: OffsetJoin) -> Vec<Vec2D> {
    let n = poly.len();
    if n < 3 || distance.abs() < 1e-6 {
        return poly.to_vec();
    }
    // Positive area (CCW in Y-up) has outward normal to the right of edge `(b - a)`.
    let orient = if polygon_signed_area(poly) >= 0.0 { -1.0 } else { 1.0 };
    let mut out = Vec::with_capacity(n * 2);
    for i in 0..n {
        emit_offset_vertex(&mut out, poly[(i + n - 1) % n], poly[i], poly[(i + 1) % n], distance, orient, join);
    }
    out
}

/// Generate stacked multi-layer offset outlines (e.g. sticker / esports badges), sorted widest-back to narrowest-front.
pub fn stacked_offset_paths(poly: &[Vec2D], layers: &[OffsetLayerSpec]) -> Vec<OffsetLayerResult> {
    let mut out: Vec<OffsetLayerResult> = layers
        .iter()
        .map(|spec| {
            let offset_poly = offset_polygon(poly, spec.distance, spec.join);
            let svg_path = polygon_to_svg_d(&offset_poly, true);
            OffsetLayerResult { distance: spec.distance, color: spec.color, polygon: offset_poly, svg_path }
        })
        .collect();
    out.sort_by(|a, b| b.distance.total_cmp(&a.distance));
    out
}
