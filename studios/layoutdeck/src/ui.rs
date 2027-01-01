//! Pro minimalist Dark Studio `egui` UI for CoCut Layout & Deck.
//!
//! Designed for zero clipped chrome on 1280x720 and larger displays:
//! - Top compact action bar (document preset, zoom, guide toggles, Present, Export PDF, Turn into Video)
//! - Left Page/Slide thumbnail filmstrip with visual frame previews and active highlight
//! - Center dark pasteboard canvas with bleed/trim/margin/column guides & live Magic Move preview
//! - Right tabbed inspector (Typography, Master Pages, Print Preflight, Deck & Video Player)
//! - Bottom status bar with page counter, live status feedback, and preflight badge

use egui::{
    Align, Align2, Color32, CornerRadius, FontId, Key, Layout, Margin, Pos2, Rect, RichText, Sense,
    Stroke, StrokeKind, pos2, vec2,
};

use crate::document::{
    ChartFrameData, ColorRgba, Frame, FrameKind, LayoutDocument, PagePreset, RectF, ShapeKind,
    SlideTransition, TextAlign, TransitionEasing, finite_or,
};
use crate::magic_move::interpolate_magic_move;
use crate::preflight_pdf::{
    PdfExportOptions, PreflightReport, PreflightSeverity, export_pdf_bytes, run_preflight,
};
use crate::text_flow::layout_text_in_frame;
use crate::video_bridge::{EditTimelinePlan, VideoExportConfig, build_video_timeline_plan};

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
    /// Warnings.
    warn: Color32,
    /// Errors.
    error: Color32,
    /// Header and status strips, and the side columns.
    bar: Color32,
    /// The ground around the page: a step darker than the panels.
    pasteboard: Color32,
}

impl Look {
    fn of(ui: &egui::Ui) -> Self {
        let v = ui.visuals();
        Self {
            ink: v.widgets.inactive.fg_stroke.color,
            muted: v.widgets.noninteractive.fg_stroke.color,
            rule: v.widgets.noninteractive.bg_stroke.color,
            field: v.extreme_bg_color,
            accent: v.selection.bg_fill,
            on_accent: v.selection.stroke.color,
            warn: v.warn_fg_color,
            error: v.error_fg_color,
            bar: v.panel_fill,
            pasteboard: v.panel_fill.lerp_to_gamma(Color32::BLACK, if v.dark_mode { 0.4 } else { 0.15 }),
        }
    }
}
const ACCENT_OK: Color32 = Color32::from_rgb(0x58, 0x94, 0x7b);
/// The marks drawn on the page itself, whose paper the host's theme does not change.
const PAGE_RULE: Color32 = Color32::from_rgb(0x32, 0x36, 0x40);
const PAGE_ERROR: Color32 = Color32::from_rgb(0xd9, 0x5b, 0x5b);
const GUIDE_BLEED: Color32 = Color32::from_rgb(0xc8, 0x5a, 0x72);
const GUIDE_MARGIN: Color32 = Color32::from_rgb(0x5b, 0x7f, 0xb8);
const GUIDE_COLUMN: Color32 = Color32::from_rgba_premultiplied(76, 130, 201, 42);

/// Right-hand inspector tab selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InspectorTab {
    #[default]
    Typography,
    Masters,
    Preflight,
    DeckVideo,
}

impl InspectorTab {
    const ALL: [Self; 4] = [Self::Typography, Self::Masters, Self::Preflight, Self::DeckVideo];

    const fn label(self) -> &'static str {
        match self {
            Self::Typography => "Type",
            Self::Masters => "Masters",
            Self::Preflight => "Preflight",
            Self::DeckVideo => "Deck",
        }
    }

    const fn tooltip(self) -> &'static str {
        match self {
            Self::Typography => "Typography Inspector — Edit frame geometry, multi-column settings, text content, and Paragraph Styles",
            Self::Masters => "Master Pages & Presets — Assign inherited Master Pages, headers/footers, column grids, and page presets",
            Self::Preflight => "Print Preflight — Run press audit for missing fonts, text overflow, image DPI, bleed/trim, and CMYK ink",
            Self::DeckVideo => "Deck & Video Bridge — Scrub Magic Move morphs, edit speaker notes, and build Edit video timelines",
        }
    }
}

/// Interactive UI state for the CoCut Layout & Deck studio.
pub struct LayoutDeckUi {
    pub doc: LayoutDocument,
    pub selected_page: usize,
    pub selected_frame_id: Option<String>,
    pub inspector_tab: InspectorTab,
    pub show_bleed: bool,
    pub show_margins: bool,
    pub show_columns: bool,
    pub zoom: f32,
    pub presentation_playing: bool,
    pub magic_move_t: f32,
    pub include_crop_marks: bool,
    pub last_preflight: Option<PreflightReport>,
    pub last_pdf_bytes: Option<Vec<u8>>,
    pub last_video_plan: Option<EditTimelinePlan>,
    pub status_message: String,
}

impl Default for LayoutDeckUi {
    fn default() -> Self {
        Self::new(LayoutDocument::sample_pitch_deck("CoCut Brand & Launch Deck"))
    }
}

