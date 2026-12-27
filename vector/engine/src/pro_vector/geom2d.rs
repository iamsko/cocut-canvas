//! Shared lightweight 2D vector geometry, color, SVG, and Document bridge utilities for `pro_vector`.

use std::fmt::Write as _;
use std::sync::Arc;

use craft_geom::{Anchor, PathData, Point, SubPath};
use serde::{Deserialize, Serialize};
use vectorcraft_color::{Color, Paint};
use vectorcraft_doc::{Appearance, AppearanceItem, Document, FillLayer, LayerColor, LineCap, LineJoin, Node, NodeId, StrokeLayer};

/// Finite 2D point / vector in document points.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Vec2D {
    pub x: f64,
    pub y: f64,
}

impl Vec2D {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };

    #[inline]
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    #[inline]
    pub fn add(self, other: Self) -> Self {
        Self { x: self.x + other.x, y: self.y + other.y }
    }

    #[inline]
    pub fn sub(self, other: Self) -> Self {
        Self { x: self.x - other.x, y: self.y - other.y }
    }

    #[inline]
    pub fn scale(self, s: f64) -> Self {
        Self { x: self.x * s, y: self.y * s }
    }

    #[inline]
    pub fn dot(self, other: Self) -> f64 {
        self.x * other.x + self.y * other.y
    }

    #[inline]
    pub fn cross(self, other: Self) -> f64 {
        self.x * other.y - self.y * other.x
    }

    #[inline]
    pub fn len_sq(self) -> f64 {
        self.x * self.x + self.y * self.y
    }

    #[inline]
    pub fn len(self) -> f64 {
        self.x.hypot(self.y)
    }

    #[inline]
    pub fn dist(self, other: Self) -> f64 {
        self.sub(other).len()
    }

    #[inline]
    pub fn normalized(self) -> Self {
        let l = self.len();
        if l > 1e-12 && l.is_finite() { Self { x: self.x / l, y: self.y / l } } else { Self::ZERO }
    }

    #[inline]
    pub fn perp_left(self) -> Self {
        Self { x: -self.y, y: self.x }
    }

    #[inline]
    pub fn lerp(self, other: Self, t: f64) -> Self {
        Self { x: self.x + (other.x - self.x) * t, y: self.y + (other.y - self.y) * t }
    }

    #[inline]
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
}

/// Axis-aligned 2D rectangle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rect2D {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect2D {
    #[inline]
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self { x, y, width, height }
    }

    #[inline]
    pub fn from_points(pts: &[Vec2D]) -> Self {
        let mut iter = pts.iter().copied().filter(|p| p.is_finite());
        let Some(first) = iter.next() else {
            return Self::new(0.0, 0.0, 0.0, 0.0);
        };
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (first.x, first.y, first.x, first.y);
        for p in iter {
            min_x = min_x.min(p.x);
            min_y = min_y.min(p.y);
            max_x = max_x.max(p.x);
            max_y = max_y.max(p.y);
        }
        Self::new(min_x, min_y, max_x - min_x, max_y - min_y)
    }

    #[inline]
    pub fn max_x(self) -> f64 {
        self.x + self.width
    }

    #[inline]
    pub fn max_y(self) -> f64 {
        self.y + self.height
    }

    #[inline]
    pub fn center(self) -> Vec2D {
        Vec2D::new(self.x + self.width * 0.5, self.y + self.height * 0.5)
    }

    #[inline]
    pub fn contains(self, p: Vec2D) -> bool {
        p.x >= self.x && p.x <= self.max_x() && p.y >= self.y && p.y <= self.max_y()
    }

    #[inline]
    pub fn intersects(self, other: Self) -> bool {
        self.x <= other.max_x() && self.max_x() >= other.x && self.y <= other.max_y() && self.max_y() >= other.y
    }
}

/// 2D affine transformation `[a, b, c, d, tx, ty]`:
/// `x' = a*x + c*y + tx`, `y' = b*x + d*y + ty`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transform2D {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub tx: f64,
    pub ty: f64,
}

impl Default for Transform2D {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform2D {
    pub const IDENTITY: Self = Self { a: 1.0, b: 0.0, c: 0.0, d: 1.0, tx: 0.0, ty: 0.0 };

    #[inline]
    pub const fn new(a: f64, b: f64, c: f64, d: f64, tx: f64, ty: f64) -> Self {
        Self { a, b, c, d, tx, ty }
    }

    #[inline]
    pub const fn translate(tx: f64, ty: f64) -> Self {
        Self { a: 1.0, b: 0.0, c: 0.0, d: 1.0, tx, ty }
    }

