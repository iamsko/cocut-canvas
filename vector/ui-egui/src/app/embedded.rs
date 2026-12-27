//! Hosting the Vector illustration workspace inside CoCut's window (`Mode::Vector`).
//!
//! [`VectorHost`] wraps an embedded [`VectorcraftApp`] that shares CoCut's single `craft` runtime,
//! `egui::Context`, fonts, theme and window. It never installs the runtime, never owns the OS
//! window title/caption bar, never closes the host window on `app.quit`, never runs standalone
//! external update checks or standalone autosave/recovery, and docks its panels under `"VectorDock"`.

use std::sync::Arc;

use craft::behavior::IconId;
use craft::color_ui::ui::InkDecimals;
use craft::layers::ui::filter::ObjectsSearch;
use craft::menu::{Node as MenuNode, context as menu_context};
use craft::platform::clock::monotonic_ms;
use craft::theme::ControlSize;
use craft::ui::buttons::{ActiveLook, Button, IconButton, PushButtonLook, ToggleButton};
use craft::ui::canvas::RulerStrip;
use craft::ui::choice::{ChoiceLook, SwatchCorners};
use craft::ui::contract::{
    Bind, CaptionInk, Gap, GlyphColon, LinkLabelInk, LinkLabelUnderline, MoveBandCursor, Props as _, QuietHeader, SectionRhythm, Show as _,
    ShowContainer as _, Trigger,
};
use craft::ui::docking::{FloatingGroupLook, IconGroupSeparator};
use craft::ui::layout_components::Row;
use craft::ui::list::{CommandHighlight, ThumbRows};
use craft::ui::menu::{Menu as UiMenu, MenuTitleLook, MenuTitlePad};
use craft::ui::patterns::form_dialogs::PresetCardLook;
use craft::ui::primitives::DrawingCursorLook;
use craft::ui::runtime::commands::CommandInput;
use craft::ui::runtime::cursor::ToolCursorSize;
use craft::ui::runtime::env::{Env, ScrubDrags, WordsOverride, with_env};
use craft::ui::runtime::frame::FrameOutput;
use craft::ui::sections::{DialogButtonLook, QuietTitleRow};
use craft::ui::style::{ModalBackdrop, StyleCx, TrackFill, Variant};
use craft::ui::tabs::{DocumentTabLook, TabCloseLook, TabTitleWidth};
use craft::ui::text::{NumberLook, NumberPrecision};
use egui::{Rect, Ui, UiBuilder};
use serde_json::{Value, json};
use vectorcraft_engine::{Session, studio};

use super::{VectorcraftApp, chrome, dialogs, edits, font_menu, menus, panel_docking, shortcuts, view};
use crate::Services;

/// Image cache budget (bytes) in low-spec mode (64 MiB).
const LOW_SPEC_IMAGE_CACHE_BYTES: usize = 64 << 20;
/// Undo history budget (bytes) in low-spec mode (64 MiB).
const LOW_SPEC_HISTORY_BUDGET: usize = 64 << 20;
/// Height of the compact embedded Vector utility strip in points.
const EMBEDDED_MENU_HEIGHT: f32 = 30.0;
/// Height of the embedded Control bar strip in points.
const EMBEDDED_CONTROL_HEIGHT: f32 = 34.0;
/// Height of the embedded status bar strip in points: fits `BarKind::Status` controls + vertical padding without clipping.
const EMBEDDED_STATUS_HEIGHT: f32 = 34.0;

impl VectorcraftApp {
    /// Host the app inside CoCut's window (`true`) or run it standalone (`false`, default).
    pub fn with_embedded(mut self, embedded: bool) -> Self {
        self.embedded = embedded;
        if embedded {
            self.ui.home = None;
            self.ui.open_panel = None;
            self.session.prefs.show_home_screen = false;
            self.session.prefs.auto_collapse_icon_panels = true;
            self.session.prefs.show_tool_tips = true;
            self.session.prefs.show_tool_cards = true;
            self.session.prefs.ui_brightness = "dark".into();
            if !self.ui.dock_workspace.layout().floating.is_empty() {
                Arc::make_mut(&mut self.ui.dock_workspace).replace(panel_docking::default_workspace(&[]));
            }
            #[cfg(not(target_arch = "wasm32"))]
            self.set_startup_update_check(false);
        }
        self
    }

