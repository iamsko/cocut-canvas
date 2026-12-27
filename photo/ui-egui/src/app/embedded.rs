//! Hosting the Photo workspace inside another app's window (CoCut's `Mode::Photo`).
//!
//! An embedded Photo workspace shares its host's single `craft` runtime, `egui::Context`, theme,
//! fonts and window. It therefore never installs the runtime (`framework::install`), never runs
//! the runtime's per-pass hooks (`embed::before_input`, `embed::before_ui`, `embed::logic`), never
//! restyles the context's global visuals, never titles or closes the host window, and docks its
//! panels under its own dock key (`"PhotoPanels"`).
//!
//! [`PhotoHost`] lazily creates [`PhotocraftApp`] on first UI draw or document/command access so
//! holding a `PhotoHost` costs zero canvas RAM/GPU until the user actually enters Photo mode.

use std::path::PathBuf;
use std::sync::PoisonError;

use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::{Document, Size};
use photocraft_engine::Session;
use serde_json::Value;

use super::{PhotocraftApp, gpu_canvas, theme};
use crate::Services;

/// Effect cache budget in low-spec mode (32 MiB).
const LOW_SPEC_FX_CACHE_BYTES: usize = 32 << 20;
/// Scratch buffer pool budget in low-spec mode (64 MiB).
const LOW_SPEC_SCRATCH_BYTES: usize = 64 << 20;
/// GPU display canvas texture budget in low-spec mode (128 MiB).
const LOW_SPEC_GPU_CANVAS_BYTES: u64 = 128 << 20;
/// GPU compositor cache budget in low-spec mode (64 MiB).
const LOW_SPEC_GPU_COMPOSITE_BYTES: u64 = 64 << 20;
/// Smaller background-defer threshold in low-spec mode so brush/zoom/pan drags stay responsive.
const LOW_SPEC_GPU_DEFER_PX: u64 = 250_000;
/// Default GPU compositor cache budget when restoring normal mode (256 MiB).
const NORMAL_GPU_COMPOSITE_BYTES: u64 = 256 << 20;
/// Max history states kept per document in low-spec mode.
const LOW_SPEC_HISTORY_STATES: u32 = 25;
/// Default history states restored when leaving low-spec mode.
const NORMAL_HISTORY_STATES: u32 = 50;

impl PhotocraftApp {
    /// Host the app inside another app's window (`true`) or run it in its own (`false`, default).
    pub fn with_embedded(mut self: Box<Self>, embedded: bool) -> Box<Self> {
        self.embedded = embedded;
        self
    }

    /// Send a window request. Embedded, the host owns the window: titles and window-sizing
    /// commands are dropped, and a close is recorded for [`Self::take_close_request`] instead of
    /// closing the host's window.
    pub(crate) fn send_window_cmd(&mut self, ctx: &egui::Context, cmd: egui::ViewportCommand) {
        if self.embedded {
            match cmd {
                egui::ViewportCommand::Close => {
                    self.embedded_close_requested = true;
                    ctx.request_repaint();
                    return;
                }
                egui::ViewportCommand::Title(_)
                | egui::ViewportCommand::InnerSize(_)
                | egui::ViewportCommand::Visible(_)
                | egui::ViewportCommand::Fullscreen(_)
                | egui::ViewportCommand::Maximized(_) => return,
                _ => {}
            }
        }
        ctx.send_viewport_cmd(cmd);
    }

    /// Embedded: whether Photo asked to close since the last call (File ▸ Exit, `app.quit`, or a
    /// lost graphics device). The host decides what that means; the window stays open.
    pub fn take_close_request(&mut self) -> bool {
        std::mem::take(&mut self.embedded_close_requested)
    }

