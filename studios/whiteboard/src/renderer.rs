//! Pure-Rust anti-aliased RGBA frame renderer for CoCut Whiteboard Explainer Studio.
//!
//! Composites the chosen procedural surface, camera-transformed physical nib strokes
//! with partial-reveal timing, and the minimalist geometric stylus nib indicator.

use serde::{Deserialize, Serialize};

use crate::brushes::{BrushStyle, evaluate_grain_mask, evaluate_nib_stamp};
use crate::camera::{CameraConfig, CameraPose, StylusCursorState, evaluate_camera_at, evaluate_stylus_at};
use crate::kinematics::{Point2D, TimedSample, clamp_unit, sanitize_f32};
use crate::planner::{WhiteboardBoard, WhiteboardStroke};
use crate::surfaces::render_surface_buffer;

/// Rendering parameters for one RGBA frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RenderOptions {
    pub width: u32,
    pub height: u32,
    /// Show the clean geometric stylus nib indicator (zero cartoon hands).
    pub show_stylus: bool,
    /// Optional explicit camera pose overriding the automatic choreographer.
    pub camera_override: Option<CameraPose>,
    /// Choreographer settings when `camera_override` is `None`.
    pub camera_config: CameraConfig,
}

impl RenderOptions {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width: width.clamp(16, 4096),
            height: height.clamp(16, 4096),
            show_stylus: true,
            camera_override: None,
            camera_config: CameraConfig::default(),
        }
    }
}

/// Output buffer and metadata for one rendered frame.
#[derive(Clone, Debug, PartialEq)]
pub struct RenderedFrame {
    pub width: u32,
    pub height: u32,
    /// Straight-alpha RGBA8 pixels (`width * height * 4`).
    pub pixels: Vec<u8>,
    pub time_s: f32,
    pub progress: f32,
    pub active_stroke_id: Option<String>,
    pub camera: CameraPose,
}

/// Convenience entrypoint rendering `board` at `time_s` into an anti-aliased RGBA8 frame.
pub fn render_frame_at(board: &WhiteboardBoard, time_s: f32, width: u32, height: u32) -> RenderedFrame {
    render_frame_with_options(board, time_s, &RenderOptions::new(width, height))
}

/// Full-control frame renderer with explicit camera and stylus options.
pub fn render_frame_with_options(board: &WhiteboardBoard, time_s: f32, opts: &RenderOptions) -> RenderedFrame {
    let w = opts.width.clamp(16, 4096);
    let h = opts.height.clamp(16, 4096);
    let t = sanitize_f32(time_s, 0.0).max(0.0);
    let mut pixels = render_surface_buffer(board.surface, w, h);

    let camera = opts
        .camera_override
        .unwrap_or_else(|| evaluate_camera_at(board, t, w, h, &opts.camera_config));

    let is_lightboard = matches!(board.surface, crate::surfaces::BoardSurface::FrostedLightboardGlass);
    let mut active_stroke_id = None;
    let frame = CanvasMut { pixels: &mut pixels, width: w, height: h };
    let mut canvas = frame;

    for stroke in &board.strokes {
        if t < stroke.start_time_s {
            continue;
        }
        let u = clamp_unit((t - stroke.start_time_s) / stroke.duration_s.max(1e-4));
        if u > 0.0 && u < 1.0 && active_stroke_id.is_none() {
            active_stroke_id = Some(stroke.id.clone());
        }
        rasterize_stroke_partial(&mut canvas, stroke, u, camera, is_lightboard);
    }

    if opts.show_stylus {
        let stylus = evaluate_stylus_at(board, t);
        if stylus.visible {
            draw_stylus_indicator(&mut canvas, &stylus, camera, board.surface.spec().is_dark);
        }
    }

    let progress = if board.total_duration_s > 1e-4 {
        (t / board.total_duration_s).clamp(0.0, 1.0)
    } else {
        1.0
    };

    RenderedFrame { width: w, height: h, pixels, time_s: t, progress, active_stroke_id, camera }
}

struct CanvasMut<'a> {
    pixels: &'a mut [u8],
    width: u32,
    height: u32,
}

