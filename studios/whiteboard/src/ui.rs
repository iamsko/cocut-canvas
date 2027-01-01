//! Quiet-luxury obsidian `egui` interface for CoCut Whiteboard Explainer Studio.
//!
//! Palette matches CoCut v1.0:
//! - Canvas `#0B0D12`
//! - Panel `#13161E`
//! - Hairline border `#222735`
//! - Ink `#ECEFF4`
//! - Cobalt accent `#3B82F6`

use egui::{
    Align, Align2, Color32, ColorImage, CornerRadius, FontId, Key, Layout, Margin, Rect, RichText,
    ScrollArea, Sense, Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, pos2, vec2,
};

use crate::brushes::NibKind;
use crate::camera::{CameraConfig, evaluate_stylus_at};
use crate::commands::WhiteboardSession;
use crate::planner::{DiagramNode, DiagramNodeKind, build_sample_explainer_board};
use crate::renderer::{RenderOptions, render_frame_with_options};
use crate::surfaces::BoardSurface;

/// The panel's colours: those of the `egui` visuals the host set, so it matches the window in every brightness.
#[derive(Clone, Copy)]
struct Look {
    /// The text.
    ink: Color32,
    /// Labels and notes.
    muted: Color32,
    /// Hairlines.
    rule: Color32,
    /// Fields, tracks and list cards.
    field: Color32,
    /// What is on or chosen.
    accent: Color32,
}

impl Look {
    fn of(ui: &Ui) -> Self {
        let v = ui.visuals();
        Self {
            ink: v.widgets.inactive.fg_stroke.color,
            muted: v.widgets.noninteractive.fg_stroke.color,
            rule: v.widgets.noninteractive.bg_stroke.color,
            field: v.extreme_bg_color,
            accent: v.selection.bg_fill,
        }
    }
}

/// High-level actions emitted by the Whiteboard panel to the host shell.
#[derive(Clone, Debug)]
pub enum WhiteboardAction {
    /// Request exporting the rendered current frame RGBA buffer.
    ExportFrameRgba { width: u32, height: u32, pixels: Vec<u8> },
    /// Notify host that the board timeline duration or content changed.
    BoardChanged,
}

/// Interactive state for the Whiteboard Explainer Studio `egui` panel.
pub struct WhiteboardUiState {
    pub session: WhiteboardSession,
    pub playing: bool,
    pub choreograph_camera: bool,
    pub node_label_draft: String,
    pub status_line: String,
    pub dirty: bool,
    preview_tex: Option<TextureHandle>,
    last_render_size: (u32, u32),
    last_render_time_bucket: i32,
}

impl Default for WhiteboardUiState {
    fn default() -> Self {
        Self {
            session: WhiteboardSession::default(),
            playing: false,
            choreograph_camera: true,
            node_label_draft: "VERIFY".into(),
            status_line: "Ready — physical nib kinematics & voiceover sync active".into(),
            dirty: true,
            preview_tex: None,
            last_render_size: (0, 0),
            last_render_time_bucket: -1,
        }
    }
}

impl WhiteboardUiState {
    fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    fn refresh_texture(&mut self, ctx: &egui::Context, w: u32, h: u32) {
        let bucket = (self.session.playhead_s * 30.0).round() as i32;
        if !self.dirty && self.last_render_size == (w, h) && self.last_render_time_bucket == bucket {
            return;
        }
        let camera_config = CameraConfig {
            choreograph_clusters: self.choreograph_camera,
            ..CameraConfig::default()
        };
        let opts = RenderOptions {
            width: w,
            height: h,
            show_stylus: self.session.show_stylus,
            camera_override: None,
            camera_config,
        };
        let frame = render_frame_with_options(&self.session.board, self.session.playhead_s, &opts);
        let img = ColorImage::from_rgba_unmultiplied([frame.width as usize, frame.height as usize], &frame.pixels);
        match &mut self.preview_tex {
            Some(tex) => tex.set(img, TextureOptions::LINEAR),
            None => {
                self.preview_tex = Some(ctx.load_texture("whiteboard.viewport", img, TextureOptions::LINEAR));
            }
        }
        self.last_render_size = (w, h);
        self.last_render_time_bucket = bucket;
        self.dirty = false;
    }
}

