//! CoCut Whiteboard Explainer Studio — authentic hand-drawn kinematics,
//! 5 physical nib models, 4 procedural surfaces, voiceover-synced diagram planning,
//! critically-damped camera choreography, anti-aliased RGBA renderer, and obsidian UI.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unimplemented,
        clippy::todo,
        clippy::unreachable
    )
)]

pub mod brushes;
pub mod camera;
pub mod commands;
pub mod glyphs;
pub mod kinematics;
pub mod planner;
pub mod renderer;
pub mod surfaces;
pub mod ui;

pub use brushes::{BrushStyle, NibKind, NibStamp, evaluate_grain_mask, evaluate_nib_stamp};
pub use camera::{
    CameraConfig, CameraPose, CriticallyDampedSpring, StylusCursorState, evaluate_camera_at,
    evaluate_stylus_at, fit_bounds_pose,
};
pub use commands::{WhiteboardSession, execute_studio_command, list_studio_commands, render_preview_rgba};
pub use glyphs::{glyph_strokes, layout_text_polylines, measure_text_width};
pub use kinematics::{
    Bounds2D, KinematicsConfig, Point2D, StrokePlan, TimedSample, minimum_jerk, minimum_jerk_velocity,
    natural_pen_lift_pause, plan_stroke,
};
pub use planner::{
    ArrowSpec, DiagramNode, DiagramNodeKind, VoiceoverMarker, WhiteboardBoard, WhiteboardStroke,
    build_sample_explainer_board,
};
pub use renderer::{RenderOptions, RenderedFrame, render_frame_at, render_frame_with_options};
pub use surfaces::{BoardSurface, SurfaceSpec, all_surfaces, render_surface_buffer, surface_pixel_rgb};
pub use ui::{WhiteboardAction, WhiteboardUiState, show_whiteboard_studio};
