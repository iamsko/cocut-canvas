//! Vector glyph contour model, metrics, masters, and built-in geometric
//! starter typeface outlines (Light & Bold masters for printable ASCII).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Errors emitted by TypeForge operations.
#[derive(Debug, Error)]
pub enum FontError {
    #[error("font validation error: {0}")]
    Validation(String),
    #[error("glyph U+{0:04X} not found")]
    GlyphNotFound(u32),
    #[error("TTF encoding error: {0}")]
    TtfEncode(String),
    #[error("TTF verification error: {0}")]
    TtfVerify(String),
}

/// A single contour control point in font design units (y-up).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CurvePoint {
    pub x: f32,
    pub y: f32,
    pub on_curve: bool,
}

impl CurvePoint {
    pub const fn on(x: f32, y: f32) -> Self {
        Self { x, y, on_curve: true }
    }

    pub const fn off(x: f32, y: f32) -> Self {
        Self { x, y, on_curve: false }
    }
}

/// Optional cubic Bézier segment representation for editorial outline authoring.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum OutlineSegment {
    LineTo { x: f32, y: f32 },
    QuadTo { cx: f32, cy: f32, x: f32, y: f32 },
    CubicTo { c1x: f32, c1y: f32, c2x: f32, c2y: f32, x: f32, y: f32 },
}

/// A closed vector contour composed of on-curve and quadratic off-curve points.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Contour {
    pub points: Vec<CurvePoint>,
}

impl Contour {
    pub fn from_points(points: Vec<CurvePoint>) -> Self {
        Self { points }
    }

    /// Build a closed rectangular contour (clockwise outer = positive fill in TTF).
    pub fn rect_cw(x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
        Self {
            points: vec![
                CurvePoint::on(x0, y0),
                CurvePoint::on(x0, y1),
                CurvePoint::on(x1, y1),
                CurvePoint::on(x1, y0),
            ],
        }
    }

    /// Build a closed counter-clockwise inner hole contour.
    pub fn rect_ccw(x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
        Self {
            points: vec![
                CurvePoint::on(x0, y0),
                CurvePoint::on(x1, y0),
                CurvePoint::on(x1, y1),
                CurvePoint::on(x0, y1),
            ],
        }
    }

    /// Build an axis-aligned elliptical contour using 8 quadratic Bézier arcs.
    pub fn ellipse(cx: f32, cy: f32, rx: f32, ry: f32, cw: bool) -> Self {
        let mut pts = Vec::with_capacity(16);
        let steps = 8usize;
        let k = (std::f32::consts::PI / steps as f32).cos().max(0.2);
        let r_off_x = rx / k;
        let r_off_y = ry / k;
        for i in 0..steps {
            let idx = if cw { steps - i } else { i };
            let a0 = (idx as f32) * std::f32::consts::TAU / steps as f32;
            let a_mid = if cw {
                a0 - std::f32::consts::PI / steps as f32
            } else {
                a0 + std::f32::consts::PI / steps as f32
            };
            pts.push(CurvePoint::on(cx + rx * a0.cos(), cy + ry * a0.sin()));
            pts.push(CurvePoint::off(cx + r_off_x * a_mid.cos(), cy + r_off_y * a_mid.sin()));
        }
        Self { points: pts }
    }

    /// Build a contour from explicit outline segments starting at `(sx, sy)`.
    pub fn from_segments(sx: f32, sy: f32, segments: &[OutlineSegment]) -> Self {
        let mut pts = vec![CurvePoint::on(sx, sy)];
        let mut prev_x = sx;
        let mut prev_y = sy;
        for seg in segments {
            match *seg {
                OutlineSegment::LineTo { x, y } => {
                    pts.push(CurvePoint::on(x, y));
                    prev_x = x;
                    prev_y = y;
                }
                OutlineSegment::QuadTo { cx, cy, x, y } => {
                    pts.push(CurvePoint::off(cx, cy));
                    pts.push(CurvePoint::on(x, y));
                    prev_x = x;
                    prev_y = y;
                }
                OutlineSegment::CubicTo { c1x, c1y, c2x, c2y, x, y } => {
                    append_cubic_as_quads(&mut pts, (prev_x, prev_y), (c1x, c1y), (c2x, c2y), (x, y));
                    prev_x = x;
                    prev_y = y;
                }
            }
        }
        Self { points: pts }
    }
}

