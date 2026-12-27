//! Comic & Motion-Comic Studio — dynamic multi-panel page layout solver
//! (diagonal action splits, gutters), vector speech/thought/shout balloons,
//! procedural speed-lines & Ben-Day halftone dots, and 2.5D parallax camera flight.

use serde::{Deserialize, Serialize};

use crate::canvas::{RectF, RgbaImage, TextBlockSpec, lerp_rgb};

/// Page composition layout strategy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PanelLayoutStyle {
    ClassicGrid,
    #[default]
    DiagonalAction,
    MangaCascade,
    HeroSplash,
}

/// Visual contour for comic balloons.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BalloonKind {
    #[default]
    Speech,
    Thought,
    Shout,
    Narration,
}

/// Vector comic balloon anchored inside a panel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ComicBalloon {
    pub kind: BalloonKind,
    pub text: String,
    pub anchor_norm: [f32; 2],
    pub tail_norm: [f32; 2],
    pub width_norm: f32,
}

/// Solved convex polygon comic panel with FX attributes and balloons.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ComicPanel {
    pub id: usize,
    pub polygon: Vec<[f32; 2]>,
    pub focus_norm: [f32; 2],
    pub accent_rgb: [u8; 3],
    pub speed_lines: f32,
    pub halftone_density: f32,
    pub balloons: Vec<ComicBalloon>,
    pub caption: String,
}

/// Page-level render specification for the Motion-Comic Studio.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ComicPageSpec {
    pub width: u32,
    pub height: u32,
    pub gutter_px: f32,
    pub style: PanelLayoutStyle,
    pub bg_rgb: [u8; 3],
    pub panel_count: usize,
    pub camera_progress_01: f32,
    pub parallax_strength: f32,
}

impl Default for ComicPageSpec {
    fn default() -> Self {
        Self {
            width: 560,
            height: 420,
            gutter_px: 10.0,
            style: PanelLayoutStyle::DiagonalAction,
            bg_rgb: [0xF6, 0xF3, 0xEA],
            panel_count: 4,
            camera_progress_01: 0.25,
            parallax_strength: 18.0,
        }
    }
}

/// Interpolated 2.5D parallax camera sample gliding between comic panels.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraFlightSample {
    pub active_panel_id: usize,
    pub center_x: f32,
    pub center_y: f32,
    pub zoom: f32,
    pub tilt_deg: f32,
    pub parallax_fg_px: [f32; 2],
    pub parallax_bg_px: [f32; 2],
}

/// Solve a comic page into crisp non-overlapping panel polygons with gutters.
pub fn solve_comic_layout(
    style: PanelLayoutStyle,
    panel_count: usize,
    width: u32,
    height: u32,
    gutter_px: f32,
) -> Vec<ComicPanel> {
    let w = width.max(120) as f32;
    let h = height.max(120) as f32;
    let g = gutter_px.clamp(2.0, 28.0);
    let count = panel_count.clamp(2, 6);
    let palette = [
        [0x2F, 0x62, 0xA8],
        [0xD4, 0x7A, 0x3B],
        [0x3E, 0x7C, 0x6B],
        [0x9B, 0x4E, 0x66],
        [0x5D, 0x6B, 0x89],
        [0xB8, 0x8A, 0x3A],
    ];
    let polys = match style {
        PanelLayoutStyle::DiagonalAction => diagonal_action_polys(w, h, g, count),
        PanelLayoutStyle::HeroSplash => hero_splash_polys(w, h, g, count),
        PanelLayoutStyle::MangaCascade => manga_cascade_polys(w, h, g, count),
        PanelLayoutStyle::ClassicGrid => classic_grid_polys(w, h, g, count),
    };
    polys
        .into_iter()
        .enumerate()
        .map(|(i, polygon)| build_panel(i, polygon, palette[i % palette.len()], style))
        .collect()
}

fn build_panel(id: usize, polygon: Vec<[f32; 2]>, accent_rgb: [u8; 3], style: PanelLayoutStyle) -> ComicPanel {
    let (kind, text, caption) = match id % 4 {
        0 => (BalloonKind::Narration, "MIDNIGHT OVER SECTOR 7", "ESTABLISHING SHOT"),
        1 => (BalloonKind::Speech, "INCOMING SIGNAL!", "ACTION TURN"),
        2 => (BalloonKind::Shout, "HOLD THE LINE!", "CLIMAX BEAT"),
        _ => (BalloonKind::Thought, "NOW OR NEVER...", "RESOLUTION"),
    };
    ComicPanel {
        id,
        polygon,
        focus_norm: [0.5, 0.48],
        accent_rgb,
        speed_lines: if matches!(style, PanelLayoutStyle::DiagonalAction) || id == 2 { 0.85 } else { 0.3 },
        halftone_density: if id % 2 == 0 { 0.45 } else { 0.65 },
        balloons: vec![ComicBalloon {
            kind,
            text: text.into(),
            anchor_norm: [0.5, 0.28],
            tail_norm: [0.42, 0.52],
            width_norm: 0.72,
        }],
        caption: caption.into(),
    }
}