impl CanvasMut<'_> {
    #[inline]
    fn blend_pixel(&mut self, x: i32, y: i32, rgb: [u8; 3], alpha: f32) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let a = clamp_unit(alpha);
        if a <= 0.002 {
            return;
        }
        let idx = ((y as u32) as usize * self.width as usize + (x as u32) as usize) * 4;
        if idx + 3 >= self.pixels.len() {
            return;
        }
        let inv = 1.0 - a;
        self.pixels[idx] = (f32::from(self.pixels[idx]) * inv + f32::from(rgb[0]) * a).clamp(0.0, 255.0) as u8;
        self.pixels[idx + 1] =
            (f32::from(self.pixels[idx + 1]) * inv + f32::from(rgb[1]) * a).clamp(0.0, 255.0) as u8;
        self.pixels[idx + 2] =
            (f32::from(self.pixels[idx + 2]) * inv + f32::from(rgb[2]) * a).clamp(0.0, 255.0) as u8;
        self.pixels[idx + 3] = 255;
    }
}

struct SegmentStamp<'a> {
    a: Point2D,
    b: Point2D,
    radius: f32,
    alpha: f32,
    edge_softness: f32,
    grain_strength: f32,
    rim_pooling: f32,
    brush: &'a BrushStyle,
    rgb_override: Option<[u8; 3]>,
}

fn rasterize_stroke_partial(
    canvas: &mut CanvasMut<'_>,
    stroke: &WhiteboardStroke,
    progress_t: f32,
    camera: CameraPose,
    is_lightboard: bool,
) {
    let samples = &stroke.plan.samples;
    if samples.is_empty() || progress_t <= 0.0 {
        return;
    }
    if samples.len() == 1 {
        let s = samples[0];
        let p = camera.world_to_screen(s.point, canvas.width, canvas.height);
        let stamp = evaluate_nib_stamp(&stroke.brush, &s);
        let seg = SegmentStamp {
            a: p,
            b: p,
            radius: (stamp.radius * camera.zoom).max(0.6),
            alpha: stamp.alpha,
            edge_softness: stamp.edge_softness,
            grain_strength: stamp.grain_strength,
            rim_pooling: stamp.rim_pooling,
            brush: &stroke.brush,
            rgb_override: None,
        };
        splat_capsule(canvas, &seg);
        return;
    }

    let mut drawn_any = false;
    for pair in samples.windows(2) {
        let s0 = pair[0];
        let s1 = pair[1];
        if s0.time_t > progress_t {
            break;
        }
        let end_s = if s1.time_t <= progress_t {
            s1
        } else {
            let span = (s1.time_t - s0.time_t).max(1e-6);
            let f = clamp_unit((progress_t - s0.time_t) / span);
            interpolate_endpoints(s0, s1, f)
        };
        let p0 = camera.world_to_screen(s0.point, canvas.width, canvas.height);
        let p1 = camera.world_to_screen(end_s.point, canvas.width, canvas.height);
        let stamp = evaluate_nib_stamp(&stroke.brush, &s0);
        let radius = (stamp.radius * camera.zoom).max(0.65);

        if is_lightboard {
            // Whisper-soft optical lightboard glow halo behind active luminous ink.
            let glow = SegmentStamp {
                a: p0,
                b: p1,
                radius: radius * 2.15,
                alpha: stamp.alpha * 0.14,
                edge_softness: 1.8,
                grain_strength: 0.0,
                rim_pooling: 0.0,
                brush: &stroke.brush,
                rgb_override: Some([stroke.brush.color_rgba[0], stroke.brush.color_rgba[1], stroke.brush.color_rgba[2]]),
            };
            splat_capsule(canvas, &glow);
        }

        let seg = SegmentStamp {
            a: p0,
            b: p1,
            radius,
            alpha: stamp.alpha,
            edge_softness: stamp.edge_softness,
            grain_strength: stamp.grain_strength,
            rim_pooling: stamp.rim_pooling,
            brush: &stroke.brush,
            rgb_override: None,
        };
        splat_capsule(canvas, &seg);
        drawn_any = true;
        if s1.time_t > progress_t {
            break;
        }
    }

    if !drawn_any {
        let p = camera.world_to_screen(samples[0].point, canvas.width, canvas.height);
        let stamp = evaluate_nib_stamp(&stroke.brush, &samples[0]);
        let seg = SegmentStamp {
            a: p,
            b: p,
            radius: (stamp.radius * camera.zoom).max(0.65),
            alpha: stamp.alpha * 0.65,
            edge_softness: stamp.edge_softness,
            grain_strength: stamp.grain_strength,
            rim_pooling: 0.0,
            brush: &stroke.brush,
            rgb_override: None,
        };
        splat_capsule(canvas, &seg);
    }
}

