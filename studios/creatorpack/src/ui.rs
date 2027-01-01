//! `egui 0.37` switcher panel for all 8 CreatorPack side-studios.

use egui::{
    Align, Color32, ColorImage, CornerRadius, Layout, Margin, Rect, RichText, ScrollArea, Sense,
    Stroke, TextureHandle, TextureOptions, Ui, pos2, vec2,
};

use crate::clip_finder::{ClipFinderConfig, find_smart_clips, sample_transcript};
use crate::commands::{CreatorPackSession, CreatorStudioKind, MockupMode, render_preview_rgba};
use crate::interactive_scene::export_scene_html5;
use crate::motion_comic::PanelLayoutStyle;
use crate::music_viz::VizStyle;
use crate::product_stage::{CameraSweep, ProductModel};
use crate::voice_narrator::{VoicePreset, calculate_script_timing};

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
    /// Text on `accent`.
    on_accent: Color32,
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
            on_accent: v.selection.stroke.color,
        }
    }
}

/// Host action emitted from the CreatorPack panel.
#[derive(Clone, Debug)]
pub enum CreatorPackAction {
    /// Deliver exported standalone HTML5 showcase text.
    ExportHtml { filename: String, content: String },
    /// Deliver exported JSON document text.
    ExportJson { filename: String, content: String },
}

/// Persistent UI state for the CreatorPack switcher panel.
pub struct CreatorPackUiState {
    pub session: CreatorPackSession,
    pub status_line: String,
    preview_tex: Option<TextureHandle>,
    dirty_preview: bool,
}

impl Default for CreatorPackUiState {
    fn default() -> Self {
        Self {
            session: CreatorPackSession::default(),
            status_line: "Ready — pick any of the 8 CreatorPack side-studios".into(),
            preview_tex: None,
            dirty_preview: true,
        }
    }
}

impl CreatorPackUiState {
    /// Switch active sub-studio and schedule a fresh preview render.
    pub fn select_studio(&mut self, studio: CreatorStudioKind) {
        self.session.active_studio = studio;
        self.dirty_preview = true;
        self.status_line = format!("{} — {}", studio.label(), studio.summary());
    }

    fn refresh_preview_if_dirty(&mut self, ctx: &egui::Context) {
        if !self.dirty_preview && self.preview_tex.is_some() {
            return;
        }
        let (w, h, rgba) = render_preview_rgba(&mut self.session, 640, 420);
        let ci = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
        self.preview_tex = Some(ctx.load_texture("creatorpack.preview", ci, TextureOptions::LINEAR));
        self.dirty_preview = false;
    }
}

/// Render the full CreatorPack studio switcher inside `ui`.
pub fn show_creatorpack_studio(
    ui: &mut Ui,
    state: &mut CreatorPackUiState,
) -> Option<CreatorPackAction> {
    let look = Look::of(ui);
    state.refresh_preview_if_dirty(ui.ctx());
    let mut action = None;

    egui::Frame::new()
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            draw_header(ui, state);
            ui.add_space(8.0);
            draw_switcher_strip(ui, state);
            ui.add_space(8.0);
            ui.columns(2, |cols| {
                draw_controls_column(&mut cols[0], state, &mut action);
                draw_preview_column(&mut cols[1], state);
            });
            ui.add_space(6.0);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.label(RichText::new(&state.status_line).color(look.muted).size(11.0));
            });
        });
    action
}

fn draw_header(ui: &mut Ui, state: &CreatorPackUiState) {
    let look = Look::of(ui);
    egui::Frame::new()
        .stroke(Stroke::new(1.0, look.rule))
        .corner_radius(CornerRadius::same(2))
        .inner_margin(Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("CreatorPack").strong().color(look.ink).size(12.0));
                ui.label(RichText::new("8 Modular Side-Studios").color(look.muted).size(11.0));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(state.session.active_studio.slug()).color(look.muted).size(11.0));
                });
            });
        });
}

fn draw_switcher_strip(ui: &mut Ui, state: &mut CreatorPackUiState) {
    let look = Look::of(ui);
    ScrollArea::horizontal().show(ui, |ui| {
        ui.horizontal(|ui| {
            for kind in CreatorStudioKind::all() {
                let selected = state.session.active_studio == kind;
                let fill = if selected { look.accent } else { look.field };
                let text_col = if selected { look.on_accent } else { look.ink };
                let btn = egui::Button::new(RichText::new(kind.label()).color(text_col).size(11.5))
                    .fill(fill)
                    .stroke(Stroke::new(1.0, if selected { look.accent } else { look.rule }))
                    .corner_radius(CornerRadius::same(2));
                if ui.add(btn).clicked() {
                    state.select_studio(kind);
                }
            }
        });
    });
}