fn diagonal_action_polys(w: f32, h: f32, g: f32, count: usize) -> Vec<Vec<[f32; 2]>> {
    let mid_y = h * 0.50;
    let slant = (w * 0.08).clamp(16.0, 56.0);
    let mut polys = vec![
        vec![[g, g], [w - g, g], [w - g, mid_y - g * 0.5 - slant * 0.4], [g, mid_y - g * 0.5 + slant * 0.4]],
    ];
    let lower_count = count.saturating_sub(1).max(1);
    let slot_w = (w - g * (lower_count as f32 + 1.0)) / lower_count as f32;
    for i in 0..lower_count {
        let x0 = g + i as f32 * (slot_w + g);
        let x1 = x0 + slot_w;
        let left_t = x0 / w;
        let right_t = x1 / w;
        let y_l = mid_y + g * 0.5 + slant * (0.4 - 0.8 * left_t);
        let y_r = mid_y + g * 0.5 + slant * (0.4 - 0.8 * right_t);
        polys.push(vec![[x0, y_l], [x1, y_r], [x1, h - g], [x0, h - g]]);
    }
    polys
}

fn hero_splash_polys(w: f32, h: f32, g: f32, count: usize) -> Vec<Vec<[f32; 2]>> {
    let split_x = w * 0.62;
    let mut polys = vec![vec![[g, g], [split_x - g * 0.5, g], [split_x - g * 0.5, h - g], [g, h - g]]];
    let side = count.saturating_sub(1).max(1);
    let cell_h = (h - g * (side as f32 + 1.0)) / side as f32;
    for i in 0..side {
        let y0 = g + i as f32 * (cell_h + g);
        polys.push(vec![[split_x + g * 0.5, y0], [w - g, y0], [w - g, y0 + cell_h], [split_x + g * 0.5, y0 + cell_h]]);
    }
    polys
}

fn manga_cascade_polys(w: f32, h: f32, g: f32, count: usize) -> Vec<Vec<[f32; 2]>> {
    let row_h = (h - g * (count as f32 + 1.0)) / count as f32;
    (0..count)
        .map(|i| {
            let y0 = g + i as f32 * (row_h + g);
            let tilt = if i % 2 == 0 { 10.0 } else { -10.0 };
            vec![[g, (y0 + tilt).max(g)], [w - g, (y0 - tilt).max(g)], [w - g, (y0 + row_h - tilt).min(h - g)], [g, (y0 + row_h + tilt).min(h - g)]]
        })
        .collect()
}

fn classic_grid_polys(w: f32, h: f32, g: f32, count: usize) -> Vec<Vec<[f32; 2]>> {
    let cols = if count <= 2 { count } else { 2 };
    let rows = count.div_ceil(cols);
    let cw = (w - g * (cols as f32 + 1.0)) / cols as f32;
    let rh = (h - g * (rows as f32 + 1.0)) / rows as f32;
    (0..count)
        .map(|i| {
            let r = i / cols;
            let c = i % cols;
            let x0 = g + c as f32 * (cw + g);
            let y0 = g + r as f32 * (rh + g);
            vec![[x0, y0], [x0 + cw, y0], [x0 + cw, y0 + rh], [x0, y0 + rh]]
        })
        .collect()
}