    /// The dock's key in the context's memory: the host's own dock uses `"Panels"`.
    pub fn dock_key(&self) -> &'static str {
        crate::panel_docking::dock_key(self.embedded)
    }

    /// Embedded: follow the host's dark (`true`) or light (`false`) theme by updating only Photo's
    /// internal design tokens without modifying the host's global egui `Visuals` or `Style`.
    pub fn sync_host_theme(&mut self, dark: bool) {
        if self.host_theme_dark == Some(dark) {
            return;
        }
        self.host_theme_dark = Some(dark);
        let chosen = if dark { theme::AppTheme::studio() } else { theme::AppTheme::studio_light() };
        let ctx = self.ctx().clone();
        self.apply_theme(&ctx, chosen);
    }

    /// Embedded `raw_input_hook`: input preparation without the runtime's `before_input` (the host
    /// already ran it). Call only while Photo is shown.
    pub fn raw_input_embedded(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        debug_assert!(self.embedded);
        eframe::App::raw_input_hook(self, ctx, raw_input);
    }

    /// Embedded `logic`: per-frame logic tick without the root window's close path or update check.
    pub fn logic_embedded(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        debug_assert!(self.embedded);
        self.logic_frame(ctx, frame);
    }

    /// Embedded `ui`: draw the Photo workspace inside `ui`'s rect without `embed::before_ui`.
    pub fn draw_embedded(&mut self, ui: &mut egui::Ui, frame: &eframe::Frame) {
        debug_assert!(self.embedded);
        photocraft_compose::discard_unreadable_pixel_caches();
        let integrity = photocraft_raster::spill::check_integrity();
        let last_error = photocraft_raster::spill::last_error();
        super::show_scratch_status(&mut self.ui, &mut self.shown_scratch_error, &mut self.blocked_scratch_status, integrity, last_error);
        self.ui_frame(ui, frame);
        crate::menus::forget_clipboard_kinds_after_copy(ui.ctx());
    }

    /// Whether no interactive drag/stroke/preview gesture is currently running.
    pub fn is_settled(&self) -> bool {
        self.live_stroke.is_none()
            && self.live_adjust.is_none()
            && self.move_preview.is_none()
            && self.transform_preview.is_none()
            && self.patch_preview.is_none()
            && self.cam_drag.is_none()
            && !self.guide_dragging
            && !self.brush_resize.active()
            && self.camera_3d.as_ref().is_none_or(|c| !c.dragging)
    }

    /// Configure weak-laptop low-spec mode (smaller interactive proxy previews, tighter compositor
    /// / scratch / GPU budgets, and faster deferred redraw thresholds).
    pub fn set_low_spec_mode(&mut self, enabled: bool) {
        self.low_spec_mode = enabled;
        self.session.prefs.edit(|p| {
            p.performance.low_resolution_previews = enabled || p.performance.low_resolution_previews;
            if enabled {
                p.performance.history_states = p.performance.history_states.min(LOW_SPEC_HISTORY_STATES);
                p.performance.cache_levels = p.performance.cache_levels.min(4);
            } else if p.performance.history_states < NORMAL_HISTORY_STATES {
                p.performance.history_states = NORMAL_HISTORY_STATES;
            }
        });
        self.session.apply_prefs();
        if enabled {
            photocraft_compose::set_effect_cache_budget(LOW_SPEC_FX_CACHE_BYTES);
            photocraft_raster::scratch::set_budget(LOW_SPEC_SCRATCH_BYTES);
            if let Some(gpu) = &self.gpu {
                gpu.set_canvas_budget(LOW_SPEC_GPU_CANVAS_BYTES);
                gpu.set_composite_cache_budget(LOW_SPEC_GPU_COMPOSITE_BYTES);
                gpu.set_defer_px(LOW_SPEC_GPU_DEFER_PX);
            }
        } else {
            photocraft_compose::set_effect_cache_budget(photocraft_compose::DEFAULT_FX_CACHE_BUDGET);
            photocraft_raster::scratch::set_budget(photocraft_raster::scratch::DEFAULT_BUDGET);
            if let Some(gpu) = &self.gpu {
                gpu.set_canvas_budget(gpu_canvas::canvas_budget(gpu_canvas::physical_memory(), gpu.video_memory()));
                gpu.set_composite_cache_budget(NORMAL_GPU_COMPOSITE_BYTES);
                gpu.set_defer_px(gpu_canvas::DEFER_PX);
            }
        }
        self.proxy = None;
        self.proxy_uploaded = None;
    }

    /// Release transient CPU/GPU canvas textures, navigator/histogram/proxy/layout caches, and
    /// compositor/scratch pools without disturbing the open document or its undo history.
    pub fn trim_caches_with_studio_dir(&mut self, studio_dir: Option<&std::path::Path>) {
        self.canvases.clear();
        self.raster_logs.clear();
        self.navigator_textures.clear();
        self.display_memo.clear();
        self.navigator_gpu.clear();
        self.navigator_plain.clear();
        self.streams.clear();
        self.bounds_cache.clear();
        self.proxy = None;
        self.proxy_uploaded = None;
        self.redraws.clear();
        self.kept = Default::default();
        self.tone_hist = None;
        self.doc_hist = None;
        self.doc_hist_preview = None;
        self.type_layout = None;
        self.info_sample = None;
        self.info_cmyk_sample = None;
        self.info_samplers = None;
        self.style_preview = None;
        self.filter_preview = None;
        self.adjust_preview = None;
        self.live_adjust_preview = None;
        self.color_range = None;
        self.levels_clipping = None;
        if let Some(cam) = self.camera_3d.as_mut() {
            cam.clear_cache();
        }
        self.thumbnail_cache.lock().unwrap_or_else(PoisonError::into_inner).clear();
        if let Some(gpu) = &self.gpu {
            gpu.retain(&[]);
        }
        photocraft_engine::studio::trim_studio_caches(studio_dir);
    }
}