fn draw_controls_column(ui: &mut Ui, state: &mut CreatorPackUiState, action: &mut Option<CreatorPackAction>) {
    let look = Look::of(ui);
    egui::Frame::new()
        .stroke(Stroke::new(1.0, look.rule))
        .corner_radius(CornerRadius::same(2))
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            ui.label(RichText::new(state.session.active_studio.label()).strong().color(look.ink).size(13.0));
            ui.label(RichText::new(state.session.active_studio.summary()).color(look.muted).size(11.0));
            ui.add_space(8.0);
            match state.session.active_studio {
                CreatorStudioKind::ClipFinder => draw_clip_finder_controls(ui, state),
                CreatorStudioKind::ScreenMockup => draw_mockup_controls(ui, state),
                CreatorStudioKind::ProductStage => draw_stage3d_controls(ui, state),
                CreatorStudioKind::VoiceNarrator => draw_voice_controls(ui, state),
                CreatorStudioKind::MotionComic => draw_comic_controls(ui, state),
                CreatorStudioKind::MusicViz => draw_music_controls(ui, state),
                CreatorStudioKind::ScriptRoughCut => draw_roughcut_controls(ui, state),
                CreatorStudioKind::InteractiveScene => draw_interactive_controls(ui, state, action),
            }
        });
}

fn draw_clip_finder_controls(ui: &mut Ui, state: &mut CreatorPackUiState) {
    if ui.button("Run Smart Clip Ranker").clicked() {
        let (segs, energy) = sample_transcript();
        let clips = find_smart_clips(&segs, &energy, &ClipFinderConfig::default());
        state.status_line = format!("Ranked {} vertical 9:16 short candidates", clips.len());
        state.dirty_preview = true;
    }
}

fn draw_mockup_controls(ui: &mut Ui, state: &mut CreatorPackUiState) {
    ui.horizontal_wrapped(|ui| {
        for (mode, label) in [
            (MockupMode::ChatThread, "Chat"),
            (MockupMode::Chyron, "Chyron"),
            (MockupMode::QuoteCard, "Quote"),
            (MockupMode::Phone, "Phone"),
        ] {
            if ui.selectable_label(state.session.mockup_mode == mode, label).clicked() {
                state.session.mockup_mode = mode;
                state.dirty_preview = true;
            }
        }
    });
    if ui.add(egui::Slider::new(&mut state.session.chat.progress_01, 0.05..=1.0).text("Reveal")).changed() {
        state.session.chyron.progress_01 = state.session.chat.progress_01;
        state.dirty_preview = true;
    }
}

fn draw_stage3d_controls(ui: &mut Ui, state: &mut CreatorPackUiState) {
    ui.horizontal_wrapped(|ui| {
        for (model, label) in [
            (ProductModel::Bottle, "Bottle"),
            (ProductModel::SmartphoneSlab, "Phone"),
            (ProductModel::PackagingBox, "Box"),
            (ProductModel::Pedestal, "Pedestal"),
        ] {
            if ui.selectable_label(state.session.stage3d.model == model, label).clicked() {
                state.session.stage3d.model = model;
                state.dirty_preview = true;
            }
        }
    });
    ui.horizontal_wrapped(|ui| {
        for (sweep, label) in [
            (CameraSweep::Orbit360, "Orbit 360"),
            (CameraSweep::HeroPushIn, "Push-In"),
            (CameraSweep::LowAngleReveal, "Low Angle"),
            (CameraSweep::TopDownTurntable, "Top-Down"),
        ] {
            if ui.selectable_label(state.session.stage3d.sweep == sweep, label).clicked() {
                state.session.stage3d.sweep = sweep;
                state.dirty_preview = true;
            }
        }
    });
    if ui.add(egui::Slider::new(&mut state.session.stage3d.progress_01, 0.0..=1.0).text("Camera")).changed() {
        state.dirty_preview = true;
    }
    if ui.add(egui::Slider::new(&mut state.session.stage3d.floor_reflectivity, 0.0..=0.8).text("Reflection")).changed() {
        state.dirty_preview = true;
    }
}

