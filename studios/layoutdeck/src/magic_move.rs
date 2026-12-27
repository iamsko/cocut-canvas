//! Smooth object-matching slide morph transitions (Magic Move) and fast pure-Rust RGBA renderer.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::document::{
    ChartFrameData, ChartKind, ColorRgba, Frame, FrameKind, LayoutDocument, RectF, ShapeKind,
    TableFrameData, TransitionEasing, finite_or, sanitize_unit,
};
use crate::text_flow::layout_text_in_frame;

const LOW_SPEC_MAX_SIDE: u32 = 960;
const ABS_MAX_SIDE: u32 = 3840;

/// How an element was paired between Slide N and Slide N+1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchKind {
    SemanticTag,
    ExactId,
    Entering,
    Exiting,
}

/// Pairing result between two consecutive slides.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MatchedElement {
    pub key: String,
    pub match_kind: MatchKind,
    pub from: Option<Frame>,
    pub to: Option<Frame>,
}

/// Interpolated presentation frame ready for software rendering or inspection.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MagicMoveFrame {
    pub width_pt: f32,
    pub height_pt: f32,
    pub background: ColorRgba,
    pub t_raw: f32,
    pub t_eased: f32,
    pub matched_count: usize,
    pub entering_count: usize,
    pub exiting_count: usize,
    pub frames: Vec<Frame>,
}

/// Configuration for RGBA software rendering.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenderOptions {
    pub max_width: u32,
    pub max_height: u32,
    pub low_spec: bool,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self { max_width: 1280, max_height: 720, low_spec: false }
    }
}

/// Rendered straight-alpha RGBA8 frame buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderedRgba {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// Evaluate a smooth easing curve on `t` in `0.0..=1.0`.
pub fn evaluate_easing(easing: TransitionEasing, t: f32) -> f32 {
    let x = sanitize_unit(t);
    match easing {
        TransitionEasing::Linear => x,
        TransitionEasing::SmoothStep => x * x * (3.0 - 2.0 * x),
        TransitionEasing::EaseInOutCubic => {
            if x < 0.5 {
                4.0 * x * x * x
            } else {
                let f = -2.0 * x + 2.0;
                1.0 - (f * f * f) * 0.5
            }
        }
        TransitionEasing::EaseOutQuart => {
            let f = 1.0 - x;
            1.0 - f * f * f * f
        }
    }
}

/// Shortest-arc angular interpolation in degrees.
pub fn lerp_angle_deg(from_deg: f32, to_deg: f32, t: f32) -> f32 {
    let a = finite_or(from_deg, 0.0);
    let b = finite_or(to_deg, 0.0);
    let mut delta = (b - a) % 360.0;
    if delta > 180.0 {
        delta -= 360.0;
    } else if delta < -180.0 {
        delta += 360.0;
    }
    a + delta * sanitize_unit(t)
}

