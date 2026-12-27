//! Smooth critically-damped pan-and-zoom camera choreographer framing active
//! board clusters + clean geometric stylus nib cursor indicator (zero cartoon hands).

use serde::{Deserialize, Serialize};

use crate::brushes::NibKind;
use crate::kinematics::{Bounds2D, Point2D, clamp_unit, minimum_jerk, sanitize_f32};
use crate::planner::WhiteboardBoard;

/// Camera pose in board world space.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraPose {
    pub center_x: f32,
    pub center_y: f32,
    pub zoom: f32,
}

impl Default for CameraPose {
    fn default() -> Self {
        Self { center_x: 640.0, center_y: 360.0, zoom: 1.0 }
    }
}

impl CameraPose {
    /// Convert a world-space coordinate into pixel space inside `width x height`.
    #[inline]
    pub fn world_to_screen(self, pt: Point2D, width: u32, height: u32) -> Point2D {
        let sx = width as f32 * 0.5 + (pt.x - self.center_x) * self.zoom;
        let sy = height as f32 * 0.5 + (pt.y - self.center_y) * self.zoom;
        Point2D::new(sx, sy)
    }
}

/// Tuning knobs for the critically-damped camera choreographer.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraConfig {
    /// Natural angular frequency `ω` controlling spring responsiveness (rad/s).
    pub omega_n: f32,
    pub min_zoom: f32,
    pub max_zoom: f32,
    /// Padding ratio around framed clusters (`0.18` = 18% breathing margin).
    pub margin_ratio: f32,
    /// Hold duration after final stroke before pulling out to full board overview.
    pub end_overview_hold_s: f32,
    /// When `true`, smoothly glides in to frame the active drawing cluster.
    pub choreograph_clusters: bool,
}

impl Default for CameraConfig {
    fn default() -> Self {
        Self {
            omega_n: 3.6,
            min_zoom: 0.35,
            max_zoom: 1.55,
            margin_ratio: 0.22,
            end_overview_hold_s: 0.25,
            choreograph_clusters: true,
        }
    }
}

/// Exact analytical critically-damped scalar spring (zero overshoot).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CriticallyDampedSpring {
    pub value: f32,
    pub velocity: f32,
}

impl CriticallyDampedSpring {
    pub const fn new(initial: f32) -> Self {
        Self { value: initial, velocity: 0.0 }
    }

    /// Advance analytically by `dt` seconds toward `target` with angular frequency `omega`.
    pub fn step(&mut self, target: f32, omega: f32, dt: f32) {
        let w = sanitize_f32(omega, 3.5).max(0.1);
        let h = sanitize_f32(dt, 0.0).clamp(0.0, 0.5);
        let x0 = self.value - target;
        let v0 = self.velocity;
        let exp = (-w * h).exp();
        let c = v0 + w * x0;
        self.value = target + (x0 + c * h) * exp;
        self.velocity = (v0 - w * c * h) * exp;
    }
}

/// Live geometric stylus nib indicator state (replaces tacky clipart hands).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StylusCursorState {
    pub visible: bool,
    pub position: Point2D,
    pub tangent_rad: f32,
    pub pressure: f32,
    pub nib: NibKind,
    pub ink_rgba: [u8; 4],
    pub pen_down: bool,
}

/// Fit `bounds` inside a `width x height` viewport with comfortable breathing margins.
pub fn fit_bounds_pose(bounds: Bounds2D, width: u32, height: u32, cfg: &CameraConfig) -> CameraPose {
    let w = (width as f32).max(16.0);
    let h = (height as f32).max(16.0);
    let margin = 1.0 - cfg.margin_ratio.clamp(0.05, 0.45);
    let zx = (w * margin) / bounds.width().max(60.0);
    let zy = (h * margin) / bounds.height().max(60.0);
    let zoom = zx.min(zy).clamp(cfg.min_zoom, cfg.max_zoom);
    let c = bounds.center();
    CameraPose { center_x: c.x, center_y: c.y, zoom }
}

