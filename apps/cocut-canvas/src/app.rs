//! CoCut Canvas shell: Quiet-Luxury Obsidian 42 px header bar, lazy-initialized
//! Photo / Illustration / Develop RAW tabs, draggable 4 px Split View divider,
//! and collapsible Still Tools drawer.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use craft::host::target::{Backend, ShellInfo};
use craft::theme::ModeChoice;
use craft::ui::fonts::{I18nScripts, UiFonts};
use craft::ui::runtime::InstallSpec;
use craft::ui::runtime::commands::CommandInput;
use craft::ui::runtime::env::{RootEnv, Scale};
use craft::ui::runtime::frame::{FrameInput, FrameOutput};
use craft::ui::shell::embed::{self, CloseDecision};
use egui::{Align2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Ui, UiBuilder, Visuals, pos2, vec2};
use lightcraft_ui_egui::LightHost;
use photocraft_ui_egui::PhotoHost;
use vectorcraft_ui_egui::VectorHost;

use crate::still_tools::StillToolsDrawer;

const TOP_BAR_HEIGHT: f32 = 42.0;
const SPLIT_DIVIDER_WIDTH: f32 = 4.0;
const DRAWER_RESIZE_WIDTH: f32 = 4.0;

// Quiet-Luxury Obsidian palette.
const BAR_DARK: Color32 = Color32::from_rgb(0x0E, 0x10, 0x14);
const BG_DARK: Color32 = Color32::from_rgb(0x0A, 0x0B, 0x0F);
const SURFACE_DARK: Color32 = Color32::from_rgb(0x14, 0x17, 0x1F);
const BORDER_DARK: Color32 = Color32::from_rgb(0x20, 0x24, 0x2E);
const INK_DARK: Color32 = Color32::from_rgb(0xEC, 0xEF, 0xF4);
const MUTED_DARK: Color32 = Color32::from_rgb(0x8E, 0x97, 0xA8);

// Matching Light palette.
const BAR_LIGHT: Color32 = Color32::from_rgb(0xF3, 0xF4, 0xF6);
const BG_LIGHT: Color32 = Color32::from_rgb(0xE8, 0xEA, 0xEF);
const SURFACE_LIGHT: Color32 = Color32::from_rgb(0xE4, 0xE7, 0xEE);
const BORDER_LIGHT: Color32 = Color32::from_rgb(0xD4, 0xD8, 0xE0);
const INK_LIGHT: Color32 = Color32::from_rgb(0x18, 0x1B, 0x22);
const MUTED_LIGHT: Color32 = Color32::from_rgb(0x5B, 0x64, 0x74);

const COBALT: Color32 = Color32::from_rgb(0x3B, 0x82, 0xF6);
const STATUS_READY: Color32 = Color32::from_rgb(0x34, 0xD3, 0x99);
const STATUS_NOTICE: Color32 = Color32::from_rgb(0xF5, 0x9E, 0x0B);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StudioTab {
    #[default]
    Photo,
    Illustration,
    DevelopRaw,
}

impl StudioTab {
    pub const ALL: [Self; 3] = [Self::Photo, Self::Illustration, Self::DevelopRaw];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Photo => "Photo",
            Self::Illustration => "Illustration",
            Self::DevelopRaw => "Develop RAW",
        }
    }

    pub const fn next_other(self, current: Self) -> Self {
        match (self, current) {
            (Self::Photo, Self::Illustration) => Self::DevelopRaw,
            (Self::Photo, _) => Self::Illustration,
            (Self::Illustration, Self::Photo) => Self::DevelopRaw,
            (Self::Illustration, _) => Self::Photo,
            (Self::DevelopRaw, Self::Photo) => Self::Illustration,
            (Self::DevelopRaw, _) => Self::Photo,
        }
    }
}

struct Palette {
    bar: Color32,
    bg: Color32,
    surface: Color32,
    border: Color32,
    ink: Color32,
    muted: Color32,
}