/// Approximate one cubic Bézier segment using 4 quadratic Bézier arcs.
pub fn append_cubic_as_quads(
    out: &mut Vec<CurvePoint>,
    p0: (f32, f32),
    p1: (f32, f32),
    p2: (f32, f32),
    p3: (f32, f32),
) {
    let steps = 4usize;
    let mut prev = p0;
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        let end = eval_cubic(p0, p1, p2, p3, t);
        let t_mid = (i as f32 - 0.5) / steps as f32;
        let mid = eval_cubic(p0, p1, p2, p3, t_mid);
        let cx = 2.0 * mid.0 - 0.5 * (prev.0 + end.0);
        let cy = 2.0 * mid.1 - 0.5 * (prev.1 + end.1);
        out.push(CurvePoint::off(cx, cy));
        out.push(CurvePoint::on(end.0, end.1));
        prev = end;
    }
}

fn eval_cubic(p0: (f32, f32), p1: (f32, f32), p2: (f32, f32), p3: (f32, f32), t: f32) -> (f32, f32) {
    let u = 1.0 - t;
    let uu = u * u;
    let tt = t * t;
    let x = uu * u * p0.0 + 3.0 * uu * t * p1.0 + 3.0 * u * tt * p2.0 + tt * t * p3.0;
    let y = uu * u * p0.1 + 3.0 * uu * t * p1.1 + 3.0 * u * tt * p2.1 + tt * t * p3.1;
    (x, y)
}

/// Integer font-unit bounding box for a glyph.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlyphBounds {
    pub x_min: i16,
    pub y_min: i16,
    pub x_max: i16,
    pub y_max: i16,
}

/// Typographic metrics shared across a glyph or font face.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GlyphMetrics {
    pub units_per_em: u16,
    pub ascender: i16,
    pub descender: i16,
    pub line_gap: i16,
    pub advance_width: u16,
    pub left_side_bearing: i16,
    pub right_side_bearing: i16,
}

impl Default for GlyphMetrics {
    fn default() -> Self {
        Self {
            units_per_em: 1000,
            ascender: 800,
            descender: -200,
            line_gap: 100,
            advance_width: 600,
            left_side_bearing: 60,
            right_side_bearing: 60,
        }
    }
}

/// Single vector glyph inside a font master.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Glyph {
    pub codepoint: u32,
    pub name: String,
    pub contours: Vec<Contour>,
    pub advance_width: u16,
    pub left_side_bearing: i16,
}

impl Glyph {
    pub fn bounds(&self) -> GlyphBounds {
        let mut x_min = f32::INFINITY;
        let mut y_min = f32::INFINITY;
        let mut x_max = f32::NEG_INFINITY;
        let mut y_max = f32::NEG_INFINITY;
        for c in &self.contours {
            for p in &c.points {
                x_min = x_min.min(p.x);
                y_min = y_min.min(p.y);
                x_max = x_max.max(p.x);
                y_max = y_max.max(p.y);
            }
        }
        if !x_min.is_finite() {
            return GlyphBounds::default();
        }
        GlyphBounds {
            x_min: x_min.floor() as i16,
            y_min: y_min.floor() as i16,
            x_max: x_max.ceil() as i16,
            y_max: y_max.ceil() as i16,
        }
    }

    pub fn right_side_bearing(&self) -> i16 {
        let b = self.bounds();
        if self.contours.is_empty() {
            return self.advance_width as i16;
        }
        self.advance_width as i16 - b.x_max
    }

