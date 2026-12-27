//! Studio-Level Vector & Design Power Tools (`pro_vector`):
//! 11 pure-Rust, zero-`unsafe`, weak-laptop-optimized engines wired into `studio::execute_doc_command`
//! and `studio::list_engine_commands`.

pub mod auto_layout;
pub mod brand_harmony;
pub mod commands;
pub mod components;
pub mod envelope_type;
pub mod geom2d;
pub mod isometric;
pub mod mesh_gradient;
pub mod shape_builder;
pub mod strokes_corners;
pub mod symmetry_pattern;
pub mod vector_3d;
pub mod vector_halftone;

pub use commands::{PRO_VECTOR_COMMANDS, ProCommandSpec, pro_vector_command_entries, try_execute_pro_vector_command};
pub use geom2d::{Rect2D, Rgba8, StyledPolygon, Transform2D, Vec2D, polygon_centroid, polygon_signed_area, polygon_to_svg_d};

#[cfg(test)]
mod tests;