fn interpolate_endpoints(a: TimedSample, b: TimedSample, f: f32) -> TimedSample {
    TimedSample {
        point: a.point.lerp(b.point, f),
        arc_len: a.arc_len + (b.arc_len - a.arc_len) * f,
        arc_t: a.arc_t + (b.arc_t - a.arc_t) * f,
        time_t: a.time_t + (b.time_t - a.time_t) * f,
        curvature: a.curvature + (b.curvature - a.curvature) * f,
        speed_norm: a.speed_norm + (b.speed_norm - a.speed_norm) * f,
        tangent_rad: a.tangent_rad,
        pressure: a.pressure + (b.pressure - a.pressure) * f,
    }
}

fn splat_capsule(canvas: &mut CanvasMut<'_>, seg: &SegmentStamp<'_>) {
    let aa_pad = (seg.edge_softness * 1.15).max(1.0);
    let extent = seg.radius + aa_pad;
    let min_x = (seg.a.x.min(seg.b.x) - extent).floor().max(0.0) as i32;
    let max_x = (seg.a.x.max(seg.b.x) + extent).ceil().min((canvas.width - 1) as f32) as i32;
    let min_y = (seg.a.y.min(seg.b.y) - extent).floor().max(0.0) as i32;
    let max_y = (seg.a.y.max(seg.b.y) + extent).ceil().min((canvas.height - 1) as f32) as i32;

    let base_rgb = seg.rgb_override.unwrap_or([
        seg.brush.color_rgba[0],
        seg.brush.color_rgba[1],
        seg.brush.color_rgba[2],
    ]);
    let rim_rgb = [
        (f32::from(base_rgb[0]) * 0.84) as u8,
        (f32::from(base_rgb[1]) * 0.84) as u8,
        (f32::from(base_rgb[2]) * 0.84) as u8,
    ];

    let abx = seg.b.x - seg.a.x;
    let aby = seg.b.y - seg.a.y;
    let ab_len_sq = abx * abx + aby * aby;

    for y in min_y..=max_y {
        let py = y as f32 + 0.5;
        for x in min_x..=max_x {
            let px = x as f32 + 0.5;
            let dist = point_to_segment_dist(px, py, seg.a, (abx, aby, ab_len_sq));
            if dist > extent {
                continue;
            }
            let coverage = clamp_unit((seg.radius + aa_pad * 0.5 - dist) / aa_pad);
            if coverage <= 0.004 {
                continue;
            }
            let grain = evaluate_grain_mask(seg.brush.nib, x, y, seg.brush.seed, seg.grain_strength);
            let rgb = if seg.rim_pooling > 0.01 && dist > seg.radius * 0.62 {
                rim_rgb
            } else {
                base_rgb
            };
            canvas.blend_pixel(x, y, rgb, seg.alpha * coverage * grain);
        }
    }
}

