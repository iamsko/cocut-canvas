//! Shared pure-Rust anti-aliased RGBA software rasterizer & bitmap font helpers
//! used across CreatorPack side-studios.

use serde::{Deserialize, Serialize};

/// Straight-alpha RGBA8 image buffer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl RgbaImage {
    /// Allocate a solid-color RGBA image clamped to safe dimensions.
    pub fn filled(width: u32, height: u32, rgba: [u8; 4]) -> Self {
        let w = width.clamp(16, 2048);
        let h = height.clamp(16, 2048);
        let total = (w as usize).saturating_mul(h as usize).saturating_mul(4);
        let mut pixels = vec![0u8; total];
        for chunk in pixels.chunks_exact_mut(4) {
            chunk.copy_from_slice(&rgba);
        }
        Self { width: w, height: h, pixels }
    }

    /// Alpha-composite a straight-alpha RGBA pixel onto `(x, y)` with bounds safety.
    #[inline]
    pub fn blend_px(&mut self, x: i32, y: i32, rgba: [u8; 4]) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 || rgba[3] == 0 {
            return;
        }
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        if idx + 3 >= self.pixels.len() {
            return;
        }
        let src_a = f32::from(rgba[3]) / 255.0;
        let dst_a = f32::from(self.pixels[idx + 3]) / 255.0;
        let out_a = src_a + dst_a * (1.0 - src_a);
        if out_a <= 1e-6 {
            return;
        }
        let inv = (1.0 - src_a) * dst_a;
        for c in 0..3 {
            let s = f32::from(rgba[c]) / 255.0;
            let d = f32::from(self.pixels[idx + c]) / 255.0;
            let o = (s * src_a + d * inv) / out_a;
            self.pixels[idx + c] = (o.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
        self.pixels[idx + 3] = (out_a.clamp(0.0, 1.0) * 255.0).round() as u8;
    }

    /// Read the RGBA pixel at `(x, y)` or `[0; 4]` if out of bounds.
    pub fn get_px(&self, x: u32, y: u32) -> [u8; 4] {
        if x >= self.width || y >= self.height {
            return [0, 0, 0, 0];
        }
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        if idx + 3 >= self.pixels.len() {
            return [0, 0, 0, 0];
        }
        [self.pixels[idx], self.pixels[idx + 1], self.pixels[idx + 2], self.pixels[idx + 3]]
    }

    /// Fill a vertical linear gradient from `top_rgb` to `bottom_rgb`.
    pub fn fill_vertical_gradient(&mut self, top_rgb: [u8; 3], bottom_rgb: [u8; 3]) {
        let h_denom = (self.height.saturating_sub(1)).max(1) as f32;
        for y in 0..self.height {
            let t = y as f32 / h_denom;
            let rgb = lerp_rgb(top_rgb, bottom_rgb, t);
            let row = (y as usize) * (self.width as usize) * 4;
            for x in 0..self.width as usize {
                let idx = row + x * 4;
                if idx + 3 < self.pixels.len() {
                    self.pixels[idx] = rgb[0];
                    self.pixels[idx + 1] = rgb[1];
                    self.pixels[idx + 2] = rgb[2];
                    self.pixels[idx + 3] = 255;
                }
            }
        }
    }

    /// Anti-aliased filled rounded rectangle using signed-distance coverage.
    pub fn fill_round_rect(&mut self, rect: RectF, radius: f32, rgba: [u8; 4]) {
        let x0 = (rect.x - 1.5).floor().max(0.0) as i32;
        let y0 = (rect.y - 1.5).floor().max(0.0) as i32;
        let x1 = (rect.x + rect.w + 1.5).ceil().min(self.width as f32) as i32;
        let y1 = (rect.y + rect.h + 1.5).ceil().min(self.height as f32) as i32;
        let cx = rect.x + rect.w * 0.5;
        let cy = rect.y + rect.h * 0.5;
        let hw = (rect.w * 0.5).max(0.5);
        let hh = (rect.h * 0.5).max(0.5);
        let r = radius.clamp(0.0, hw.min(hh));
        for y in y0..y1 {
            for x in x0..x1 {
                let d = sd_round_box(x as f32 + 0.5 - cx, y as f32 + 0.5 - cy, hw, hh, r);
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    let a = (f32::from(rgba[3]) * cov).round() as u8;
                    self.blend_px(x, y, [rgba[0], rgba[1], rgba[2], a]);
                }
            }
        }
    }

    /// Anti-aliased rounded rectangle outline.
    pub fn stroke_round_rect(&mut self, rect: RectF, radius: f32, thickness: f32, rgba: [u8; 4]) {
        let pad = thickness + 2.0;
        let x0 = (rect.x - pad).floor().max(0.0) as i32;
        let y0 = (rect.y - pad).floor().max(0.0) as i32;
        let x1 = (rect.x + rect.w + pad).ceil().min(self.width as f32) as i32;
        let y1 = (rect.y + rect.h + pad).ceil().min(self.height as f32) as i32;
        let cx = rect.x + rect.w * 0.5;
        let cy = rect.y + rect.h * 0.5;
        let hw = (rect.w * 0.5).max(0.5);
        let hh = (rect.h * 0.5).max(0.5);
        let r = radius.clamp(0.0, hw.min(hh));
        let half_t = thickness.max(0.5) * 0.5;
        for y in y0..y1 {
            for x in x0..x1 {
                let d = sd_round_box(x as f32 + 0.5 - cx, y as f32 + 0.5 - cy, hw, hh, r).abs();
                let cov = (half_t + 0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    let a = (f32::from(rgba[3]) * cov).round() as u8;
                    self.blend_px(x, y, [rgba[0], rgba[1], rgba[2], a]);
                }
            }
        }
    }

    /// Anti-aliased filled circle.
    pub fn fill_circle(&mut self, cx: f32, cy: f32, radius: f32, rgba: [u8; 4]) {
        let r = radius.max(0.5);
        let x0 = (cx - r - 1.5).floor().max(0.0) as i32;
        let y0 = (cy - r - 1.5).floor().max(0.0) as i32;
        let x1 = (cx + r + 1.5).ceil().min(self.width as f32) as i32;
        let y1 = (cy + r + 1.5).ceil().min(self.height as f32) as i32;
        for y in y0..y1 {
            for x in x0..x1 {
                let dx = x as f32 + 0.5 - cx;
                let dy = y as f32 + 0.5 - cy;
                let d = (dx * dx + dy * dy).sqrt() - r;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    let a = (f32::from(rgba[3]) * cov).round() as u8;
                    self.blend_px(x, y, [rgba[0], rgba[1], rgba[2], a]);
                }
            }
        }
    }

    /// Anti-aliased thick line segment using capsule SDF.
    pub fn draw_line(&mut self, p0: [f32; 2], p1: [f32; 2], thickness: f32, rgba: [u8; 4]) {
        let half_t = thickness.max(0.5) * 0.5;
        let pad = half_t + 1.5;
        let x0 = (p0[0].min(p1[0]) - pad).floor().max(0.0) as i32;
        let y0 = (p0[1].min(p1[1]) - pad).floor().max(0.0) as i32;
        let x1 = (p0[0].max(p1[0]) + pad).ceil().min(self.width as f32) as i32;
        let y1 = (p0[1].max(p1[1]) + pad).ceil().min(self.height as f32) as i32;
        let bx = p1[0] - p0[0];
        let by = p1[1] - p0[1];
        let denom = (bx * bx + by * by).max(1e-6);
        for y in y0..y1 {
            for x in x0..x1 {
                let px = x as f32 + 0.5 - p0[0];
                let py = y as f32 + 0.5 - p0[1];
                let h = ((px * bx + py * by) / denom).clamp(0.0, 1.0);
                let dx = px - bx * h;
                let dy = py - by * h;
                let d = (dx * dx + dy * dy).sqrt() - half_t;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    let a = (f32::from(rgba[3]) * cov).round() as u8;
                    self.blend_px(x, y, [rgba[0], rgba[1], rgba[2], a]);
                }
            }
        }
    }

    /// Crisp 5x7 ASCII bitmap text drawer with integer scale.
    pub fn draw_text(&mut self, x: i32, y: i32, text: &str, scale: i32, rgba: [u8; 4]) {
        let s = scale.clamp(1, 8);
        let mut cursor_x = x;
        for ch in text.chars() {
            let glyph = glyph_5x7(ch.to_ascii_uppercase());
            for (row, bits) in glyph.iter().enumerate() {
                for col in 0..5 {
                    if (bits >> (4 - col)) & 1 == 1 {
                        self.fill_block(cursor_x + col * s, y + (row as i32) * s, s, rgba);
                    }
                }
            }
            cursor_x += 6 * s;
            if cursor_x >= self.width as i32 {
                break;
            }
        }
    }

    /// Draw wrapped text within `max_width` pixels and return number of lines drawn.
    pub fn draw_wrapped_text(&mut self, spec: TextBlockSpec<'_>) -> usize {
        let s = spec.scale.clamp(1, 8);
        let char_w = (6 * s).max(1);
        let max_chars = ((spec.max_width / char_w).max(4)) as usize;
        let lines = wrap_lines(spec.text, max_chars, spec.max_lines);
        let line_h = 9 * s;
        for (idx, line) in lines.iter().enumerate() {
            self.draw_text(spec.x, spec.y + (idx as i32) * line_h, line, s, spec.rgba);
        }
        lines.len()
    }

    fn fill_block(&mut self, x: i32, y: i32, size: i32, rgba: [u8; 4]) {
        for dy in 0..size {
            for dx in 0..size {
                self.blend_px(x + dx, y + dy, rgba);
            }
        }
    }

    /// Downscale cleanly to fit `(max_w, max_h)` using area box sampling when needed.
    pub fn fit_within(&self, max_w: u32, max_h: u32) -> Self {
        if (max_w == 0 || self.width <= max_w) && (max_h == 0 || self.height <= max_h) {
            return self.clone();
        }
        let sx = if max_w == 0 { 1.0 } else { max_w as f32 / self.width as f32 };
        let sy = if max_h == 0 { 1.0 } else { max_h as f32 / self.height as f32 };
        let scale = sx.min(sy).clamp(0.05, 1.0);
        let nw = ((self.width as f32 * scale).round() as u32).max(1);
        let nh = ((self.height as f32 * scale).round() as u32).max(1);
        let mut pixels = vec![0u8; (nw as usize) * (nh as usize) * 4];
        for dy in 0..nh {
            let src_y = ((dy as f32 / nh as f32) * self.height as f32) as u32;
            for dx in 0..nw {
                let src_x = ((dx as f32 / nw as f32) * self.width as f32) as u32;
                let px = self.get_px(src_x.min(self.width - 1), src_y.min(self.height - 1));
                let idx = ((dy as usize) * (nw as usize) + (dx as usize)) * 4;
                pixels[idx..idx + 4].copy_from_slice(&px);
            }
        }
        Self { width: nw, height: nh, pixels }
    }
}