    pub fn full_metrics(&self, face: &FontMeta) -> GlyphMetrics {
        GlyphMetrics {
            units_per_em: face.units_per_em,
            ascender: face.ascender,
            descender: face.descender,
            line_gap: face.line_gap,
            advance_width: self.advance_width,
            left_side_bearing: self.left_side_bearing,
            right_side_bearing: self.right_side_bearing(),
        }
    }
}

/// Pairwise optical kerning adjustment in font design units.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KerningPair {
    pub left: u32,
    pub right: u32,
    pub adjustment: i16,
}

/// High-level font family metadata stored in `name`, `head`, `hhea`, and `OS/2`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FontMeta {
    pub family_name: String,
    pub subfamily_name: String,
    pub postscript_name: String,
    pub version_string: String,
    pub designer: String,
    pub units_per_em: u16,
    pub ascender: i16,
    pub descender: i16,
    pub line_gap: i16,
}

impl Default for FontMeta {
    fn default() -> Self {
        Self {
            family_name: "CoCut Grotesk".into(),
            subfamily_name: "Regular".into(),
            postscript_name: "CoCutGrotesk-Regular".into(),
            version_string: "Version 1.000".into(),
            designer: "CoCut TypeForge".into(),
            units_per_em: 1000,
            ascender: 800,
            descender: -200,
            line_gap: 100,
        }
    }
}

/// One design master (e.g., Light 200 or Bold 800) mapping Unicode codepoint -> Glyph.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FontMaster {
    pub name: String,
    pub weight: u16,
    pub glyphs: BTreeMap<u32, Glyph>,
}

/// Editable TypeForge font project with Light & Bold masters, variable axes, and kerning.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FontProject {
    pub meta: FontMeta,
    pub light_master: FontMaster,
    pub bold_master: FontMaster,
    pub weight: f32,
    pub slant_deg: f32,
    pub tracking: i16,
    pub kerning: Vec<KerningPair>,
}

impl Default for FontProject {
    fn default() -> Self {
        Self::new_grotesk("CoCut Grotesk")
    }
}

impl FontProject {
    /// Create a ready-to-export geometric grotesk typeface with Light & Bold masters.
    pub fn new_grotesk(family_name: &str) -> Self {
        let ps = family_name.replace(' ', "") + "-Regular";
        let meta = FontMeta {
            family_name: family_name.to_string(),
            postscript_name: ps,
            ..FontMeta::default()
        };
        let light_master = build_master("Light", 200, 48.0);
        let bold_master = build_master("Bold", 800, 122.0);
        Self {
            meta,
            light_master,
            bold_master,
            weight: 450.0,
            slant_deg: 0.0,
            tracking: 0,
            kerning: Vec::new(),
        }
    }

    /// Return kerning adjustment between two Unicode codepoints.
    pub fn kerning_between(&self, left: u32, right: u32) -> i16 {
        self.kerning
            .iter()
            .find(|p| p.left == left && p.right == right)
            .map_or(0, |p| p.adjustment)
    }

    /// Insert or replace a glyph inside both masters (or light/bold individually).
    pub fn set_glyph(&mut self, glyph: Glyph, master_tag: &str) {
        let cp = glyph.codepoint;
        match master_tag {
            "light" => {
                self.light_master.glyphs.insert(cp, glyph);
            }
            "bold" => {
                self.bold_master.glyphs.insert(cp, glyph);
            }
            _ => {
                self.light_master.glyphs.insert(cp, glyph.clone());
                self.bold_master.glyphs.insert(cp, glyph);
            }
        }
    }
}

fn build_master(name: &str, weight: u16, stem: f32) -> FontMaster {
    let mut glyphs = BTreeMap::new();
    // Space
    glyphs.insert(
        ' ' as u32,
        Glyph {
            codepoint: ' ' as u32,
            name: "space".into(),
            contours: Vec::new(),
            advance_width: 280,
            left_side_bearing: 0,
        },
    );
    let chars: &str =
        "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789.,-!?:;/+=";
    for ch in chars.chars() {
        let g = build_geometric_glyph(ch, stem);
        glyphs.insert(ch as u32, g);
    }
    FontMaster { name: name.into(), weight, glyphs }
}

