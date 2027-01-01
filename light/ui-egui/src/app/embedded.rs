//! Hosting the Develop workspace inside another app's window (CoCut's `Mode::Develop`).
//!
//! An embedded app shares its host's single `craft` runtime, egui context, theme, fonts and
//! window. It therefore never installs the runtime (`install_framework`), never restyles the
//! context or installs fonts, never opens startup tours or checks for external updates, never
//! titles or closes the host window, and docks its panels under its own dock key
//! (`"DevelopPanels"`).
//!
//! CoCut instantiates [`LightHost`] lazily on first entry into the Develop workspace (zero RAM /
//! GPU cost until opened), drives it with [`LightHost::raw_input_embedded`],
//! [`LightHost::logic_embedded`] and [`LightHost::draw_embedded`], syncs catalogs via
//! [`LightHost::load_catalog`] / [`LightHost::save_catalog`], renders live developed output via
//! [`LightHost::render_developed_rgba`], executes MCP commands via [`LightHost::execute_command`] /
//! [`LightHost::list_commands`], and manages weak-laptop memory via
//! [`LightHost::set_low_spec_mode`] and [`LightHost::trim_caches`].

use serde_json::{Value, json};

use crate::{LightcraftApp, Services, theme};

/// Low-spec preview long-edge cap (px): fast proxy browse & edit on weak laptops.
const LOW_SPEC_PREVIEW_LIMIT: u32 = 1280;
/// Low-spec decoded preview LRU capacity.
const LOW_SPEC_PREVIEW_CAPACITY: usize = 2;

impl LightcraftApp {
    /// Host the app inside another app's window (`true`) or run it in its own (`false`, the
    /// default).
    pub fn with_embedded(mut self, embedded: bool) -> Self {
        self.embedded = embedded;
        if embedded {
            self.fonts_ready = true;
            self.host_theme = Some(theme::ThemeKind::Charcoal);
            self.ui.settings.check_for_updates_at_start = false;
            self.ui.seen_version = Some(env!("CARGO_PKG_VERSION").to_string());
        }
        self
    }

    /// Send a window request. Embedded, the host owns the window: a title, resize, fullscreen,
    /// maximize/minimize, drag, or theme request is dropped, and a close is recorded for
    /// [`Self::take_close_request`] instead of closing the host's window.
    pub(crate) fn send_window_cmd(&mut self, ctx: &egui::Context, cmd: egui::ViewportCommand) {
        if self.embedded {
            match cmd {
                egui::ViewportCommand::Close => {
                    self.embedded_close_requested = true;
                    ctx.request_repaint();
                    return;
                }
                egui::ViewportCommand::Title(_)
                | egui::ViewportCommand::CancelClose
                | egui::ViewportCommand::SetTheme(_)
                | egui::ViewportCommand::Fullscreen(_)
                | egui::ViewportCommand::Maximized(_)
                | egui::ViewportCommand::Minimized(_)
                | egui::ViewportCommand::StartDrag
                | egui::ViewportCommand::InnerSize(_) => return,
                _ => {}
            }
        }
        ctx.send_viewport_cmd(cmd);
    }

    /// Embedded: whether the app asked to close since the last call. The host decides what that
    /// means; the host window stays open.
    pub fn take_close_request(&mut self) -> bool {
        std::mem::take(&mut self.embedded_close_requested)
    }