impl LayoutDeckUi {
    /// Construct a Dark Studio UI session backed by `doc`.
    pub fn new(doc: LayoutDocument) -> Self {
        let first_frame = doc
            .pages
            .first()
            .and_then(|p| p.frames.first())
            .map(|f| f.id.clone());
        Self {
            doc,
            selected_page: 0,
            selected_frame_id: first_frame,
            inspector_tab: InspectorTab::Typography,
            show_bleed: true,
            show_margins: true,
            show_columns: true,
            zoom: 1.0,
            presentation_playing: false,
            magic_move_t: 0.0,
            include_crop_marks: true,
            last_preflight: None,
            last_pdf_bytes: None,
            last_video_plan: None,
            status_message: "Ready — Space: Present, Left/Right: Slides, G: Guides, Ctrl+P: Preflight, Ctrl+E: PDF".into(),
        }
    }

    /// Render the Layout & Deck studio inside any `egui::Ui` viewport.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        self.show_in_ui(ui);
    }

    /// Render the studio inside an embedded host `egui::Ui` with deterministic zero-clipping layout.
    pub fn show_in_ui(&mut self, ui: &mut egui::Ui) {
        let look = Look::of(ui);
        self.handle_shortcuts(ui.ctx());
        self.clamp_selection();
        self.advance_presentation(ui.ctx());

        let full = ui.available_rect_before_wrap();
        if full.width() < 80.0 || full.height() < 80.0 {
            return;
        }
        ui.painter().rect_filled(full, 0.0, look.pasteboard);

        let top_h = 36.0_f32.min(full.height() * 0.2);
        let status_h = 28.0_f32.min(full.height() * 0.15);
        let body_top = full.top() + top_h;
        let body_bottom = (full.bottom() - status_h).max(body_top + 40.0);

        let left_w = (full.width() * 0.15).clamp(152.0, 200.0).min((full.width() * 0.25).max(80.0));
        let right_w = (full.width() * 0.22).clamp(228.0, 286.0).min((full.width() * 0.32).max(120.0));

        let top_rect = Rect::from_min_max(full.min, pos2(full.right(), body_top));
        let status_rect = Rect::from_min_max(pos2(full.left(), body_bottom), full.max);
        let left_rect = Rect::from_min_max(pos2(full.left(), body_top), pos2(full.left() + left_w, body_bottom));
        let right_rect = Rect::from_min_max(pos2(full.right() - right_w, body_top), pos2(full.right(), body_bottom));
        let canvas_rect = Rect::from_min_max(pos2(left_rect.right(), body_top), pos2(right_rect.left(), body_bottom));

        // Top toolbar
        ui.painter().rect_filled(top_rect, 0.0, look.bar);
        ui.painter().hline(top_rect.x_range(), top_rect.bottom(), Stroke::new(1.0, look.rule));
        let mut top_ui = child_ui(ui, top_rect.shrink2(vec2(10.0, 5.0)), "layoutdeck.topbar");
        self.draw_top_bar(&mut top_ui);

        // Left filmstrip
        ui.painter().rect_filled(left_rect, 0.0, look.bar);
        ui.painter().vline(left_rect.right(), left_rect.y_range(), Stroke::new(1.0, look.rule));
        let mut left_ui = child_ui(ui, left_rect.shrink2(vec2(8.0, 8.0)), "layoutdeck.filmstrip");
        self.draw_filmstrip(&mut left_ui);

        // Right inspector
        ui.painter().rect_filled(right_rect, 0.0, look.bar);
        ui.painter().vline(right_rect.left(), right_rect.y_range(), Stroke::new(1.0, look.rule));
        let mut right_ui = child_ui(ui, right_rect.shrink2(vec2(10.0, 8.0)), "layoutdeck.inspector");
        self.draw_inspector(&mut right_ui);

        // Center canvas
        if canvas_rect.width() > 32.0 && canvas_rect.height() > 32.0 {
            let mut canvas_ui = child_ui(ui, canvas_rect.shrink(6.0), "layoutdeck.canvas");
            self.draw_canvas(&mut canvas_ui);
        }

        // Bottom status bar
        ui.painter().rect_filled(status_rect, 0.0, look.bar);
        ui.painter().hline(status_rect.x_range(), status_rect.top(), Stroke::new(1.0, look.rule));
        let mut status_ui = child_ui(ui, status_rect.shrink2(vec2(10.0, 4.0)), "layoutdeck.statusbar");
        self.draw_status_bar(&mut status_ui);
    }

    fn clamp_selection(&mut self) {
        if self.doc.pages.is_empty() {
            self.selected_page = 0;
            self.selected_frame_id = None;
        } else if self.selected_page >= self.doc.pages.len() {
            self.selected_page = self.doc.pages.len() - 1;
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        ctx.input(|i| {
            if i.key_pressed(Key::Space) {
                self.presentation_playing = !self.presentation_playing;
                self.status_message = if self.presentation_playing {
                    "Playing presentation transition preview".into()
                } else {
                    "Presentation preview paused".into()
                };
            }
            if i.key_pressed(Key::ArrowRight) && self.selected_page + 1 < self.doc.pages.len() {
                self.selected_page += 1;
                self.magic_move_t = 0.0;
            }
            if i.key_pressed(Key::ArrowLeft) && self.selected_page > 0 {
                self.selected_page -= 1;
                self.magic_move_t = 0.0;
            }
            if i.key_pressed(Key::G) {
                let next = !self.show_margins;
                self.show_margins = next;
                self.show_columns = next;
            }
            if i.modifiers.shift && !i.modifiers.command && i.key_pressed(Key::N) {
                let idx = self.doc.add_slide(
                    format!("Slide {}", self.doc.pages.len() + 1),
                    Some("New Section"),
                    None,
                    None,
                );
                self.selected_page = idx;
                self.magic_move_t = 0.0;
                self.status_message = format!("Added page {}", idx + 1);
            }
            if i.modifiers.command && i.key_pressed(Key::P) {
                self.trigger_preflight();
            }
            if i.modifiers.command && i.key_pressed(Key::E) {
                self.trigger_export_pdf();
            }
        });
    }

    fn advance_presentation(&mut self, ctx: &egui::Context) {
        if !self.presentation_playing {
            return;
        }
        let dt = ctx.input(|i| i.stable_dt).clamp(0.001, 0.1);
        self.magic_move_t += dt * 0.9;
        if self.magic_move_t >= 1.0 {
            if self.selected_page + 1 < self.doc.pages.len() {
                self.selected_page += 1;
                self.magic_move_t = 0.0;
            } else {
                self.magic_move_t = 0.0;
                self.presentation_playing = false;
                self.status_message = "Presentation preview complete".into();
            }
        }
        ctx.request_repaint();
    }

    fn draw_top_bar(&mut self, ui: &mut egui::Ui) {
        let look = Look::of(ui);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Layout & Deck").strong().color(look.ink).size(12.5));
            ui.separator();

            if ui
                .button(RichText::new(self.doc.preset.label()).color(look.ink).size(11.0))
                .on_hover_text("Document Preset — Click to cycle Print (A4/Letter/Magazine/Poster) and Deck (16:9/9:16) formats")
                .clicked()
            {
                self.cycle_preset();
            }

            if ui
                .small_button("+ Slide")
                .on_hover_text("Add Page / Slide (Shift+N) — Appends a new page inheriting the active Master Page")
                .clicked()
            {
                let idx = self.doc.add_slide(
                    format!("Slide {}", self.doc.pages.len() + 1),
                    Some("New Section"),
                    None,
                    None,
                );
                self.selected_page = idx;
                self.status_message = format!("Added page {}", idx + 1);
            }

            ui.separator();
            toggle_pill(
                ui,
                "Bleed",
                &mut self.show_bleed,
                "Bleed Guide — Displays outer print bleed allowance beyond trim edge",
            );
            toggle_pill(
                ui,
                "Margins",
                &mut self.show_margins,
                "Margin Guides (G) — Displays safe print margin frame",
            );
            toggle_pill(
                ui,
                "Cols",
                &mut self.show_columns,
                "Column Grid (G) — Displays Master Page multi-column layout tracks",
            );

            ui.separator();
            if ui.small_button("-").on_hover_text("Zoom Out — Decreases canvas magnification").clicked() {
                self.zoom = (self.zoom - 0.15).clamp(0.35, 3.0);
            }
            ui.label(RichText::new(format!("{:.0}%", self.zoom * 100.0)).color(look.muted).size(11.0));
            if ui.small_button("+").on_hover_text("Zoom In — Increases canvas magnification").clicked() {
                self.zoom = (self.zoom + 0.15).clamp(0.35, 3.0);
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let video_btn = egui::Button::new(RichText::new("Turn into Video").color(look.on_accent).size(11.0))
                    .fill(look.accent)
                    .corner_radius(CornerRadius::same(2));
                if ui
                    .add(video_btn)
                    .on_hover_text("Turn Deck into Narrated Video — Exports timed slides, Magic Move segments, voiceover cues, and captions for CoCut Edit")
                    .clicked()
                {
                    self.trigger_video_bridge();
                }

                if ui
                    .button(RichText::new("Export PDF").color(look.ink).size(11.0))
                    .on_hover_text("Export Vector PDF 1.4 (Ctrl+E) — Writes multi-page vector PDF with optional bleed and crop marks")
                    .clicked()
                {
                    self.trigger_export_pdf();
                }

                let play_lbl = if self.presentation_playing { "Pause" } else { "Present" };
                if ui
                    .button(RichText::new(play_lbl).color(look.ink).size(11.0))
                    .on_hover_text("Presentation Player (Space) — Plays live Magic Move transitions across slides")
                    .clicked()
                {
                    self.presentation_playing = !self.presentation_playing;
                }
            });
        });
    }

    fn draw_status_bar(&self, ui: &mut egui::Ui) {
        let look = Look::of(ui);
        ui.horizontal_centered(|ui| {
            let page_info = if self.doc.pages.is_empty() {
                "No pages".to_owned()
            } else {
                format!("Page {} / {}", self.selected_page + 1, self.doc.pages.len())
            };
            ui.label(RichText::new(page_info).color(look.ink).size(11.0));
            ui.separator();
            ui.add(egui::Label::new(RichText::new(&self.status_message).color(look.muted).size(11.0)).truncate());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(ref rep) = self.last_preflight {
                    let (txt, col) = if rep.passed {
                        (format!("Preflight OK ({} warn)", rep.warning_count), ACCENT_OK)
                    } else {
                        (format!("Preflight: {} err, {} warn", rep.error_count, rep.warning_count), look.error)
                    };
                    ui.label(RichText::new(txt).color(col).size(11.0));
                }
            });
        });
    }

    fn draw_filmstrip(&mut self, ui: &mut egui::Ui) {
        let look = Look::of(ui);
        ui.horizontal(|ui| {
            ui.label(RichText::new("PAGES & SLIDES").color(look.muted).size(10.5).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .small_button("+")
                    .on_hover_text("Add Page — Creates a new page with the active Master Page")
                    .clicked()
                {
                    let idx = self.doc.add_slide(format!("Page {}", self.doc.pages.len() + 1), None, None, None);
                    self.selected_page = idx;
                }
            });
        });
        ui.add_space(4.0);

        egui::ScrollArea::vertical().id_salt("layoutdeck.filmstrip.scroll").auto_shrink([false, false]).show(ui, |ui| {
            let page_count = self.doc.pages.len();
            for idx in 0..page_count {
                self.draw_thumbnail_card(ui, idx);
                ui.add_space(6.0);
            }
        });
    }

    fn draw_thumbnail_card(&mut self, ui: &mut egui::Ui, idx: usize) {
        let look = Look::of(ui);
        let Some(page) = self.doc.pages.get(idx) else { return };
        let selected = self.selected_page == idx;
        let card_w = (ui.available_width() - 2.0).max(110.0);
        let aspect = (page.height_pt / page.width_pt.max(1.0)).clamp(0.45, 1.5);
        let thumb_h = (card_w * aspect).clamp(52.0, 128.0);
        let total_h = thumb_h + 24.0;

        let (rect, resp) = ui.allocate_exact_size(vec2(card_w, total_h), Sense::click());
        if resp.clicked() {
            self.selected_page = idx;
            self.magic_move_t = 0.0;
        }

        let border_col = if selected { look.accent } else { look.rule };
        ui.painter().rect_filled(rect, CornerRadius::same(2), look.field);
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(2),
            Stroke::new(if selected { 1.5 } else { 1.0 }, border_col),
            StrokeKind::Inside,
        );

        let preview_rect = Rect::from_min_size(rect.min + vec2(6.0, 6.0), vec2(card_w - 12.0, thumb_h - 6.0));
        let bg = to_color32(self.doc.effective_page_background(idx));
        ui.painter().rect_filled(preview_rect, CornerRadius::same(2), bg);

        let sx = preview_rect.width() / page.width_pt.max(1.0);
        let sy = preview_rect.height() / page.height_pt.max(1.0);
        for f in &page.frames {
            if !f.visible {
                continue;
            }
            let b = f.bounds.sanitized();
            let fr = Rect::from_min_size(
                preview_rect.min + vec2(b.x * sx, b.y * sy),
                vec2((b.width * sx).max(2.0), (b.height * sy).max(2.0)),
            );
            let col = match &f.kind {
                FrameKind::Text(_) => Color32::from_rgba_premultiplied(200, 206, 218, 120),
                _ => to_color32(f.primary_color()),
            };
            ui.painter().rect_filled(fr, 1.0, col);
        }

        let label = format!("{}. {}", idx + 1, page.name);
        let label_clip = Rect::from_min_max(pos2(rect.left() + 6.0, rect.bottom() - 22.0), pos2(rect.right() - 6.0, rect.bottom() - 4.0));
        ui.painter().with_clip_rect(label_clip).text(
            pos2(rect.left() + 7.0, rect.bottom() - 14.0),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(10.5),
            if selected { look.ink } else { look.muted },
        );
    }

    fn draw_canvas(&mut self, ui: &mut egui::Ui) {
        let look = Look::of(ui);
        let avail = ui.available_rect_before_wrap();
        let (rect, resp) = ui.allocate_exact_size(avail.size(), Sense::click());
        let painter = ui.painter().clone();
        painter.rect_filled(rect, 0.0, look.pasteboard);

        let Some(page) = self.doc.pages.get(self.selected_page) else {
            painter.text(rect.center(), Align2::CENTER_CENTER, "No pages in document", FontId::proportional(14.0), look.muted);
            return;
        };

        let (page_w, page_h, bg_col, frames) = self.resolve_active_canvas_scene(page.width_pt, page.height_pt);

        let pad = 24.0;
        let fit_scale = ((rect.width() - pad * 2.0) / page_w.max(1.0))
            .min((rect.height() - pad * 2.0) / page_h.max(1.0))
            .clamp(0.1, 3.0);
        let scale = fit_scale * self.zoom;
        let draw_size = vec2(page_w * scale, page_h * scale);
        let page_rect = Rect::from_center_size(rect.center(), draw_size);

        painter.rect_filled(page_rect.translate(vec2(0.0, 4.0)), 2.0, Color32::from_rgba_premultiplied(0, 0, 0, 95));
        painter.rect_filled(page_rect, 1.0, to_color32(bg_col));
        painter.rect_stroke(page_rect, 1.0, Stroke::new(1.0, look.rule), StrokeKind::Outside);

        if self.show_bleed && self.doc.bleed_pt > 0.0 {
            let b_px = self.doc.bleed_pt * scale;
            painter.rect_stroke(page_rect.expand(b_px), 0.0, Stroke::new(1.0, GUIDE_BLEED), StrokeKind::Outside);
        }

        if self.show_margins || self.show_columns {
            self.draw_canvas_guides(&painter, page_rect, scale);
        }

        let mut clicked_frame: Option<String> = None;
        for frame in &frames {
            let fr = doc_to_screen_rect(page_rect.min, frame.bounds, scale);
            draw_frame_on_canvas(&self.doc, &painter, frame, fr, scale);
            if self.selected_frame_id.as_deref() == Some(frame.id.as_str()) {
                painter.rect_stroke(fr, 1.0, Stroke::new(1.5, look.accent), StrokeKind::Outside);
            }
            if resp.clicked() {
                if let Some(pos) = resp.interact_pointer_pos() {
                    if fr.contains(pos) && !frame.locked {
                        clicked_frame = Some(frame.id.clone());
                    }
                }
            }
        }
        if let Some(fid) = clicked_frame {
            self.selected_frame_id = Some(fid);
        }
    }

    fn resolve_active_canvas_scene(&self, page_w: f32, page_h: f32) -> (f32, f32, ColorRgba, Vec<Frame>) {
        if self.magic_move_t > 0.001 && self.selected_page + 1 < self.doc.pages.len() {
            let easing = match self.doc.pages[self.selected_page].transition {
                SlideTransition::MagicMove { easing, .. } => easing,
                _ => TransitionEasing::EaseInOutCubic,
            };
            if let Ok(mm) = interpolate_magic_move(&self.doc, self.selected_page, self.selected_page + 1, self.magic_move_t, easing) {
                return (mm.width_pt, mm.height_pt, mm.background, mm.frames);
            }
        }
        (
            page_w,
            page_h,
            self.doc.effective_page_background(self.selected_page),
            self.doc.resolve_page_frames(self.selected_page),
        )
    }

    fn draw_canvas_guides(&self, painter: &egui::Painter, page_rect: Rect, scale: f32) {
        let (margins, _) = self.doc.effective_page_guides(self.selected_page);
        if self.show_margins {
            let mr = Rect::from_min_max(
                pos2(page_rect.left() + margins.left * scale, page_rect.top() + margins.top * scale),
                pos2(page_rect.right() - margins.right * scale, page_rect.bottom() - margins.bottom * scale),
            );
            if mr.is_positive() {
                painter.rect_stroke(mr, 0.0, Stroke::new(1.0, GUIDE_MARGIN), StrokeKind::Inside);
            }
        }
        if self.show_columns {
            for col in self.doc.page_column_rects(self.selected_page) {
                let sr = doc_to_screen_rect(page_rect.min, col, scale);
                painter.rect_filled(sr, 0.0, GUIDE_COLUMN);
            }
        }
    }

    fn draw_inspector(&mut self, ui: &mut egui::Ui) {
        let look = Look::of(ui);
        ui.horizontal(|ui| {
            for tab in InspectorTab::ALL {
                let active = self.inspector_tab == tab;
                let fill = if active { look.accent } else { look.field };
                let btn = egui::Button::new(RichText::new(tab.label()).color(if active { look.on_accent } else { look.ink }).size(11.0))
                    .fill(fill)
                    .corner_radius(CornerRadius::same(2));
                if ui.add(btn).on_hover_text(tab.tooltip()).clicked() {
                    self.inspector_tab = tab;
                }
            }
        });
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(4.0);

        egui::ScrollArea::vertical().id_salt("layoutdeck.inspector.scroll").auto_shrink([false, false]).show(ui, |ui| {
            match self.inspector_tab {
                InspectorTab::Typography => self.draw_typography_tab(ui),
                InspectorTab::Masters => self.draw_masters_tab(ui),
                InspectorTab::Preflight => self.draw_preflight_tab(ui),
                InspectorTab::DeckVideo => self.draw_deck_video_tab(ui),
            }
        });
    }

    fn draw_typography_tab(&mut self, ui: &mut egui::Ui) {
        let look = Look::of(ui);
        ui.label(RichText::new("FRAME & TYPOGRAPHY").color(look.muted).size(10.5).strong());
        ui.add_space(4.0);
        let Some(page) = self.doc.pages.get_mut(self.selected_page) else { return };
        let frame_opt = match self.selected_frame_id.as_deref() {
            Some(fid) => page.frames.iter_mut().find(|f| f.id == fid),
            None => page.frames.first_mut(),
        };
        let Some(frame) = frame_opt else {
            ui.label(RichText::new("Select a frame on the canvas to inspect.").color(look.muted).size(11.5));
            return;
        };

        ui.label(RichText::new(&frame.name).color(look.ink).strong().size(12.0));
        ui.horizontal(|ui| {
            ui.label(RichText::new("X").color(look.muted).size(11.0));
            ui.add(egui::DragValue::new(&mut frame.bounds.x).speed(1.0).range(-200.0..=5000.0));
            ui.label(RichText::new("Y").color(look.muted).size(11.0));
            ui.add(egui::DragValue::new(&mut frame.bounds.y).speed(1.0).range(-200.0..=5000.0));
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new("W").color(look.muted).size(11.0));
            ui.add(egui::DragValue::new(&mut frame.bounds.width).speed(1.0).range(8.0..=5000.0));
            ui.label(RichText::new("H").color(look.muted).size(11.0));
            ui.add(egui::DragValue::new(&mut frame.bounds.height).speed(1.0).range(8.0..=5000.0));
        });

        if let FrameKind::Text(ref mut td) = frame.kind {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Columns").color(look.muted).size(11.0));
                ui.add(egui::DragValue::new(&mut td.columns).range(1..=6));
            });
            if td.overflow {
                ui.label(RichText::new("Overflow Warning: text exceeds frame bounds").color(look.error).size(11.0));
            }
            ui.add_space(4.0);
            ui.add(egui::TextEdit::multiline(&mut td.text).desired_rows(5).desired_width(f32::INFINITY));
        }

        ui.add_space(8.0);
        ui.separator();
        ui.label(RichText::new("PARAGRAPH STYLES").color(look.muted).size(10.5).strong());
        for style in &mut self.doc.paragraph_styles {
            ui.horizontal(|ui| {
                ui.label(RichText::new(&style.name).color(look.ink).size(11.0));
                ui.add(egui::DragValue::new(&mut style.character.font_size_pt).speed(0.5).range(6.0..=96.0).suffix("pt"));
                let align_lbl = match style.align {
                    TextAlign::Left => "L",
                    TextAlign::Center => "C",
                    TextAlign::Right => "R",
                    TextAlign::Justify => "J",
                };
                if ui.small_button(align_lbl).on_hover_text("Cycle paragraph text alignment").clicked() {
                    style.align = match style.align {
                        TextAlign::Left => TextAlign::Center,
                        TextAlign::Center => TextAlign::Right,
                        TextAlign::Right => TextAlign::Justify,
                        TextAlign::Justify => TextAlign::Left,
                    };
                }
            });
        }
    }

    fn draw_masters_tab(&mut self, ui: &mut egui::Ui) {
        let look = Look::of(ui);
        ui.label(RichText::new("MASTER PAGE ASSIGNMENT").color(look.muted).size(10.5).strong());
        ui.add_space(4.0);
        let active_master = self.doc.pages.get(self.selected_page).and_then(|p| p.master_id.clone());
        let master_ids: Vec<(String, String)> = self.doc.masters.iter().map(|m| (m.id.clone(), m.name.clone())).collect();

        for (mid, mname) in &master_ids {
            let is_cur = active_master.as_deref() == Some(mid.as_str());
            if ui
                .selectable_label(is_cur, RichText::new(mname).color(look.ink).size(11.5))
                .on_hover_text("Apply Master Page — Inherits headers, footers, {page}/{total} numbers, margins, and columns")
                .clicked()
            {
                let _ = self.doc.apply_master(self.selected_page, Some(mid));
                self.status_message = format!("Applied master `{mname}` to page {}", self.selected_page + 1);
            }
        }
        if ui
            .selectable_label(active_master.is_none(), RichText::new("None (Detached)").color(look.muted).size(11.5))
            .clicked()
        {
            let _ = self.doc.apply_master(self.selected_page, None);
        }

        if let Some(mid) = active_master.as_deref() {
            if let Some(master) = self.doc.masters.iter_mut().find(|m| m.id == mid) {
                ui.add_space(8.0);
                ui.separator();
                ui.label(RichText::new("MASTER GUIDES & TOKENS").color(look.muted).size(10.5).strong());
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Cols").color(look.muted).size(11.0));
                    ui.add(egui::DragValue::new(&mut master.columns.count).range(1..=12));
                    ui.label(RichText::new("Gutter").color(look.muted).size(11.0));
                    ui.add(egui::DragValue::new(&mut master.columns.gutter_pt).range(0.0..=72.0).suffix("pt"));
                });
                let mut footer = master.footer_text.clone().unwrap_or_default();
                ui.label(RichText::new("Footer ({page}, {total}, {title})").color(look.muted).size(10.5));
                if ui.add(egui::TextEdit::singleline(&mut footer).desired_width(f32::INFINITY)).changed() {
                    master.footer_text = if footer.trim().is_empty() { None } else { Some(footer) };
                }
            }
        }

        ui.add_space(8.0);
        ui.separator();
        ui.label(RichText::new("DOCUMENT PRESETS").color(look.muted).size(10.5).strong());
        for preset in PagePreset::ALL_NAMED {
            if ui.selectable_label(self.doc.preset == preset, RichText::new(preset.label()).color(look.ink).size(11.0)).clicked() {
                self.apply_preset(preset);
            }
        }
    }

    fn draw_preflight_tab(&mut self, ui: &mut egui::Ui) {
        let look = Look::of(ui);
        ui.horizontal(|ui| {
            if ui
                .button(RichText::new("Run Preflight").color(look.ink).size(11.5))
                .on_hover_text("Run Print Preflight (Ctrl+P) — Checks missing fonts, text overflow, image DPI < 300, bleed/trim safety, and CMYK ink coverage")
                .clicked()
            {
                self.trigger_preflight();
            }
            ui.checkbox(&mut self.include_crop_marks, RichText::new("Crop Marks").color(look.muted).size(11.0));
        });
        ui.add_space(6.0);

        let Some(ref rep) = self.last_preflight else {
            ui.label(RichText::new("Click Run Preflight to audit print readiness.").color(look.muted).size(11.0));
            return;
        };

        let status_col = if rep.passed { ACCENT_OK } else { look.error };
        ui.label(
            RichText::new(format!(
                "{} — {} errors, {} warnings",
                if rep.passed { "READY FOR PRESS" } else { "ACTION REQUIRED" },
                rep.error_count,
                rep.warning_count
            ))
            .color(status_col)
            .strong()
            .size(11.5),
        );
        ui.label(RichText::new(format!("Peak CMYK Ink Coverage: {:.0}%", rep.max_ink_coverage_pct)).color(look.muted).size(11.0));
        ui.add_space(6.0);

        for issue in &rep.issues {
            let sev_col = match issue.severity {
                PreflightSeverity::Error => look.error,
                PreflightSeverity::Warning => look.warn,
                PreflightSeverity::Info => look.accent,
            };
            egui::Frame::new()
                .fill(look.field)
                .inner_margin(Margin::same(6))
                .corner_radius(CornerRadius::same(2))
                .stroke(Stroke::new(1.0, look.rule))
                .show(ui, |ui| {
                    ui.label(RichText::new(&issue.message).color(sev_col).size(11.0));
                    ui.label(RichText::new(&issue.suggestion).color(look.muted).size(10.0));
                });
            ui.add_space(4.0);
        }
    }

    fn draw_deck_video_tab(&mut self, ui: &mut egui::Ui) {
        let look = Look::of(ui);
        ui.label(RichText::new("MAGIC MOVE & SPEAKER NOTES").color(look.muted).size(10.5).strong());
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Morph").color(look.muted).size(11.0));
            ui.add(egui::Slider::new(&mut self.magic_move_t, 0.0..=1.0).show_value(true));
        });

        if let Some(page) = self.doc.pages.get_mut(self.selected_page) {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Hold Duration").color(look.muted).size(11.0));
                ui.add(egui::DragValue::new(&mut page.duration_sec).speed(0.25).range(1.0..=120.0).suffix("s"));
            });
            ui.add_space(4.0);
            ui.label(RichText::new("Speaker Notes (Voiceover Script)").color(look.muted).size(10.5));
            ui.add(egui::TextEdit::multiline(&mut page.speaker_notes).desired_rows(5).desired_width(f32::INFINITY));
        }

        ui.add_space(8.0);
        if ui
            .button(RichText::new("Build Narrated Video Plan").color(look.ink).size(11.5))
            .on_hover_text("Compile timed slides, Magic Move segments, and voiceover cues for CoCut Edit")
            .clicked()
        {
            self.trigger_video_bridge();
        }

        if let Some(ref plan) = self.last_video_plan {
            ui.add_space(6.0);
            ui.label(
                RichText::new(format!(
                    "Edit Plan Ready: {:.1}s ({} slides, {} transitions, {} VO cues)",
                    plan.total_duration_sec,
                    plan.slide_segments.len(),
                    plan.transition_segments.len(),
                    plan.voiceover_cues.len()
                ))
                .color(ACCENT_OK)
                .size(11.0),
            );
        }
    }

    fn cycle_preset(&mut self) {
        let cur = PagePreset::ALL_NAMED
            .iter()
            .position(|&p| p == self.doc.preset)
            .unwrap_or(0);
        let next = PagePreset::ALL_NAMED[(cur + 1) % PagePreset::ALL_NAMED.len()];
        self.apply_preset(next);
    }

    fn apply_preset(&mut self, preset: PagePreset) {
        self.doc.preset = preset;
        self.doc.bleed_pt = preset.default_bleed_pt();
        let (w, h) = preset.dimensions_pt();
        for page in &mut self.doc.pages {
            page.width_pt = w;
            page.height_pt = h;
        }
        self.status_message = format!("Switched document preset to {}", preset.label());
    }

    fn trigger_preflight(&mut self) {
        let report = run_preflight(&self.doc);
        self.status_message = if report.passed {
            format!("Preflight passed ({} warnings)", report.warning_count)
        } else {
            format!("Preflight flagged {} errors, {} warnings", report.error_count, report.warning_count)
        };
        self.last_preflight = Some(report);
        self.inspector_tab = InspectorTab::Preflight;
    }

    fn trigger_export_pdf(&mut self) {
        let opts = PdfExportOptions {
            include_bleed: self.show_bleed,
            include_crop_marks: self.include_crop_marks,
            ..PdfExportOptions::default()
        };
        match export_pdf_bytes(&self.doc, &opts) {
            Ok(bytes) => {
                self.status_message = format!("Exported PDF 1.4 ({} pages, {} bytes)", self.doc.pages.len(), bytes.len());
                self.last_pdf_bytes = Some(bytes);
            }
            Err(err) => {
                self.status_message = format!("PDF export failed: {err}");
            }
        }
    }

    fn trigger_video_bridge(&mut self) {
        let plan = build_video_timeline_plan(&self.doc, &VideoExportConfig::default());
        self.status_message = format!(
            "Built Edit video timeline ({:.1}s, {} VO cues, {} captions)",
            plan.total_duration_sec,
            plan.voiceover_cues.len(),
            plan.captions.len()
        );
        self.last_video_plan = Some(plan);
        self.inspector_tab = InspectorTab::DeckVideo;
    }
}