impl Palette {
    const fn for_theme(dark: bool) -> Self {
        if dark {
            Self {
                bar: BAR_DARK,
                bg: BG_DARK,
                surface: SURFACE_DARK,
                border: BORDER_DARK,
                ink: INK_DARK,
                muted: MUTED_DARK,
            }
        } else {
            Self {
                bar: BAR_LIGHT,
                bg: BG_LIGHT,
                surface: SURFACE_LIGHT,
                border: BORDER_LIGHT,
                ink: INK_LIGHT,
                muted: MUTED_LIGHT,
            }
        }
    }
}

pub struct CocutCanvasApp {
    dark_theme: bool,
    active_tab: StudioTab,
    split_enabled: bool,
    split_secondary: StudioTab,
    split_focused_secondary: bool,
    split_ratio: f32,
    drawer_open: bool,
    drawer_width: f32,
    still_tools: StillToolsDrawer,
    photo: Option<PhotoHost>,
    vector: Option<VectorHost>,
    light: Option<LightHost>,
    wgpu_state: Option<eframe::egui_wgpu::RenderState>,
    studio_dir: Option<PathBuf>,
    status_text: String,
    status_notice: bool,
}

impl CocutCanvasApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        install_craft_runtime(&cc.egui_ctx);
        apply_host_visuals(&cc.egui_ctx, true);

        let studio_dir = std::env::current_dir().ok().map(|p| p.join(".cocut-canvas-cache"));
        Self {
            dark_theme: true,
            active_tab: StudioTab::Photo,
            split_enabled: false,
            split_secondary: StudioTab::Illustration,
            split_focused_secondary: false,
            split_ratio: 0.5,
            drawer_open: false,
            drawer_width: 420.0,
            still_tools: StillToolsDrawer::default(),
            photo: None,
            vector: None,
            light: None,
            wgpu_state: cc.wgpu_render_state.clone(),
            studio_dir,
            status_text: "Ready".to_owned(),
            status_notice: false,
        }
    }

    fn focused_studio(&self) -> StudioTab {
        if self.split_enabled && self.split_focused_secondary {
            self.split_secondary
        } else {
            self.active_tab
        }
    }

    fn set_theme(&mut self, ctx: &egui::Context, dark: bool) {
        self.dark_theme = dark;
        apply_host_visuals(ctx, dark);
        if let Some(photo) = &mut self.photo {
            photo.sync_host_theme(dark);
        }
        if let Some(vector) = &mut self.vector {
            vector.sync_host_theme(dark);
        }
        if let Some(light) = &mut self.light {
            light.sync_host_theme(dark);
        }
    }

    fn bind_wgpu_if_needed(&mut self, tab: StudioTab) {
        if tab != StudioTab::Photo {
            return;
        }
        if let Some(photo) = &mut self.photo
            && let Some(rs) = self.wgpu_state.clone()
            && !photo.is_initialized()
        {
            photo.set_wgpu(rs);
        }
    }

    fn ensure_studio(&mut self, ctx: &egui::Context, tab: StudioTab) {
        match tab {
            StudioTab::Photo => {
                if self.photo.is_none() {
                    let mut host = PhotoHost::new(ctx.clone());
                    host.set_studio_dir(self.studio_dir.clone());
                    host.sync_host_theme(self.dark_theme);
                    if let Some(rs) = self.wgpu_state.clone() {
                        host.set_wgpu(rs);
                    }
                    self.photo = Some(host);
                }
                self.bind_wgpu_if_needed(tab);
            }
            StudioTab::Illustration => {
                if self.vector.is_none() {
                    let mut host = VectorHost::new();
                    host.sync_host_theme(self.dark_theme);
                    self.vector = Some(host);
                }
            }
            StudioTab::DevelopRaw => {
                if self.light.is_none() {
                    let mut host = LightHost::new();
                    host.sync_host_theme(self.dark_theme);
                    self.light = Some(host);
                }
            }
        }
    }

    fn build_frame_input(&mut self, ctx: &egui::Context, output: FrameOutput, focused: StudioTab) -> FrameInput {
        let mut root = RootEnv::new();
        root.mode = if self.dark_theme { ModeChoice::Dark } else { ModeChoice::Light };
        root.scale = Scale::new(ctx.zoom_factor());
        root.tab_toggles_chrome = false;

        let commands = match focused {
            StudioTab::Photo => match &mut self.photo {
                Some(host) => host.command_input_embedded(ctx, output),
                None => CommandInput::new(),
            },
            StudioTab::Illustration => match &mut self.vector {
                Some(host) => host.command_input_embedded(ctx, output),
                None => CommandInput::new(),
            },
            StudioTab::DevelopRaw => CommandInput::new(),
        };

        FrameInput::new(root).commands(commands)
    }

    fn forward_raw_input(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput, tab: StudioTab) {
        match tab {
            StudioTab::Photo => {
                if let Some(host) = &mut self.photo {
                    host.raw_input_embedded(ctx, raw_input);
                }
            }
            StudioTab::Illustration => {
                if let Some(host) = &mut self.vector {
                    host.raw_input_embedded(ctx, raw_input);
                }
            }
            StudioTab::DevelopRaw => {
                if let Some(host) = &mut self.light {
                    host.raw_input_embedded(ctx, raw_input);
                }
            }
        }
    }

    fn tick_studio(&mut self, ctx: &egui::Context, frame: &eframe::Frame, tab: StudioTab) {
        self.ensure_studio(ctx, tab);
        let close_requested = match tab {
            StudioTab::Photo => {
                if let Some(host) = &mut self.photo {
                    host.logic_embedded(ctx, frame);
                    host.take_close_request()
                } else {
                    false
                }
            }
            StudioTab::Illustration => {
                if let Some(host) = &mut self.vector {
                    host.logic_embedded(ctx);
                    host.take_close_request()
                } else {
                    false
                }
            }
            StudioTab::DevelopRaw => {
                if let Some(host) = &mut self.light {
                    host.logic_embedded(ctx);
                    host.take_close_request()
                } else {
                    false
                }
            }
        };
        if close_requested {
            self.status_text = format!("{} requested close (host window remains open)", tab.label());
            self.status_notice = true;
        }
    }

    fn draw_top_bar(&mut self, ui: &mut Ui, rect: Rect, pal: &Palette) {
        ui.painter().rect_filled(rect, 0.0, pal.bar);
        ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, pal.border));

        let mut bar_ui = ui.new_child(
            UiBuilder::new()
                .max_rect(rect.shrink2(vec2(14.0, 0.0)))
                .id_salt("cocut_canvas_topbar"),
        );
        bar_ui.set_clip_rect(rect.intersect(ui.clip_rect()));

        let center_x = rect.center().x;
        let ctx = ui.ctx().clone();

        // Left: Brand mark.
        bar_ui.horizontal_centered(|ui| {
            draw_brand_mark(ui, pal.ink);
            ui.add_space(6.0);
            ui.label(RichText::new("CoCut Canvas").size(13.5).strong().color(pal.ink));
        });

        // Right: Theme toggle + status indicator.
        let mut toggle_theme = false;
        let right_rect = Rect::from_min_max(pos2(rect.right() - 190.0, rect.top()), pos2(rect.right() - 14.0, rect.bottom()));
        let mut right_ui = ui.new_child(UiBuilder::new().max_rect(right_rect).id_salt("cocut_canvas_topbar_right"));
        right_ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let dot_color = if self.status_notice { STATUS_NOTICE } else { STATUS_READY };
            let (dot_rect, dot_resp) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
            ui.painter().circle_filled(dot_rect.center(), 3.5, dot_color);
            dot_resp.on_hover_text(&self.status_text);

            ui.add_space(6.0);
            let theme_label = if self.dark_theme { "Light" } else { "Dark" };
            if draw_pill_button(ui, theme_label, false, pal).clicked() {
                toggle_theme = true;
            }
        });
        if toggle_theme {
            self.set_theme(&ctx, !self.dark_theme);
        }

        // Center: Live studio tabs + Split toggle + Still Tools toggle.
        let group_w = if self.split_enabled { 560.0_f32 } else { 460.0_f32 }.min((rect.width() - 340.0).max(280.0));
        let center_rect = Rect::from_center_size(pos2(center_x, rect.center().y), vec2(group_w, rect.height()));
        let mut center_ui = ui.new_child(UiBuilder::new().max_rect(center_rect).id_salt("cocut_canvas_topbar_center"));
        center_ui.set_clip_rect(rect.intersect(ui.clip_rect()));
        center_ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 0.0);
            for tab in StudioTab::ALL {
                let is_active = self.active_tab == tab;
                let resp = draw_tab_item(ui, tab.label(), is_active, pal);
                if resp.clicked() {
                    self.active_tab = tab;
                    self.split_focused_secondary = false;
                    if self.split_enabled && self.split_secondary == self.active_tab {
                        self.split_secondary = self.active_tab.next_other(self.active_tab);
                    }
                    self.status_text = format!("Active studio: {}", tab.label());
                    self.status_notice = false;
                }
            }

            ui.add_space(8.0);
            let split_resp = draw_pill_button(ui, "Split", self.split_enabled, pal);
            if split_resp.clicked() {
                self.split_enabled = !self.split_enabled;
                if self.split_enabled && self.split_secondary == self.active_tab {
                    self.split_secondary = self.active_tab.next_other(self.active_tab);
                }
                self.split_focused_secondary = false;
            }

            if self.split_enabled {
                let sec_label = self.split_secondary.label();
                let sec_resp = draw_pill_button(ui, sec_label, true, pal);
                if sec_resp.clicked() {
                    self.split_secondary = self.active_tab.next_other(self.split_secondary);
                }
            }

            let tools_resp = draw_pill_button(ui, "Still Tools", self.drawer_open, pal);
            if tools_resp.clicked() {
                self.drawer_open = !self.drawer_open;
            }
        });
    }

    fn draw_studio_pane(&mut self, ui: &mut Ui, frame: &eframe::Frame, rect: Rect, tab: StudioTab, salt: &str) {
        let ctx = ui.ctx().clone();
        self.ensure_studio(&ctx, tab);

        let mut child = ui.new_child(UiBuilder::new().max_rect(rect).id_salt(salt));
        child.set_clip_rect(rect.intersect(ui.clip_rect()));

        match tab {
            StudioTab::Photo => {
                if let Some(host) = &mut self.photo {
                    host.draw_embedded(&mut child, frame);
                }
            }
            StudioTab::Illustration => {
                if let Some(host) = &mut self.vector {
                    host.draw_embedded(&mut child);
                }
            }
            StudioTab::DevelopRaw => {
                if let Some(host) = &mut self.light {
                    host.draw_embedded(&mut child);
                }
            }
        }
    }

    fn draw_split_body(&mut self, ui: &mut Ui, frame: &eframe::Frame, area: Rect, pal: &Palette) {
        let usable_w = (area.width() - SPLIT_DIVIDER_WIDTH).max(2.0);
        let left_w = (usable_w * self.split_ratio).clamp(usable_w * 0.20, usable_w * 0.80);
        let left_rect = Rect::from_min_max(area.min, pos2(area.left() + left_w, area.bottom()));
        let div_rect = Rect::from_min_max(pos2(left_rect.right(), area.top()), pos2(left_rect.right() + SPLIT_DIVIDER_WIDTH, area.bottom()));
        let right_rect = Rect::from_min_max(pos2(div_rect.right(), area.top()), area.max);

        // Update focus when user presses inside either split pane.
        if let Some(pos) = ui.ctx().input(|i| {
            if i.pointer.primary_pressed() {
                i.pointer.interact_pos()
            } else {
                None
            }
        }) {
            if left_rect.contains(pos) {
                self.split_focused_secondary = false;
            } else if right_rect.contains(pos) {
                self.split_focused_secondary = true;
            }
        }

        let primary = self.active_tab;
        let secondary = if self.split_secondary == primary {
            primary.next_other(primary)
        } else {
            self.split_secondary
        };

        self.draw_studio_pane(ui, frame, left_rect, primary, "cocut_split_left");
        self.draw_studio_pane(ui, frame, right_rect, secondary, "cocut_split_right");

        // Draggable 4 px divider.
        let div_resp = ui.interact(div_rect, egui::Id::unique("cocut_canvas_split_divider"), Sense::drag());
        if div_resp.hovered() || div_resp.dragged() {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        }
        if div_resp.dragged() {
            let delta = div_resp.drag_delta().x;
            self.split_ratio = ((left_w + delta) / usable_w).clamp(0.20, 0.80);
        }
        let div_color = if div_resp.hovered() || div_resp.dragged() {
            COBALT
        } else {
            pal.border
        };
        ui.painter().rect_filled(div_rect, 0.0, div_color);
        let focus_rect = if self.split_focused_secondary { right_rect } else { left_rect };
        ui.painter().hline(focus_rect.x_range(), focus_rect.top() + 1.0, Stroke::new(2.0, COBALT));
    }
}

