//! CoCut TypeForge — custom vector font foundry with variable Weight/Slant
//! interpolation, optical kerning, anti-aliased specimen rendering, and a
//! spec-compliant binary TrueType (`.ttf`) writer.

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

pub mod commands;
pub mod glyph;
pub mod interpolate;
pub mod render;
pub mod ttf_writer;
pub mod ui;

pub use commands::{
    TypeForgeSession, execute_studio_command, list_studio_commands, render_preview_rgba,
};
pub use glyph::{
    Contour, CurvePoint, FontError, FontMaster, FontMeta, FontProject, Glyph, GlyphBounds,
    GlyphMetrics, KerningPair, OutlineSegment,
};
pub use interpolate::{
    compute_optical_kerning, flatten_contour_to_quads, interpolate_glyph, interpolate_master,
    materialize_instance,
};
pub use render::{SpecimenConfig, render_glyph_rgba, render_specimen_rgba};
pub use ttf_writer::{TtfReport, TtfTableSummary, verify_ttf_integrity, write_ttf_bytes};
pub use ui::{TypeForgeAction, TypeForgeUiState, show_typeforge_panel};