fn build_geometric_glyph(ch: char, stem: f32) -> Glyph {
    let upper = ch.to_ascii_uppercase();
    let is_lower = ch.is_ascii_lowercase();
    let h = if is_lower { 520.0 } else { 700.0 };
    let w = glyph_width(upper, is_lower);
    let s = (stem * if is_lower { 0.88 } else { 1.0 }).min(w * 0.36);
    let lsb = 48.0;
    let contours = build_char_contours(upper, lsb, w, h, s);
    let adv = (lsb + w + lsb).round() as u16;
    Glyph {
        codepoint: ch as u32,
        name: glyph_name(ch),
        contours,
        advance_width: adv,
        left_side_bearing: lsb as i16,
    }
}

fn glyph_width(upper: char, is_lower: bool) -> f32 {
    let base = match upper {
        'I' | '1' | '.' | ',' | ':' | ';' | '!' | '/' => 160.0,
        'M' | 'W' => 560.0,
        'A' | 'O' | 'Q' | 'G' | 'D' | 'H' | 'N' | 'U' | 'V' | 'X' | 'Y' | '0' => 470.0,
        _ => 420.0,
    };
    if is_lower { base * 0.88 } else { base }
}

fn glyph_name(ch: char) -> String {
    match ch {
        ' ' => "space".into(),
        '.' => "period".into(),
        ',' => "comma".into(),
        '-' => "hyphen".into(),
        '!' => "exclam".into(),
        '?' => "question".into(),
        ':' => "colon".into(),
        ';' => "semicolon".into(),
        '/' => "slash".into(),
        '+' => "plus".into(),
        '=' => "equal".into(),
        c if c.is_ascii_alphanumeric() => c.to_string(),
        c => format!("uni{:04X}", c as u32),
    }
}

fn bar_quad(p0: (f32, f32), p1: (f32, f32), thickness: f32) -> Contour {
    let dx = p1.0 - p0.0;
    let dy = p1.1 - p0.1;
    let len = (dx * dx + dy * dy).sqrt().max(1.0);
    let nx = -dy / len * (thickness * 0.5);
    let ny = dx / len * (thickness * 0.5);
    Contour::from_points(vec![
        CurvePoint::on(p0.0 + nx, p0.1 + ny),
        CurvePoint::on(p1.0 + nx, p1.1 + ny),
        CurvePoint::on(p1.0 - nx, p1.1 - ny),
        CurvePoint::on(p0.0 - nx, p0.1 - ny),
    ])
}

fn build_char_contours(ch: char, x0: f32, w: f32, h: f32, s: f32) -> Vec<Contour> {
    let x1 = x0 + w;
    let xm = x0 + w * 0.5;
    let ym = h * 0.5;
    match ch {
        'A' => vec![
            bar_quad((x0, 0.0), (xm - s * 0.25, h), s),
            bar_quad((x1, 0.0), (xm + s * 0.25, h), s),
            Contour::rect_cw(x0 + w * 0.18, h * 0.30, x1 - w * 0.18, h * 0.30 + s * 0.85),
        ],
        'B' | 'P' | 'R' => build_bpr(ch, x0, w, h, s),
        'C' | 'G' | 'O' | 'Q' | '0' => build_round(ch, x0, w, h, s),
        'D' => vec![
            Contour::rect_cw(x0, 0.0, x0 + s, h),
            Contour::rect_cw(x0, h - s, x1 - w * 0.22, h),
            Contour::rect_cw(x0, 0.0, x1 - w * 0.22, s),
            bar_quad((x1 - w * 0.22, h - s * 0.5), (x1 - s * 0.4, ym), s),
            bar_quad((x1 - s * 0.4, ym), (x1 - w * 0.22, s * 0.5), s),
        ],
        'E' | 'F' | 'L' | 'T' => build_eflt(ch, x0, w, h, s),
        'H' | 'I' | 'N' | 'M' | 'W' => build_himnw(ch, x0, w, h, s),
        'J' | 'U' | 'V' | 'Y' => build_juvy(ch, x0, w, h, s),
        'K' | 'X' | 'Z' | 'S' => build_kxzs(ch, x0, w, h, s),
        _ => build_digits_punct(ch, x0, w, h, s),
    }
}