    #[inline]
    pub const fn scale(sx: f64, sy: f64) -> Self {
        Self { a: sx, b: 0.0, c: 0.0, d: sy, tx: 0.0, ty: 0.0 }
    }

    #[inline]
    pub fn rotate(rad: f64) -> Self {
        let (s, c) = rad.sin_cos();
        Self { a: c, b: s, c: -s, d: c, tx: 0.0, ty: 0.0 }
    }

    #[inline]
    pub fn reflect_angle(rad: f64) -> Self {
        let (s, c) = (2.0 * rad).sin_cos();
        Self { a: c, b: s, c: s, d: -c, tx: 0.0, ty: 0.0 }
    }

    #[inline]
    pub fn apply(self, p: Vec2D) -> Vec2D {
        Vec2D::new(self.a * p.x + self.c * p.y + self.tx, self.b * p.x + self.d * p.y + self.ty)
    }

    /// Compose `self * rhs` (applies `rhs` first, then `self`).
    #[inline]
    pub fn then_from(self, rhs: Self) -> Self {
        Self {
            a: self.a * rhs.a + self.c * rhs.b,
            b: self.b * rhs.a + self.d * rhs.b,
            c: self.a * rhs.c + self.c * rhs.d,
            d: self.b * rhs.c + self.d * rhs.d,
            tx: self.a * rhs.tx + self.c * rhs.ty + self.tx,
            ty: self.b * rhs.tx + self.d * rhs.ty + self.ty,
        }
    }

    #[inline]
    pub fn determinant(self) -> f64 {
        self.a * self.d - self.b * self.c
    }

    /// Analytical inverse, returning `None` if singular.
    #[inline]
    pub fn inverse(self) -> Option<Self> {
        let det = self.determinant();
        if !det.is_finite() || det.abs() < 1e-12 {
            return None;
        }
        let inv = 1.0 / det;
        let a = self.d * inv;
        let b = -self.b * inv;
        let c = -self.c * inv;
        let d = self.a * inv;
        let tx = -(a * self.tx + c * self.ty);
        let ty = -(b * self.tx + d * self.ty);
        Some(Self { a, b, c, d, tx, ty })
    }
}

/// Straight-alpha 8-bit sRGB color.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rgba8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Default for Rgba8 {
    fn default() -> Self {
        Self { r: 255, g: 255, b: 255, a: 255 }
    }
}

impl Rgba8 {
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub fn from_hex(hex: &str) -> Option<Self> {
        let trimmed = hex.trim();
        let h = trimmed.strip_prefix('#').unwrap_or(trimmed);
        if h.len() == 8 && h.chars().all(|c| c.is_ascii_hexdigit()) {
            let r = u8::from_str_radix(h.get(0..2)?, 16).ok()?;
            let g = u8::from_str_radix(h.get(2..4)?, 16).ok()?;
            let b = u8::from_str_radix(h.get(4..6)?, 16).ok()?;
            let a = u8::from_str_radix(h.get(6..8)?, 16).ok()?;
            return Some(Self { r, g, b, a });
        }
        let color = Color::from_hex(trimmed)?;
        let [r, g, b, a] = color.to_rgba8(1.0);
        Some(Self { r, g, b, a })
    }

    pub fn to_hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }

    pub fn to_f32_rgb(self) -> [f32; 3] {
        [f32::from(self.r) / 255.0, f32::from(self.g) / 255.0, f32::from(self.b) / 255.0]
    }

    pub fn to_f32_rgba(self) -> [f32; 4] {
        [
            f32::from(self.r) / 255.0,
            f32::from(self.g) / 255.0,
            f32::from(self.b) / 255.0,
            f32::from(self.a) / 255.0,
        ]
    }

    pub fn from_f32_rgba(c: [f32; 4]) -> Self {
        let q = |v: f32| {
            if v.is_finite() { (v.clamp(0.0, 1.0) * 255.0).round() as u8 } else { 0 }
        };
        Self { r: q(c[0]), g: q(c[1]), b: q(c[2]), a: q(c[3]) }
    }

    pub fn to_doc_color(self) -> Color {
        Color::rgb8(self.r, self.g, self.b)
    }
}

/// Signed shoelace area of a closed polygon (positive for CCW in Y-up, CW in Y-down).
pub fn polygon_signed_area(pts: &[Vec2D]) -> f64 {
    if pts.len() < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    for i in 0..pts.len() {
        let a = pts[i];
        let b = pts[(i + 1) % pts.len()];
        sum += a.x * b.y - b.x * a.y;
    }
    0.5 * sum
}