/// Sample the smooth 2.5D parallax camera trajectory flying across comic panels.
pub fn sample_panel_camera(
    panels: &[ComicPanel],
    progress_01: f32,
    parallax_strength: f32,
) -> CameraFlightSample {
    if panels.is_empty() {
        return CameraFlightSample {
            active_panel_id: 0,
            center_x: 0.0,
            center_y: 0.0,
            zoom: 1.0,
            tilt_deg: 0.0,
            parallax_fg_px: [0.0, 0.0],
            parallax_bg_px: [0.0, 0.0],
        };
    }
    let t = progress_01.clamp(0.0, 1.0);
    let seg_f = t * (panels.len().saturating_sub(1)) as f32;
    let a_idx = (seg_f.floor() as usize).min(panels.len() - 1);
    let b_idx = (a_idx + 1).min(panels.len() - 1);
    let local = seg_f - a_idx as f32;
    let eased = local * local * (3.0 - 2.0 * local);
    let ca = polygon_centroid(&panels[a_idx].polygon);
    let cb = polygon_centroid(&panels[b_idx].polygon);
    let wave = (t * std::f32::consts::TAU).sin();
    let p = parallax_strength.clamp(0.0, 64.0);
    CameraFlightSample {
        active_panel_id: panels[if eased < 0.5 { a_idx } else { b_idx }].id,
        center_x: ca[0] + (cb[0] - ca[0]) * eased,
        center_y: ca[1] + (cb[1] - ca[1]) * eased,
        zoom: 1.15 + 0.18 * (eased * std::f32::consts::PI).sin(),
        tilt_deg: wave * 2.4,
        parallax_fg_px: [wave * p, (eased - 0.5) * p * 0.4],
        parallax_bg_px: [-wave * p * 0.35, -(eased - 0.5) * p * 0.15],
    }
}

/// Render a full comic page with halftones, speed-lines, ink borders, and vector balloons.
pub fn render_comic_page(spec: &ComicPageSpec, panels: &[ComicPanel]) -> RgbaImage {
    let mut img = RgbaImage::filled(spec.width, spec.height, [spec.bg_rgb[0], spec.bg_rgb[1], spec.bg_rgb[2], 255]);
    for panel in panels {
        paint_panel(&mut img, panel);
    }
    img
}

fn paint_panel(img: &mut RgbaImage, panel: &ComicPanel) {
    if panel.polygon.len() < 3 {
        return;
    }
    let (min_x, min_y, max_x, max_y) = polygon_bounds(&panel.polygon);
    let cx = min_x + (max_x - min_x) * panel.focus_norm[0];
    let cy = min_y + (max_y - min_y) * panel.focus_norm[1];
    let x0 = min_x.floor().max(0.0) as i32;
    let y0 = min_y.floor().max(0.0) as i32;
    let x1 = max_x.ceil().min(img.width as f32) as i32;
    let y1 = max_y.ceil().min(img.height as f32) as i32;
    let light_tint = lerp_rgb(panel.accent_rgb, [248, 245, 236], 0.72);
    let dark_tint = lerp_rgb(panel.accent_rgb, [20, 22, 28], 0.18);

    for y in y0..y1 {
        let vt = ((y as f32 - min_y) / (max_y - min_y).max(1.0)).clamp(0.0, 1.0);
        for x in x0..x1 {
            if !point_in_polygon(x as f32 + 0.5, y as f32 + 0.5, &panel.polygon) {
                continue;
            }
            let mut rgb = lerp_rgb(light_tint, dark_tint, vt * 0.78);
            // Ben-Day halftone dots
            if halftone_hit(x, y, panel.halftone_density, vt) {
                rgb = lerp_rgb(rgb, [18, 20, 26], 0.24);
            }
            // Radial speed lines
            if speed_line_hit(x as f32 - cx, y as f32 - cy, panel.speed_lines) {
                rgb = lerp_rgb(rgb, [252, 250, 244], 0.65);
            }
            img.blend_px(x, y, [rgb[0], rgb[1], rgb[2], 255]);
        }
    }

    // Bold comic ink borders
    for i in 0..panel.polygon.len() {
        let a = panel.polygon[i];
        let b = panel.polygon[(i + 1) % panel.polygon.len()];
        img.draw_line(a, b, 3.2, [0x14, 0x15, 0x1A, 255]);
    }

    for balloon in &panel.balloons {
        paint_balloon(img, balloon, (min_x, min_y, max_x, max_y));
    }
}