    /// The dock's key in the context's memory: the host's own dock uses `"Panels"`.
    pub fn dock_key(&self) -> &'static str {
        crate::docking::dock_key(self.embedded)
    }

    /// Embedded: follow the host's light (`dark == false`) or dark (`dark == true`) theme. Only
    /// Develop's own colour tokens change; the host's context style, visuals and theme preference
    /// stay untouched.
    pub fn sync_host_theme(&mut self, dark: bool) {
        let kind = if dark { theme::ThemeKind::Charcoal } else { theme::ThemeKind::Silver };
        self.host_theme = Some(kind);
        self.host_colors = None;
    }

    /// Embedded: draw the chrome in the host's own colours, so the studios of one window share their surfaces. The
    /// photo, scope, map, star and flag colours stay Develop's, those of its dark or light theme.
    pub fn sync_host_colors(&mut self, colors: theme::HostColors) {
        self.sync_host_theme(colors.dark);
        self.host_colors = Some(colors);
    }

    /// Embedded command bridge: Develop's own keys in the framework's keymap, for the host's frame input.
    pub fn command_input_embedded(&self) -> craft::ui::runtime::commands::CommandInput {
        crate::shortcuts::framework_commands(&self.ui.settings.keymap)
    }

    /// Embedded `raw_input_hook`: prepares input without touching the host's `craft` runtime.
    /// Call only while the Develop workspace is shown.
    pub fn raw_input_embedded(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        debug_assert!(self.embedded);
        self.raw_input_hook(ctx, raw_input);
    }

    /// Embedded `logic`: advances renders, background tasks and state without mutating the host's
    /// fonts, theme, language, or window lifecycle.
    pub fn logic_embedded(&mut self, ctx: &egui::Context) {
        debug_assert!(self.embedded);
        self.logic(ctx);
    }

    /// Embedded `ui`: draws the Develop workspace inside `ui`'s rect, using its own dock key
    /// (`"DevelopPanels"`) and panel IDs.
    pub fn draw_embedded(&mut self, ui: &mut egui::Ui) {
        debug_assert!(self.embedded);
        self.ui(ui);
    }

    /// Toggle weak-laptop / low-spec performance mode:
    /// - fast embedded-JPEG / proxy browse (1280 px preview cap, no background preview prep or
    ///   neighbour prefetch);
    /// - half-resolution (`0.5x`) interactive slider drags;
    /// - bounded RAM cache sized via `lightcraft-sysmem`.
    pub fn set_low_spec_mode(&mut self, enabled: bool) {
        if self.low_spec_mode == enabled {
            return;
        }
        self.low_spec_mode = enabled;
        if enabled {
            if self.saved_pre_low_spec.is_none() {
                self.saved_pre_low_spec =
                    Some((self.ui.settings.preview_limit, self.ui.settings.memory_mb, self.ui.settings.background_prep));
            }
            let low_spec_prep = lightcraft_engine::prep::PrepSettings {
                culling: lightcraft_engine::prep::ModePrep {
                    previews: false,
                    ahead: 0,
                    eye_ahead: 0,
                    scope: lightcraft_engine::prep::Scope::OnScreen,
                },
                library: lightcraft_engine::prep::ModePrep {
                    previews: false,
                    ahead: 0,
                    eye_ahead: 0,
                    scope: lightcraft_engine::prep::Scope::OnScreen,
                },
                develop: lightcraft_engine::prep::DevelopPrep {
                    ahead: 0,
                    scope: lightcraft_engine::prep::Scope::OnScreen,
                },
            };
            self.ui.settings.preview_limit = LOW_SPEC_PREVIEW_LIMIT;
            self.ui.settings.background_prep = low_spec_prep;
            self.session.prep.app = low_spec_prep;
            self.session.media.preview_capacity = LOW_SPEC_PREVIEW_CAPACITY;
            let budget = lightcraft_engine::memory::low_spec_budget_bytes();
            let applied = self.session.set_memory_budget(budget);
            let mb = u32::try_from((applied >> 20).max(64)).unwrap_or(256);
            self.ui.settings.memory_mb = mb;
            self.memory_applied = Some(mb);
            self.session.media.enforce_budget();
            lightcraft_engine::gpu::trim_pool(0);
            let _ = lightcraft_engine::memory::release_sysmem();
        } else {
            self.session.media.preview_capacity = 0;
            if let Some((preview_limit, memory_mb, bg_prep)) = self.saved_pre_low_spec.take() {
                self.ui.settings.preview_limit = preview_limit;
                self.ui.settings.memory_mb = memory_mb;
                self.ui.settings.background_prep = bg_prep;
                self.session.prep.app = bg_prep;
                if memory_mb == 0 {
                    self.session.reset_memory_budget();
                } else {
                    self.session.set_memory_budget((memory_mb as usize).saturating_mul(1024 * 1024));
                }
                self.memory_applied = Some(memory_mb);
            } else {
                self.ui.settings.preview_limit = 0;
                self.ui.settings.memory_mb = 0;
                self.session.reset_memory_budget();
                self.memory_applied = Some(0);
            }
        }
    }

    /// Whether low-spec performance mode is enabled.
    pub fn low_spec_mode(&self) -> bool {
        self.low_spec_mode
    }

    /// Release renderer textures, stage caches, decoded sources, rendered preview memory, GPU
    /// buffer pool, and free OS allocator pages (`lightcraft-sysmem`).
    pub fn trim_caches(&mut self) {
        self.renderer.forget_all();
        self.region_view = None;
        self.region_before_view = None;
        self.region_tiles.clear();
        self.compare_windows = [None; 2];
        self.compare_tiles.clear();
        self.hover_preview = None;
        self.loupe_shown = None;
        self.session.trim_caches();
    }
}