    /// Embedded: follow the host's dark (`true`) or light (`false`) theme without touching the
    /// shared `egui::Context` visuals.
    pub fn sync_host_theme(&mut self, dark: bool) {
        if self.host_dark_theme != Some(dark) {
            self.host_dark_theme = Some(dark);
            self.session.prefs.ui_brightness = if dark { "dark".into() } else { "light".into() };
        }
    }

    /// Embedded command bridge: consumes the craft runtime's [`FrameOutput`] from the host
    /// (`fired`/`dimmed` commands, ended previews), refreshes Vector's menu/tool catalog on `ctx`,
    /// and returns Vector's [`CommandInput`] so `ToolRail` buttons, flyouts, menus, tooltips, and
    /// keyboard shortcuts resolve cleanly inside CoCut.
    pub fn command_input_embedded(&mut self, ctx: &egui::Context, out: FrameOutput) -> CommandInput {
        self.adopt_context(ctx);
        for fired in &out.fired {
            shortcuts::run_fired(self, ctx, fired);
        }
        for fired in &out.dimmed {
            shortcuts::run_dimmed(self, ctx, fired);
        }
        font_menu::end_previews(self, &out.ended_previews);
        edits::end_removed(self, &out.removed_gestures);
        crate::panels::three_d::end_removed(self, &out.removed_gestures);
        dialogs::three_d::sync_graphics_source(self);
        menus::model::refresh(self, ctx);
        menus::model::command_input(self)
    }

    /// Embedded: whether the workspace asked to close (`app.quit` / File ▸ Exit) since the last
    /// check. CoCut switches back to its editor instead of closing its window.
    pub fn take_close_request(&mut self) -> bool {
        if self.ui.status == "quit" {
            self.embedded_close_requested = true;
            self.ui.status.clear();
        }
        std::mem::take(&mut self.embedded_close_requested)
    }