impl eframe::App for CocutCanvasApp {
    fn on_exit(&mut self) {
        self.still_tools.trim_caches();
        if let Some(photo) = &mut self.photo {
            photo.on_exit();
        }
        if let Some(vector) = &mut self.vector {
            vector.on_exit();
        }
        if let Some(light) = &mut self.light {
            let _ = light.shutdown(Duration::from_secs(2));
        }
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        let focused = self.focused_studio();
        embed::before_input(ctx, |output: FrameOutput| self.build_frame_input(ctx, output, focused));
        let primary = self.active_tab;
        self.forward_raw_input(ctx, raw_input, primary);
        if self.split_enabled {
            let secondary = if self.split_secondary == primary {
                primary.next_other(primary)
            } else {
                self.split_secondary
            };
            self.forward_raw_input(ctx, raw_input, secondary);
        }
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        embed::logic(ctx, || CloseDecision::Close);
        let primary = self.active_tab;
        self.tick_studio(ctx, frame, primary);
        if self.split_enabled {
            let secondary = if self.split_secondary == primary {
                primary.next_other(primary)
            } else {
                self.split_secondary
            };
            self.tick_studio(ctx, frame, secondary);
        }
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        #[cfg(not(target_arch = "wasm32"))]
        embed::before_ui(ui.ctx(), frame);

        let pal = Palette::for_theme(self.dark_theme);
        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0.0, pal.bg);

