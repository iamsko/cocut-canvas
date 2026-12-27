//! 10. Gallery Borders, Film Frames, EXIF Print Stamp & Watermark.
//!
//! Composes archival Museum Matte, Polaroid, or 35mm Film-Sprocket borders around developed
//! photos with neat EXIF camera/lens/ISO caption text (built-in pure-Rust 5×7 bitmap glyph
//! renderer — zero external font files required) and configurable opacity watermarks.

use serde::{Deserialize, Serialize};

use super::{RgbFrame, clamp01, lerp, sanitize_f32};

/// Visual frame style around a developed photograph.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GalleryFrameStyle {
    #[default]
    MuseumMatte,
    Polaroid,
    FilmSprocket35mm,
}

impl GalleryFrameStyle {
    pub fn parse(s: &str) -> Option<Self> {
        let key: String = s.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect();
        match key.as_str() {
            "museummatte" | "museum" | "matte" => Some(Self::MuseumMatte),
            "polaroid" | "instant" => Some(Self::Polaroid),
            "filmsprocket35mm" | "film35mm" | "35mm" | "sprocket" | "film" => Some(Self::FilmSprocket35mm),
            _ => None,
        }
    }
}

/// EXIF metadata fields formatted neatly into the frame print stamp.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExifStampInfo {
    pub camera: String,
    pub lens: String,
    pub focal_mm: Option<f32>,
    pub aperture: Option<f32>,
    pub shutter: String,
    pub iso: Option<u32>,
    pub title: String,
    pub frame_number: Option<u32>,
}

impl ExifStampInfo {
    /// Format a crisp single-line EXIF gallery caption.
    pub fn format_caption(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if !self.camera.trim().is_empty() {
            parts.push(self.camera.trim().to_ascii_uppercase());
        }
        if !self.lens.trim().is_empty() {
            parts.push(self.lens.trim().to_ascii_uppercase());
        }
        let mut exposure_bits: Vec<String> = Vec::new();
        if let Some(mm) = self.focal_mm
            && mm.is_finite()
            && mm > 0.0
        {
            exposure_bits.push(format!("{}MM", mm.round() as u32));
        }
        if let Some(f) = self.aperture
            && f.is_finite()
            && f > 0.0
        {
            exposure_bits.push(format!("F/{f:.1}"));
        }
        if !self.shutter.trim().is_empty() {
            exposure_bits.push(self.shutter.trim().to_ascii_uppercase());
        }
        if let Some(iso) = self.iso
            && iso > 0
        {
            exposure_bits.push(format!("ISO {iso}"));
        }
        if !exposure_bits.is_empty() {
            parts.push(exposure_bits.join(" "));
        }
        if parts.is_empty() && !self.title.trim().is_empty() {
            parts.push(self.title.trim().to_ascii_uppercase());
        }
        parts.join("  |  ")
    }
}

/// Watermark placement anchor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WatermarkPosition {
    #[default]
    BottomRight,
    BottomLeft,
    TopRight,
    TopLeft,
    Center,
    Tiled,
}

/// Configurable opacity text watermark overlay.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WatermarkConfig {
    pub text: String,
    /// Watermark opacity `0.0..=1.0`.
    pub opacity: f32,
    /// Integer glyph pixel scale `1..=8`.
    pub scale: usize,
    pub position: WatermarkPosition,
    pub color: [f32; 3],
    pub margin_px: usize,
}

impl Default for WatermarkConfig {
    fn default() -> Self {
        Self {
            text: String::new(),
            opacity: 0.35,
            scale: 2,
            position: WatermarkPosition::BottomRight,
            color: [1.0, 1.0, 1.0],
            margin_px: 16,
        }
    }
}

/// Complete Gallery Border, Film Frame, EXIF Print Stamp & Watermark configuration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GalleryFrameConfig {
    pub style: GalleryFrameStyle,
    /// Base border thickness relative to the photo's short edge (`0.04..=0.25`).
    pub border_ratio: f32,
    /// Matte paper RGB color (used for `MuseumMatte` and `Polaroid`).
    pub matte_color: [f32; 3],
    /// Draw a subtle museum inner bevel/rule line around the photograph.
    pub accent_line: bool,
    pub show_exif_stamp: bool,
    pub exif: ExifStampInfo,
    pub watermark: Option<WatermarkConfig>,
}

impl Default for GalleryFrameConfig {
    fn default() -> Self {
        Self {
            style: GalleryFrameStyle::MuseumMatte,
            border_ratio: 0.08,
            matte_color: [0.96, 0.955, 0.94],
            accent_line: true,
            show_exif_stamp: true,
            exif: ExifStampInfo::default(),
            watermark: None,
        }
    }
}

/// Compact 5×7 ASCII bitmap glyph table (each byte is a 5-bit row, MSB at bit 4).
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
        '2' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
        '3' => [0x1E, 0x01, 0x01, 0x0E, 0x01, 0x01, 0x1E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        '/' => [0x01, 0x02, 0x02, 0x04, 0x08, 0x08, 0x10],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        ':' => [0x00, 0x0C, 0x0C, 0x00, 0x0C, 0x0C, 0x00],
        '|' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x04, 0x04, 0x08],
        '@' => [0x0E, 0x11, 0x17, 0x15, 0x17, 0x10, 0x0E],
        _ => [0x00; 7],
    }
}