/// Pair frames between Slide N and Slide N+1 by `semantic_tag` first, then by exact `id`.
pub fn match_slide_frames(from_frames: &[Frame], to_frames: &[Frame]) -> Vec<MatchedElement> {
    let mut to_by_tag: HashMap<&str, usize> = HashMap::new();
    let mut to_by_id: HashMap<&str, usize> = HashMap::new();
    let mut to_used = vec![false; to_frames.len()];

    for (idx, f) in to_frames.iter().enumerate() {
        if let Some(tag) = f.semantic_tag.as_deref().filter(|s| !s.is_empty()) {
            to_by_tag.entry(tag).or_insert(idx);
        }
        to_by_id.entry(f.id.as_str()).or_insert(idx);
    }

    let mut pairs = Vec::with_capacity(from_frames.len() + to_frames.len());

    for src in from_frames {
        let mut matched: Option<(usize, MatchKind, String)> = None;
        if let Some(tag) = src.semantic_tag.as_deref().filter(|s| !s.is_empty()) {
            if let Some(&t_idx) = to_by_tag.get(tag) {
                if !to_used[t_idx] {
                    matched = Some((t_idx, MatchKind::SemanticTag, format!("tag:{tag}")));
                }
            }
        }
        if matched.is_none() {
            if let Some(&t_idx) = to_by_id.get(src.id.as_str()) {
                if !to_used[t_idx] {
                    matched = Some((t_idx, MatchKind::ExactId, format!("id:{}", src.id)));
                }
            }
        }

        if let Some((t_idx, kind, key)) = matched {
            to_used[t_idx] = true;
            pairs.push(MatchedElement {
                key,
                match_kind: kind,
                from: Some(src.clone()),
                to: Some(to_frames[t_idx].clone()),
            });
        } else {
            pairs.push(MatchedElement {
                key: format!("exit:{}", src.id),
                match_kind: MatchKind::Exiting,
                from: Some(src.clone()),
                to: None,
            });
        }
    }

    for (idx, dst) in to_frames.iter().enumerate() {
        if !to_used[idx] {
            pairs.push(MatchedElement {
                key: format!("enter:{}", dst.id),
                match_kind: MatchKind::Entering,
                from: None,
                to: Some(dst.clone()),
            });
        }
    }

    pairs
}

/// Compute a smooth Magic Move morphed slide between `from_page` and `to_page` at normalized time `t`.
pub fn interpolate_magic_move(
    doc: &LayoutDocument,
    from_page: usize,
    to_page: usize,
    t: f32,
    easing: TransitionEasing,
) -> Result<MagicMoveFrame, String> {
    let src_page = doc
        .pages
        .get(from_page)
        .ok_or_else(|| format!("from_page {from_page} out of range (pages: {})", doc.pages.len()))?;
    let dst_page = doc
        .pages
        .get(to_page)
        .ok_or_else(|| format!("to_page {to_page} out of range (pages: {})", doc.pages.len()))?;

    let t_raw = sanitize_unit(t);
    let u = evaluate_easing(easing, t_raw);
    let from_frames = doc.resolve_page_frames(from_page);
    let to_frames = doc.resolve_page_frames(to_page);
    let pairs = match_slide_frames(&from_frames, &to_frames);

    let mut matched_count = 0usize;
    let mut entering_count = 0usize;
    let mut exiting_count = 0usize;
    let mut out_frames = Vec::with_capacity(pairs.len());

    for pair in pairs {
        match (pair.from, pair.to) {
            (Some(a), Some(b)) => {
                matched_count += 1;
                out_frames.push(morph_frame(&a, &b, u));
            }
            (Some(mut a), None) => {
                exiting_count += 1;
                a.opacity = (sanitize_unit(a.opacity) * (1.0 - u)).clamp(0.0, 1.0);
                if a.opacity > 0.005 {
                    out_frames.push(a);
                }
            }
            (None, Some(mut b)) => {
                entering_count += 1;
                b.opacity = (sanitize_unit(b.opacity) * u).clamp(0.0, 1.0);
                if b.opacity > 0.005 {
                    out_frames.push(b);
                }
            }
            (None, None) => {}
        }
    }

    out_frames.sort_by_key(|f| f.z_index);

    let bg_from = doc.effective_page_background(from_page);
    let bg_to = doc.effective_page_background(to_page);

    Ok(MagicMoveFrame {
        width_pt: (src_page.width_pt + (dst_page.width_pt - src_page.width_pt) * u).max(1.0),
        height_pt: (src_page.height_pt + (dst_page.height_pt - src_page.height_pt) * u).max(1.0),
        background: bg_from.lerp(bg_to, u),
        t_raw,
        t_eased: u,
        matched_count,
        entering_count,
        exiting_count,
        frames: out_frames,
    })
}