fn child_ui(parent: &mut egui::Ui, rect: Rect, id: &str) -> egui::Ui {
    let mut child = parent.new_child(egui::UiBuilder::new().max_rect(rect).id_salt(id));
    child.set_clip_rect(rect.intersect(parent.clip_rect()));
    child
}

fn toggle_pill(ui: &mut egui::Ui, label: &str, state: &mut bool, tooltip: &str) {
    let look = Look::of(ui);
    let fill = if *state { look.accent } else { look.field };
    let btn = egui::Button::new(RichText::new(label).color(if *state { look.on_accent } else { look.ink }).size(11.0))
        .fill(fill)
        .corner_radius(CornerRadius::same(2));
    if ui.add(btn).on_hover_text(tooltip).clicked() {
        *state = !*state;
    }
}

fn to_color32(c: ColorRgba) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a)
}

fn doc_to_screen_rect(origin: Pos2, bounds: RectF, scale: f32) -> Rect {
    let b = bounds.sanitized();
    Rect::from_min_size(origin + vec2(b.x * scale, b.y * scale), vec2(b.width * scale, b.height * scale))
}

fn draw_frame_on_canvas(doc: &LayoutDocument, painter: &egui::Painter, frame: &Frame, rect: Rect, scale: f32) {
    let op = finite_or(frame.opacity, 1.0).clamp(0.0, 1.0);
    match &frame.kind {
        FrameKind::Shape(sh) => {
            let fill = with_opacity(sh.fill, op);
            match sh.shape_kind {
                ShapeKind::Ellipse => {
                    painter.circle_filled(rect.center(), rect.width().min(rect.height()) * 0.5, fill);
                }
                ShapeKind::RoundedRect { radius_pt } => {
                    let r = (finite_or(radius_pt, 4.0) * scale).clamp(0.0, 24.0) as u8;
                    painter.rect_filled(rect, CornerRadius::same(r), fill);
                }
                _ => {
                    painter.rect_filled(rect, 0.0, fill);
                }
            }
            if let Some(sc) = sh.stroke {
                painter.rect_stroke(
                    rect,
                    0.0,
                    Stroke::new((finite_or(sh.stroke_width_pt, 1.0) * scale).max(1.0), with_opacity(sc, op)),
                    StrokeKind::Inside,
                );
            }
        }
        FrameKind::Image(img) => {
            painter.rect_filled(rect, 2.0, with_opacity(img.placeholder_color, op));
            painter.rect_stroke(rect, 2.0, Stroke::new(1.0, PAGE_RULE), StrokeKind::Inside);
            painter.line_segment([rect.left_top(), rect.right_bottom()], Stroke::new(1.0, PAGE_RULE));
            painter.line_segment([rect.right_top(), rect.left_bottom()], Stroke::new(1.0, PAGE_RULE));
        }
        FrameKind::Text(td) => {
            if let Some(fill) = td.fill {
                painter.rect_filled(rect, 2.0, with_opacity(fill, op));
            }
            if let Some(style) = doc.find_paragraph_style(&td.paragraph_style_id) {
                let (lines, overflow) =
                    layout_text_in_frame(&td.text, frame.bounds, td.columns, td.column_gutter_pt, td.padding_pt, style);
                let sz = (style.character.font_size_pt * scale).clamp(7.0, 48.0);
                let col = with_opacity(style.character.color, op);
                let text_painter = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
                for line in &lines {
                    let lx = rect.left() + (line.x - frame.bounds.x) * scale;
                    let ly = rect.top() + (line.y - frame.bounds.y) * scale;
                    text_painter.text(pos2(lx, ly), Align2::LEFT_TOP, &line.text, FontId::proportional(sz), col);
                }
                if td.overflow || overflow {
                    let badge = Rect::from_min_size(pos2(rect.right() - 12.0, rect.bottom() - 12.0), vec2(12.0, 12.0));
                    painter.rect_filled(badge, 2.0, PAGE_ERROR);
                    painter.text(badge.center(), Align2::CENTER_CENTER, "+", FontId::proportional(10.0), Color32::WHITE);
                }
            }
        }
        FrameKind::Table(tb) => {
            painter.rect_filled(rect, 2.0, with_opacity(tb.header_fill, op * 0.45));
            painter.rect_stroke(rect, 2.0, Stroke::new(1.0, with_opacity(tb.border_color, op)), StrokeKind::Inside);
            painter.text(
                rect.min + vec2(6.0, 6.0),
                Align2::LEFT_TOP,
                &frame.name,
                FontId::proportional(10.5),
                with_opacity(tb.text_color, op),
            );
        }
        FrameKind::Chart(ch) => draw_chart_on_canvas(painter, ch, rect, scale, op),
    }
}