/// Embedded Develop studio host for CoCut (`Mode::Develop`).
///
/// Lazy-constructed on first entry to the Develop tab (zero RAM/GPU cost while unopened).
pub struct LightHost {
    app: LightcraftApp,
}

impl Default for LightHost {
    fn default() -> Self {
        Self::new()
    }
}

impl LightHost {
    /// Create a new embedded Develop host with native filesystem hooks and `lightcraft-sysmem`
    /// allocator relief, without touching `egui::Context` or opening any standalone disk library.
    pub fn new() -> Self {
        let session = lightcraft_engine::Session::with_native_fs();
        let app = LightcraftApp::new(session, Services::default()).with_embedded(true);
        Self { app }
    }

    /// Create a new embedded Develop host and load `catalog` (from
    /// `cocut_project::LightCatalogEnvelope::catalog`).
    pub fn with_catalog(catalog: &Value) -> Result<Self, String> {
        let mut host = Self::new();
        host.load_catalog(catalog)?;
        Ok(host)
    }

    /// Sync with CoCut's light/dark theme without modifying `ctx`'s global style or fonts.
    pub fn sync_host_theme(&mut self, dark: bool) {
        self.app.sync_host_theme(dark);
    }

    /// Draw Develop's chrome in the host's colours ([`LightcraftApp::sync_host_colors`]).
    pub fn sync_host_colors(&mut self, colors: theme::HostColors) {
        self.app.sync_host_colors(colors);
    }

    /// Whether the host's window may close: running imports and exports, and changes that couldn't be written, are
    /// asked about first, and the answer that lets it close comes through `take_close_request`.
    pub fn may_close(&mut self) -> bool {
        crate::panels::notices::may_close(&mut self.app)
    }

    /// Draw Develop's menus inside the host's menu row, in `ui`'s remaining width.
    pub fn menu_bar(&mut self, ui: &mut egui::Ui) {
        crate::menubar::show_in_window(&mut self.app, ui, ui.available_width());
    }

    /// Develop's commands for the host's frame input while it has the keyboard.
    pub fn command_input_embedded(&self) -> craft::ui::runtime::commands::CommandInput {
        self.app.command_input_embedded()
    }

    /// Embedded `raw_input` hook: call only while the Develop workspace is active/shown.
    pub fn raw_input_embedded(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        self.app.raw_input_embedded(ctx, raw_input);
    }

    /// Embedded logic pass: advances renders, tasks, and state without touching host window/theme/runtime.
    pub fn logic_embedded(&mut self, ctx: &egui::Context) {
        self.app.logic_embedded(ctx);
    }