fn build_bpr(ch: char, x0: f32, w: f32, h: f32, s: f32) -> Vec<Contour> {
    let x1 = x0 + w;
    let ym = h * 0.5;
    let mut out = vec![
        Contour::rect_cw(x0, 0.0, x0 + s, h),
        Contour::rect_cw(x0, h - s, x1 - s * 0.4, h),
        Contour::rect_cw(x0, ym - s * 0.4, x1 - s * 0.4, ym + s * 0.5),
        Contour::rect_cw(x1 - s, ym + s * 0.1, x1, h - s * 0.1),
    ];
    if ch == 'B' {
        out.push(Contour::rect_cw(x0, 0.0, x1 - s * 0.2, s));
        out.push(Contour::rect_cw(x1 - s, s * 0.1, x1, ym));
    } else if ch == 'R' {
        out.push(bar_quad((x0 + w * 0.45, ym), (x1 - s * 0.2, 0.0), s));
    }
    out
}

fn build_round(ch: char, x0: f32, w: f32, h: f32, s: f32) -> Vec<Contour> {
    let cx = x0 + w * 0.5;
    let cy = h * 0.5;
    let rx = w * 0.5;
    let ry = h * 0.5;
    let mut out = vec![Contour::ellipse(cx, cy, rx, ry, true)];
    let irx = (rx - s).max(16.0);
    let iry = (ry - s * 1.05).max(16.0);
    out.push(Contour::ellipse(cx, cy, irx, iry, false));
    if ch == 'C' || ch == 'G' {
        out.push(Contour::rect_ccw(cx, cy - ry * 0.36, x0 + w + 10.0, cy + ry * 0.36));
    }
    if ch == 'G' {
        out.push(Contour::rect_cw(cx, cy - s * 0.6, x0 + w, cy + s * 0.3));
        out.push(Contour::rect_cw(x0 + w - s, 0.0, x0 + w, cy + s * 0.3));
    }
    if ch == 'Q' {
        out.push(bar_quad((cx + rx * 0.1, cy - ry * 0.2), (x0 + w, -20.0), s * 0.85));
    }
    out
}

fn build_eflt(ch: char, x0: f32, w: f32, h: f32, s: f32) -> Vec<Contour> {
    let x1 = x0 + w;
    let xm = x0 + w * 0.5;
    let ym = h * 0.5;
    match ch {
        'E' => vec![
            Contour::rect_cw(x0, 0.0, x0 + s, h),
            Contour::rect_cw(x0, h - s, x1, h),
            Contour::rect_cw(x0, ym - s * 0.45, x1 - w * 0.14, ym + s * 0.45),
            Contour::rect_cw(x0, 0.0, x1, s),
        ],
        'F' => vec![
            Contour::rect_cw(x0, 0.0, x0 + s, h),
            Contour::rect_cw(x0, h - s, x1, h),
            Contour::rect_cw(x0, ym - s * 0.45, x1 - w * 0.14, ym + s * 0.45),
        ],
        'L' => vec![
            Contour::rect_cw(x0, 0.0, x0 + s, h),
            Contour::rect_cw(x0, 0.0, x1, s),
        ],
        _ => vec![
            Contour::rect_cw(x0, h - s, x1, h),
            Contour::rect_cw(xm - s * 0.5, 0.0, xm + s * 0.5, h),
        ],
    }
}