/// Simple rectangle in floating-point pixel coordinates.
#[derive(Clone, Copy, Debug)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectF {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
}

/// Parameters for wrapped bitmap text rendering.
#[derive(Clone, Copy, Debug)]
pub struct TextBlockSpec<'a> {
    pub x: i32,
    pub y: i32,
    pub max_width: i32,
    pub max_lines: usize,
    pub scale: i32,
    pub rgba: [u8; 4],
    pub text: &'a str,
}

/// Linear interpolation between two RGB triples.
#[inline]
pub fn lerp_rgb(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let k = t.clamp(0.0, 1.0);
    [
        (f32::from(a[0]) + (f32::from(b[0]) - f32::from(a[0])) * k).round() as u8,
        (f32::from(a[1]) + (f32::from(b[1]) - f32::from(a[1])) * k).round() as u8,
        (f32::from(a[2]) + (f32::from(b[2]) - f32::from(a[2])) * k).round() as u8,
    ]
}

/// Signed distance to an axis-aligned rounded rectangle centered at the origin.
#[inline]
pub fn sd_round_box(px: f32, py: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = px.abs() - (hw - r);
    let qy = py.abs() - (hh - r);
    let out_x = qx.max(0.0);
    let out_y = qy.max(0.0);
    (out_x * out_x + out_y * out_y).sqrt() + qx.max(qy).min(0.0) - r
}

