//! 9. Vector Halftone, Woodcut Engraving & Stipple Generator:
//! Convert luminance fields or gradients into crisp scalable vector circle halftone grids,
//! variable-width woodcut engraving lines, or blue-noise stipple dots (outputting clean SVG paths).

use std::collections::HashMap;
use std::f64::consts::TAU;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use super::geom2d::{Rect2D, Vec2D, polygon_to_svg_d};

/// Continuous luminance field (`0.0` = black/dark, `1.0` = white/bright).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum LuminanceField {
    LinearGradient { angle_deg: f64, min_luma: f64, max_luma: f64 },
    RadialGradient { center: Vec2D, radius: f64, inner_luma: f64, outer_luma: f64 },
    Grid { width: usize, height: usize, values: Vec<f32> },
}

impl LuminanceField {
    /// Sample luminance in `0.0..=1.0` at point `p` within `bounds`.
    pub fn sample(&self, p: Vec2D, bounds: Rect2D) -> f64 {
        let u = if bounds.width.abs() > 1e-9 { ((p.x - bounds.x) / bounds.width).clamp(0.0, 1.0) } else { 0.5 };
        let v = if bounds.height.abs() > 1e-9 { ((p.y - bounds.y) / bounds.height).clamp(0.0, 1.0) } else { 0.5 };
        match self {
            Self::LinearGradient { angle_deg, min_luma, max_luma } => {
                let (s, c) = angle_deg.to_radians().sin_cos();
                let proj = ((u - 0.5) * c + (v - 0.5) * s + 0.5).clamp(0.0, 1.0);
                (min_luma + (max_luma - min_luma) * proj).clamp(0.0, 1.0)
            }
            Self::RadialGradient { center, radius, inner_luma, outer_luma } => {
                let r = radius.abs().max(1e-6);
                let t = (p.dist(*center) / r).clamp(0.0, 1.0);
                (inner_luma + (outer_luma - inner_luma) * t).clamp(0.0, 1.0)
            }
            Self::Grid { width, height, values } => {
                if *width == 0 || *height == 0 || values.len() < width.saturating_mul(*height) {
                    return 0.5;
                }
                let gx = u * ((*width - 1) as f64);
                let gy = v * ((*height - 1) as f64);
                let x0 = (gx.floor() as usize).min(width - 1);
                let y0 = (gy.floor() as usize).min(height - 1);
                let x1 = (x0 + 1).min(width - 1);
                let y1 = (y0 + 1).min(height - 1);
                let fx = gx - (x0 as f64);
                let fy = gy - (y0 as f64);
                let s00 = f64::from(values[y0 * width + x0]);
                let s10 = f64::from(values[y0 * width + x1]);
                let s01 = f64::from(values[y1 * width + x0]);
                let s11 = f64::from(values[y1 * width + x1]);
                let top = s00 + (s10 - s00) * fx;
                let bot = s01 + (s11 - s01) * fx;
                (top + (bot - top) * fy).clamp(0.0, 1.0)
            }
        }
    }
}

/// Halftone / engraving / stipple generation mode.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum HalftoneStyle {
    CircleGrid {
        spacing: f64,
        angle_deg: f64,
        min_radius: f64,
        max_radius: f64,
        invert: bool,
    },
    WoodcutEngraving {
        line_spacing: f64,
        angle_deg: f64,
        wave_amplitude: f64,
        wave_freq: f64,
        min_width: f64,
        max_width: f64,
        sample_step: f64,
    },
    BlueNoiseStipple {
        dot_count: usize,
        dot_radius: f64,
        seed: u64,
    },
}

/// One circular dot primitive.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HalftoneDot {
    pub center: Vec2D,
    pub radius: f64,
}

/// Scalable vector halftone / engraving output.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HalftoneResult {
    pub dots: Vec<HalftoneDot>,
    pub ribbons: Vec<Vec<Vec2D>>,
    pub svg_paths: Vec<String>,
    pub svg_document: String,
    pub primitive_count: usize,
}

fn circle_svg_path(c: Vec2D, r: f64) -> String {
    format!("M{:.3} {:.3} a{:.3} {:.3} 0 1 0 {:.3} 0 a{:.3} {:.3} 0 1 0 {:.3} 0 Z", c.x - r, c.y, r, r, 2.0 * r, r, r, -2.0 * r)
}