        let top_rect = Rect::from_min_max(full.min, pos2(full.right(), (full.top() + TOP_BAR_HEIGHT).min(full.bottom())));
        self.draw_top_bar(ui, top_rect, &pal);

        let body_rect = Rect::from_min_max(pos2(full.left(), top_rect.bottom()), full.max);
        let canvas_rect = if self.drawer_open {
            let max_drawer = (body_rect.width() * 0.55).max(320.0);
            let dw = self.drawer_width.clamp(320.0, max_drawer);
            let handle_rect = Rect::from_min_max(
                pos2(body_rect.right() - dw - DRAWER_RESIZE_WIDTH, body_rect.top()),
                pos2(body_rect.right() - dw, body_rect.bottom()),
            );
            let drawer_rect = Rect::from_min_max(pos2(handle_rect.right(), body_rect.top()), body_rect.max);
            let handle_resp = ui.interact(handle_rect, egui::Id::unique("cocut_canvas_drawer_handle"), Sense::drag());
            if handle_resp.hovered() || handle_resp.dragged() {
                ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
            }
            if handle_resp.dragged() {
                self.drawer_width = (self.drawer_width - handle_resp.drag_delta().x).clamp(320.0, max_drawer);
            }
            let h_color = if handle_resp.hovered() || handle_resp.dragged() {
                COBALT
            } else {
                pal.border
            };
            ui.painter().rect_filled(handle_rect, 0.0, h_color);

            let mut drawer_ui = ui.new_child(UiBuilder::new().max_rect(drawer_rect).id_salt("cocut_canvas_still_tools"));
            drawer_ui.set_clip_rect(drawer_rect.intersect(ui.clip_rect()));
            self.still_tools.show(&mut drawer_ui, self.dark_theme);

            Rect::from_min_max(body_rect.min, pos2(handle_rect.left(), body_rect.bottom()))
        } else {
            body_rect
        };