/// Word-wrap text into at most `max_lines` lines of `max_chars` width.
pub fn wrap_lines(text: &str, max_chars: usize, max_lines: usize) -> Vec<String> {
    let limit = max_chars.max(4);
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let next_len = if current.is_empty() { word.chars().count() } else { current.chars().count() + 1 + word.chars().count() };
        if next_len > limit && !current.is_empty() {
            lines.push(std::mem::take(&mut current));
            if lines.len() >= max_lines {
                return lines;
            }
        }
        if !current.is_empty() {
            current.push(' ');
        }
        current.push_str(word);
    }
    if !current.is_empty() && lines.len() < max_lines {
        lines.push(current);
    }
    lines
}

/// Parse a `#RRGGBB` or `RRGGBB` hex string safely.
pub fn parse_hex_rgb(raw: &str, fallback: [u8; 3]) -> [u8; 3] {
    let trimmed = raw.trim().trim_start_matches('#');
    if trimmed.len() != 6 || !trimmed.is_ascii() {
        return fallback;
    }
    let Ok(r) = u8::from_str_radix(&trimmed[0..2], 16) else { return fallback };
    let Ok(g) = u8::from_str_radix(&trimmed[2..4], 16) else { return fallback };
    let Ok(b) = u8::from_str_radix(&trimmed[4..6], 16) else { return fallback };
    [r, g, b]
}

fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch {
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
        _ => glyph_digit_or_punct(ch),
    }
}

fn glyph_digit_or_punct(ch: char) -> [u8; 7] {
    match ch {
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F],
        '3' => [0x1F, 0x02, 0x04, 0x06, 0x01, 0x11, 0x0E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        '!' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04],
        '?' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x00, 0x04],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x04, 0x04, 0x08],
        ':' => [0x00, 0x0C, 0x0C, 0x00, 0x0C, 0x0C, 0x00],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '@' => [0x0E, 0x11, 0x17, 0x15, 0x17, 0x10, 0x0E],
        '%' => [0x18, 0x19, 0x02, 0x04, 0x08, 0x13, 0x03],
        '/' => [0x01, 0x02, 0x02, 0x04, 0x08, 0x08, 0x10],
        '\'' => [0x04, 0x04, 0x08, 0x00, 0x00, 0x00, 0x00],
        '"' => [0x0A, 0x0A, 0x00, 0x00, 0x00, 0x00, 0x00],
        ' ' => [0x00; 7],
        _ => [0x00, 0x00, 0x00, 0x0E, 0x00, 0x00, 0x00],
    }
}