    /// The dock key in egui memory (`"VectorDock"` when embedded, `"Dock"` standalone).
    pub fn dock_key(&self) -> &'static str {
        panel_docking::dock_key(self.embedded)
    }

    /// Embedded `ui_frame` body: applies Vector's local widget tokens via `with_env` without
    /// creating a nested `AppShell::new(WindowKey::main())` or modifying the OS window title.
    pub(super) fn draw_embedded_frame(&mut self, ui: &mut Ui, words: Option<WordsOverride>) {
        let ctx = ui.ctx().clone();
        let native_ppp = ctx.pixels_per_point() / ctx.zoom_factor();
        let print = self.print_ppi();
        let prefs = self.session.prefs.clone();
        with_env(
            ui,
            |env| {
                env.values.set(DrawingCursorLook::Monochrome);
                env.values.set(ToolCursorSize::Compact);
                env.values.set(view::zoom_scheme(print, native_ppp));
                env.values.set(if prefs.scrub_numeric_fields { ScrubDrags::LabelOnly } else { ScrubDrags::Off });
                env.values.set(NumberPrecision::Measured);
                env.values.set(NumberLook::Inline);
                env.values.set(RulerStrip::Slim);
                env.values.set(if prefs.whole_ink_percents { InkDecimals::Whole } else { InkDecimals::Hundredths });
                env.values.set(PushButtonLook::Filled);
                env.values.set(ActiveLook::Pressed);
                env.values.set(GlyphColon::Form);
                env.values.set(LinkLabelInk::Neutral);
                env.values.set(LinkLabelUnderline::Inside);
                env.values.set(CaptionInk::Normal);
                env.values.set(CommandHighlight::Hover);
                env.values.set(ChoiceLook::Fill);
                env.values.set(SwatchCorners::Square);
                env.values.set(FloatingGroupLook::Palette);
                env.values.set(TrackFill::Accent);
                env.values.set(DialogButtonLook::Filled);
                env.values.set(ModalBackdrop::Clear);
                env.values.set(SectionRhythm::Spaced);
                env.values.set(QuietHeader::Heads);
                env.values.set(QuietTitleRow::Text);
                env.values.set(ThumbRows::Tight);
                env.values.set(ObjectsSearch::Fill);
                env.values.set(MenuTitleLook::Row);
                env.values.set(MenuTitlePad::Control);
                env.values.set(MoveBandCursor::Arrow);
                env.values.set(DocumentTabLook::Semibold);
                env.values.set(if prefs.regular_width_tab_titles { TabTitleWidth::Regular } else { TabTitleWidth::Condensed });
                env.values.set(TabCloseLook::Glyph);
                env.values.set(IconGroupSeparator::Rule);
                env.values.set(PresetCardLook::PageTile);
                env.words = words;
            },
            |ui| {
                self.draw_embedded_chrome_and_dock(ui);
            },
        );
    }

    fn draw_embedded_chrome_and_dock(&mut self, ui: &mut Ui) {
        let full = ui.max_rect();
        let env = Env::of(ui);
        let style = StyleCx::of_env(ui.ctx(), &env);
        let bar_bg = style.color(env.tokens.color.surface.panel).egui();
        let rule = style.color(env.tokens.color.line.border).egui();
        let mut top = full.top();
        let mut bottom = full.bottom();

        // 1. Compact embedded Vector utility strip: folds the redundant full-width File/Edit/...
        // menu bar into a single compact "Menu" button so CoCut's top chrome stays clean.
        let menu_rect = Rect::from_min_max(egui::pos2(full.left(), top), egui::pos2(full.right(), (top + EMBEDDED_MENU_HEIGHT).min(bottom)));
        top = menu_rect.bottom();
        if menu_rect.height() >= 4.0 {
            ui.painter().rect_filled(menu_rect, 0.0, bar_bg);
            ui.painter().hline(menu_rect.x_range(), menu_rect.bottom(), egui::Stroke::new(1.0, rule));
            let mut bar_ui = ui.new_child(UiBuilder::new().max_rect(menu_rect.shrink2(egui::vec2(8.0, 2.0))).id_salt("vector-embedded-menubar"));
            bar_ui.set_clip_rect(menu_rect.intersect(ui.clip_rect()));
            bar_ui.horizontal_centered(|ui| {
                let menu_btn = Button::new("Vector Menu")
                    .icon(IconId::new("menu"))
                    .trailing_icon(IconId::new("chevron-down"))
                    .variant(Variant::GHOST)
                    .tooltip("Open Vector studio menus (File, Edit, Object, Type, Select, Effect, View, Window)")
                    .show(ui);
                if menu_btn.clicked() {
                    crate::scripts_menu::refresh(self, ui.ctx());
                }
                let menu_nodes: Vec<MenuNode> = self
                    .menus
                    .laid
                    .menus
                    .iter()
                    .map(|m| MenuNode::submenu(m.title.clone(), m.children.clone()))
                    .collect();
                UiMenu::new("Vector Menu").opened_by(&menu_btn, Trigger::Click).show(ui, |ui, _| {
                    menu_context::rows(ui, &menu_nodes);
                });

                let mut labels_on = self.session.prefs.tool_group_labels;
                let labels_before = labels_on;
                ToggleButton::new("Labels", Bind::bound(&mut labels_on))
                    .size(ControlSize::Sm)
                    .tooltip("Show or hide tool category labels in the toolbar")
                    .show(ui);
                if labels_on != labels_before {
                    self.session.prefs.tool_group_labels = labels_on;
                }

                let mut ctrl_on = self.ui.control_bar;
                let ctrl_before = ctrl_on;
                ToggleButton::new("Control Bar", Bind::bound(&mut ctrl_on))
                    .size(ControlSize::Sm)
                    .tooltip("Show or hide the contextual tool Control bar")
                    .show(ui);
                if ctrl_on != ctrl_before {
                    self.ui.control_bar = ctrl_on;
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    Row::new().gap(Gap::Item).show(ui, |ui, _| {
                        crate::workspaces::switcher(self, ui);
                        IconButton::command(IconId::new("search"), "help.commandPalette")
                            .label(tl!("Search commands"))
                            .show(ui);
                    });
                });
            });
        }

        // 2. Optional Vector Control bar.
        if self.ui.control_bar && bottom - top > EMBEDDED_CONTROL_HEIGHT + 64.0 {
            let ctrl_rect = Rect::from_min_max(egui::pos2(full.left(), top), egui::pos2(full.right(), top + EMBEDDED_CONTROL_HEIGHT));
            top = ctrl_rect.bottom();
            ui.painter().rect_filled(ctrl_rect, 0.0, bar_bg);
            ui.painter().hline(ctrl_rect.x_range(), ctrl_rect.bottom(), egui::Stroke::new(1.0, rule));
            let mut ctrl_ui = ui.new_child(UiBuilder::new().max_rect(ctrl_rect).id_salt("vector-embedded-controlbar"));
            ctrl_ui.set_clip_rect(ctrl_rect.intersect(ui.clip_rect()));
            chrome::control_bar(self, &mut ctrl_ui);
        }

        // 3. Optional bottom status bar.
        let status_rect = if self.ui.status_bar && bottom - top > EMBEDDED_STATUS_HEIGHT + 64.0 {
            let r = Rect::from_min_max(egui::pos2(full.left(), bottom - EMBEDDED_STATUS_HEIGHT), egui::pos2(full.right(), bottom));
            bottom = r.top();
            Some(r)
        } else {
            None
        };

        // 4. Center dock area (Tools rail + Canvas + Properties/Layers/Swatches).
        let body_rect = Rect::from_min_max(egui::pos2(full.left(), top), egui::pos2(full.right(), bottom.max(top)));
        {
            let mut body_ui = ui.new_child(UiBuilder::new().max_rect(body_rect).id_salt("vector-embedded-dock"));
            body_ui.set_clip_rect(body_rect.intersect(ui.clip_rect()));
            let t0 = monotonic_ms();
            panel_docking::show(self, &mut body_ui, None);
            self.spans.next_dock_ms += monotonic_ms() - t0;
            crate::place::window_files(self, &mut body_ui);
        }

        if let Some(status_rect) = status_rect {
            ui.painter().rect_filled(status_rect, 0.0, bar_bg);
            ui.painter().hline(status_rect.x_range(), status_rect.top(), egui::Stroke::new(1.0, rule));
            let inner = Rect::from_min_max(
                egui::pos2(status_rect.left() + 4.0, status_rect.top() + 1.0),
                egui::pos2((status_rect.right() - 4.0).max(status_rect.left() + 4.0), status_rect.bottom()),
            );
            let mut status_ui = ui.new_child(UiBuilder::new().max_rect(inner).id_salt("vector-embedded-statusbar"));
            status_ui.set_clip_rect(status_rect.intersect(ui.clip_rect()));
            status_ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                chrome::status_bar(self, ui);
            });
        }
    }
}