        if self.split_enabled {
            self.draw_split_body(ui, frame, canvas_rect, &pal);
        } else {
            let primary = self.active_tab;
            self.draw_studio_pane(ui, frame, canvas_rect, primary, "cocut_canvas_primary");
        }
    }
}

fn install_craft_runtime(ctx: &egui::Context) {
    #[cfg(test)]
    let desktop: Arc<dyn craft::window::system::WindowSystem> = Arc::new(craft::window::system::NoWindows);
    #[cfg(not(test))]
    let desktop: Arc<dyn craft::window::system::WindowSystem> = Arc::new(craft::window::system::SystemWindows);

    let spec = InstallSpec::new(ShellInfo::default().backend(Backend::from_env()), desktop).app_id("com.cocut.canvas");
    let fonts = UiFonts::new(&I18nScripts);
    let _ = embed::install(ctx, spec, &fonts);
}

fn apply_host_visuals(ctx: &egui::Context, dark: bool) {
    let mut v = if dark { Visuals::dark() } else { Visuals::light() };
    let pal = Palette::for_theme(dark);
    v.panel_fill = pal.bar;
    v.window_fill = pal.surface;
    v.extreme_bg_color = pal.bg;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, pal.border);
    v.selection.bg_fill = COBALT;
    ctx.set_visuals(v);
}