/// Measure pixel width and height of a rendered bitmap text string.
fn text_size(text: &str, scale: usize) -> (usize, usize) {
    let s = scale.clamp(1, 8);
    let chars = text.chars().count();
    if chars == 0 {
        return (0, 0);
    }
    let w = chars.saturating_mul(6).saturating_sub(1).saturating_mul(s);
    (w, 7 * s)
}

/// Alpha-blend bitmap text onto `frame` at top-left `(ox, oy)`.
fn draw_text(frame: &mut RgbFrame, text: &str, ox: usize, oy: usize, scale: usize, color: [f32; 3], opacity: f32) {
    let s = scale.clamp(1, 8);
    let alpha = clamp01(opacity);
    if alpha <= 1e-4 || text.is_empty() {
        return;
    }
    let mut cursor_x = ox;
    for ch in text.chars() {
        let rows = glyph_5x7(ch);
        for (gy, bits) in rows.iter().enumerate() {
            for gx in 0..5 {
                if (bits >> (4 - gx)) & 1 == 1 {
                    let px0 = cursor_x + gx * s;
                    let py0 = oy + gy * s;
                    for dy in 0..s {
                        for dx in 0..s {
                            let x = px0 + dx;
                            let y = py0 + dy;
                            if x < frame.width && y < frame.height {
                                let cur = frame.get_clamped(x as isize, y as isize);
                                frame.set(x, y, [lerp(cur[0], color[0], alpha), lerp(cur[1], color[1], alpha), lerp(cur[2], color[2], alpha)]);
                            }
                        }
                    }
                }
            }
        }
        cursor_x = cursor_x.saturating_add(6 * s);
    }
}

/// Draw 35mm film sprocket perforations along top and bottom film rebate strips.
fn draw_35mm_sprockets(canvas: &mut RgbFrame, top_band: usize, bot_start: usize, bot_band: usize) {
    let hole_h = (top_band / 2).clamp(4, 24);
    let hole_w = ((hole_h as f32 * 0.72) as usize).max(3);
    let pitch = (hole_w * 2).max(6);
    let top_y0 = top_band.saturating_sub(hole_h) / 2;
    let bot_y0 = bot_start + bot_band.saturating_sub(hole_h) / 2;
    let hole_col = [0.92, 0.92, 0.90];

    let mut x = pitch / 2;
    while x + hole_w < canvas.width {
        for y in top_y0..(top_y0 + hole_h).min(canvas.height) {
            for dx in 0..hole_w {
                canvas.set(x + dx, y, hole_col);
            }
        }
        for y in bot_y0..(bot_y0 + hole_h).min(canvas.height) {
            for dx in 0..hole_w {
                canvas.set(x + dx, y, hole_col);
            }
        }
        x += pitch;
    }
}

/// Draw subtle 1px accent bezel rectangle around the photo inset.
fn draw_accent_bevel(canvas: &mut RgbFrame, left: usize, top: usize, w: usize, h: usize, color: [f32; 3]) {
    if left == 0 || top == 0 {
        return;
    }
    let x0 = left.saturating_sub(1);
    let y0 = top.saturating_sub(1);
    let x1 = (left + w).min(canvas.width.saturating_sub(1));
    let y1 = (top + h).min(canvas.height.saturating_sub(1));
    for x in x0..=x1 {
        canvas.set(x, y0, color);
        canvas.set(x, y1, color);
    }
    for y in y0..=y1 {
        canvas.set(x0, y, color);
        canvas.set(x1, y, color);
    }
}

/// Stamp watermark onto the photo area of `canvas`.
fn apply_watermark_to_region(canvas: &mut RgbFrame, wm: &WatermarkConfig, left: usize, top: usize, w: usize, h: usize) {
    if wm.text.trim().is_empty() || wm.opacity <= 1e-4 {
        return;
    }
    let text = wm.text.trim();
    let scale = wm.scale.clamp(1, 8);
    let (tw, th) = text_size(text, scale);
    let margin = wm.margin_px.min(w / 4).min(h / 4);

    if wm.position == WatermarkPosition::Tiled {
        let step_x = (tw + margin * 3).max(24);
        let step_y = (th + margin * 3).max(20);
        let mut y = top + margin;
        while y + th < top + h {
            let mut x = left + margin;
            while x + tw < left + w {
                draw_text(canvas, text, x, y, scale, wm.color, wm.opacity);
                x += step_x;
            }
            y += step_y;
        }
        return;
    }

    let (ox, oy) = match wm.position {
        WatermarkPosition::BottomRight => (left + w.saturating_sub(tw + margin), top + h.saturating_sub(th + margin)),
        WatermarkPosition::BottomLeft => (left + margin, top + h.saturating_sub(th + margin)),
        WatermarkPosition::TopRight => (left + w.saturating_sub(tw + margin), top + margin),
        WatermarkPosition::TopLeft => (left + margin, top + margin),
        WatermarkPosition::Center => (left + w.saturating_sub(tw) / 2, top + h.saturating_sub(th) / 2),
        WatermarkPosition::Tiled => (left + margin, top + margin),
    };
    draw_text(canvas, text, ox, oy, scale, wm.color, wm.opacity);
}