/// Embedded Vector studio host for CoCut (`Mode::Vector`).
///
/// Created lazily by CoCut on first entry to the Vector studio or on first interactive document
/// operation (zero RAM/GPU allocation while `Option<VectorHost>` is `None`).
pub struct VectorHost {
    app: VectorcraftApp,
    low_spec: bool,
}

impl Default for VectorHost {
    fn default() -> Self {
        Self::new()
    }
}

impl VectorHost {
    /// Create a fresh embedded Vector studio host with no open document.
    pub fn new() -> Self {
        let app = VectorcraftApp::new(Session::new(), Services::default()).with_embedded(true);
        Self { app, low_spec: false }
    }

    /// Create an embedded Vector studio host initialized with a new document of `(width, height)`.
    pub fn with_document(name: &str, width: f64, height: f64) -> Self {
        let mut host = Self::new();
        let _ = host.new_document(name, width, height);
        host
    }

    /// Follow CoCut's dark (`true`) or light (`false`) theme.
    pub fn sync_host_theme(&mut self, dark: bool) {
        self.app.sync_host_theme(dark);
    }

    /// Supply Vector's command catalog and consume fired/dimmed commands during CoCut's
    /// `embed::before_input` pass so Vector toolbar icons, flyouts, menus, and shortcuts work.
    pub fn command_input_embedded(&mut self, ctx: &egui::Context, out: FrameOutput) -> CommandInput {
        self.app.command_input_embedded(ctx, out)
    }

    /// Forward raw input preparation while the Vector studio is visible.
    pub fn raw_input_embedded(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        self.app.raw_input(ctx, raw_input);
    }

    /// Run per-frame background work (tool ticks, font/link polls, menu refresh) while visible.
    pub fn logic_embedded(&mut self, ctx: &egui::Context) {
        self.app.adopt_context(ctx);
        self.app.tick(ctx);
    }