#[inline]
fn point_to_segment_dist(px: f32, py: f32, a: Point2D, ab: (f32, f32, f32)) -> f32 {
    let (abx, aby, len_sq) = ab;
    let t = if len_sq > 1e-6 {
        (((px - a.x) * abx + (py - a.y) * aby) / len_sq).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let dx = px - (a.x + abx * t);
    let dy = py - (a.y + aby * t);
    (dx * dx + dy * dy).sqrt()
}

/// Draw a sleek minimalist geometric stylus nib reticle (NO cartoon hands!).
fn draw_stylus_indicator(canvas: &mut CanvasMut<'_>, stylus: &StylusCursorState, camera: CameraPose, is_dark: bool) {
    let p = camera.world_to_screen(stylus.position, canvas.width, canvas.height);
    let ink_rgb = [stylus.ink_rgba[0], stylus.ink_rgba[1], stylus.ink_rgba[2]];
    let chrome = if is_dark { [236u8, 239, 244] } else { [24u8, 28, 36] };
    let accent = [59u8, 130, 246];
    let shadow = if is_dark { [0u8, 0, 0] } else { [28u8, 34, 46] };

    // Outer precision reticle ring.
    let ring_r = if stylus.pen_down { 10.5 } else { 15.0 };
    draw_ring(canvas, p, ring_r, 1.4, chrome, if stylus.pen_down { 0.42 } else { 0.28 });

    // Subtle angled geometric stylus body pointing from top-right to the active tip.
    let angle = -0.78_f32; // clean 45-degree drafting pen silhouette
    let tip = p;
    let collar = Point2D::new(tip.x + angle.cos() * 14.0, tip.y + angle.sin() * 14.0);
    let tail = Point2D::new(tip.x + angle.cos() * 44.0, tip.y + angle.sin() * 44.0);
    let shadow_off = if stylus.pen_down { 1.5 } else { 4.5 };

    let dummy = BrushStyle::new(stylus.nib, 2.0, [0, 0, 0, 255]);
    // Soft shadow.
    splat_capsule(
        canvas,
        &SegmentStamp {
            a: Point2D::new(tip.x + shadow_off, tip.y + shadow_off),
            b: Point2D::new(tail.x + shadow_off, tail.y + shadow_off),
            radius: 3.4,
            alpha: 0.20,
            edge_softness: 2.0,
            grain_strength: 0.0,
            rim_pooling: 0.0,
            brush: &dummy,
            rgb_override: Some(shadow),
        },
    );
    // Tapered metallic shaft.
    splat_capsule(
        canvas,
        &SegmentStamp {
            a: collar,
            b: tail,
            radius: 3.1,
            alpha: 0.90,
            edge_softness: 1.0,
            grain_strength: 0.0,
            rim_pooling: 0.0,
            brush: &dummy,
            rgb_override: Some(chrome),
        },
    );
    // Cobalt precision collar ring.
    splat_capsule(
        canvas,
        &SegmentStamp {
            a: Point2D::new(tip.x + angle.cos() * 11.0, tip.y + angle.sin() * 11.0),
            b: Point2D::new(tip.x + angle.cos() * 15.0, tip.y + angle.sin() * 15.0),
            radius: 3.5,
            alpha: 0.95,
            edge_softness: 0.9,
            grain_strength: 0.0,
            rim_pooling: 0.0,
            brush: &dummy,
            rgb_override: Some(accent),
        },
    );
    // Sharp nib cone tip.
    splat_capsule(
        canvas,
        &SegmentStamp {
            a: tip,
            b: collar,
            radius: 1.6,
            alpha: 0.95,
            edge_softness: 0.85,
            grain_strength: 0.0,
            rim_pooling: 0.0,
            brush: &dummy,
            rgb_override: Some(chrome),
        },
    );
    // Active ink contact dot.
    if stylus.pen_down {
        splat_capsule(
            canvas,
            &SegmentStamp {
                a: tip,
                b: tip,
                radius: 2.4 + stylus.pressure * 1.4,
                alpha: 0.92,
                edge_softness: 0.8,
                grain_strength: 0.0,
                rim_pooling: 0.0,
                brush: &dummy,
                rgb_override: Some(ink_rgb),
            },
        );
    }
}

fn draw_ring(canvas: &mut CanvasMut<'_>, center: Point2D, radius: f32, thickness: f32, rgb: [u8; 3], alpha: f32) {
    let extent = radius + thickness + 1.5;
    let min_x = (center.x - extent).floor().max(0.0) as i32;
    let max_x = (center.x + extent).ceil().min((canvas.width - 1) as f32) as i32;
    let min_y = (center.y - extent).floor().max(0.0) as i32;
    let max_y = (center.y + extent).ceil().min((canvas.height - 1) as f32) as i32;
    for y in min_y..=max_y {
        let dy = y as f32 + 0.5 - center.y;
        for x in min_x..=max_x {
            let dx = x as f32 + 0.5 - center.x;
            let d = ((dx * dx + dy * dy).sqrt() - radius).abs();
            if d <= thickness + 1.0 {
                let cov = clamp_unit((thickness + 0.5 - d) / 1.0);
                canvas.blend_pixel(x, y, rgb, alpha * cov);
            }
        }
    }
}