/// Lazily-initialized embedded Photo studio host for CoCut's shared `egui::Context`.
///
/// Allocates zero canvas RAM or GPU resources until first drawn or mutated. When closed or
/// switched away from, call [`PhotoHost::trim_caches`] to release transient GPU/CPU caches.
pub struct PhotoHost {
    ctx: egui::Context,
    wgpu: Option<eframe::egui_wgpu::RenderState>,
    studio_dir: Option<PathBuf>,
    host_dark: Option<bool>,
    low_spec: bool,
    pending_manifest: Option<Value>,
    app: Option<Box<PhotocraftApp>>,
}

impl PhotoHost {
    /// Create a lazy embedded Photo studio host bound to CoCut's shared `egui::Context`.
    pub fn new(ctx: egui::Context) -> Self {
        Self { ctx, wgpu: None, studio_dir: None, host_dark: Some(true), low_spec: false, pending_manifest: None, app: None }
    }

    /// Attach CoCut's shared wgpu `RenderState` (applied lazily on first initialization).
    pub fn with_wgpu(mut self, rs: eframe::egui_wgpu::RenderState) -> Self {
        self.set_wgpu(rs);
        self
    }

    /// Attach or update CoCut's shared wgpu `RenderState`.
    pub fn set_wgpu(&mut self, rs: eframe::egui_wgpu::RenderState) {
        if let Some(app) = self.app.as_mut() {
            app.set_wgpu(rs.clone());
            if self.low_spec {
                app.set_low_spec_mode(true);
            }
        }
        self.wgpu = Some(rs);
    }

    /// Set the project's content-addressed studio folder (`tiles/<hash>.zst`, `blobs/<hash>.zst`).
    pub fn set_studio_dir(&mut self, dir: Option<PathBuf>) {
        self.studio_dir = dir;
    }

    /// Follow CoCut's dark (`true`) or light (`false`) theme without restyling the host's context.
    pub fn sync_host_theme(&mut self, dark: bool) {
        self.host_dark = Some(dark);
        if let Some(app) = self.app.as_mut() {
            app.sync_host_theme(dark);
        }
    }

    /// Embedded command bridge: receives the host runtime's [`FrameOutput`] and returns Photo's
    /// [`CommandInput`] so Photo's `ToolRail` icons, flyouts, menus, and shortcuts resolve cleanly.
    pub fn command_input_embedded(
        &mut self,
        ctx: &egui::Context,
        output: craft::ui::runtime::frame::FrameOutput,
    ) -> craft::ui::runtime::commands::CommandInput {
        self.ensure_app().command_input_embedded(ctx, output)
    }

    /// Embedded `raw_input_hook`. Call only while Photo mode is shown.
    pub fn raw_input_embedded(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        if let Some(app) = self.app.as_mut() {
            app.raw_input_embedded(ctx, raw_input);
        }
    }

    /// Embedded `logic` tick.
    pub fn logic_embedded(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let app = self.ensure_app();
        app.logic_embedded(ctx, frame);
    }

    /// Embedded `ui` pass: lazily initializes Photo on first draw and renders inside `ui`'s rect.
    pub fn draw_embedded(&mut self, ui: &mut egui::Ui, frame: &eframe::Frame) {
        let app = self.ensure_app();
        app.draw_embedded(ui, frame);
    }

    /// Clean shutdown hook when CoCut exits.
    pub fn on_exit(&mut self) {
        if let Some(app) = self.app.as_mut() {
            eframe::App::on_exit(&mut **app);
        }
    }

    /// Returns `true` once if Photo requested to close (e.g. File ▸ Exit).
    pub fn take_close_request(&mut self) -> bool {
        self.app.as_mut().is_some_and(|app| app.take_close_request())
    }

