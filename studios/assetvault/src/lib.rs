//! CoCut AssetVault — zero-network procedural, vector, and Foley library
//! generating RGBA overlays, SVG paths, and 48 kHz WAV/PCM stems on demand.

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

pub mod catalog;
pub mod commands;
pub mod foley_audio;
pub mod procedural_rgba;
pub mod ui;
pub mod vector_svg;

pub use catalog::{AssetCategory, AssetEntry, AssetOutputKind, VaultCatalog, VaultError};
pub use commands::{
    AssetVaultSession, execute_studio_command, list_studio_commands, render_preview_rgba,
};
pub use foley_audio::{FoleyPreset, encode_wav_16bit_mono, generate_foley_stem};
pub use procedural_rgba::{
    OverlayParams, Primitive3DKind, render_asset_rgba, render_film_burn_rgba,
    render_halation_grain_rgba, render_lower_third_rgba, render_primitive_3d_rgba,
    render_torn_paper_rgba,
};
pub use ui::{AssetVaultUiState, show_assetvault_panel};
pub use vector_svg::{SvgAsset, generate_svg_asset};