fn morph_frame(a: &Frame, b: &Frame, u: f32) -> Frame {
    let mut base = if u < 0.5 { a.clone() } else { b.clone() };
    base.bounds = a.bounds.lerp(b.bounds, u);
    base.rotation_deg = lerp_angle_deg(a.rotation_deg, b.rotation_deg, u);
    base.opacity = (sanitize_unit(a.opacity) + (sanitize_unit(b.opacity) - sanitize_unit(a.opacity)) * u).clamp(0.0, 1.0);
    base.z_index = ((a.z_index as f32) + ((b.z_index - a.z_index) as f32) * u).round() as i32;

    match (&a.kind, &b.kind, &mut base.kind) {
        (FrameKind::Shape(sa), FrameKind::Shape(sb), FrameKind::Shape(dst)) => {
            dst.fill = sa.fill.lerp(sb.fill, u);
            dst.stroke = match (sa.stroke, sb.stroke) {
                (Some(ca), Some(cb)) => Some(ca.lerp(cb, u)),
                (Some(ca), None) => Some(ca.lerp(ColorRgba::TRANSPARENT, u)),
                (None, Some(cb)) => Some(ColorRgba::TRANSPARENT.lerp(cb, u)),
                (None, None) => None,
            };
            dst.stroke_width_pt = sa.stroke_width_pt + (sb.stroke_width_pt - sa.stroke_width_pt) * u;
        }
        (FrameKind::Text(ta), FrameKind::Text(tb), FrameKind::Text(dst)) => {
            dst.fill = match (ta.fill, tb.fill) {
                (Some(ca), Some(cb)) => Some(ca.lerp(cb, u)),
                (Some(ca), None) => Some(ca.lerp(ColorRgba::TRANSPARENT, u)),
                (None, Some(cb)) => Some(ColorRgba::TRANSPARENT.lerp(cb, u)),
                (None, None) => None,
            };
        }
        (FrameKind::Image(ia), FrameKind::Image(ib), FrameKind::Image(dst)) => {
            dst.placeholder_color = ia.placeholder_color.lerp(ib.placeholder_color, u);
        }
        (FrameKind::Chart(ca), FrameKind::Chart(cb), FrameKind::Chart(dst)) => {
            dst.accent = ca.accent.lerp(cb.accent, u);
            dst.secondary = ca.secondary.lerp(cb.secondary, u);
            let len = ca.values.len().min(cb.values.len());
            if len > 0 && dst.values.len() >= len {
                for i in 0..len {
                    dst.values[i] = ca.values[i] + (cb.values[i] - ca.values[i]) * u;
                }
            }
        }
        _ => {}
    }

    base
}

/// Render a single page of `doc` to straight-alpha RGBA8 pixels.
pub fn render_page_rgba(doc: &LayoutDocument, page_index: usize, options: RenderOptions) -> Result<RenderedRgba, String> {
    let page = doc
        .pages
        .get(page_index)
        .ok_or_else(|| format!("page index {page_index} out of range"))?;
    let frame = MagicMoveFrame {
        width_pt: finite_or(page.width_pt, 960.0).max(1.0),
        height_pt: finite_or(page.height_pt, 540.0).max(1.0),
        background: doc.effective_page_background(page_index),
        t_raw: 0.0,
        t_eased: 0.0,
        matched_count: 0,
        entering_count: 0,
        exiting_count: 0,
        frames: doc.resolve_page_frames(page_index),
    };
    Ok(render_deck_frame_rgba(doc, &frame, options))
}

/// Render a [`MagicMoveFrame`] to a flat straight-alpha RGBA8 buffer with zero per-pixel allocations.
pub fn render_deck_frame_rgba(
    doc: &LayoutDocument,
    deck_frame: &MagicMoveFrame,
    options: RenderOptions,
) -> RenderedRgba {
    let (out_w, out_h, scale) = compute_output_dims(deck_frame.width_pt, deck_frame.height_pt, options);
    let mut canvas = CanvasRgba::new(out_w, out_h, deck_frame.background);

    for frame in &deck_frame.frames {
        if !frame.visible || sanitize_unit(frame.opacity) <= 0.004 {
            continue;
        }
        render_frame_to_canvas(doc, frame, scale, &mut canvas);
    }

    RenderedRgba { width: out_w, height: out_h, pixels: canvas.pixels }
}