    /// The isolated dock key in CoCut's shared `egui::Context` (`"PhotoPanels"`).
    pub fn dock_key(&self) -> &'static str {
        crate::panel_docking::dock_key(true)
    }

    /// Create and activate a new RGBA8 document with the given dimensions.
    pub fn new_document(&mut self, name: &str, width: u32, height: u32) -> Result<(), String> {
        let w = width.clamp(1, photocraft_format::MAX_CANVAS_SIDE);
        let h = height.clamp(1, photocraft_format::MAX_CANVAS_SIDE);
        let doc_name = if name.trim().is_empty() { "Untitled" } else { name };
        let doc = Document::with_background(doc_name, Size::new(w, h), ColorMode::Rgb, SampleType::U8, Color::WHITE);
        self.pending_manifest = None;
        let app = self.ensure_app();
        while !app.session.documents().is_empty() {
            let _ = app.session.close(0);
        }
        app.session.add_document(doc, None);
        app.sync_views();
        Ok(())
    }

    /// Load a document manifest JSON (matching `cocut_project::PhotoDocEnvelope::manifest`).
    ///
    /// If the embedded UI has not been opened yet, stores the manifest lazily after validating it
    /// so opening a CoCut project with Photo documents costs zero canvas RAM/GPU until entered.
    pub fn load_manifest(&mut self, manifest: &Value) -> Result<(), String> {
        let studio_dir = self.studio_dir.clone();
        let doc = photocraft_engine::studio::load_manifest_json(manifest, studio_dir.as_deref())?;
        if let Some(app) = self.app.as_mut() {
            photocraft_engine::studio::replace_or_open_document(&mut app.session, doc);
            app.sync_views();
            self.pending_manifest = None;
        } else {
            self.pending_manifest = Some(manifest.clone());
        }
        Ok(())
    }

    /// Save the active document to its `.pcraft` manifest JSON (matching
    /// `cocut_project::PhotoDocEnvelope::manifest`), persisting referenced tiles/blobs into the
    /// shared content-addressed store (and `studio_dir` when set).
    pub fn save_manifest(&self) -> Value {
        if let Some(app) = self.app.as_ref() {
            let Some(st) = app.session.active() else {
                return Value::Null;
            };
            return photocraft_engine::studio::save_manifest_json(&st.doc, self.studio_dir.as_deref()).unwrap_or(Value::Null);
        }
        self.pending_manifest.clone().unwrap_or(Value::Null)
    }

    /// Display name of the active document, if any.
    pub fn document_name(&self) -> Option<String> {
        if let Some(app) = self.app.as_ref() {
            return app.session.active().map(|st| st.doc.name.clone());
        }
        let m = self.pending_manifest.as_ref()?;
        m.pointer("/document/name").or_else(|| m.get("name")).and_then(Value::as_str).map(str::to_owned)
    }

    /// Canvas pixel dimensions `(width, height)` of the active document, if any.
    pub fn document_size(&self) -> Option<(u32, u32)> {
        if let Some(app) = self.app.as_ref() {
            return app.session.active().map(|st| (st.doc.size.width, st.doc.size.height));
        }
        let m = self.pending_manifest.as_ref()?;
        let size = m.pointer("/document/size");
        let w = size.and_then(|s| s.get("width")).or_else(|| m.get("width")).and_then(Value::as_u64)?;
        let h = size.and_then(|s| s.get("height")).or_else(|| m.get("height")).and_then(Value::as_u64)?;
        Some((u32::try_from(w).ok()?, u32::try_from(h).ok()?))
    }

    /// Monotonic edit revision of the active document (`0` when no document is loaded).
    pub fn document_revision(&self) -> u64 {
        self.app.as_ref().and_then(|app| app.session.active()).map_or(0, |st| st.revision)
    }

    /// Whether no interactive stroke, drag, or live preview gesture is in flight.
    pub fn is_settled(&self) -> bool {
        self.app.as_ref().is_none_or(|app| app.is_settled())
    }

    /// Render the active document to straight-alpha RGBA8 scaled to fit `(max_w, max_h)` for
    /// zero-render-step live timeline embedding.
    pub fn render_rgba(&self, max_w: u32, max_h: u32) -> Option<(u32, u32, Vec<u8>)> {
        if let Some(app) = self.app.as_ref() {
            let st = app.session.active()?;
            return photocraft_engine::studio::render_document_rgba(&st.doc, max_w, max_h);
        }
        let manifest = self.pending_manifest.as_ref()?;
        photocraft_engine::studio::render_manifest_rgba(manifest, self.studio_dir.as_deref(), max_w, max_h)
    }

    /// Import straight-alpha RGBA8 pixels (`width * height * 4`) as a new raster layer (e.g. from
    /// Develop RAW -> Photo round-trip). Returns the created layer id.
    pub fn import_rgba_layer(&mut self, name: &str, width: u32, height: u32, rgba: &[u8]) -> Result<u64, String> {
        let app = self.ensure_app();
        let id = photocraft_engine::studio::import_rgba_layer_into_session(&mut app.session, name, width, height, rgba)?;
        app.sync_views();
        Ok(id)
    }

    /// Export the active layer's straight-alpha RGBA8 pixels (e.g. for Photo -> Vector tracing).
    pub fn export_layer_rgba(&self) -> Option<(u32, u32, Vec<u8>)> {
        if let Some(app) = self.app.as_ref() {
            return photocraft_engine::studio::export_active_layer_rgba(&app.session);
        }
        let manifest = self.pending_manifest.as_ref()?;
        photocraft_engine::studio::export_active_layer_rgba_from_manifest(manifest, self.studio_dir.as_deref())
    }

    /// Execute a Photo engine command by id with JSON parameters (for MCP automation).
    pub fn execute_command(&mut self, id: &str, params: Value) -> Result<Value, String> {
        let app = self.ensure_app();
        app.run(id, params)
    }

    /// List all registered Photo engine commands as a JSON array (for MCP discovery).
    pub fn list_commands(&self) -> Value {
        photocraft_engine::studio::list_engine_commands()
    }

    /// Enable or disable weak-laptop low-spec mode (reduced interactive previews and tighter RAM/GPU
    /// cache budgets).
    pub fn set_low_spec_mode(&mut self, enabled: bool) {
        self.low_spec = enabled;
        if let Some(app) = self.app.as_mut() {
            app.set_low_spec_mode(enabled);
        }
    }

    /// Whether low-spec performance mode is currently enabled.
    pub fn low_spec_mode(&self) -> bool {
        self.low_spec
    }

    /// Release transient GPU/CPU canvas textures, proxy/histogram caches, effect cache, and scratch
    /// pool buffers (call when switching away from Photo mode or when idle).
    pub fn trim_caches(&mut self) {
        let studio_dir = self.studio_dir.clone();
        if let Some(app) = self.app.as_mut() {
            app.trim_caches_with_studio_dir(studio_dir.as_deref());
        } else {
            photocraft_engine::studio::trim_studio_caches(studio_dir.as_deref());
        }
    }

    /// Whether the underlying [`PhotocraftApp`] has been lazily instantiated yet.
    pub fn is_initialized(&self) -> bool {
        self.app.is_some()
    }

    /// Immutable access to the underlying [`PhotocraftApp`], if already initialized.
    pub fn app(&self) -> Option<&PhotocraftApp> {
        self.app.as_deref()
    }

    /// Mutable access to the underlying [`PhotocraftApp`], initializing it lazily if needed.
    pub fn app_mut(&mut self) -> &mut PhotocraftApp {
        self.ensure_app()
    }

    /// Initialize [`PhotocraftApp`] on first use, sharing CoCut's `egui::Context` without touching
    /// the host's craft runtime or global egui style.
    fn ensure_app(&mut self) -> &mut PhotocraftApp {
        let ctx = &self.ctx;
        let wgpu = &self.wgpu;
        let host_dark = self.host_dark;
        let low_spec = self.low_spec;
        let studio_dir = &self.studio_dir;
        let pending_manifest = &mut self.pending_manifest;
        let app = self.app.get_or_insert_with(|| {
            crate::icons::register();
            egui_extras::install_image_loaders(ctx);
            let mut app = PhotocraftApp::with_context(ctx.clone(), Session::new(), Services::default()).with_embedded(true);
            app.sync_host_theme(host_dark.unwrap_or(true));
            if let Some(rs) = wgpu.clone() {
                app.set_wgpu(rs);
            }
            if low_spec {
                app.set_low_spec_mode(true);
            }
            if let Some(manifest) = pending_manifest.take()
                && let Ok(doc) = photocraft_engine::studio::load_manifest_json(&manifest, studio_dir.as_deref())
            {
                app.session.add_document(doc, None);
                app.sync_views();
            }
            app
        });
        &mut **app
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn root_commands(ctx: &egui::Context, mut f: impl FnMut(&egui::Ui)) -> Vec<egui::ViewportCommand> {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| f(ui));
        out.textures_delta.clear();
        out.viewport_output.values().flat_map(|v| v.commands.iter().cloned()).collect()
    }

    #[test]
    fn photo_host_is_lazy_until_opened() {
        let ctx = egui::Context::default();
        let host = PhotoHost::new(ctx);
        assert!(!host.is_initialized());
        assert_eq!(host.dock_key(), "PhotoPanels");
        assert!(host.is_settled());
        assert_eq!(host.document_revision(), 0);
    }

    #[test]
    fn embedded_app_never_titles_or_closes_the_host_window() {
        let ctx = egui::Context::default();
        let mut host = PhotoHost::new(ctx.clone());
        let app = host.app_mut();
        assert!(app.embedded);
        let cmds = root_commands(&ctx, |ui| {
            app.send_window_cmd(ui.ctx(), egui::ViewportCommand::Title("Photo".into()));
            app.send_window_cmd(ui.ctx(), egui::ViewportCommand::Close);
        });
        assert!(!cmds.iter().any(|c| matches!(c, egui::ViewportCommand::Title(_) | egui::ViewportCommand::Close)));
        assert!(app.take_close_request());
        assert!(!app.take_close_request());
    }

    #[test]
    fn embedded_theme_sync_does_not_mutate_host_context_style() {
        let ctx = egui::Context::default();
        let panel_before = ctx.global_style().visuals.panel_fill;
        let pref_before = ctx.options(|o| o.theme_preference);
        let mut host = PhotoHost::new(ctx.clone());
        host.sync_host_theme(false);
        let _ = host.app_mut();
        assert_eq!(ctx.global_style().visuals.panel_fill, panel_before);
        assert_eq!(ctx.options(|o| o.theme_preference), pref_before);
        assert!(!theme::Tokens::get(&ctx).dark());
        host.sync_host_theme(true);
        assert_eq!(ctx.global_style().visuals.panel_fill, panel_before);
        assert_eq!(ctx.options(|o| o.theme_preference), pref_before);
        assert!(theme::Tokens::get(&ctx).dark());
    }

    #[test]
    fn manifest_round_trip_render_rgba_and_layer_import_export() {
        let ctx = egui::Context::default();
        let mut host = PhotoHost::new(ctx.clone());
        assert!(host.new_document("Thumbnail", 64, 32).is_ok());
        assert_eq!(host.document_name().as_deref(), Some("Thumbnail"));
        assert_eq!(host.document_size(), Some((64, 32)));

        // Import a solid red 64x32 RGBA layer
        let mut red = Vec::with_capacity(64 * 32 * 4);
        for _ in 0..(64 * 32) {
            red.extend_from_slice(&[255, 0, 0, 255]);
        }
        assert!(host.import_rgba_layer("Developed RAW", 64, 32, &red).is_ok());

        // Export active layer RGBA and verify pixels
        let exported = host.export_layer_rgba();
        assert!(exported.is_some());
        if let Some((w, h, px)) = exported {
            assert_eq!((w, h), (64, 32));
            assert_eq!(&px[0..4], &[255, 0, 0, 255]);
        }

        // Save manifest and reload into a brand-new PhotoHost
        let manifest = host.save_manifest();
        assert!(!manifest.is_null());
        let mut host2 = PhotoHost::new(ctx);
        assert!(host2.load_manifest(&manifest).is_ok());
        assert!(!host2.is_initialized(), "load_manifest stays lazy until UI opens");

        // Render downscaled live RGBA straight from lazy host
        let rendered = host2.render_rgba(32, 32);
        assert!(rendered.is_some());
        if let Some((rw, rh, px)) = rendered {
            assert_eq!((rw, rh), (32, 16));
            assert_eq!(&px[0..4], &[255, 0, 0, 255]);
        }

        // MCP command list & execution + low-spec / trim_caches
        let cmds = host.list_commands();
        assert!(cmds.as_array().is_some_and(|arr| !arr.is_empty()));
        assert!(host.execute_command("layer.new.layer", json!({"name": "Overlay"})).is_ok());
        host.set_low_spec_mode(true);
        assert!(host.low_spec_mode());
        host.trim_caches();
    }
}