    /// Draw the embedded Vector studio workspace inside CoCut's body `Ui`.
    pub fn draw_embedded(&mut self, ui: &mut Ui) {
        self.app.ui(ui);
    }

    /// Whether the embedded workspace asked to close (`app.quit` / File ▸ Exit).
    pub fn take_close_request(&mut self) -> bool {
        self.app.take_close_request()
    }

    /// Cleanly release worker threads and caches when CoCut exits.
    pub fn on_exit(&mut self) {
        self.trim_caches();
    }

    /// The egui dock memory key (`"VectorDock"`).
    pub fn dock_key(&self) -> &'static str {
        self.app.dock_key()
    }

    /// Replace any open documents with a fresh vector document titled `name` of `(width, height)`.
    pub fn new_document(&mut self, name: &str, width: f64, height: f64) -> Result<(), String> {
        while !self.app.session.documents().is_empty() {
            self.app.session.close_document(0);
        }
        let doc = studio::new_document(name, width, height);
        self.app.session.add_document(doc, None);
        self.app.ui.home = None;
        self.app.sync_views();
        self.invalidate_canvas();
        Ok(())
    }

    /// Load a serialized `VectorDocEnvelope::doc` JSON value into the host as the active document.
    pub fn load_doc(&mut self, doc: &Value) -> Result<(), String> {
        let parsed = studio::document_from_json(doc)?;
        if let Some(idx) = self.app.session.active_index() {
            self.app.session.replace_document(idx, parsed);
        } else {
            self.app.session.add_document(parsed, None);
        }
        self.app.ui.home = None;
        self.app.sync_views();
        self.invalidate_canvas();
        Ok(())
    }

    /// Apply a remote collaborator's document update without clobbering the local undo history.
    pub fn apply_remote_doc(&mut self, doc: &Value) -> Result<(), String> {
        let parsed = studio::document_from_json(doc)?;
        if let Some(st) = self.app.session.active_mut() {
            st.doc = Arc::new(parsed);
            st.revision = st.revision.wrapping_add(1);
            self.app.sync_views();
            self.invalidate_canvas();
            Ok(())
        } else {
            self.load_doc(doc)
        }
    }

    /// Serialize the active document into JSON matching `cocut_project::VectorDocEnvelope::doc`.
    pub fn save_doc(&self) -> Value {
        self.app
            .session
            .active()
            .map(|st| studio::document_to_json(&st.doc))
            .unwrap_or(Value::Null)
    }

    /// Monotonic revision of the active document (0 if no document is open).
    pub fn doc_revision(&self) -> u64 {
        self.app.session.active().map(|st| st.revision).unwrap_or(0)
    }

    /// Whether no interactive drag or dialog preview is currently in progress.
    pub fn is_settled(&self) -> bool {
        !self.app.session.in_interaction()
    }

    /// Number of artboards in the active document.
    pub fn artboard_count(&self) -> usize {
        self.app.session.active().map(|st| st.doc.artboards.len()).unwrap_or(0)
    }

    /// Dimensions `(width, height)` in document points of `artboard_idx` in the active document.
    pub fn artboard_size(&self, artboard_idx: usize) -> Option<(f64, f64)> {
        let ab = self.app.session.active()?.doc.artboards.get(artboard_idx)?;
        Some((ab.rect.width().abs().max(1.0), ab.rect.height().abs().max(1.0)))
    }

    /// Render `artboard_idx` of the active document at `scale` pixels-per-point into
    /// straight-alpha RGBA8 `(width, height, pixels)` for live zero-render-step timeline embedding.
    pub fn render_artboard_rgba(&mut self, artboard_idx: usize, scale: f64) -> Option<(u32, u32, Vec<u8>)> {
        let doc = self.app.session.active()?.doc.clone();
        studio::render_artboard_rgba_with(&mut self.app.canvas.renderer, &doc, artboard_idx, scale)
    }

    /// Trace straight-alpha RGBA8 pixels (`width` x `height`) into vector paths using
    /// `vectorcraft-trace` and insert them into the active document (Photo->Vector handoff).
    pub fn trace_rgba_to_paths(&mut self, width: u32, height: u32, rgba: &[u8]) -> Result<Value, String> {
        let result = studio::trace_rgba_into_session(&mut self.app.session, width, height, rgba)?;
        self.app.ui.home = None;
        self.app.sync_views();
        self.invalidate_canvas();
        Ok(result)
    }

    /// Export `artboard_idx` of the active document as SVG 1.1 text (Vector->Motion 3D handoff).
    pub fn export_artboard_svg(&self, artboard_idx: usize) -> Option<String> {
        let doc = &self.app.session.active()?.doc;
        studio::export_document_artboard_svg(doc, artboard_idx)
    }

    /// Execute a Vector UI or engine command by id (MCP `vector.execute`).
    pub fn execute_command(&mut self, id: &str, params: Value) -> Result<Value, String> {
        if id == "app.quit" {
            self.app.embedded_close_requested = true;
            return Ok(Value::Null);
        }
        let res = self.app.run(id, params);
        if self.app.ui.status == "quit" {
            self.app.embedded_close_requested = true;
            self.app.ui.status.clear();
        }
        res
    }

    /// List available Vector engine and UI commands (MCP `vector.commands`).
    pub fn list_commands(&self) -> Value {
        let mut commands: Vec<Value> = self
            .app
            .session
            .commands()
            .into_iter()
            .map(|c| {
                json!({
                    "id": c.id,
                    "label": c.label,
                    "params": c.params,
                    "enabled": c.enabled,
                })
            })
            .collect();
        for &(id, label, _shortcut, params) in crate::menus::UI_COMMANDS {
            if !commands.iter().any(|c| c["id"].as_str() == Some(id)) {
                commands.push(json!({
                    "id": id,
                    "label": label,
                    "params": params,
                    "enabled": true,
                }));
            }
        }
        json!({ "commands": commands })
    }

    /// Toggle weak-laptop low-spec mode: enables wait-for-still reprojection during pan/zoom,
    /// simplified 1x drag previews, single-threaded rendering, and bounded image/history caches.
    pub fn set_low_spec_mode(&mut self, low_spec: bool) {
        self.low_spec = low_spec;
        self.app.low_spec = low_spec;
        if low_spec {
            self.app.canvas.waits_for_still = true;
            self.app.canvas.renderer.threads = 0;
            self.app.session.prefs.animated_zoom = false;
            self.app.session.prefs.gpu_performance = false;
            self.app.session.history_budget = LOW_SPEC_HISTORY_BUDGET;
            vectorcraft_render::set_image_cache_budget(LOW_SPEC_IMAGE_CACHE_BYTES);
            studio::trim_session_histories(&mut self.app.session);
        } else {
            self.app.canvas.waits_for_still = cfg!(target_arch = "wasm32");
            self.app.canvas.renderer.threads = vectorcraft_render::default_threads();
            self.app.session.history_budget = vectorcraft_engine::default_history_budget();
            vectorcraft_render::set_image_cache_budget(vectorcraft_render::IMAGE_CACHE_MAX);
        }
    }

    /// Whether weak-laptop low-spec mode is currently enabled.
    pub fn low_spec_mode(&self) -> bool {
        self.low_spec
    }

    /// Release GPU textures, render worker threads, raster/geometry caches, and excess undo
    /// history memory when switching away from the Vector tab or under memory pressure.
    pub fn trim_caches(&mut self) {
        let threads = if self.low_spec { 0 } else { vectorcraft_render::default_threads() };
        self.app.canvas.texture = None;
        self.app.canvas.key = None;
        self.app.canvas.shown = None;
        self.app.canvas.isolation_frame = None;
        self.app.canvas.fill = None;
        self.app.canvas.patch_renderer = None;
        self.app.canvas.worker = None;
        self.app.canvas.fill_worker = None;
        self.app.canvas.worker_started = false;
        self.app.canvas.still = None;
        self.app.canvas.reused = None;
        self.app.canvas.artboard_thumbs = None;
        self.app.canvas.selection_marks = None;
        self.app.canvas.hover_outline.clear();
        self.app.canvas.panes = Default::default();
        self.app.canvas.doc_info = None;
        self.app.canvas.map_surfaces = None;
        self.app.canvas.palette = None;
        self.app.canvas.renderer = vectorcraft_render::Renderer::new();
        self.app.canvas.renderer.threads = threads;
        studio::trim_session_histories(&mut self.app.session);
    }

    pub fn app(&self) -> &VectorcraftApp {
        &self.app
    }

    pub fn app_mut(&mut self) -> &mut VectorcraftApp {
        &mut self.app
    }

    pub fn session(&self) -> &Session {
        &self.app.session
    }

    pub fn session_mut(&mut self) -> &mut Session {
        &mut self.app.session
    }

    fn invalidate_canvas(&mut self) {
        self.app.canvas.key = None;
        self.app.canvas.shown = None;
        self.app.canvas.isolation_frame = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_new_doc_roundtrips_renders_and_exports_svg() {
        let mut host = VectorHost::with_document("Brand Logo", 320.0, 240.0);
        assert_eq!(host.dock_key(), "VectorDock");
        assert_eq!(host.artboard_count(), 1);
        assert_eq!(host.artboard_size(0), Some((320.0, 240.0)));

        // Draw a rectangle via MCP command
        let reply = host
            .execute_command("shape.rectangle", json!({"x": 20.0, "y": 20.0, "width": 100.0, "height": 80.0}))
            .expect("shape.rectangle should succeed");
        assert!(reply.get("id").is_some());

        // Save and reload via JSON envelope
        let saved = host.save_doc();
        assert!(!saved.is_null());
        let mut host2 = VectorHost::new();
        host2.load_doc(&saved).expect("load_doc should succeed");
        assert_eq!(host2.artboard_size(0), Some((320.0, 240.0)));

        // Live zero-render-step RGBA render
        let (w, h, rgba) = host2.render_artboard_rgba(0, 1.0).expect("artboard 0 should render");
        assert_eq!((w, h), (320, 240));
        assert_eq!(rgba.len(), 320 * 240 * 4);

        // SVG export for Motion 3D handoff
        let svg = host2.export_artboard_svg(0).expect("artboard 0 should export SVG");
        assert!(svg.contains("<svg"));
        assert!(host2.export_artboard_svg(99).is_none());
    }

    #[test]
    fn host_traces_rgba_to_vector_paths() {
        let mut host = VectorHost::with_document("Trace Test", 64.0, 64.0);
        let mut rgba = vec![255u8; 64 * 64 * 4];
        for y in 16..48 {
            for x in 16..48 {
                let i = (y * 64 + x) * 4;
                rgba[i..i + 4].copy_from_slice(&[220, 40, 40, 255]);
            }
        }
        let info = host.trace_rgba_to_paths(64, 64, &rgba).expect("trace should succeed");
        assert!(info["paths"].as_u64().unwrap_or(0) >= 1);
        assert!(info["anchors"].as_u64().unwrap_or(0) >= 4);
    }

    #[test]
    fn host_embedded_quit_and_low_spec_trim() {
        let mut host = VectorHost::with_document("Perf Test", 100.0, 100.0);
        host.set_low_spec_mode(true);
        assert!(host.low_spec_mode());
        assert!(host.app().canvas.waits_for_still);
        host.trim_caches();
        assert!(host.app().canvas.texture.is_none());

        host.execute_command("app.quit", json!({})).unwrap();
        assert!(host.take_close_request());
        assert!(!host.take_close_request());

        let cmds = host.list_commands();
        assert!(cmds["commands"].as_array().is_some_and(|a| !a.is_empty()));
    }

    #[test]
    fn host_embedded_defaults_fix_icons_tooltips_flyouts_and_status_height() {
        let host = VectorHost::new();
        assert!(host.app().embedded);
        assert!(host.app().ui.open_panel.is_none());
        assert!(host.app().ui.dock_workspace.layout().floating.is_empty());
        assert!(host.app().session.prefs.auto_collapse_icon_panels);
        assert!(host.app().session.prefs.show_tool_tips);
        assert!(host.app().session.prefs.show_tool_cards);
        assert_eq!(host.app().session.prefs.ui_brightness, "dark");
        assert!(EMBEDDED_STATUS_HEIGHT >= 32.0);
        let icons = crate::icons::ToolIcons::of(&host.app().session.prefs);
        for (_, slots) in crate::toolbar::BASIC {
            for group in *slots {
                for id in *group {
                    let rail_tool = crate::toolbar::rail_tool_with_icons(id, icons);
                    assert!(rail_tool.icon.is_some(), "tool `{id}` must carry an explicit SVG icon");
                }
            }
        }
    }
}