fn compute_output_dims(width_pt: f32, height_pt: f32, options: RenderOptions) -> (u32, u32, f32) {
    let w_pt = finite_or(width_pt, 960.0).max(1.0);
    let h_pt = finite_or(height_pt, 540.0).max(1.0);
    let side_cap = if options.low_spec { LOW_SPEC_MAX_SIDE } else { ABS_MAX_SIDE };
    let max_w = if options.max_width == 0 { side_cap } else { options.max_width.min(side_cap) };
    let max_h = if options.max_height == 0 { side_cap } else { options.max_height.min(side_cap) };

    let sx = (max_w as f32) / w_pt;
    let sy = (max_h as f32) / h_pt;
    let scale = sx.min(sy).clamp(0.05, 4.0);
    let out_w = ((w_pt * scale).round() as u32).clamp(1, max_w.max(1));
    let out_h = ((h_pt * scale).round() as u32).clamp(1, max_h.max(1));
    (out_w, out_h, scale)
}

struct CanvasRgba {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl CanvasRgba {
    fn new(width: u32, height: u32, bg: ColorRgba) -> Self {
        let count = (width as usize).saturating_mul(height as usize);
        let mut pixels = vec![0u8; count.saturating_mul(4)];
        for chunk in pixels.chunks_exact_mut(4) {
            chunk[0] = bg.r;
            chunk[1] = bg.g;
            chunk[2] = bg.b;
            chunk[3] = 255;
        }
        Self { width, height, pixels }
    }

    #[inline]
    fn blend_pixel(&mut self, x: i32, y: i32, color: ColorRgba, opacity: f32) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let alpha = (f32::from(color.a) / 255.0) * sanitize_unit(opacity);
        if alpha <= 0.002 {
            return;
        }
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        if idx + 3 >= self.pixels.len() {
            return;
        }
        let inv = 1.0 - alpha;
        self.pixels[idx] = (f32::from(color.r) * alpha + f32::from(self.pixels[idx]) * inv).round().clamp(0.0, 255.0) as u8;
        self.pixels[idx + 1] =
            (f32::from(color.g) * alpha + f32::from(self.pixels[idx + 1]) * inv).round().clamp(0.0, 255.0) as u8;
        self.pixels[idx + 2] =
            (f32::from(color.b) * alpha + f32::from(self.pixels[idx + 2]) * inv).round().clamp(0.0, 255.0) as u8;
        self.pixels[idx + 3] = 255;
    }

    fn fill_rect(&mut self, rect: RectF, color: ColorRgba, opacity: f32) {
        let r = rect.sanitized();
        let x0 = (r.x.floor() as i32).max(0);
        let y0 = (r.y.floor() as i32).max(0);
        let x1 = (r.right().ceil() as i32).min(self.width as i32);
        let y1 = (r.bottom().ceil() as i32).min(self.height as i32);
        for py in y0..y1 {
            for px in x0..x1 {
                self.blend_pixel(px, py, color, opacity);
            }
        }
    }

    fn stroke_rect(&mut self, rect: RectF, color: ColorRgba, thickness: f32, opacity: f32) {
        let t = finite_or(thickness, 1.0).max(1.0);
        let r = rect.sanitized();
        self.fill_rect(RectF::new(r.x, r.y, r.width, t), color, opacity);
        self.fill_rect(RectF::new(r.x, (r.bottom() - t).max(r.y), r.width, t), color, opacity);
        self.fill_rect(RectF::new(r.x, r.y, t, r.height), color, opacity);
        self.fill_rect(RectF::new((r.right() - t).max(r.x), r.y, t, r.height), color, opacity);
    }

