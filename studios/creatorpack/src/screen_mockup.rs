//! Screen & Social Mockup Studio — anti-aliased RGBA renderer for animated chat threads,
//! breaking-news chyrons, social quote cards, and sleek bezel phone mockups.

use serde::{Deserialize, Serialize};

use crate::canvas::{RectF, RgbaImage, TextBlockSpec, lerp_rgb};

/// Visual theme for chat threads and social quote cards.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MockupTheme {
    #[default]
    Dark,
    Light,
}

/// Single chat message bubble inside an animated chat thread.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub sender: String,
    pub text: String,
    pub outgoing: bool,
    #[serde(default)]
    pub timestamp: String,
    #[serde(default)]
    pub typing_dots: bool,
}

/// Specification for rendering an animated chat thread frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChatThreadSpec {
    pub title: String,
    pub subtitle: String,
    pub theme: MockupTheme,
    pub messages: Vec<ChatMessage>,
    pub progress_01: f32,
    pub width: u32,
    pub height: u32,
}

impl Default for ChatThreadSpec {
    fn default() -> Self {
        Self {
            title: "Launch War Room".into(),
            subtitle: "3 members active".into(),
            theme: MockupTheme::Dark,
            messages: vec![
                ChatMessage { sender: "Maya".into(), text: "Final cut just exported in 42 seconds!".into(), outgoing: false, timestamp: "09:41".into(), typing_dots: false },
                ChatMessage { sender: "You".into(), text: "Ship the vertical teaser first.".into(), outgoing: true, timestamp: "09:42".into(), typing_dots: false },
                ChatMessage { sender: "Leo".into(), text: "".into(), outgoing: false, timestamp: "09:42".into(), typing_dots: true },
            ],
            progress_01: 0.85,
            width: 640,
            height: 420,
        }
    }
}

/// Specification for rendering a breaking-news broadcast chyron banner.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChyronSpec {
    pub network_tag: String,
    pub headline: String,
    pub subline: String,
    pub live_badge: bool,
    pub accent_rgb: [u8; 3],
    pub width: u32,
    pub height: u32,
    pub progress_01: f32,
}

impl Default for ChyronSpec {
    fn default() -> Self {
        Self {
            network_tag: "STUDIO NEWS".into(),
            headline: "COCUT 1.0 SHIPS FULL MODULAR CREATIVE SUITE".into(),
            subline: "Zero-latency timeline, 3D stage, voice mastering, and live collaboration".into(),
            live_badge: true,
            accent_rgb: [0xC9, 0x3B, 0x3B],
            width: 800,
            height: 220,
            progress_01: 1.0,
        }
    }
}

/// Specification for rendering a clean social quote card.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QuoteCardSpec {
    pub author: String,
    pub handle: String,
    pub quote: String,
    pub metric_label: String,
    pub theme: MockupTheme,
    pub accent_rgb: [u8; 3],
    pub width: u32,
    pub height: u32,
}

impl Default for QuoteCardSpec {
    fn default() -> Self {
        Self {
            author: "Elena Vance".into(),
            handle: "@elenavance".into(),
            quote: "Cut the fluff before the second frame. Great pacing feels like oxygen.".into(),
            metric_label: "48K SAVES".into(),
            theme: MockupTheme::Dark,
            accent_rgb: [0x4C, 0x82, 0xC9],
            width: 640,
            height: 360,
        }
    }
}

/// Specification for rendering a sleek bezel phone mockup.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PhoneMockupSpec {
    pub device_title: String,
    pub status_time: String,
    pub screen_top_rgb: [u8; 3],
    pub screen_bottom_rgb: [u8; 3],
    pub bezel_rgb: [u8; 3],
    pub show_notch: bool,
    pub overlay_caption: String,
    pub width: u32,
    pub height: u32,
}

impl Default for PhoneMockupSpec {
    fn default() -> Self {
        Self {
            device_title: "COCUT MOBILE".into(),
            status_time: "09:41".into(),
            screen_top_rgb: [0x21, 0x32, 0x4D],
            screen_bottom_rgb: [0x11, 0x13, 0x18],
            bezel_rgb: [0x1D, 0x20, 0x26],
            show_notch: true,
            overlay_caption: "VERTICAL REEL READY".into(),
            width: 400,
            height: 600,
        }
    }
}

struct ChatPalette {
    bg: [u8; 3],
    header: [u8; 3],
    incoming: [u8; 4],
    outgoing: [u8; 4],
    ink_dark: [u8; 4],
    ink_light: [u8; 4],
    muted: [u8; 4],
}