/// Area-weighted centroid of a simple polygon, falling back to vertex mean if degenerate.
pub fn polygon_centroid(pts: &[Vec2D]) -> Vec2D {
    if pts.is_empty() {
        return Vec2D::ZERO;
    }
    let area = polygon_signed_area(pts);
    if area.abs() > 1e-9 {
        let mut cx = 0.0;
        let mut cy = 0.0;
        for i in 0..pts.len() {
            let a = pts[i];
            let b = pts[(i + 1) % pts.len()];
            let cross = a.x * b.y - b.x * a.y;
            cx += (a.x + b.x) * cross;
            cy += (a.y + b.y) * cross;
        }
        let denom = 6.0 * area;
        return Vec2D::new(cx / denom, cy / denom);
    }
    let inv = 1.0 / (pts.len() as f64);
    let mut sx = 0.0;
    let mut sy = 0.0;
    for p in pts {
        sx += p.x;
        sy += p.y;
    }
    Vec2D::new(sx * inv, sy * inv)
}

/// Ray-casting point-in-polygon test.
pub fn point_in_polygon(pt: Vec2D, poly: &[Vec2D]) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let mut inside = false;
    let n = poly.len();
    for i in 0..n {
        let a = poly[i];
        let b = poly[(i + 1) % n];
        let crosses_y = (a.y > pt.y) != (b.y > pt.y);
        if crosses_y {
            let denom = b.y - a.y;
            if denom.abs() > 1e-15 {
                let x_hit = a.x + (pt.y - a.y) * (b.x - a.x) / denom;
                if pt.x < x_hit {
                    inside = !inside;
                }
            }
        }
    }
    inside
}

/// Format a polygon or open polyline as a compact SVG path `d` string.
pub fn polygon_to_svg_d(pts: &[Vec2D], closed: bool) -> String {
    let mut out = String::new();
    for (idx, p) in pts.iter().enumerate() {
        let cmd = if idx == 0 { 'M' } else { 'L' };
        let _ = write!(out, "{cmd}{:.3} {:.3}", p.x, p.y);
        if idx + 1 < pts.len() {
            out.push(' ');
        }
    }
    if closed && !pts.is_empty() {
        out.push_str(" Z");
    }
    out
}

/// Convert a polygon or open polyline into `craft_geom::PathData`.
pub fn polygon_to_path_data(pts: &[Vec2D], closed: bool) -> PathData {
    let anchors: Vec<Anchor> = pts
        .iter()
        .copied()
        .filter(|p| p.is_finite())
        .map(|p| Anchor::corner(Point::new(p.x, p.y)))
        .collect();
    PathData::single(SubPath::new(anchors, closed))
}

/// A styled vector shape ready to append into a `vectorcraft_doc::Document`.
#[derive(Clone, Debug)]
pub struct StyledPolygon {
    pub points: Vec<Vec2D>,
    pub closed: bool,
    pub fill: Option<Rgba8>,
    pub stroke: Option<(Rgba8, f64)>,
}

/// Append a group of styled polygons to the topmost layer of `doc` and return the group `NodeId`.
pub fn append_styled_group_to_doc(doc: &mut Document, group_name: &str, items: &[StyledPolygon]) -> Option<NodeId> {
    if items.is_empty() {
        return None;
    }
    let mut children = Vec::with_capacity(items.len());
    for item in items {
        if item.points.len() < 2 {
            continue;
        }
        let path = polygon_to_path_data(&item.points, item.closed);
        let mut ap_items = Vec::new();
        if let Some(fill) = item.fill {
            let mut fl = FillLayer::new(Paint::solid(fill.to_doc_color()));
            fl.opacity = f32::from(fill.a) / 255.0;
            ap_items.push(AppearanceItem::Fill(fl));
        }
        if let Some((stroke_col, width)) = item.stroke {
            let mut sl = StrokeLayer::new(Paint::solid(stroke_col.to_doc_color()), width.max(0.1));
            sl.opacity = f32::from(stroke_col.a) / 255.0;
            sl.cap = LineCap::Round;
            sl.join = LineJoin::Round;
            ap_items.push(AppearanceItem::Stroke(sl));
        }
        let id = doc.alloc_id();
        let node = Node::path(id, path, Appearance { items: ap_items, ..Default::default() });
        children.push(Arc::new(node));
    }
    if children.is_empty() {
        return None;
    }
    if doc.layers.is_empty() {
        let lid = doc.alloc_id();
        doc.layers.push(Arc::new(Node::layer(lid, "Layer 1", LayerColor::Preset(0))));
    }
    let gid = doc.alloc_id();
    let mut group = Node::group(gid, children);
    group.name = Some(group_name.to_owned());
    if let Some(layer) = doc.layers.last_mut()
        && let Some(ch) = Arc::make_mut(layer).children_mut()
    {
        ch.push(Arc::new(group));
        return Some(gid);
    }
    None
}