    fn fill_rotated_shape(&mut self, rect: RectF, kind: ShapeKind, rotation_deg: f32, color: ColorRgba, opacity: f32) {
        let r = rect.sanitized();
        if r.width < 0.5 || r.height < 0.5 {
            return;
        }
        let (cx, cy) = r.center();
        let hw = r.width * 0.5;
        let hh = r.height * 0.5;
        let rad = finite_or(rotation_deg, 0.0).to_radians();
        let (sin_a, cos_a) = rad.sin_cos();

        let ext_x = hw * cos_a.abs() + hh * sin_a.abs();
        let ext_y = hw * sin_a.abs() + hh * cos_a.abs();
        let x0 = ((cx - ext_x).floor() as i32).max(0);
        let y0 = ((cy - ext_y).floor() as i32).max(0);
        let x1 = ((cx + ext_x).ceil() as i32).min(self.width as i32);
        let y1 = ((cy + ext_y).ceil() as i32).min(self.height as i32);

        let max_corner_r = hw.min(hh).max(0.0);
        let corner_r = match kind {
            ShapeKind::RoundedRect { radius_pt } => finite_or(radius_pt, 4.0).clamp(0.0, max_corner_r),
            ShapeKind::Badge => max_corner_r,
            _ => 0.0,
        };

        for py in y0..y1 {
            let dy = (py as f32 + 0.5) - cy;
            for px in x0..x1 {
                let dx = (px as f32 + 0.5) - cx;
                let lx = dx * cos_a + dy * sin_a;
                let ly = -dx * sin_a + dy * cos_a;
                let inside = match kind {
                    ShapeKind::Rectangle => lx.abs() <= hw && ly.abs() <= hh,
                    ShapeKind::Ellipse => {
                        let nx = lx / hw.max(0.5);
                        let ny = ly / hh.max(0.5);
                        nx * nx + ny * ny <= 1.0
                    }
                    ShapeKind::RoundedRect { .. } | ShapeKind::Badge => {
                        let qx = (lx.abs() - (hw - corner_r)).max(0.0);
                        let qy = (ly.abs() - (hh - corner_r)).max(0.0);
                        qx * qx + qy * qy <= corner_r * corner_r
                    }
                    ShapeKind::Line => lx.abs() <= hw && ly.abs() <= 1.25_f32.max(hh * 0.2),
                };
                if inside {
                    self.blend_pixel(px, py, color, opacity);
                }
            }
        }
    }

    fn draw_line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, color: ColorRgba, opacity: f32) {
        let dx = x1 - x0;
        let dy = y1 - y0;
        let steps = dx.abs().max(dy.abs()).ceil().clamp(1.0, 4096.0) as i32;
        for i in 0..=steps {
            let frac = (i as f32) / (steps as f32);
            let px = (x0 + dx * frac).round() as i32;
            let py = (y0 + dy * frac).round() as i32;
            self.blend_pixel(px, py, color, opacity);
        }
    }

    fn draw_text_line(&mut self, text: &str, x: f32, y: f32, font_px: f32, color: ColorRgba, opacity: f32) {
        let scale = (font_px / 7.0).clamp(1.0, 10.0).round() as i32;
        let adv = scale * 6;
        let mut cursor_x = x.round() as i32;
        let base_y = y.round() as i32;

        for ch in text.chars() {
            if cursor_x >= self.width as i32 {
                break;
            }
            let glyph = glyph_5x7(ch);
            for (row, &bits) in glyph.iter().enumerate() {
                for col in 0..5 {
                    if (bits & (1 << (4 - col))) != 0 {
                        for sy in 0..scale {
                            for sx in 0..scale {
                                self.blend_pixel(
                                    cursor_x + (col as i32) * scale + sx,
                                    base_y + (row as i32) * scale + sy,
                                    color,
                                    opacity,
                                );
                            }
                        }
                    }
                }
            }
            cursor_x += adv;
        }
    }
}