fn draw_voice_controls(ui: &mut Ui, state: &mut CreatorPackUiState) {
    for preset in VoicePreset::all() {
        if ui.selectable_label(state.session.voice_preset == preset, preset.label()).clicked() {
            state.session.voice_preset = preset;
            state.dirty_preview = true;
        }
    }
    if ui.add(egui::Slider::new(&mut state.session.voice_wpm, 85.0..=220.0).text("WPM")).changed() {
        state.dirty_preview = true;
    }
    if ui.button("Recalculate Pacing Plan").clicked() {
        let plan = calculate_script_timing(&state.session.voice_script, state.session.voice_preset, state.session.voice_wpm);
        state.status_line = format!("{} lines — total {:.1}s", plan.lines.len(), plan.total_duration_sec);
    }
}

fn draw_comic_controls(ui: &mut Ui, state: &mut CreatorPackUiState) {
    ui.horizontal_wrapped(|ui| {
        for (style, label) in [
            (PanelLayoutStyle::DiagonalAction, "Diagonal"),
            (PanelLayoutStyle::ClassicGrid, "Grid"),
            (PanelLayoutStyle::MangaCascade, "Cascade"),
            (PanelLayoutStyle::HeroSplash, "Splash"),
        ] {
            if ui.selectable_label(state.session.comic.style == style, label).clicked() {
                state.session.comic.style = style;
                state.dirty_preview = true;
            }
        }
    });
    if ui.add(egui::Slider::new(&mut state.session.comic.panel_count, 2..=6).text("Panels")).changed() {
        state.dirty_preview = true;
    }
}

fn draw_music_controls(ui: &mut Ui, state: &mut CreatorPackUiState) {
    ui.horizontal_wrapped(|ui| {
        for (style, label) in [
            (VizStyle::RadialRing, "Radial"),
            (VizStyle::SpectrumBars, "Bars"),
            (VizStyle::MirroredWaveform, "Wave"),
            (VizStyle::DualPulse, "Dual"),
        ] {
            if ui.selectable_label(state.session.music.style == style, label).clicked() {
                state.session.music.style = style;
                state.dirty_preview = true;
            }
        }
    });
    if ui.add(egui::Slider::new(&mut state.session.music.time_sec, 0.0..=4.0).text("Time (s)")).changed() {
        state.dirty_preview = true;
    }
}

fn draw_roughcut_controls(ui: &mut Ui, state: &mut CreatorPackUiState) {
    let look = Look::of(ui);
    ui.label(RichText::new("Aligns multi-take transcripts, strips filler words, and emits CMX-3600 EDL + B-roll markers.").color(look.muted).size(11.0));
    if ui.button("Refresh EDL Preview").clicked() {
        state.dirty_preview = true;
        state.status_line = "Rough-Cut builder ready via creator.roughcut.build".into();
    }
}

fn draw_interactive_controls(ui: &mut Ui, state: &mut CreatorPackUiState, action: &mut Option<CreatorPackAction>) {
    let look = Look::of(ui);
    ui.label(RichText::new(format!("{} interactive nodes configured", state.session.scene.nodes.len())).color(look.muted).size(11.0));
    ui.horizontal(|ui| {
        if ui.button("Export HTML5").clicked() {
            let content = export_scene_html5(&state.session.scene);
            state.status_line = format!("Exported standalone HTML5 ({} bytes)", content.len());
            *action = Some(CreatorPackAction::ExportHtml { filename: "interactive-scene.html".into(), content });
        }
        if ui.button("Export JSON").clicked()
            && let Ok(content) = serde_json::to_string_pretty(&state.session.scene)
        {
            state.status_line = format!("Exported scene JSON ({} bytes)", content.len());
            *action = Some(CreatorPackAction::ExportJson { filename: "interactive-scene.json".into(), content });
        }
    });
}

fn draw_preview_column(ui: &mut Ui, state: &CreatorPackUiState) {
    let look = Look::of(ui);
    let desired = vec2(ui.available_width().max(180.0), 280.0);
    let (rect, _resp) = ui.allocate_exact_size(desired, Sense::hover());
    ui.painter().rect_stroke(rect, CornerRadius::same(2), Stroke::new(1.0, look.rule), egui::StrokeKind::Inside);
    if let Some(tex) = &state.preview_tex {
        let inner = rect.shrink(8.0);
        ui.painter().image(
            tex.id(),
            inner,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }
}