fn chat_palette(theme: MockupTheme) -> ChatPalette {
    match theme {
        MockupTheme::Dark => ChatPalette {
            bg: [0x12, 0x14, 0x19],
            header: [0x1B, 0x1E, 0x25],
            incoming: [0x25, 0x2A, 0x34, 255],
            outgoing: [0x3B, 0x6F, 0xB8, 255],
            ink_dark: [0xEC, 0xF0, 0xF6, 255],
            ink_light: [0xFA, 0xFC, 0xFF, 255],
            muted: [0x8D, 0x97, 0xA6, 255],
        },
        MockupTheme::Light => ChatPalette {
            bg: [0xF2, 0xF4, 0xF7],
            header: [0xFF, 0xFF, 0xFF],
            incoming: [0xE4, 0xE7, 0xEE, 255],
            outgoing: [0x2B, 0x6C, 0xC4, 255],
            ink_dark: [0x18, 0x1B, 0x22, 255],
            ink_light: [0xFF, 0xFF, 0xFF, 255],
            muted: [0x60, 0x68, 0x76, 255],
        },
    }
}

/// Render an animated dark/light chat thread with message reveal and typing dots.
pub fn render_chat_thread(spec: &ChatThreadSpec) -> RgbaImage {
    let pal = chat_palette(spec.theme);
    let mut img = RgbaImage::filled(spec.width, spec.height, [pal.bg[0], pal.bg[1], pal.bg[2], 255]);
    let w = img.width as f32;
    let h = img.height as f32;
    let pad = (w * 0.04).max(12.0);
    let header_h = (h * 0.16).clamp(48.0, 76.0);

    img.fill_round_rect(
        RectF::new(pad, pad, w - pad * 2.0, header_h),
        14.0,
        [pal.header[0], pal.header[1], pal.header[2], 255],
    );
    img.fill_circle(pad + 28.0, pad + header_h * 0.5, 16.0, [0x4C, 0x82, 0xC9, 255]);
    let initial = spec.title.chars().next().unwrap_or('C').to_string();
    img.draw_text((pad + 23.0) as i32, (pad + header_h * 0.5 - 7.0) as i32, &initial, 2, [255, 255, 255, 255]);
    img.draw_text((pad + 54.0) as i32, (pad + header_h * 0.26) as i32, &spec.title, 2, pal.ink_dark);
    img.draw_text((pad + 54.0) as i32, (pad + header_h * 0.62) as i32, &spec.subtitle, 1, pal.muted);

    let prog = spec.progress_01.clamp(0.05, 1.0);
    let visible = ((spec.messages.len() as f32 * prog).ceil() as usize).clamp(1, spec.messages.len().max(1));
    let mut cursor_y = pad + header_h + 18.0;
    let max_bubble_w = (w - pad * 2.0) * 0.72;

    for msg in spec.messages.iter().take(visible) {
        if cursor_y + 42.0 > h - pad {
            break;
        }
        let bubble_h = if msg.typing_dots { 38.0 } else { 54.0 };
        let bx = if msg.outgoing { w - pad - max_bubble_w } else { pad };
        let fill = if msg.outgoing { pal.outgoing } else { pal.incoming };
        let text_col = if msg.outgoing { pal.ink_light } else { pal.ink_dark };

        img.fill_round_rect(RectF::new(bx + 2.0, cursor_y + 3.0, max_bubble_w, bubble_h), 14.0, [0, 0, 0, 48]);
        img.fill_round_rect(RectF::new(bx, cursor_y, max_bubble_w, bubble_h), 14.0, fill);
        if msg.typing_dots {
            draw_typing_dots(&mut img, bx + 22.0, cursor_y + bubble_h * 0.5, prog, pal.muted);
        } else {
            img.draw_wrapped_text(TextBlockSpec {
                x: (bx + 14.0) as i32,
                y: (cursor_y + 12.0) as i32,
                max_width: (max_bubble_w - 28.0) as i32,
                max_lines: 2,
                scale: 1,
                rgba: text_col,
                text: &msg.text,
            });
            if !msg.timestamp.is_empty() {
                img.draw_text((bx + max_bubble_w - 42.0) as i32, (cursor_y + bubble_h - 14.0) as i32, &msg.timestamp, 1, text_col);
            }
        }
        cursor_y += bubble_h + 14.0;
    }
    img
}

fn draw_typing_dots(img: &mut RgbaImage, start_x: f32, cy: f32, phase: f32, color: [u8; 4]) {
    for idx in 0..3 {
        let bounce = ((phase * 14.0 + idx as f32 * 1.3).sin() * 3.5).round();
        img.fill_circle(start_x + idx as f32 * 14.0, cy - bounce, 4.0, color);
    }
}

