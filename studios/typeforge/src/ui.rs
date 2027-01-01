//! `egui 0.37` inspector panel for CoCut TypeForge.

use egui::{
    Color32, CornerRadius, Margin, RichText, ScrollArea, Stroke, StrokeKind, TextureHandle,
    TextureOptions, Ui, vec2,
};

use crate::commands::TypeForgeSession;
use crate::interpolate::{compute_optical_kerning, materialize_instance};
use crate::render::{SpecimenConfig, render_glyph_rgba, render_specimen_rgba};
use crate::ttf_writer::write_ttf_bytes;

/// The panel's colours: those of the `egui` visuals the host set, so it matches the window in every brightness.
#[derive(Clone, Copy)]
struct Look {
    /// The text.
    ink: Color32,
    /// Labels and notes.
    muted: Color32,
    /// Hairlines.
    rule: Color32,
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
            accent: v.selection.bg_fill,
        }
    }
}

/// Actions requested by the TypeForge panel for the host application.
#[derive(Clone, Debug)]
pub enum TypeForgeAction {
    ExportTtfBytes { filename: String, bytes: Vec<u8> },
}

/// UI state holding preview textures and session data.
pub struct TypeForgeUiState {
    pub session: TypeForgeSession,
    pub status_line: String,
    dirty: bool,
    specimen_tex: Option<TextureHandle>,
    glyph_tex: Option<TextureHandle>,
}

impl Default for TypeForgeUiState {
    fn default() -> Self {
        Self {
            session: TypeForgeSession::default(),
            status_line: "Ready — adjust Weight / Slant axes or export TrueType (.ttf)".into(),
            dirty: true,
            specimen_tex: None,
            glyph_tex: None,
        }
    }
}

impl TypeForgeUiState {
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    fn refresh_textures(&mut self, ctx: &egui::Context) {
        if !self.dirty && self.specimen_tex.is_some() && self.glyph_tex.is_some() {
            return;
        }
        let spec_cfg = SpecimenConfig {
            text: self.session.specimen_text.clone(),
            width: 560,
            height: 140,
            font_px: 58.0,
            ..SpecimenConfig::default()
        };
        let spec_px = render_specimen_rgba(&self.session.project, &spec_cfg);
        let spec_img = egui::ColorImage::from_rgba_unmultiplied([560, 140], &spec_px);
        self.specimen_tex = Some(ctx.load_texture("tf_specimen", spec_img, TextureOptions::LINEAR));

        let inst = materialize_instance(&self.session.project);
        if let Some(g) = inst.glyphs.get(&self.session.selected_codepoint) {
            let g_px = render_glyph_rgba(g, self.session.project.meta.units_per_em, 200, 200);
            let g_img = egui::ColorImage::from_rgba_unmultiplied([200, 200], &g_px);
            self.glyph_tex = Some(ctx.load_texture("tf_glyph", g_img, TextureOptions::LINEAR));
        }
        self.dirty = false;
    }
}

/// Draw the TypeForge studio panel inside any `egui::Ui`.
pub fn show_typeforge_panel(ui: &mut Ui, state: &mut TypeForgeUiState) -> Option<TypeForgeAction> {
    let look = Look::of(ui);
    let mut action = None;
    let _kb_free = !ui.ctx().egui_wants_keyboard_input();
    state.refresh_textures(ui.ctx());

    egui::Frame::new()
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            action = show_header(ui, state);
            ui.add_space(8.0);
            show_controls(ui, state);
            ui.add_space(8.0);
            show_previews(ui, state);
            ui.add_space(6.0);
            ui.label(RichText::new(&state.status_line).size(11.0).color(look.muted));
        });
    action
}

fn show_header(ui: &mut Ui, state: &mut TypeForgeUiState) -> Option<TypeForgeAction> {
    let look = Look::of(ui);
    let mut action = None;
    ui.horizontal(|ui| {
        ui.label(RichText::new("TYPEFORGE").strong().size(12.0).color(look.ink));
        ui.label(RichText::new(&state.session.project.meta.family_name).size(12.0).color(look.muted));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Export .TTF").clicked() {
                match write_ttf_bytes(&state.session.project) {
                    Ok(bytes) => {
                        let name = format!(
                            "{}.ttf",
                            state.session.project.meta.family_name.replace(' ', "")
                        );
                        state.status_line = format!("Exported {name} ({} bytes)", bytes.len());
                        action = Some(TypeForgeAction::ExportTtfBytes { filename: name, bytes });
                    }
                    Err(err) => state.status_line = format!("Export error: {err}"),
                }
            }
            if ui.button("Auto Kern").clicked() {
                let inst = materialize_instance(&state.session.project);
                let pairs = compute_optical_kerning(&inst, 84.0, 720.0);
                state.status_line = format!("Computed {} optical kerning pairs", pairs.len());
                state.session.project.kerning = pairs;
                state.dirty = true;
            }
        });
    });
    action
}

fn show_controls(ui: &mut Ui, state: &mut TypeForgeUiState) {
    let look = Look::of(ui);
    egui::Frame::new()
        .corner_radius(CornerRadius::same(2))
        .stroke(Stroke::new(1.0, look.rule))
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            let mut changed = false;
            ui.horizontal(|ui| {
                ui.label(RichText::new("Specimen:").color(look.muted).size(11.5));
                changed |= ui.text_edit_singleline(&mut state.session.specimen_text).changed();
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                changed |= ui
                    .add(egui::Slider::new(&mut state.session.project.weight, 100.0..=900.0).text("Weight"))
                    .changed();
                changed |= ui
                    .add(egui::Slider::new(&mut state.session.project.slant_deg, -15.0..=15.0).text("Slant°"))
                    .changed();
                let mut trk = state.session.project.tracking as f32;
                if ui.add(egui::Slider::new(&mut trk, -60.0..=160.0).text("Tracking")).changed() {
                    state.session.project.tracking = trk.round() as i16;
                    changed = true;
                }
            });
            if changed {
                state.dirty = true;
            }
        });
}

fn show_previews(ui: &mut Ui, state: &mut TypeForgeUiState) {
    let look = Look::of(ui);
    if let Some(tex) = &state.specimen_tex {
        egui::Frame::new()
            .corner_radius(CornerRadius::same(2))
            .stroke(Stroke::new(1.0, look.rule))
            .inner_margin(Margin::same(6))
            .show(ui, |ui| {
                ui.image((tex.id(), vec2(ui.available_width().min(560.0), 130.0)));
            });
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if let Some(tex) = &state.glyph_tex {
            let (rect, _) = ui.allocate_exact_size(vec2(160.0, 160.0), egui::Sense::hover());
            ui.painter().rect_stroke(rect, CornerRadius::same(2), Stroke::new(1.0, look.accent), StrokeKind::Inside);
            ui.painter().image(
                tex.id(),
                rect.shrink(2.0),
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        ui.add_space(8.0);
        ScrollArea::vertical()
            .id_salt("tf_glyph_grid")
            .max_height(160.0)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let cps: Vec<u32> = state.session.project.light_master.glyphs.keys().copied().collect();
                    for cp in cps {
                        let label = char::from_u32(cp).map_or_else(|| format!("{cp:X}"), |c| c.to_string());
                        let selected = state.session.selected_codepoint == cp;
                        if ui.selectable_label(selected, label).clicked() {
                            state.session.selected_codepoint = cp;
                            state.dirty = true;
                        }
                    }
                });
            });
    });
}