fn build_himnw(ch: char, x0: f32, w: f32, h: f32, s: f32) -> Vec<Contour> {
    let x1 = x0 + w;
    let xm = x0 + w * 0.5;
    let ym = h * 0.5;
    match ch {
        'H' => vec![
            Contour::rect_cw(x0, 0.0, x0 + s, h),
            Contour::rect_cw(x1 - s, 0.0, x1, h),
            Contour::rect_cw(x0, ym - s * 0.45, x1, ym + s * 0.45),
        ],
        'I' => vec![Contour::rect_cw(xm - s * 0.5, 0.0, xm + s * 0.5, h)],
        'N' => vec![
            Contour::rect_cw(x0, 0.0, x0 + s, h),
            Contour::rect_cw(x1 - s, 0.0, x1, h),
            bar_quad((x0 + s * 0.4, h), (x1 - s * 0.4, 0.0), s * 0.92),
        ],
        'M' => vec![
            Contour::rect_cw(x0, 0.0, x0 + s, h),
            Contour::rect_cw(x1 - s, 0.0, x1, h),
            bar_quad((x0 + s * 0.45, h), (xm, h * 0.25), s * 0.85),
            bar_quad((x1 - s * 0.45, h), (xm, h * 0.25), s * 0.85),
        ],
        _ => vec![
            bar_quad((x0 + s * 0.3, h), (x0 + w * 0.25, 0.0), s * 0.88),
            bar_quad((x0 + w * 0.25, 0.0), (xm, h * 0.62), s * 0.82),
            bar_quad((xm, h * 0.62), (x1 - w * 0.25, 0.0), s * 0.82),
            bar_quad((x1 - w * 0.25, 0.0), (x1 - s * 0.3, h), s * 0.88),
        ],
    }
}

fn build_juvy(ch: char, x0: f32, w: f32, h: f32, s: f32) -> Vec<Contour> {
    let x1 = x0 + w;
    let xm = x0 + w * 0.5;
    match ch {
        'J' => vec![
            Contour::rect_cw(x1 - s, s * 0.5, x1, h),
            Contour::rect_cw(x0 + w * 0.15, 0.0, x1, s),
            Contour::rect_cw(x0 + w * 0.15, 0.0, x0 + w * 0.15 + s, h * 0.26),
        ],
        'U' => vec![
            Contour::rect_cw(x0, s * 0.5, x0 + s, h),
            Contour::rect_cw(x1 - s, s * 0.5, x1, h),
            Contour::rect_cw(x0, 0.0, x1, s),
        ],
        'V' => vec![
            bar_quad((x0 + s * 0.35, h), (xm, 0.0), s),
            bar_quad((x1 - s * 0.35, h), (xm, 0.0), s),
        ],
        _ => vec![
            bar_quad((x0 + s * 0.35, h), (xm, h * 0.45), s * 0.92),
            bar_quad((x1 - s * 0.35, h), (xm, h * 0.45), s * 0.92),
            Contour::rect_cw(xm - s * 0.48, 0.0, xm + s * 0.48, h * 0.50),
        ],
    }
}

fn build_kxzs(ch: char, x0: f32, w: f32, h: f32, s: f32) -> Vec<Contour> {
    let x1 = x0 + w;
    let ym = h * 0.5;
    match ch {
        'K' => vec![
            Contour::rect_cw(x0, 0.0, x0 + s, h),
            bar_quad((x0 + s * 0.6, ym * 0.85), (x1 - s * 0.3, h), s * 0.9),
            bar_quad((x0 + s * 0.8, ym * 1.1), (x1 - s * 0.2, 0.0), s * 0.9),
        ],
        'X' => vec![
            bar_quad((x0 + s * 0.25, h), (x1 - s * 0.25, 0.0), s * 0.92),
            bar_quad((x1 - s * 0.25, h), (x0 + s * 0.25, 0.0), s * 0.92),
        ],
        'Z' => vec![
            Contour::rect_cw(x0, h - s, x1, h),
            bar_quad((x1 - s * 0.3, h - s * 0.4), (x0 + s * 0.3, s * 0.4), s * 0.92),
            Contour::rect_cw(x0, 0.0, x1, s),
        ],
        _ => vec![
            Contour::rect_cw(x0, h - s, x1, h),
            Contour::rect_cw(x0, ym, x0 + s, h),
            Contour::rect_cw(x0, ym - s * 0.45, x1, ym + s * 0.45),
            Contour::rect_cw(x1 - s, 0.0, x1, ym),
            Contour::rect_cw(x0, 0.0, x1, s),
        ],
    }
}