/// Render a crisp broadcast breaking-news chyron lower-third banner.
pub fn render_chyron(spec: &ChyronSpec) -> RgbaImage {
    let mut img = RgbaImage::filled(spec.width, spec.height, [0x0D, 0x10, 0x16, 255]);
    let w = img.width as f32;
    let h = img.height as f32;
    let slide = spec.progress_01.clamp(0.0, 1.0);
    let eased = 1.0 - (1.0 - slide).powi(3);
    let offset_x = (1.0 - eased) * (-w * 0.4);
    let band_y = h * 0.34;
    let band_h = (h * 0.44).max(60.0);
    let left = 24.0 + offset_x;
    let band_w = (w - 48.0).max(120.0);

    // Subtle broadcast accent bar & top tag pill
    img.fill_round_rect(RectF::new(left, band_y - 30.0, 150.0, 28.0), 6.0, [spec.accent_rgb[0], spec.accent_rgb[1], spec.accent_rgb[2], 255]);
    img.draw_text((left + 12.0) as i32, (band_y - 21.0) as i32, &spec.network_tag, 1, [255, 255, 255, 255]);
    if spec.live_badge {
        let lx = left + 160.0;
        img.fill_round_rect(RectF::new(lx, band_y - 30.0, 68.0, 28.0), 6.0, [0x1C, 0x20, 0x2A, 255]);
        img.fill_circle(lx + 14.0, band_y - 16.0, 4.5, [0xFF, 0x4D, 0x4D, 255]);
        img.draw_text((lx + 24.0) as i32, (band_y - 21.0) as i32, "LIVE", 1, [255, 255, 255, 255]);
    }

    img.fill_round_rect(RectF::new(left, band_y + 4.0, band_w, band_h), 8.0, [0, 0, 0, 90]);
    img.fill_round_rect(RectF::new(left, band_y, band_w, band_h), 8.0, [0xF5, 0xF7, 0xFB, 255]);
    img.fill_round_rect(RectF::new(left, band_y, 10.0, band_h), 4.0, [spec.accent_rgb[0], spec.accent_rgb[1], spec.accent_rgb[2], 255]);
    img.draw_wrapped_text(TextBlockSpec {
        x: (left + 24.0) as i32,
        y: (band_y + 14.0) as i32,
        max_width: (band_w - 38.0) as i32,
        max_lines: 2,
        scale: 2,
        rgba: [0x12, 0x15, 0x1B, 255],
        text: &spec.headline,
    });
    img.fill_round_rect(RectF::new(left, band_y + band_h + 6.0, band_w, 28.0), 5.0, [0x1A, 0x1F, 0x28, 255]);
    img.draw_text((left + 16.0) as i32, (band_y + band_h + 15.0) as i32, &spec.subline, 1, [0xC9, 0xD2, 0xE0, 255]);
    img
}

/// Render a high-contrast social quote card with accent bar and author badge.
pub fn render_quote_card(spec: &QuoteCardSpec) -> RgbaImage {
    let dark = matches!(spec.theme, MockupTheme::Dark);
    let top = if dark { [0x18, 0x1B, 0x22] } else { [0xFB, 0xFC, 0xFE] };
    let bot = if dark { [0x0E, 0x10, 0x15] } else { [0xEC, 0xF0, 0xF5] };
    let ink = if dark { [0xF0, 0xF3, 0xF8, 255] } else { [0x16, 0x1A, 0x21, 255] };
    let muted = if dark { [0x92, 0x9B, 0xAA, 255] } else { [0x5A, 0x62, 0x70, 255] };

    let mut img = RgbaImage::filled(spec.width, spec.height, [top[0], top[1], top[2], 255]);
    img.fill_vertical_gradient(top, bot);
    let w = img.width as f32;
    let h = img.height as f32;
    let card = RectF::new(26.0, 24.0, w - 52.0, h - 48.0);
    let card_fill = if dark { [0x1A, 0x1E, 0x26, 235] } else { [0xFF, 0xFF, 0xFF, 242] };
    img.fill_round_rect(card, 20.0, card_fill);
    img.stroke_round_rect(card, 20.0, 1.5, [spec.accent_rgb[0], spec.accent_rgb[1], spec.accent_rgb[2], 140]);
    img.fill_round_rect(RectF::new(card.x + 28.0, card.y + 28.0, 56.0, 6.0), 3.0, [spec.accent_rgb[0], spec.accent_rgb[1], spec.accent_rgb[2], 255]);

    img.draw_wrapped_text(TextBlockSpec {
        x: (card.x + 28.0) as i32,
        y: (card.y + 56.0) as i32,
        max_width: (card.w - 56.0) as i32,
        max_lines: 5,
        scale: 2,
        rgba: ink,
        text: &spec.quote,
    });

    let footer_y = card.y + card.h - 60.0;
    img.fill_circle(card.x + 48.0, footer_y + 16.0, 18.0, [spec.accent_rgb[0], spec.accent_rgb[1], spec.accent_rgb[2], 255]);
    let initial = spec.author.chars().next().unwrap_or('A').to_string();
    img.draw_text((card.x + 43.0) as i32, (footer_y + 9.0) as i32, &initial, 2, [255, 255, 255, 255]);
    img.draw_text((card.x + 78.0) as i32, (footer_y + 4.0) as i32, &spec.author, 2, ink);
    img.draw_text((card.x + 78.0) as i32, (footer_y + 24.0) as i32, &spec.handle, 1, muted);
    if !spec.metric_label.is_empty() {
        img.fill_round_rect(RectF::new(card.x + card.w - 134.0, footer_y + 4.0, 106.0, 26.0), 13.0, [spec.accent_rgb[0], spec.accent_rgb[1], spec.accent_rgb[2], 46]);
        img.draw_text((card.x + card.w - 118.0) as i32, (footer_y + 13.0) as i32, &spec.metric_label, 1, [spec.accent_rgb[0], spec.accent_rgb[1], spec.accent_rgb[2], 255]);
    }
    img
}