/// Compose a Gallery Border / Polaroid / 35mm Film Frame + EXIF Stamp + Watermark around `photo`.
pub fn compose_gallery_frame(photo: &RgbFrame, cfg: &GalleryFrameConfig) -> RgbFrame {
    if photo.is_empty() {
        return photo.clone();
    }
    let short = photo.width.min(photo.height) as f32;
    let ratio = sanitize_f32(cfg.border_ratio, 0.08).clamp(0.03, 0.25);
    let base = ((short * ratio).round() as usize).max(8);

    let (left, right, top, bottom, bg, text_col) = match cfg.style {
        GalleryFrameStyle::MuseumMatte => {
            let extra_bot = if cfg.show_exif_stamp { (base / 2).max(14) } else { 0 };
            (base, base, base, base + extra_bot, cfg.matte_color, [0.22, 0.22, 0.24])
        }
        GalleryFrameStyle::Polaroid => {
            let chin = ((base as f32 * 3.1).round() as usize).max(28);
            (base, base, base, chin, cfg.matte_color, [0.24, 0.23, 0.22])
        }
        GalleryFrameStyle::FilmSprocket35mm => {
            let rebate = ((base as f32 * 1.45).round() as usize).max(18);
            let side = (base / 2).max(6);
            (side, side, rebate, rebate, [0.07, 0.065, 0.06], [0.92, 0.68, 0.22])
        }
    };

    let out_w = photo.width.saturating_add(left).saturating_add(right);
    let out_h = photo.height.saturating_add(top).saturating_add(bottom);
    let mut canvas = RgbFrame::filled(out_w, out_h, bg);

    // Blit photo into the framed window
    for y in 0..photo.height {
        let src_row = y * photo.width;
        let dst_row = (top + y) * out_w + left;
        if let (Some(src_slice), Some(dst_slice)) = (
            photo.pixels.get(src_row..src_row + photo.width),
            canvas.pixels.get_mut(dst_row..dst_row + photo.width),
        ) {
            dst_slice.copy_from_slice(src_slice);
        }
    }

    if cfg.style == GalleryFrameStyle::FilmSprocket35mm {
        draw_35mm_sprockets(&mut canvas, top, top + photo.height, bottom);
        let frame_no = cfg.exif.frame_number.unwrap_or(36);
        let mark = format!("{frame_no}A");
        draw_text(&mut canvas, &mark, left + 4, 2, 1, text_col, 0.9);
    } else if cfg.accent_line {
        draw_accent_bevel(&mut canvas, left, top, photo.width, photo.height, [0.78, 0.77, 0.75]);
    }

    // EXIF print stamp centered cleanly in the bottom border
    if cfg.show_exif_stamp {
        let caption = cfg.exif.format_caption();
        if !caption.is_empty() {
            let scale = if out_w >= 900 { 2 } else { 1 };
            let (tw, th) = text_size(&caption, scale);
            let ox = out_w.saturating_sub(tw) / 2;
            let oy = top + photo.height + bottom.saturating_sub(th) / 2;
            draw_text(&mut canvas, &caption, ox, oy, scale, text_col, 0.88);
        }
    }

    if let Some(wm) = &cfg.watermark {
        apply_watermark_to_region(&mut canvas, wm, left, top, photo.width, photo.height);
    }

    canvas
}

#[cfg(test)]
mod tests {
    use super::{ExifStampInfo, GalleryFrameConfig, GalleryFrameStyle, WatermarkConfig, WatermarkPosition, compose_gallery_frame};
    use crate::pro_develop::RgbFrame;

    #[test]
    fn gallery_frames_compose_borders_exif_and_watermark() {
        let photo = RgbFrame::filled(120, 80, [0.3, 0.4, 0.5]);
        let exif = ExifStampInfo {
            camera: "Nikon Z 8".into(),
            lens: "50mm f/1.8".into(),
            focal_mm: Some(50.0),
            aperture: Some(1.8),
            shutter: "1/250s".into(),
            iso: Some(200),
            title: String::new(),
            frame_number: Some(24),
        };
        let caption = exif.format_caption();
        assert!(caption.contains("NIKON Z 8") && caption.contains("ISO 200"));

        for style in [GalleryFrameStyle::MuseumMatte, GalleryFrameStyle::Polaroid, GalleryFrameStyle::FilmSprocket35mm] {
            let cfg = GalleryFrameConfig {
                style,
                exif: exif.clone(),
                watermark: Some(WatermarkConfig {
                    text: "STUDIO".into(),
                    opacity: 0.4,
                    scale: 1,
                    position: WatermarkPosition::BottomRight,
                    ..WatermarkConfig::default()
                }),
                ..GalleryFrameConfig::default()
            };
            let framed = compose_gallery_frame(&photo, &cfg);
            assert!(framed.width > photo.width && framed.height > photo.height);
        }
    }
}