fn build_digits_punct(ch: char, x0: f32, w: f32, h: f32, s: f32) -> Vec<Contour> {
    let x1 = x0 + w;
    let xm = x0 + w * 0.5;
    let ym = h * 0.5;
    match ch {
        '1' => vec![Contour::rect_cw(xm - s * 0.5, 0.0, xm + s * 0.5, h)],
        '2' => vec![
            Contour::rect_cw(x0, h - s, x1, h),
            Contour::rect_cw(x1 - s, ym, x1, h),
            Contour::rect_cw(x0, ym - s * 0.45, x1, ym + s * 0.45),
            Contour::rect_cw(x0, 0.0, x0 + s, ym),
            Contour::rect_cw(x0, 0.0, x1, s),
        ],
        '3' => vec![
            Contour::rect_cw(x0, h - s, x1, h),
            Contour::rect_cw(x0, ym - s * 0.45, x1, ym + s * 0.45),
            Contour::rect_cw(x0, 0.0, x1, s),
            Contour::rect_cw(x1 - s, 0.0, x1, h),
        ],
        '4' => vec![
            Contour::rect_cw(x0, ym, x0 + s, h),
            Contour::rect_cw(x0, ym - s * 0.45, x1, ym + s * 0.45),
            Contour::rect_cw(x1 - s, 0.0, x1, h),
        ],
        '5' => build_kxzs('S', x0, w, h, s),
        '7' => vec![
            Contour::rect_cw(x0, h - s, x1, h),
            bar_quad((x1 - s * 0.4, h - s * 0.3), (x0 + w * 0.3, 0.0), s),
        ],
        '.' | ',' => vec![Contour::rect_cw(xm - s * 0.5, 0.0, xm + s * 0.5, s * 1.15)],
        '-' => vec![Contour::rect_cw(x0, ym - s * 0.45, x1, ym + s * 0.45)],
        '!' => vec![
            Contour::rect_cw(xm - s * 0.45, s * 1.9, xm + s * 0.45, h),
            Contour::rect_cw(xm - s * 0.48, 0.0, xm + s * 0.48, s * 1.15),
        ],
        ':' | ';' => vec![
            Contour::rect_cw(xm - s * 0.45, h * 0.58, xm + s * 0.45, h * 0.58 + s * 1.1),
            Contour::rect_cw(xm - s * 0.45, s * 0.2, xm + s * 0.45, s * 1.3),
        ],
        '/' => vec![bar_quad((x0 + s * 0.2, 0.0), (x1 - s * 0.2, h), s * 0.85)],
        '+' => vec![
            Contour::rect_cw(x0, ym - s * 0.45, x1, ym + s * 0.45),
            Contour::rect_cw(xm - s * 0.45, ym - w * 0.45, xm + s * 0.45, ym + w * 0.45),
        ],
        '=' => vec![
            Contour::rect_cw(x0, ym + s * 0.65, x1, ym + s * 1.55),
            Contour::rect_cw(x0, ym - s * 1.55, x1, ym - s * 0.65),
        ],
        '?' => vec![
            Contour::rect_cw(x0, h - s, x1, h),
            Contour::rect_cw(x1 - s, ym, x1, h),
            Contour::rect_cw(xm - s * 0.45, ym - s * 0.45, x1, ym + s * 0.45),
            Contour::rect_cw(xm - s * 0.45, s * 1.9, xm + s * 0.45, ym),
            Contour::rect_cw(xm - s * 0.48, 0.0, xm + s * 0.48, s * 1.15),
        ],
        _ => vec![
            Contour::rect_cw(x0, 0.0, x0 + s, h),
            Contour::rect_cw(x1 - s, 0.0, x1, h),
            Contour::rect_cw(x0, h - s, x1, h),
            Contour::rect_cw(x0, ym - s * 0.45, x1, ym + s * 0.45),
            Contour::rect_cw(x0, 0.0, x1, s),
        ],
    }
}