fn scale_rect(r: RectF, s: f32) -> RectF {
    let clean = r.sanitized();
    RectF::new(clean.x * s, clean.y * s, clean.width * s, clean.height * s)
}

fn render_frame_to_canvas(doc: &LayoutDocument, frame: &Frame, scale: f32, canvas: &mut CanvasRgba) {
    let rect_px = scale_rect(frame.bounds, scale);
    let opacity = sanitize_unit(frame.opacity);

    match &frame.kind {
        FrameKind::Shape(sh) => {
            canvas.fill_rotated_shape(rect_px, sh.shape_kind, frame.rotation_deg, sh.fill, opacity);
            if let Some(stroke_col) = sh.stroke {
                canvas.stroke_rect(rect_px, stroke_col, (sh.stroke_width_pt * scale).max(1.0), opacity);
            }
        }
        FrameKind::Image(img) => {
            canvas.fill_rect(rect_px, img.placeholder_color, opacity);
            let border = ColorRgba::rgba(255, 255, 255, 70);
            canvas.stroke_rect(rect_px, border, 1.0, opacity);
            canvas.draw_line(rect_px.x, rect_px.y, rect_px.right(), rect_px.bottom(), border, opacity * 0.5);
            canvas.draw_line(rect_px.right(), rect_px.y, rect_px.x, rect_px.bottom(), border, opacity * 0.5);
        }
        FrameKind::Text(td) => {
            if let Some(fill) = td.fill {
                canvas.fill_rect(rect_px, fill, opacity);
            }
            if let Some(style) = doc.find_paragraph_style(&td.paragraph_style_id) {
                let (lines, _) =
                    layout_text_in_frame(&td.text, frame.bounds, td.columns, td.column_gutter_pt, td.padding_pt, style);
                let font_px = (style.character.font_size_pt * scale).clamp(7.0, 56.0);
                for line in &lines {
                    canvas.draw_text_line(&line.text, line.x * scale, line.y * scale, font_px, style.character.color, opacity);
                }
            }
        }
        FrameKind::Table(tb) => render_table(tb, rect_px, scale, opacity, canvas),
        FrameKind::Chart(ch) => render_chart(ch, rect_px, scale, opacity, canvas),
    }
}

fn render_table(tb: &TableFrameData, rect: RectF, scale: f32, opacity: f32, canvas: &mut CanvasRgba) {
    let total_rows = 1 + tb.rows.len();
    let cols = tb.headers.len().max(1);
    let row_h = (rect.height / total_rows as f32).max(8.0);
    let col_w = (rect.width / cols as f32).max(8.0);
    let font_px = (tb.font_size_pt * scale).clamp(7.0, 20.0);

    canvas.fill_rect(RectF::new(rect.x, rect.y, rect.width, row_h), tb.header_fill, opacity);
    for (c, head) in tb.headers.iter().enumerate() {
        canvas.draw_text_line(head, rect.x + (c as f32) * col_w + 4.0, rect.y + 4.0, font_px, tb.text_color, opacity);
    }
    for (r_idx, row) in tb.rows.iter().enumerate() {
        let ry = rect.y + ((r_idx + 1) as f32) * row_h;
        if r_idx % 2 == 1 {
            canvas.fill_rect(RectF::new(rect.x, ry, rect.width, row_h), tb.stripe_fill, opacity);
        }
        for (c, cell) in row.iter().take(cols).enumerate() {
            canvas.draw_text_line(cell, rect.x + (c as f32) * col_w + 4.0, ry + 4.0, font_px, tb.text_color, opacity);
        }
    }
    canvas.stroke_rect(rect, tb.border_color, 1.0, opacity);
}