fn draw_brand_mark(ui: &mut Ui, ink: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(4), COBALT);
    let inner = rect.shrink(4.5);
    ui.painter().line_segment([inner.left_bottom(), inner.right_top()], Stroke::new(1.8, Color32::WHITE));
    ui.painter().rect_stroke(rect, CornerRadius::same(4), Stroke::new(0.75, Color32::from_rgba_unmultiplied(ink.r(), ink.g(), ink.b(), 36)), StrokeKind::Inside);
}

fn draw_tab_item(ui: &mut Ui, label: &str, active: bool, pal: &Palette) -> egui::Response {
    let width = (label.len() as f32 * 7.2 + 24.0).max(66.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(width, TOP_BAR_HEIGHT), Sense::click());
    if resp.hovered() && !active {
        ui.painter().rect_filled(rect.shrink2(vec2(2.0, 6.0)), CornerRadius::same(4), pal.surface);
    }
    let color = if active { pal.ink } else { pal.muted };
    ui.painter().text(Pos2::new(rect.center().x, rect.center().y), Align2::CENTER_CENTER, label, FontId::proportional(12.5), color);
    if active {
        let bar = Rect::from_min_max(pos2(rect.left() + 8.0, rect.bottom() - 2.0), pos2(rect.right() - 8.0, rect.bottom()));
        ui.painter().rect_filled(bar, CornerRadius::same(1), COBALT);
    }
    resp
}

fn draw_pill_button(ui: &mut Ui, label: &str, active: bool, pal: &Palette) -> egui::Response {
    let width = (label.len() as f32 * 6.8 + 18.0).max(48.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 24.0), Sense::click());
    let fill = if active {
        COBALT.gamma_multiply(0.18)
    } else if resp.hovered() {
        pal.surface
    } else {
        Color32::TRANSPARENT
    };
    let stroke_color = if active { COBALT } else { pal.border };
    ui.painter().rect_filled(rect, CornerRadius::same(4), fill);
    ui.painter().rect_stroke(rect, CornerRadius::same(4), Stroke::new(1.0, stroke_color), StrokeKind::Inside);
    let ink = if active { pal.ink } else { pal.muted };
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, label, FontId::proportional(11.5), ink);
    resp
}