/// Render a sleek modern bezel phone mockup with glossy glass sheen and caption card.
pub fn render_phone_mockup(spec: &PhoneMockupSpec) -> RgbaImage {
    let mut img = RgbaImage::filled(spec.width, spec.height, [0x0F, 0x11, 0x16, 255]);
    img.fill_vertical_gradient([0x18, 0x1B, 0x22], [0x0B, 0x0D, 0x11]);
    let w = img.width as f32;
    let h = img.height as f32;
    let phone_h = (h * 0.84).max(160.0);
    let phone_w = (phone_h * 0.5).min(w * 0.72);
    let px = (w - phone_w) * 0.5;
    let py = (h - phone_h) * 0.5;

    // Ground drop shadow + outer titanium bezel
    img.fill_round_rect(RectF::new(px + 10.0, py + 16.0, phone_w, phone_h), 34.0, [0, 0, 0, 120]);
    img.fill_round_rect(RectF::new(px, py, phone_w, phone_h), 34.0, [spec.bezel_rgb[0], spec.bezel_rgb[1], spec.bezel_rgb[2], 255]);
    img.stroke_round_rect(RectF::new(px, py, phone_w, phone_h), 34.0, 2.5, [0x6A, 0x72, 0x82, 220]);

    // Inner display gradient + diagonal sheen
    let inset = (phone_w * 0.055).max(8.0);
    let sx = px + inset;
    let sy = py + inset;
    let sw = phone_w - inset * 2.0;
    let sh = phone_h - inset * 2.0;
    for y in sy.floor().max(0.0) as u32..(sy + sh).ceil().min(h) as u32 {
        let t = ((y as f32 - sy) / sh.max(1.0)).clamp(0.0, 1.0);
        let rgb = lerp_rgb(spec.screen_top_rgb, spec.screen_bottom_rgb, t);
        for x in sx.floor().max(0.0) as u32..(sx + sw).ceil().min(w) as u32 {
            let sheen = if (x as f32 - sx) + (y as f32 - sy) * 0.45 < sw * 0.52 { 18 } else { 0 };
            let r = (u16::from(rgb[0]) + sheen).min(255) as u8;
            let g = (u16::from(rgb[1]) + sheen).min(255) as u8;
            let b = (u16::from(rgb[2]) + sheen).min(255) as u8;
            img.blend_px(x as i32, y as i32, [r, g, b, 255]);
        }
    }
    img.stroke_round_rect(RectF::new(sx, sy, sw, sh), 24.0, 2.0, [0x0A, 0x0C, 0x10, 255]);

    if spec.show_notch {
        let nw = sw * 0.34;
        img.fill_round_rect(RectF::new(sx + (sw - nw) * 0.5, sy + 8.0, nw, 16.0), 8.0, [0x09, 0x0B, 0x0F, 255]);
    }
    img.draw_text((sx + 16.0) as i32, (sy + 12.0) as i32, &spec.status_time, 1, [240, 244, 252, 255]);
    img.fill_round_rect(RectF::new(sx + 18.0, sy + sh * 0.62, sw - 36.0, 68.0), 14.0, [0x12, 0x16, 0x1E, 210]);
    img.draw_text((sx + 30.0) as i32, (sy + sh * 0.62 + 16.0) as i32, &spec.device_title, 1, [0x78, 0xA8, 0xE8, 255]);
    img.draw_wrapped_text(TextBlockSpec {
        x: (sx + 30.0) as i32,
        y: (sy + sh * 0.62 + 34.0) as i32,
        max_width: (sw - 58.0) as i32,
        max_lines: 2,
        scale: 1,
        rgba: [248, 250, 255, 255],
        text: &spec.overlay_caption,
    });
    img.fill_round_rect(RectF::new(sx + sw * 0.32, sy + sh - 12.0, sw * 0.36, 4.0), 2.0, [255, 255, 255, 190]);
    img
}