/// Render the complete Whiteboard Explainer Studio panel.
pub fn show_whiteboard_studio(ui: &mut Ui, state: &mut WhiteboardUiState) -> Option<WhiteboardAction> {
    let mut action = None;
    handle_shortcuts(ui, state);
    advance_playback(ui, state);

    egui::Frame::NONE
        .show(ui, |ui| {
            action = show_topbar(ui, state).or_else(|| action.clone());
            ui.add_space(6.0);
            let avail_h = (ui.available_height() - 62.0).max(200.0);
            ui.horizontal(|ui| {
                let inspector_w = 264.0_f32;
                let canvas_w = (ui.available_width() - inspector_w - 10.0).max(280.0);
                ui.allocate_ui(vec2(canvas_w, avail_h), |ui| {
                    show_canvas_viewport(ui, state, canvas_w, avail_h);
                });
                ui.add_space(8.0);
                ui.allocate_ui(vec2(inspector_w, avail_h), |ui| {
                    if show_inspector(ui, state) {
                        action = Some(WhiteboardAction::BoardChanged);
                    }
                });
            });
            ui.add_space(6.0);
            show_timeline_bar(ui, state);
        });
    action
}

fn handle_shortcuts(ui: &Ui, state: &mut WhiteboardUiState) {
    if ui.ctx().egui_wants_keyboard_input() {
        return;
    }
    ui.input(|inp| {
        if inp.key_pressed(Key::Space) {
            state.playing = !state.playing;
        }
        if inp.key_pressed(Key::Home) || inp.key_pressed(Key::R) {
            state.session.playhead_s = 0.0;
            state.mark_dirty();
        }
        if inp.key_pressed(Key::End) {
            state.session.playhead_s = state.session.board.total_duration_s;
            state.mark_dirty();
        }
    });
}

fn advance_playback(ui: &Ui, state: &mut WhiteboardUiState) {
    if !state.playing {
        return;
    }
    let dt = ui.input(|i| i.unstable_dt).clamp(0.0, 0.1);
    let max_t = state.session.board.total_duration_s.max(0.5);
    state.session.playhead_s += dt;
    if state.session.playhead_s >= max_t {
        state.session.playhead_s = max_t;
        state.playing = false;
    }
    state.mark_dirty();
    ui.ctx().request_repaint();
}

fn show_topbar(ui: &mut Ui, state: &mut WhiteboardUiState) -> Option<WhiteboardAction> {
    let look = Look::of(ui);
    let mut action = None;
    egui::Frame::NONE
        .stroke(Stroke::new(1.0, look.rule))
        .corner_radius(CornerRadius::same(2))
        .inner_margin(Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Whiteboard Explainer").size(12.0).strong().color(look.ink));
                ui.label(RichText::new(&state.session.board.title).size(12.0).color(look.muted));
                ui.separator();

                let play_label = if state.playing { "Pause" } else { "Play" };
                if ui.button(play_label).clicked() {
                    if state.session.playhead_s >= state.session.board.total_duration_s {
                        state.session.playhead_s = 0.0;
                    }
                    state.playing = !state.playing;
                    state.mark_dirty();
                }
                if ui.button("Reset").clicked() {
                    state.session.playhead_s = 0.0;
                    state.playing = false;
                    state.mark_dirty();
                }
                ui.checkbox(&mut state.session.show_stylus, "Stylus").on_hover_text("Toggle geometric stylus indicator");
                if ui.checkbox(&mut state.choreograph_camera, "Auto-Camera").changed() {
                    state.mark_dirty();
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Export Frame").clicked() {
                        let opts = RenderOptions::new(1280, 720);
                        let frame = render_frame_with_options(&state.session.board, state.session.playhead_s, &opts);
                        action = Some(WhiteboardAction::ExportFrameRgba {
                            width: frame.width,
                            height: frame.height,
                            pixels: frame.pixels,
                        });
                    }
                    if ui.button("Demo Board").clicked() {
                        state.session.board = build_sample_explainer_board(state.session.board.surface);
                        state.session.playhead_s = state.session.board.total_duration_s * 0.52;
                        state.playing = false;
                        state.mark_dirty();
                        state.status_line = "Loaded sample Signal Flow explainer board".into();
                        action = Some(WhiteboardAction::BoardChanged);
                    }
                    ui.label(
                        RichText::new(format!(
                            "{:.2}s / {:.2}s",
                            state.session.playhead_s, state.session.board.total_duration_s
                        ))
                        .monospace()
                        .size(12.0)
                        .color(look.ink),
                    );
                });
            });
        });
    action
}

