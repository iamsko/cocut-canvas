//! The PhotoCraft engine for apps: [`photocraft_engine_core`] and the engine crates built on it,
//! re-exported at the paths the engine has always had, with every engine command installed.
//!
//! Commands run through one registry per process, which a process installs before its first
//! command. [`Session::new`], [`install`], [`command_specs`] and [`commands::find`] install every
//! engine command first, so a frontend uses the engine as one crate.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::ops::{Deref, DerefMut};

/// The session type the engine hands to callbacks (a job's `apply`, for example). [`Session`]
/// dereferences to it, so `&mut Session` passes wherever `&mut CoreSession` is asked for.
/// `CoreSession::new()` and `default()` install no commands: an app constructs [`Session`].
pub use photocraft_engine_core::Session as CoreSession;
pub use photocraft_engine_core::*;
// The painting commands' modules, at the paths they had inside the engine.
pub use photocraft_engine_paint::{
    adjustment_brush_cmds, brush_cmds, brush_key_cmds, eraser_cmds, face_cmds, fill_cmds, fill_key_cmds, history_source, paint_cmds, pick_cmds, redeye_cmds,
    retouch_cmds, sampler_cmds, selection_brush_cmds, stamp_cmds,
};
// The vector-area commands' modules, likewise.
pub use photocraft_engine_vector::{
    align_cmds, comps_cmds, layer_css_cmds, layer_svg_cmds, layer_xmp_cmds, notes_cmds, path_edit_cmds, rasterize_style_cmds, shape_attributes_cmds,
    smart_svg_cmds, trap_cmds, type_area_cmds, type_caret_cmds, type_mask_cmds, type_styles_cmds,
};

mod install;

pub use install::install;

/// The engine's commands (`photocraft_engine_core::cmd`), with [`command_specs`](commands::command_specs)
/// and [`find`](commands::find) installing every engine command first.
pub mod commands {
    pub use crate::{command_specs, find};
    pub use photocraft_engine_core::cmd::*;
    pub use photocraft_engine_paint::cmd::{
        adjustment_brush_cmds, brush_cmds, brush_key_cmds, eraser_cmds, face_cmds, fill_cmds, fill_key_cmds, paint_cmds, pick_cmds, redeye_cmds, retouch_cmds,
        sampler_cmds, selection_brush_cmds, stamp_cmds,
    };
    pub use photocraft_engine_vector::cmd::{
        align_cmds, comps_cmds, layer_css_cmds, layer_svg_cmds, layer_xmp_cmds, notes_cmds, path_edit_cmds, rasterize_style_cmds, shape_attributes_cmds,
        smart_svg_cmds, trap_cmds, type_area_cmds, type_caret_cmds, type_mask_cmds, type_styles_cmds,
    };
}
pub use commands as cmd;

/// Every engine command in registry order, installed first: for callers that read the registry
/// before any session exists (menus, docs, tests).
pub fn command_specs() -> &'static [CommandSpec] {
    // A conflicting install makes every read report the conflict.
    let _ = install();
    registry::command_specs()
}

/// The engine command `id`, installed first (see [`command_specs`]).
pub fn find(id: &str) -> Option<&'static CommandSpec> {
    let _ = install();
    registry::find(id)
}

/// A session with every engine command installed.
pub struct Session(CoreSession);

impl Session {
    /// A new session, after installing every engine command for the process.
    pub fn new() -> Self {
        // A conflicting install reports itself at the session's first command.
        let _ = install();
        Self(CoreSession::new())
    }
}

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}

impl Deref for Session {
    type Target = CoreSession;

    fn deref(&self) -> &CoreSession {
        &self.0
    }
}

impl DerefMut for Session {
    fn deref_mut(&mut self) -> &mut CoreSession {
        &mut self.0
    }
}

/// A session with every engine command installed; the same as [`Session::new`].
pub fn session() -> Session {
    Session::new()
}

/// Headless Photo studio helpers (manifest load/save, live RGBA rendering, cross-studio RGBA
/// import/export, and MCP command execution) with all engine commands installed.
pub mod studio {
    use std::path::Path;

    pub use photocraft_engine_core::studio_impl::{
        JsonValue, collect_manifest_object_paths, export_active_layer_rgba, export_active_layer_rgba_from_manifest, export_layer_rgba_from_doc,
        flush_studio_objects_to_dir, import_rgba_layer_into_session, import_rgba_layer_to_manifest, load_manifest_json, new_blank_manifest,
        render_document_rgba, render_manifest_rgba, replace_or_open_document, save_manifest_json, surface_from_rgba8, trim_studio_caches,
    };

    /// Execute command `id` with `params` against `manifest` (installing every Photo engine
    /// command first) and return `(updated_manifest, command_reply)`.
    pub fn execute_manifest_command(
        manifest: &JsonValue,
        id: &str,
        params: JsonValue,
        studio_dir: Option<&Path>,
    ) -> std::result::Result<(JsonValue, JsonValue), String> {
        let _ = crate::install();
        photocraft_engine_core::studio_impl::execute_manifest_command(manifest, id, params, studio_dir)
    }

    /// List every registered Photo engine command (installing all engine tables first).
    pub fn list_engine_commands() -> JsonValue {
        let _ = crate::install();
        photocraft_engine_core::studio_impl::list_engine_commands()
    }
}