    /// Embedded UI pass: draws the Develop workspace inside `ui` under dock key `"DevelopPanels"`.
    pub fn draw_embedded(&mut self, ui: &mut egui::Ui) {
        self.app.draw_embedded(ui);
    }

    /// Whether the embedded workspace asked to close since the last call (host stays open).
    pub fn take_close_request(&mut self) -> bool {
        self.app.take_close_request()
    }

    /// Wait for render workers / GPU idle before exiting the host process.
    pub fn shutdown(&mut self, timeout: std::time::Duration) -> bool {
        self.app.shutdown(timeout)
    }

    /// Dock area key (`"DevelopPanels"`).
    pub fn dock_key(&self) -> &'static str {
        self.app.dock_key()
    }

    /// Load a catalog snapshot JSON (matching `cocut_project::LightCatalogEnvelope::catalog`).
    /// `Value::Null` or `{}` loads a fresh empty catalog.
    pub fn load_catalog(&mut self, catalog: &Value) -> Result<(), String> {
        self.app.session.load_catalog_json(catalog)?;
        self.app.renderer.forget_all();
        self.app.region_view = None;
        self.app.region_before_view = None;
        self.app.region_tiles.clear();
        self.app.compare_windows = [None; 2];
        self.app.compare_tiles.clear();
        self.app.hover_preview = None;
        self.app.gesture = None;
        self.app.brush_live = None;
        self.app.loupe_shown = None;
        Ok(())
    }

    /// Serialize the current catalog to JSON (matching `cocut_project::LightCatalogEnvelope::catalog`).
    pub fn save_catalog(&self) -> Value {
        self.app.session.save_catalog_json()
    }

    /// Monotonic catalog revision counter (bumps on every local catalog op or `load_catalog`).
    pub fn catalog_revision(&self) -> u64 {
        self.app.session.catalog.revision
    }

    /// Whether no interactive slider drag or canvas gesture is currently in progress.
    pub fn is_settled(&self) -> bool {
        self.app.session.interaction.is_none() && self.app.gesture.is_none() && self.app.brush_live.is_none()
    }

    /// Synchronously render developed photo `photo_id` fitted to `max_side` px (long edge) as RGBA8.
    /// Returns `Some((width, height, rgba_bytes))` for live zero-render-step timeline & Photo
    /// smart-layer embedding, or `None` if the photo is missing or could not decode.
    pub fn render_developed_rgba(&mut self, photo_id: u64, max_side: u32) -> Option<(u32, u32, Vec<u8>)> {
        self.app.session.render_developed_rgba(photo_id, max_side)
    }

    /// Return `(file_name, width, height)` for `photo_id`, if present in the catalog.
    pub fn photo_info(&self, photo_id: u64) -> Option<(String, u32, u32)> {
        self.app.session.photo_info(photo_id)
    }

    /// Currently active photo ID, if any.
    pub fn active_photo_id(&self) -> Option<u64> {
        self.app.session.active().map(|id| id.0)
    }

    /// Select a photo by ID.
    pub fn select_photo(&mut self, photo_id: u64) -> Result<(), String> {
        self.app.run("library.select", json!({"ids": [photo_id]})).map(|_| ())
    }

    /// Execute any engine or UI command (MCP / cross-studio automation).
    pub fn execute_command(&mut self, id: &str, params: Value) -> Result<Value, String> {
        self.app.run(id, params)
    }

    /// List all available engine and UI commands as a JSON array (MCP discovery).
    pub fn list_commands(&self) -> Value {
        crate::control::all_commands(&self.app)
    }

    /// Enable or disable low-spec mode for weak laptops.
    pub fn set_low_spec_mode(&mut self, enabled: bool) {
        self.app.set_low_spec_mode(enabled);
    }

    /// Whether low-spec mode is currently enabled.
    pub fn low_spec_mode(&self) -> bool {
        self.app.low_spec_mode()
    }

    /// Aggressively trim renderer textures, stage caches, decoded sources, GPU buffer pool,
    /// and release free allocator pages via `lightcraft-sysmem`.
    pub fn trim_caches(&mut self) {
        self.app.trim_caches();
    }

    pub fn app(&self) -> &LightcraftApp {
        &self.app
    }

    pub fn app_mut(&mut self) -> &mut LightcraftApp {
        &mut self.app
    }

    pub fn session(&self) -> &lightcraft_engine::Session {
        &self.app.session
    }

    pub fn session_mut(&mut self) -> &mut lightcraft_engine::Session {
        &mut self.app.session
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeKind;

    fn root_commands(ctx: &egui::Context, mut f: impl FnMut(&egui::Ui)) -> Vec<egui::ViewportCommand> {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| f(ui));
        out.textures_delta.clear();
        out.viewport_output.values().flat_map(|v| v.commands.iter().cloned()).collect()
    }

    #[test]
    fn embedded_host_never_titles_or_closes_the_window() {
        let ctx = egui::Context::default();
        let mut host = LightHost::new();
        assert!(host.app().embedded);
        let cmds = root_commands(&ctx, |ui| {
            host.app_mut().send_window_cmd(ui.ctx(), egui::ViewportCommand::Title("Develop".into()));
            host.app_mut().send_window_cmd(ui.ctx(), egui::ViewportCommand::Close);
        });
        assert!(!cmds.iter().any(|c| matches!(c, egui::ViewportCommand::Title(_) | egui::ViewportCommand::Close)));
        assert!(host.take_close_request());
        assert!(!host.take_close_request());
    }

    #[test]
    fn embedded_dock_has_its_own_key() {
        assert_eq!(crate::docking::dock_key(false), "Panels");
        assert_eq!(crate::docking::dock_key(true), "DevelopPanels");
        assert_eq!(LightHost::new().dock_key(), "DevelopPanels");
    }

    #[test]
    fn embedded_theme_follows_host_without_touching_context_visuals() {
        let ctx = egui::Context::default();
        let fill_before = ctx.global_style().visuals.panel_fill;
        let pref_before = ctx.options(|o| o.theme_preference);
        let mut host = LightHost::new();
        host.sync_host_theme(false);
        host.app_mut().sync_theme(&ctx);
        assert_eq!(crate::theme::current(&ctx), Some(ThemeKind::Silver));
        host.sync_host_theme(true);
        host.app_mut().sync_theme(&ctx);
        assert_eq!(crate::theme::current(&ctx), Some(ThemeKind::Charcoal));
        assert_eq!(ctx.global_style().visuals.panel_fill, fill_before);
        assert_eq!(ctx.options(|o| o.theme_preference), pref_before);
    }

    #[test]
    fn catalog_round_trip_and_render_developed_rgba() {
        let mut demo = lightcraft_engine::Session::with_demo();
        let first_id = demo.visible().first().copied().map(|p| p.0).unwrap_or(1);
        let snap = demo.save_catalog_json();

        let mut host = LightHost::with_catalog(&snap).unwrap_or_else(|_| LightHost::new());
        assert_eq!(host.photo_info(first_id).is_some(), true);
        let saved = host.save_catalog();
        assert!(!saved.is_null());

        let rendered = host.render_developed_rgba(first_id, 128);
        assert!(rendered.is_some());
        if let Some((w, h, rgba)) = rendered {
            assert!(w > 0 && w <= 128 && h > 0 && h <= 128);
            assert_eq!(rgba.len(), (w as usize) * (h as usize) * 4);
        }

        let cmds = host.list_commands();
        assert!(cmds.as_array().is_some_and(|a| !a.is_empty()));

        host.set_low_spec_mode(true);
        assert!(host.low_spec_mode());
        host.trim_caches();
        host.set_low_spec_mode(false);
        assert!(!host.low_spec_mode());
    }
}