fn show_canvas_viewport(ui: &mut Ui, state: &mut WhiteboardUiState, width: f32, height: f32) {
    let look = Look::of(ui);
    egui::Frame::NONE
        .stroke(Stroke::new(1.0, look.rule))
        .corner_radius(CornerRadius::same(2))
        .inner_margin(Margin::same(6))
        .show(ui, |ui| {
            let inner_w = (width - 12.0).max(120.0);
            let inner_h = (height - 12.0).max(90.0);
            // Clamp internal software raster resolution for instant low-spec laptop scrubbing.
            let rw = (inner_w.min(960.0) as u32).max(160);
            let rh = (inner_h.min(540.0) as u32).max(100);
            state.refresh_texture(ui.ctx(), rw, rh);

            let (rect, _resp) = ui.allocate_exact_size(vec2(inner_w, inner_h), Sense::hover());
            if let Some(tex) = &state.preview_tex {
                let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                ui.painter().image(tex.id(), rect, uv, Color32::WHITE);
            }
            ui.painter().rect_stroke(rect, CornerRadius::same(2), Stroke::new(1.0, look.rule), StrokeKind::Inside);
        });
}

fn show_inspector(ui: &mut Ui, state: &mut WhiteboardUiState) -> bool {
    let look = Look::of(ui);
    let mut changed = false;
    egui::Frame::NONE
        .stroke(Stroke::new(1.0, look.rule))
        .corner_radius(CornerRadius::same(2))
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            ScrollArea::vertical()
                .id_salt(egui::Id::unique("whiteboard.inspector.scroll"))
                .show(ui, |ui| {
                    changed |= show_surface_picker(ui, state);
                    ui.add_space(10.0);
                    show_nib_picker(ui, state);
                    ui.add_space(10.0);
                    changed |= show_node_builder(ui, state);
                    ui.add_space(10.0);
                    show_voiceover_markers(ui, state);
                    ui.add_space(10.0);
                    show_kinematics_metrics(ui, state);
                });
        });
    changed
}

fn show_surface_picker(ui: &mut Ui, state: &mut WhiteboardUiState) -> bool {
    let look = Look::of(ui);
    let mut changed = false;
    ui.label(RichText::new("SURFACE").size(11.0).strong().color(look.muted));
    ui.add_space(4.0);
    for surface in BoardSurface::all() {
        let spec = surface.spec();
        let active = state.session.board.surface == surface;
        let fill = if active { look.field } else { Color32::TRANSPARENT };
        let stroke = if active { look.accent } else { look.rule };
        let inner = egui::Frame::NONE
            .fill(fill)
            .stroke(Stroke::new(1.0, stroke))
            .corner_radius(CornerRadius::same(2))
            .inner_margin(Margin::symmetric(8, 6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let (swatch, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                    ui.painter().rect_filled(
                        swatch,
                        CornerRadius::same(3),
                        Color32::from_rgb(spec.bg_rgb[0], spec.bg_rgb[1], spec.bg_rgb[2]),
                    );
                    ui.painter().rect_stroke(swatch, CornerRadius::same(3), Stroke::new(1.0, look.rule), StrokeKind::Inside);
                    ui.label(RichText::new(spec.name).size(12.0).color(look.ink));
                });
            });
        let resp = ui.interact(inner.response.rect, egui::Id::unique(spec.slug), Sense::click());
        if resp.clicked() {
            state.session.board.set_surface(surface, true);
            state.mark_dirty();
            state.status_line = format!("Surface: {} ({})", spec.name, spec.bg_hex);
            changed = true;
        }
        ui.add_space(3.0);
    }
    changed
}

fn show_nib_picker(ui: &mut Ui, state: &mut WhiteboardUiState) {
    let look = Look::of(ui);
    ui.label(RichText::new("PHYSICAL NIB").size(11.0).strong().color(look.muted));
    ui.add_space(4.0);
    for nib in NibKind::all() {
        let selected = state.session.active_nib == nib;
        if ui
            .selectable_label(selected, RichText::new(nib.display_name()).size(12.0).color(look.ink))
            .on_hover_text(nib.description())
            .clicked()
        {
            state.session.active_nib = nib;
        }
    }
}

fn show_node_builder(ui: &mut Ui, state: &mut WhiteboardUiState) -> bool {
    let look = Look::of(ui);
    let mut changed = false;
    ui.label(RichText::new("ADD DIAGRAM NODE").size(11.0).strong().color(look.muted));
    ui.add_space(4.0);
    ui.text_edit_singleline(&mut state.node_label_draft);
    ui.add_space(4.0);
    if ui.button("+ Add Node").clicked() {
        let label = state.node_label_draft.trim();
        let final_label = if label.is_empty() { "STEP".to_string() } else { label.to_string() };
        let idx = state.session.board.nodes.len();
        let x = 120.0 + ((idx % 3) as f32) * 320.0;
        let y = 560.0_f32.min(180.0 + ((idx / 3) as f32) * 165.0);
        let accent = state.session.board.default_accent_rgba();
        let start = state.session.board.total_duration_s + 0.15;
        state.session.board.add_diagram_node(DiagramNode {
            id: format!("node_ui_{}", idx + 1),
            label: final_label.to_ascii_uppercase(),
            x,
            y,
            width: 220.0,
            height: 100.0,
            kind: DiagramNodeKind::RoundedCard,
            color_rgba: accent,
            nib: state.session.active_nib,
            start_time_s: start,
            duration_s: 1.35,
        });
        state.session.playhead_s = state.session.board.total_duration_s;
        state.mark_dirty();
        state.status_line = format!("Added node \"{final_label}\"");
        changed = true;
    }
    changed
}