/// Deterministic XorShift64* PRNG for repeatable blue-noise stippling.
struct FastRng(u64);

impl FastRng {
    fn new(seed: u64) -> Self {
        Self(if seed == 0 { 0x9E37_79B9_7F4A_7C15 } else { seed })
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn next_f64(&mut self) -> f64 {
        let bits = self.next_u64() >> 11;
        (bits as f64) * (1.0 / ((1u64 << 53) as f64))
    }
}

fn generate_circle_grid(bounds: Rect2D, field: &LuminanceField, style: HalftoneStyle) -> (Vec<HalftoneDot>, Vec<String>) {
    let HalftoneStyle::CircleGrid { spacing, angle_deg, min_radius, max_radius, invert } = style else {
        return (Vec::new(), Vec::new());
    };
    let step = spacing.abs().max(2.0);
    let r_min = min_radius.max(0.0);
    let r_max = max_radius.max(r_min + 0.1);
    let center = bounds.center();
    let diag = bounds.width.hypot(bounds.height) * 0.55;
    let steps = ((diag / step).ceil() as i32).clamp(1, 200);
    let (sa, ca) = angle_deg.to_radians().sin_cos();

    let mut dots = Vec::new();
    let mut svg_paths = Vec::new();
    for gy in -steps..=steps {
        for gx in -steps..=steps {
            let lx = f64::from(gx) * step;
            let ly = f64::from(gy) * step;
            let pt = Vec2D::new(center.x + lx * ca - ly * sa, center.y + lx * sa + ly * ca);
            if !bounds.contains(pt) {
                continue;
            }
            let luma = field.sample(pt, bounds);
            let weight = if invert { luma } else { 1.0 - luma };
            let r = r_min + (r_max - r_min) * weight.clamp(0.0, 1.0).sqrt();
            if r > 0.08 {
                dots.push(HalftoneDot { center: pt, radius: r });
                svg_paths.push(circle_svg_path(pt, r));
            }
        }
    }
    (dots, svg_paths)
}

fn generate_woodcut(bounds: Rect2D, field: &LuminanceField, style: HalftoneStyle) -> (Vec<Vec<Vec2D>>, Vec<String>) {
    let HalftoneStyle::WoodcutEngraving {
        line_spacing,
        angle_deg,
        wave_amplitude,
        wave_freq,
        min_width,
        max_width,
        sample_step,
    } = style
    else {
        return (Vec::new(), Vec::new());
    };
    let spacing = line_spacing.abs().max(2.0);
    let step = sample_step.abs().max(2.0);
    let w_min = min_width.max(0.1);
    let w_max = max_width.max(w_min + 0.2);
    let center = bounds.center();
    let diag = bounds.width.hypot(bounds.height) * 0.55;
    let line_count = ((diag / spacing).ceil() as i32).clamp(1, 150);
    let samples = ((2.0 * diag / step).ceil() as usize).clamp(4, 240);
    let (sa, ca) = angle_deg.to_radians().sin_cos();
    let dir = Vec2D::new(ca, sa);
    let perp = Vec2D::new(-sa, ca);

    let mut ribbons = Vec::new();
    let mut svg_paths = Vec::new();

    for line_idx in -line_count..=line_count {
        let base_off = f64::from(line_idx) * spacing;
        let mut upper = Vec::new();
        let mut lower = Vec::new();
        for s in 0..=samples {
            let along = -diag + (2.0 * diag) * (s as f64) / (samples as f64);
            let wave = wave_amplitude * (along * wave_freq * TAU / bounds.width.max(1.0)).sin();
            let pt = center.add(dir.scale(along)).add(perp.scale(base_off + wave));
            if !bounds.contains(pt) {
                continue;
            }
            let darkness = (1.0 - field.sample(pt, bounds)).clamp(0.0, 1.0);
            let half_w = 0.5 * (w_min + (w_max - w_min) * darkness);
            upper.push(pt.add(perp.scale(half_w)));
            lower.push(pt.sub(perp.scale(half_w)));
        }
        if upper.len() >= 2 {
            let mut ribbon = upper;
            lower.reverse();
            ribbon.extend(lower);
            svg_paths.push(polygon_to_svg_d(&ribbon, true));
            ribbons.push(ribbon);
        }
    }
    (ribbons, svg_paths)
}

fn nearest_dist_sq(pt: Vec2D, cell_size: f64, grid: &HashMap<(i32, i32), Vec<Vec2D>>) -> f64 {
    let cx = (pt.x / cell_size).floor() as i32;
    let cy = (pt.y / cell_size).floor() as i32;
    let mut best = f64::INFINITY;
    for dy in -1..=1 {
        for dx in -1..=1 {
            if let Some(bucket) = grid.get(&(cx + dx, cy + dy)) {
                for &q in bucket {
                    best = best.min(pt.sub(q).len_sq());
                }
            }
        }
    }
    best
}

fn generate_blue_noise_stipple(bounds: Rect2D, field: &LuminanceField, style: HalftoneStyle) -> (Vec<HalftoneDot>, Vec<String>) {
    let HalftoneStyle::BlueNoiseStipple { dot_count, dot_radius, seed } = style else {
        return (Vec::new(), Vec::new());
    };
    let target = dot_count.clamp(1, 5_000);
    let radius = dot_radius.abs().max(0.25);
    let area = (bounds.width * bounds.height).max(1.0);
    let cell_size = (area / (target as f64)).sqrt().max(radius * 2.0);
    let mut rng = FastRng::new(seed);
    let mut grid: HashMap<(i32, i32), Vec<Vec2D>> = HashMap::new();
    let mut dots = Vec::with_capacity(target);
    let mut svg_paths = Vec::with_capacity(target);

    // Mitchell's best-candidate blue-noise approximation accelerated by spatial hashing.
    for _ in 0..target {
        let mut best_pt = bounds.center();
        let mut best_score = -1.0f64;
        for _ in 0..8 {
            let px = bounds.x + rng.next_f64() * bounds.width;
            let py = bounds.y + rng.next_f64() * bounds.height;
            let cand = Vec2D::new(px, py);
            let darkness = (1.0 - field.sample(cand, bounds)).clamp(0.05, 1.0);
            let dist_sq = nearest_dist_sq(cand, cell_size, &grid);
            let clamped_d = if dist_sq.is_finite() { dist_sq.sqrt().min(cell_size * 2.0) } else { cell_size * 2.0 };
            let score = clamped_d * darkness;
            if score > best_score {
                best_score = score;
                best_pt = cand;
            }
        }
        let cx = (best_pt.x / cell_size).floor() as i32;
        let cy = (best_pt.y / cell_size).floor() as i32;
        grid.entry((cx, cy)).or_default().push(best_pt);
        let darkness = (1.0 - field.sample(best_pt, bounds)).clamp(0.15, 1.0);
        let r = radius * (0.45 + 0.55 * darkness);
        dots.push(HalftoneDot { center: best_pt, radius: r });
        svg_paths.push(circle_svg_path(best_pt, r));
    }
    (dots, svg_paths)
}

/// Convert a luminance field into scalable vector halftone dots, woodcut ribbons, or blue-noise stipple.
pub fn generate_halftone(bounds: Rect2D, field: &LuminanceField, style: HalftoneStyle, ink_hex: &str) -> HalftoneResult {
    let (dots, ribbons, svg_paths) = match style {
        HalftoneStyle::CircleGrid { .. } => {
            let (d, p) = generate_circle_grid(bounds, field, style);
            (d, Vec::new(), p)
        }
        HalftoneStyle::WoodcutEngraving { .. } => {
            let (r, p) = generate_woodcut(bounds, field, style);
            (Vec::new(), r, p)
        }
        HalftoneStyle::BlueNoiseStipple { .. } => {
            let (d, p) = generate_blue_noise_stipple(bounds, field, style);
            (d, Vec::new(), p)
        }
    };

    let fill = if ink_hex.trim().is_empty() { "#111111" } else { ink_hex.trim() };
    let mut svg = String::new();
    let _ = write!(
        svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{:.2} {:.2} {:.2} {:.2}\">",
        bounds.x,
        bounds.y,
        bounds.width.max(1.0),
        bounds.height.max(1.0)
    );
    for path in &svg_paths {
        let _ = write!(svg, "<path d=\"{path}\" fill=\"{fill}\"/>");
    }
    svg.push_str("</svg>");

    let primitive_count = dots.len() + ribbons.len();
    HalftoneResult { dots, ribbons, svg_paths, svg_document: svg, primitive_count }
}