fn paint_balloon(img: &mut RgbaImage, balloon: &ComicBalloon, bounds: (f32, f32, f32, f32)) {
    let pw = (bounds.2 - bounds.0).max(40.0);
    let ph = (bounds.3 - bounds.1).max(30.0);
    let bw = (pw * balloon.width_norm.clamp(0.35, 0.88)).min(pw - 18.0);
    let bh = 38.0f32.min(ph * 0.45);
    let bx = bounds.0 + pw * balloon.anchor_norm[0] - bw * 0.5;
    let by = bounds.1 + ph * balloon.anchor_norm[1] - bh * 0.5;
    let tx = bounds.0 + pw * balloon.tail_norm[0];
    let ty = bounds.1 + ph * balloon.tail_norm[1];

    match balloon.kind {
        BalloonKind::Speech => {
            img.draw_line([bx + bw * 0.42, by + bh * 0.8], [tx, ty], 4.5, [0x14, 0x15, 0x1A, 255]);
            img.draw_line([bx + bw * 0.42, by + bh * 0.8], [tx, ty], 2.2, [255, 255, 255, 255]);
            img.fill_round_rect(RectF::new(bx, by, bw, bh), bh * 0.45, [255, 255, 255, 255]);
            img.stroke_round_rect(RectF::new(bx, by, bw, bh), bh * 0.45, 2.2, [0x14, 0x15, 0x1A, 255]);
        }
        BalloonKind::Thought => {
            img.fill_circle((bx + bw * 0.4 + tx) * 0.5, (by + bh + ty) * 0.5, 4.5, [255, 255, 255, 255]);
            img.fill_circle(tx, ty, 3.0, [255, 255, 255, 255]);
            img.fill_round_rect(RectF::new(bx, by, bw, bh), bh * 0.48, [255, 255, 255, 255]);
            img.stroke_round_rect(RectF::new(bx, by, bw, bh), bh * 0.48, 2.0, [0x35, 0x3A, 0x45, 255]);
        }
        BalloonKind::Shout => {
            img.fill_round_rect(RectF::new(bx - 3.0, by - 3.0, bw + 6.0, bh + 6.0), 6.0, [0xFF, 0xDE, 0x59, 255]);
            img.stroke_round_rect(RectF::new(bx - 3.0, by - 3.0, bw + 6.0, bh + 6.0), 6.0, 2.8, [0x14, 0x15, 0x1A, 255]);
        }
        BalloonKind::Narration => {
            img.fill_round_rect(RectF::new(bx, by, bw, bh), 2.0, [0xF8, 0xE6, 0xA8, 255]);
            img.stroke_round_rect(RectF::new(bx, by, bw, bh), 2.0, 2.0, [0x14, 0x15, 0x1A, 255]);
        }
    }
    img.draw_wrapped_text(TextBlockSpec {
        x: (bx + 10.0) as i32,
        y: (by + 11.0) as i32,
        max_width: (bw - 18.0) as i32,
        max_lines: 2,
        scale: 1,
        rgba: [0x12, 0x14, 0x19, 255],
        text: &balloon.text,
    });
}

fn halftone_hit(x: i32, y: i32, density: f32, v_t: f32) -> bool {
    if density <= 0.05 {
        return false;
    }
    let gx = ((x + y) % 10) as f32 - 5.0;
    let gy = ((x - y).rem_euclid(10)) as f32 - 5.0;
    let r = density.clamp(0.0, 1.0) * (1.1 + v_t * 2.1);
    gx * gx + gy * gy < r * r
}

fn speed_line_hit(dx: f32, dy: f32, intensity: f32) -> bool {
    if intensity <= 0.1 {
        return false;
    }
    let dist = (dx * dx + dy * dy).sqrt();
    if dist < 44.0 {
        return false;
    }
    let angle = dy.atan2(dx);
    let stripe = (angle * 22.0).sin().abs();
    stripe > (1.0 - intensity * 0.06)
}

fn polygon_bounds(poly: &[[f32; 2]]) -> (f32, f32, f32, f32) {
    let mut min_x = f32::MAX;
    let mut min_y = f32::MAX;
    let mut max_x = f32::MIN;
    let mut max_y = f32::MIN;
    for p in poly {
        min_x = min_x.min(p[0]);
        min_y = min_y.min(p[1]);
        max_x = max_x.max(p[0]);
        max_y = max_y.max(p[1]);
    }
    (min_x, min_y, max_x, max_y)
}

fn polygon_centroid(poly: &[[f32; 2]]) -> [f32; 2] {
    let mut sx = 0.0f32;
    let mut sy = 0.0f32;
    for p in poly {
        sx += p[0];
        sy += p[1];
    }
    let n = poly.len().max(1) as f32;
    [sx / n, sy / n]
}

fn point_in_polygon(px: f32, py: f32, poly: &[[f32; 2]]) -> bool {
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let xi = poly[i][0];
        let yi = poly[i][1];
        let xj = poly[j][0];
        let yj = poly[j][1];
        let intersect = ((yi > py) != (yj > py)) && (px < (xj - xi) * (py - yi) / ((yj - yi).abs().max(1e-6) * if yj >= yi { 1.0 } else { -1.0 }) + xi);
        if intersect {
            inside = !inside;
        }
        j = i;
    }
    inside
}