fn render_chart(ch: &ChartFrameData, rect: RectF, scale: f32, opacity: f32, canvas: &mut CanvasRgba) {
    let pad = (12.0 * scale).max(6.0);
    let plot = RectF::new(
        rect.x + pad,
        rect.y + pad * 2.0,
        (rect.width - pad * 2.0).max(8.0),
        (rect.height - pad * 3.0).max(8.0),
    );
    canvas.fill_rect(rect, ColorRgba::rgba(28, 32, 40, 210), opacity);
    canvas.stroke_rect(rect, ColorRgba::rgba(72, 80, 96, 220), 1.0, opacity);
    canvas.draw_text_line(&ch.title, rect.x + pad, rect.y + 4.0, (11.0 * scale).clamp(7.0, 20.0), ch.text_color, opacity);

    if ch.values.is_empty() {
        return;
    }
    let max_val = ch
        .values
        .iter()
        .copied()
        .filter(|v| v.is_finite() && *v > 0.0)
        .fold(1.0_f32, f32::max);

    match ch.chart_kind {
        ChartKind::Bar | ChartKind::Pie => {
            let slot = plot.width / ch.values.len() as f32;
            let bar_w = (slot * 0.62).max(2.0);
            for (i, &val) in ch.values.iter().enumerate() {
                let norm = (finite_or(val, 0.0).max(0.0) / max_val).clamp(0.0, 1.0);
                let bh = (plot.height * norm).max(2.0);
                let bx = plot.x + (i as f32) * slot + (slot - bar_w) * 0.5;
                let by = plot.bottom() - bh;
                let col = if i % 2 == 0 { ch.accent } else { ch.secondary };
                canvas.fill_rect(RectF::new(bx, by, bar_w, bh), col, opacity);
            }
        }
        ChartKind::HorizontalBar => {
            let slot = plot.height / ch.values.len() as f32;
            let bar_h = (slot * 0.62).max(2.0);
            for (i, &val) in ch.values.iter().enumerate() {
                let norm = (finite_or(val, 0.0).max(0.0) / max_val).clamp(0.0, 1.0);
                let bw = (plot.width * norm).max(2.0);
                let by = plot.y + (i as f32) * slot + (slot - bar_h) * 0.5;
                let col = if i % 2 == 0 { ch.accent } else { ch.secondary };
                canvas.fill_rect(RectF::new(plot.x, by, bw, bar_h), col, opacity);
            }
        }
        ChartKind::Line => {
            let count = ch.values.len();
            let step = if count > 1 { plot.width / (count - 1) as f32 } else { 0.0 };
            let mut prev: Option<(f32, f32)> = None;
            for (i, &val) in ch.values.iter().enumerate() {
                let norm = (finite_or(val, 0.0).max(0.0) / max_val).clamp(0.0, 1.0);
                let px = plot.x + (i as f32) * step;
                let py = plot.bottom() - plot.height * norm;
                if let Some((ox, oy)) = prev {
                    canvas.draw_line(ox, oy, px, py, ch.accent, opacity);
                }
                canvas.fill_rect(RectF::new(px - 2.0, py - 2.0, 4.0, 4.0), ch.secondary, opacity);
                prev = Some((px, py));
            }
        }
    }
}

/// Compact 5x7 monochrome bitmap font for crisp dependency-free RGBA text preview rendering.
fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x12, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F],
        '3' => [0x1E, 0x01, 0x01, 0x0E, 0x01, 0x01, 0x1E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x0E, 0x10, 0x1E, 0x11, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x01, 0x0E],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x04, 0x04, 0x08],
        '/' => [0x01, 0x01, 0x02, 0x04, 0x08, 0x10, 0x10],
        ':' => [0x00, 0x0C, 0x0C, 0x00, 0x0C, 0x0C, 0x00],
        '&' => [0x0C, 0x12, 0x14, 0x08, 0x15, 0x12, 0x0D],
        ' ' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        _ => [0x00, 0x0E, 0x0A, 0x0A, 0x0E, 0x00, 0x00],
    }
}