/// Evaluate deterministic critically-damped camera pose for `board` at `time_s`.
pub fn evaluate_camera_at(
    board: &WhiteboardBoard,
    time_s: f32,
    width: u32,
    height: u32,
    cfg: &CameraConfig,
) -> CameraPose {
    let board_bounds = Bounds2D {
        min_x: 0.0,
        min_y: 0.0,
        max_x: board.world_width.max(120.0),
        max_y: board.world_height.max(120.0),
    };
    let overview_bounds = board.content_bounds().unwrap_or(board_bounds);
    let overview = fit_bounds_pose(overview_bounds, width, height, cfg);
    if !cfg.choreograph_clusters || board.strokes.is_empty() {
        return overview;
    }

    let safe_t = sanitize_f32(time_s, 0.0).clamp(0.0, board.total_duration_s + 2.0);
    let dt = 1.0 / 30.0;
    let steps = ((safe_t / dt).ceil() as usize).clamp(1, 900);

    let mut sx = CriticallyDampedSpring::new(overview.center_x);
    let mut sy = CriticallyDampedSpring::new(overview.center_y);
    let mut sz = CriticallyDampedSpring::new(overview.zoom);

    for i in 1..=steps {
        let t = (i as f32 * dt).min(safe_t);
        let target = desired_camera_target(board, t, overview, (width, height), cfg);
        sx.step(target.center_x, cfg.omega_n, dt);
        sy.step(target.center_y, cfg.omega_n, dt);
        sz.step(target.zoom, cfg.omega_n * 0.85, dt);
    }

    CameraPose {
        center_x: sx.value,
        center_y: sy.value,
        zoom: sz.value.clamp(cfg.min_zoom, cfg.max_zoom),
    }
}

/// Evaluate exact geometric stylus nib indicator state at `time_s`.
pub fn evaluate_stylus_at(board: &WhiteboardBoard, time_s: f32) -> StylusCursorState {
    let hidden = StylusCursorState {
        visible: false,
        position: Point2D::default(),
        tangent_rad: -0.65,
        pressure: 0.0,
        nib: NibKind::ArchivalFountainInk,
        ink_rgba: board.default_ink_rgba(),
        pen_down: false,
    };
    if board.strokes.is_empty() {
        return hidden;
    }
    let t = sanitize_f32(time_s, 0.0);
    if t < 0.0 || t > board.total_duration_s + 0.15 {
        return hidden;
    }

    for (idx, stroke) in board.strokes.iter().enumerate() {
        if t >= stroke.start_time_s && t <= stroke.end_time_s() {
            let local_u = clamp_unit((t - stroke.start_time_s) / stroke.duration_s.max(1e-4));
            if let Some(sample) = stroke.plan.sample_at_time(local_u) {
                return StylusCursorState {
                    visible: true,
                    position: sample.point,
                    tangent_rad: sample.tangent_rad,
                    pressure: sample.pressure,
                    nib: stroke.brush.nib,
                    ink_rgba: stroke.brush.color_rgba,
                    pen_down: true,
                };
            }
        }
        // Check graceful pen-lift glide to the next stroke.
        if let Some(next) = board.strokes.get(idx + 1)
            && t > stroke.end_time_s()
            && t < next.start_time_s
        {
            return lift_glide_state(stroke, next, t);
        }
    }
    hidden
}

fn desired_camera_target(
    board: &WhiteboardBoard,
    t: f32,
    overview: CameraPose,
    viewport: (u32, u32),
    cfg: &CameraConfig,
) -> CameraPose {
    if t >= board.total_duration_s - cfg.end_overview_hold_s.max(0.0) {
        return overview;
    }
    let Some(cluster) = board.active_cluster_bounds(t) else {
        return overview;
    };
    let padded = Bounds2D {
        min_x: cluster.min_x - 85.0,
        min_y: cluster.min_y - 65.0,
        max_x: cluster.max_x + 85.0,
        max_y: cluster.max_y + 65.0,
    };
    let focused = fit_bounds_pose(padded, viewport.0, viewport.1, cfg);
    // Keep camera zoom dignified (gentle 1.0–1.32x push-in, never dizzying jump cuts).
    let gentle_zoom = focused.zoom.min(overview.zoom * 1.32).max(overview.zoom * 0.96);
    CameraPose {
        center_x: overview.center_x + (focused.center_x - overview.center_x) * 0.52,
        center_y: overview.center_y + (focused.center_y - overview.center_y) * 0.52,
        zoom: gentle_zoom,
    }
}

fn lift_glide_state(
    prev: &crate::planner::WhiteboardStroke,
    next: &crate::planner::WhiteboardStroke,
    t: f32,
) -> StylusCursorState {
    let a = prev.last_point().unwrap_or_default();
    let b = next.first_point().unwrap_or(a);
    let span = (next.start_time_s - prev.end_time_s()).max(1e-4);
    let eased = minimum_jerk((t - prev.end_time_s()) / span);
    let arc_lift = (eased * std::f32::consts::PI).sin() * 14.0;
    let pos = Point2D::new(a.x + (b.x - a.x) * eased, a.y + (b.y - a.y) * eased - arc_lift);
    let tangent = (b.y - a.y).atan2(b.x - a.x);
    StylusCursorState {
        visible: true,
        position: pos,
        tangent_rad: tangent,
        pressure: 0.0,
        nib: next.brush.nib,
        ink_rgba: next.brush.color_rgba,
        pen_down: false,
    }
}