fn show_voiceover_markers(ui: &mut Ui, state: &mut WhiteboardUiState) {
    let look = Look::of(ui);
    ui.label(RichText::new("VOICEOVER MARKERS").size(11.0).strong().color(look.muted));
    ui.add_space(4.0);
    let markers = state.session.board.voiceover_markers.clone();
    for m in markers {
        let label = format!("{:>4.1}s  {}", m.time_s, m.label);
        if ui.selectable_label(false, RichText::new(label).size(11.5).color(look.ink)).clicked() {
            state.session.playhead_s = m.time_s;
            state.playing = false;
            state.mark_dirty();
        }
    }
}

fn show_kinematics_metrics(ui: &mut Ui, state: &WhiteboardUiState) {
    let look = Look::of(ui);
    let stylus = evaluate_stylus_at(&state.session.board, state.session.playhead_s);
    ui.label(RichText::new("KINEMATICS").size(11.0).strong().color(look.muted));
    ui.add_space(4.0);
    let pen_state = if stylus.pen_down { "CONTACT" } else { "LIFTED" };
    ui.label(RichText::new(format!("Strokes: {}", state.session.board.strokes.len())).size(11.5).color(look.ink));
    ui.label(RichText::new(format!("Stylus:  {pen_state}")).size(11.5).color(look.ink));
    ui.label(RichText::new(format!("Pressure: {:.0}%", stylus.pressure * 100.0)).size(11.5).color(look.muted));
    ui.label(RichText::new(&state.status_line).size(11.0).color(look.muted));
}

fn show_timeline_bar(ui: &mut Ui, state: &mut WhiteboardUiState) {
    let look = Look::of(ui);
    egui::Frame::NONE
        .stroke(Stroke::new(1.0, look.rule))
        .corner_radius(CornerRadius::same(2))
        .inner_margin(Margin::symmetric(8, 6))
        .show(ui, |ui| {
            let max_t = state.session.board.total_duration_s.max(0.5);
            let avail_w = ui.available_width();
            let (track, resp) = ui.allocate_exact_size(vec2(avail_w, 34.0), Sense::click_and_drag());
            let painter = ui.painter();
            painter.rect_filled(track, CornerRadius::same(2), look.field);
            painter.rect_stroke(track, CornerRadius::same(2), Stroke::new(1.0, look.rule), StrokeKind::Inside);

            for stroke in &state.session.board.strokes {
                let x0 = track.min.x + (stroke.start_time_s / max_t).clamp(0.0, 1.0) * track.width();
                let x1 = track.min.x + (stroke.end_time_s() / max_t).clamp(0.0, 1.0) * track.width();
                let seg = Rect::from_min_max(pos2(x0, track.min.y + 8.0), pos2(x1.max(x0 + 2.0), track.max.y - 8.0));
                painter.rect_filled(seg, CornerRadius::same(2), look.accent.gamma_multiply(0.45));
            }
            for m in &state.session.board.voiceover_markers {
                let mx = track.min.x + (m.time_s / max_t).clamp(0.0, 1.0) * track.width();
                painter.line_segment([pos2(mx, track.min.y), pos2(mx, track.max.y)], Stroke::new(1.0, look.ink.gamma_multiply(0.35)));
                painter.text(pos2(mx + 4.0, track.min.y + 3.0), Align2::LEFT_TOP, &m.id, FontId::proportional(9.5), look.muted);
            }

            let px = track.min.x + (state.session.playhead_s / max_t).clamp(0.0, 1.0) * track.width();
            painter.line_segment([pos2(px, track.min.y - 2.0), pos2(px, track.max.y + 2.0)], Stroke::new(2.0, look.accent));

            if (resp.clicked() || resp.dragged())
                && let Some(ptr) = resp.interact_pointer_pos()
            {
                let u = ((ptr.x - track.min.x) / track.width().max(1.0)).clamp(0.0, 1.0);
                state.session.playhead_s = u * max_t;
                state.playing = false;
                state.mark_dirty();
            }
        });
}