fn draw_chart_on_canvas(painter: &egui::Painter, ch: &ChartFrameData, rect: Rect, scale: f32, op: f32) {
    painter.rect_filled(rect, 3.0, Color32::from_rgba_premultiplied(28, 32, 40, (220.0 * op) as u8));
    painter.rect_stroke(rect, 3.0, Stroke::new(1.0, PAGE_RULE), StrokeKind::Inside);
    painter.text(
        rect.min + vec2(8.0, 6.0),
        Align2::LEFT_TOP,
        &ch.title,
        FontId::proportional((11.0 * scale).clamp(8.0, 16.0)),
        with_opacity(ch.text_color, op),
    );
    if ch.values.is_empty() {
        return;
    }
    let max_v = ch
        .values
        .iter()
        .copied()
        .filter(|v| v.is_finite() && *v > 0.0)
        .fold(1.0_f32, f32::max);
    let plot = rect.shrink2(vec2(10.0, 22.0));
    if !plot.is_positive() {
        return;
    }
    let slot = plot.width() / ch.values.len() as f32;
    for (i, &val) in ch.values.iter().enumerate() {
        let norm = (finite_or(val, 0.0).max(0.0) / max_v).clamp(0.0, 1.0);
        let bh = (plot.height() * norm).max(2.0);
        let br = Rect::from_min_size(
            pos2(plot.left() + (i as f32) * slot + slot * 0.18, plot.bottom() - bh),
            vec2((slot * 0.64).max(2.0), bh),
        );
        let c = if i % 2 == 0 { ch.accent } else { ch.secondary };
        painter.rect_filled(br, 2.0, with_opacity(c, op));
    }
}

fn with_opacity(c: ColorRgba, op: f32) -> Color32 {
    let a = (f32::from(c.a) * op.clamp(0.0, 1.0)).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgba_unmultiplied(c.r, c.g, c.b, a)
}
