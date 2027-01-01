//! `egui 0.37` browser panel for CoCut AssetVault.

use egui::{
    Color32, ColorImage, CornerRadius, Margin, RichText, ScrollArea, Stroke, TextureHandle,
    TextureOptions, Ui, vec2,
};

use crate::catalog::{AssetCategory, AssetOutputKind};
use crate::commands::{AssetVaultSession, render_preview_rgba};

/// The panel's colours: those of the `egui` visuals the host set, so it matches the window in every brightness.
#[derive(Clone, Copy)]
struct Look {
    /// The text.
    ink: Color32,
    /// Labels and notes.
    muted: Color32,
    /// Hairlines.
    rule: Color32,
}

impl Look {
    fn of(ui: &Ui) -> Self {
        let v = ui.visuals();
        Self {
            ink: v.widgets.inactive.fg_stroke.color,
            muted: v.widgets.noninteractive.fg_stroke.color,
            rule: v.widgets.noninteractive.bg_stroke.color,
        }
    }
}

/// UI state for the built-in Asset Vault browser.
pub struct AssetVaultUiState {
    pub session: AssetVaultSession,
    pub category_filter: Option<AssetCategory>,
    pub status_line: String,
    dirty: bool,
    preview_tex: Option<TextureHandle>,
}

impl Default for AssetVaultUiState {
    fn default() -> Self {
        Self {
            session: AssetVaultSession::default(),
            category_filter: None,
            status_line: "Zero-network procedural vault ready".into(),
            dirty: true,
            preview_tex: None,
        }
    }
}

impl AssetVaultUiState {
    fn refresh_preview(&mut self, ctx: &egui::Context) {
        if !self.dirty && self.preview_tex.is_some() {
            return;
        }
        let (w, h, px) = render_preview_rgba(&self.session, 320, 180);
        let img = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px);
        self.preview_tex = Some(ctx.load_texture("av_preview", img, TextureOptions::LINEAR));
        self.dirty = false;
    }
}

/// Draw the AssetVault studio panel inside any `egui::Ui`.
pub fn show_assetvault_panel(ui: &mut Ui, state: &mut AssetVaultUiState) {
    let look = Look::of(ui);
    let _kb_free = !ui.ctx().egui_wants_keyboard_input();
    state.refresh_preview(ui.ctx());

    egui::Frame::new()
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            ui.label(RichText::new("ASSET VAULT").strong().size(12.0).color(look.ink));
            ui.add_space(6.0);
            show_filters(ui, state);
            ui.add_space(8.0);
            show_body(ui, state);
            ui.add_space(6.0);
            ui.label(RichText::new(&state.status_line).size(11.0).color(look.muted));
        });
}

fn show_filters(ui: &mut Ui, state: &mut AssetVaultUiState) {
    let look = Look::of(ui);
    egui::Frame::new()
        .corner_radius(CornerRadius::same(2))
        .stroke(Stroke::new(1.0, look.rule))
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Search:").size(11.5).color(look.muted));
                ui.text_edit_singleline(&mut state.session.search_query);
            });
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if ui.selectable_label(state.category_filter.is_none(), "All").clicked() {
                    state.category_filter = None;
                }
                for cat in AssetCategory::all() {
                    if ui.selectable_label(state.category_filter == Some(cat), cat.label()).clicked() {
                        state.category_filter = Some(cat);
                    }
                }
            });
        });
}

fn show_body(ui: &mut Ui, state: &mut AssetVaultUiState) {
    let mut picked: Option<(String, String)> = None;
    ui.horizontal(|ui| {
        ScrollArea::vertical()
            .id_salt("av_list_scroll")
            .max_height(210.0)
            .max_width(280.0)
            .show(ui, |ui| {
                let hits = state.session.catalog.search(&state.session.search_query, state.category_filter);
                for item in hits {
                    let badge = match item.output_kind {
                        AssetOutputKind::RgbaOverlay => "RGBA",
                        AssetOutputKind::SvgVector => "SVG",
                        AssetOutputKind::AudioWav48k => "48k",
                    };
                    let sel = state.session.selected_id == item.id;
                    let label = format!("[{badge}] {}", item.name);
                    if ui.selectable_label(sel, label).clicked() {
                        picked = Some((item.id.clone(), item.name.clone()));
                    }
                }
            });
        ui.add_space(8.0);
        ui.vertical(|ui| {
            if let Some(tex) = &state.preview_tex {
                ui.image((tex.id(), vec2(260.0, 146.0)));
            }
            let mut changed = false;
            changed |= ui
                .add(egui::Slider::new(&mut state.session.intensity, 0.1..=1.4).text("Intensity"))
                .changed();
            changed |= ui
                .add(egui::Slider::new(&mut state.session.progress, 0.0..=1.0).text("Progress"))
                .changed();
            if changed {
                state.dirty = true;
            }
        });
    });
    if let Some((id, name)) = picked {
        state.session.selected_id = id;
        state.status_line = format!("Selected: {name}");
        state.dirty = true;
    }
}
