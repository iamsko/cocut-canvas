//! CoCut Canvas shell: one menu row over lazily created Photo / Illustration / Develop RAW studios, Split View with a
//! draggable divider, and the collapsible Still Tools drawer.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use craft::host::target::{Backend, ShellInfo};
use craft::ui::fonts::{I18nScripts, UiFonts};
use craft::ui::runtime::InstallSpec;
use craft::ui::runtime::frame::{FrameInput, FrameOutput};
use craft::ui::runtime::overlay;
use craft::ui::shell::embed::{self, CloseDecision};
use egui::{CursorIcon, Pos2, Rect, Sense, Stroke, Ui, UiBuilder, pos2};
use lightcraft_ui_egui::LightHost;
use photocraft_ui_egui::PhotoHost;
use photocraft_ui_egui::theme::{AppTheme, Tokens};
use vectorcraft_ui_egui::VectorHost;

use crate::menu_row::{self, Action};
use crate::still_tools::StillToolsDrawer;
use crate::{appearance, photo_services};

const SPLIT_DIVIDER_WIDTH: f32 = 4.0;
const DRAWER_RESIZE_WIDTH: f32 = 4.0;
const DRAWER_MIN: f32 = 320.0;
/// The band at the top edge that shows the menu row while a full-screen mode hides it.
const REVEAL_EDGE: f32 = 2.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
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

/// A pane of the window's body with the studio in it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pane {
    studio: StudioTab,
    rect: Rect,
}

pub struct CocutCanvasApp {
    /// The theme on screen: the Photo preferences' choice, which every studio follows.
    theme: AppTheme,
    active_tab: StudioTab,
    split_enabled: bool,
    split_secondary: StudioTab,
    split_focused_secondary: bool,
    split_ratio: f32,
    /// Where the panes of Split View were in the last frame: a press gives the pane under it the keyboard.
    split_panes: Option<[Pane; 2]>,
    drawer_open: bool,
    drawer_width: f32,
    still_tools: StillToolsDrawer,
    photo: Option<PhotoHost>,
    vector: Option<VectorHost>,
    light: Option<LightHost>,
    wgpu_state: Option<eframe::egui_wgpu::RenderState>,
    studio_dir: Option<PathBuf>,
    /// A message of the host's own, shown in the menu row until it is put away or replaced.
    notice: String,
    menu_row: menu_row::Measured,
    /// The menu row is shown over a full-screen mode: the pointer came to the top edge.
    row_revealed: bool,
    /// The studio the runtime's commands went to in the last frame, which gets what they fired.
    commands_of: StudioTab,
    full_screen: FullScreen,
}

/// The window's full screen as the studio's screen mode asks for it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct FullScreen {
    /// The host asked the system for full screen.
    asked: bool,
    /// The system put the window in full screen since.
    reached: bool,
}

/// What the host does about full screen this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FullScreenStep {
    Nothing,
    Enter,
    Leave,
    /// The system left full screen on its own: the studio returns to its standard mode.
    ResetMode,
}

impl FullScreen {
    /// `wanted` is the studio's mode, `shown` what the system reports, where it does.
    fn step(&mut self, wanted: bool, shown: Option<bool>) -> FullScreenStep {
        if wanted && !self.asked {
            *self = Self { asked: true, reached: false };
            return FullScreenStep::Enter;
        }
        if !wanted && self.asked {
            *self = Self::default();
            return FullScreenStep::Leave;
        }
        if self.asked && shown == Some(true) {
            self.reached = true;
        }
        if self.asked && self.reached && shown == Some(false) {
            *self = Self::default();
            return FullScreenStep::ResetMode;
        }
        FullScreenStep::Nothing
    }
}

impl CocutCanvasApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let studio_dir = std::env::current_dir().ok().map(|p| p.join(".cocut-canvas-cache"));
        let photo = PhotoHost::new(cc.egui_ctx.clone()).with_services(photo_services::desktop(&cc.egui_ctx));
        Self::with_photo(&cc.egui_ctx, photo, cc.wgpu_render_state.clone(), studio_dir)
    }

    fn with_photo(
        ctx: &egui::Context,
        photo: PhotoHost,
        wgpu_state: Option<eframe::egui_wgpu::RenderState>,
        studio_dir: Option<PathBuf>,
    ) -> Self {
        install_craft_runtime(ctx);
        let mut photo = photo.with_hosted_menus();
        photo.set_studio_dir(studio_dir.clone());
        if let Some(rs) = wgpu_state.clone() {
            photo.set_wgpu(rs);
        }
        let theme = photo.theme();
        appearance::style(ctx, &theme);
        Self {
            theme,
            active_tab: StudioTab::Photo,
            split_enabled: false,
            split_secondary: StudioTab::Illustration,
            split_focused_secondary: false,
            split_ratio: 0.5,
            split_panes: None,
            drawer_open: false,
            drawer_width: 420.0,
            still_tools: StillToolsDrawer::default(),
            // Only the host: the app itself is created on first use.
            photo: Some(photo),
            vector: None,
            light: None,
            wgpu_state,
            studio_dir,
            notice: String::new(),
            menu_row: menu_row::Measured::default(),
            row_revealed: false,
            commands_of: StudioTab::Photo,
            full_screen: FullScreen::default(),
        }
    }

    /// The studio of the second pane: never the first pane's.
    fn secondary(&self) -> Option<StudioTab> {
        self.split_enabled.then(|| {
            if self.split_secondary == self.active_tab {
                self.active_tab.next_other(self.active_tab)
            } else {
                self.split_secondary
            }
        })
    }

    /// The studio the keyboard, the menus and the commands belong to.
    fn focused_studio(&self) -> StudioTab {
        self.secondary().filter(|_| self.split_focused_secondary).unwrap_or(self.active_tab)
    }

    /// The studios on screen, the first pane's first.
    fn shown_studios(&self) -> impl Iterator<Item = StudioTab> + use<> {
        std::iter::once(self.active_tab).chain(self.secondary())
    }

    /// Follow the theme Photo's preferences select, whoever picked it: the appearance menu or Photo itself.
    fn follow_theme(&mut self, ctx: &egui::Context) {
        let Some(theme) = self.photo.as_ref().map(PhotoHost::theme) else { return };
        if theme == self.theme {
            return;
        }
        self.theme = theme;
        appearance::style(ctx, &self.theme);
        self.sync_neighbors();
        ctx.request_repaint();
    }

    /// Hand the theme to the studios other than Photo.
    fn sync_neighbors(&mut self) {
        if let Some(vector) = &mut self.vector {
            vector.sync_host_brightness(appearance::illustration(&self.theme));
        }
        if let Some(light) = &mut self.light {
            light.sync_host_colors(appearance::develop(&self.theme));
        }
    }

    fn ensure_photo(&mut self, ctx: &egui::Context) -> &mut PhotoHost {
        let photo = self.photo.get_or_insert_with(|| PhotoHost::new(ctx.clone()).with_hosted_menus());
        if !photo.is_initialized() {
            if let Some(rs) = self.wgpu_state.clone() {
                photo.set_wgpu(rs);
            }
            photo.set_studio_dir(self.studio_dir.clone());
            // Opening and saving run on a worker thread, as in any desktop build.
            photo.app_mut().background_jobs = true;
        }
        photo
    }

    fn ensure_studio(&mut self, ctx: &egui::Context, tab: StudioTab) {
        match tab {
            StudioTab::Photo => {
                self.ensure_photo(ctx);
            }
            StudioTab::Illustration if self.vector.is_none() => {
                self.vector = Some(VectorHost::new());
                self.sync_neighbors();
            }
            StudioTab::DevelopRaw if self.light.is_none() => {
                self.light = Some(LightHost::new());
                self.sync_neighbors();
            }
            StudioTab::Illustration | StudioTab::DevelopRaw => {}
        }
    }

    /// The runtime's input for the coming frame: Photo's root values for the whole window, with the focused studio's
    /// commands. What the last frame fired goes to the studio whose commands it had.
    fn build_frame_input(&mut self, ctx: &egui::Context, output: FrameOutput, raw: &egui::RawInput) -> FrameInput {
        let focused = self.focused_studio();
        self.ensure_studio(ctx, focused);
        let mut output = output;
        if self.commands_of != focused {
            let fired = std::mem::take(&mut output);
            match self.commands_of {
                StudioTab::Photo => drop(self.ensure_photo(ctx).command_input_embedded(ctx, fired)),
                StudioTab::Illustration => drop(self.vector.as_mut().map(|host| host.command_input_embedded(ctx, fired))),
                StudioTab::DevelopRaw => {}
            }
        }
        self.commands_of = focused;
        let commands = match focused {
            StudioTab::Photo => return self.ensure_photo(ctx).frame_input_embedded(ctx, output, raw),
            StudioTab::Illustration => self.vector.as_mut().map(|host| host.command_input_embedded(ctx, output)),
            StudioTab::DevelopRaw => self.light.as_ref().map(LightHost::command_input_embedded),
        };
        self.ensure_photo(ctx).frame_input_for_neighbor(ctx, commands.unwrap_or_default())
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

    /// A press or a file dropped in a pane of Split View gives it the keyboard. A press in a menu or a dialog over the panes does not:
    /// it belongs to the studio that opened it.
    fn focus_pressed_pane(&mut self, ctx: &egui::Context, raw: &egui::RawInput) {
        let Some(panes) = self.split_panes.filter(|_| self.split_enabled) else { return };
        if overlay::any_open(ctx, overlay::OpenFilter::Any) {
            return;
        }
        let pressed = raw.events.iter().rev().find_map(|event| match event {
            egui::Event::PointerButton { pos, pressed: true, .. } => Some(*pos),
            _ => None,
        });
        let dropped = || (!raw.dropped_files.is_empty()).then(|| last_position(ctx, raw)).flatten();
        if let Some(at) = pressed.or_else(dropped).and_then(|pos| pane_at(&panes, pos)) {
            self.split_focused_secondary = at == 1;
        }
    }

    fn tick_studio(&mut self, ctx: &egui::Context, frame: &eframe::Frame, tab: StudioTab) {
        self.ensure_studio(ctx, tab);
        let close_requested = match tab {
            StudioTab::Photo => self.photo.as_mut().is_some_and(|host| {
                host.logic_embedded(ctx, frame);
                host.take_close_request()
            }),
            StudioTab::Illustration => self.vector.as_mut().is_some_and(|host| {
                host.logic_embedded(ctx);
                host.take_close_request()
            }),
            StudioTab::DevelopRaw => self.light.as_mut().is_some_and(|host| {
                host.logic_embedded(ctx);
                host.take_close_request()
            }),
        };
        if close_requested {
            // File › Exit, or the answer to an unsaved-changes question: the window's own close path asks every studio.
            ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
        }
    }

    /// Ask each studio with documents whether the window may close. One that asks the user first comes on screen.
    fn close_decision(&mut self) -> CloseDecision {
        let held = if self.photo.as_mut().is_some_and(|host| host.close_decision() == CloseDecision::Hold) {
            Some(StudioTab::Photo)
        } else if self.vector.as_mut().is_some_and(|host| host.close_decision() == CloseDecision::Hold) {
            Some(StudioTab::Illustration)
        } else if self.light.as_mut().is_some_and(|host| !host.may_close()) {
            Some(StudioTab::DevelopRaw)
        } else {
            None
        };
        let Some(studio) = held else { return CloseDecision::Close };
        if self.secondary() == Some(studio) {
            self.split_focused_secondary = true;
        } else {
            self.show_studio(studio);
        }
        CloseDecision::Hold
    }

    /// Show `studio` in the first pane and give it the keyboard.
    fn show_studio(&mut self, studio: StudioTab) {
        self.active_tab = studio;
        self.split_focused_secondary = false;
        if self.split_secondary == studio {
            self.split_secondary = studio.next_other(studio);
        }
    }

    fn run(&mut self, ctx: &egui::Context, action: Action) {
        match action {
            Action::Studio(studio) => {
                // The selector names the focused pane's studio. In Split View it swaps to the pane the studio is in.
                if self.secondary() == Some(studio) {
                    self.split_focused_secondary = true;
                } else if self.split_enabled && self.split_focused_secondary && studio != self.active_tab {
                    self.split_secondary = studio;
                } else {
                    self.show_studio(studio);
                }
            }
            Action::Secondary(studio) => {
                // The menu lists the studios other than the focused one: the pick goes to the other pane.
                if self.split_focused_secondary {
                    let focused = self.focused_studio();
                    self.active_tab = studio;
                    self.split_secondary = focused;
                } else {
                    self.split_secondary = studio;
                }
            }
            Action::Split(on) => {
                let focused = self.focused_studio();
                self.split_enabled = on;
                self.show_studio(focused);
            }
            Action::Tools(open) => self.drawer_open = open,
            Action::Theme(theme) => {
                self.ensure_photo(ctx).set_theme(theme);
                self.follow_theme(ctx);
            }
            Action::DismissNotice => self.notice.clear(),
        }
        ctx.request_repaint();
    }

    fn draw_menu_row(&mut self, ui: &mut Ui, rect: Rect) {
        let ctx = ui.ctx().clone();
        let focused = self.focused_studio();
        self.ensure_studio(&ctx, focused);
        let other = self.secondary().map(|secondary| if self.split_focused_secondary { self.active_tab } else { secondary });
        let mut measured = self.menu_row;
        let (photo, vector, light) = (&mut self.photo, &mut self.vector, &mut self.light);
        let state =
            menu_row::State { studio: focused, secondary: other, tools_open: self.drawer_open, theme: &self.theme, notice: &self.notice };
        let actions = menu_row::show(ui, rect, &state, &mut measured, |ui| match focused {
            StudioTab::Photo => {
                if let Some(host) = photo {
                    host.menu_bar(ui);
                }
            }
            StudioTab::Illustration => {
                if let Some(host) = vector {
                    host.menu_bar(ui);
                }
            }
            StudioTab::DevelopRaw => {
                if let Some(host) = light {
                    host.menu_bar(ui);
                }
            }
        });
        self.menu_row = measured;
        for action in actions {
            self.run(&ctx, action);
        }
    }

    /// Whether the studio's screen mode shows its canvas alone, without the menu row.
    fn row_hidden(&self) -> bool {
        self.active_tab == StudioTab::Photo && !self.split_enabled && self.photo.as_ref().is_some_and(|photo| photo.screen_mode().body_only())
    }

    /// Bring the window to the screen mode Photo is in. Another studio, or Split View, shows the window as it is.
    fn sync_full_screen(&mut self, ctx: &egui::Context) {
        let Some(photo) = self.photo.as_mut() else { return };
        let wanted = self.active_tab == StudioTab::Photo && !self.split_enabled && photo.screen_mode().is_full_screen();
        let shown = ctx.input_for(egui::ViewportId::ROOT, |i| i.viewport().fullscreen);
        match self.full_screen.step(wanted, shown) {
            FullScreenStep::Nothing => {}
            FullScreenStep::Enter => ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Fullscreen(true)),
            FullScreenStep::Leave => ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Fullscreen(false)),
            FullScreenStep::ResetMode => photo.leave_full_screen(),
        }
    }

    /// In a mode without the row, the pointer at the top edge shows it over the canvas until it leaves and no menu of
    /// it is open, so the menus and the studio selector stay in reach.
    fn draw_revealed_row(&mut self, ui: &Ui, full: Rect) {
        let ctx = ui.ctx().clone();
        let band = Rect::from_min_max(full.min, pos2(full.right(), full.top() + menu_row::HEIGHT));
        let (pos, down) = ctx.input(|i| (i.pointer.latest_pos(), i.pointer.any_down()));
        let at_edge = !down && pos.is_some_and(|pos| pos.y <= full.top() + REVEAL_EDGE);
        let on_row = pos.is_some_and(|pos| band.contains(pos));
        let menu_open = overlay::any_open(&ctx, overlay::OpenFilter::Keys);
        self.row_revealed = at_edge || self.row_revealed && (on_row || menu_open);
        if self.row_revealed {
            egui::Area::new(egui::Id::unique("cocut_canvas_revealed_row")).order(egui::Order::Foreground).fixed_pos(band.min).show(&ctx, |ui| {
                ui.set_min_size(band.size());
                self.draw_menu_row(ui, band);
            });
        }
    }

    fn draw_studio_pane(&mut self, ui: &mut Ui, frame: &eframe::Frame, pane: Pane, salt: &str) {
        let ctx = ui.ctx().clone();
        self.ensure_studio(&ctx, pane.studio);

        let mut child = ui.new_child(UiBuilder::new().max_rect(pane.rect).id_salt(salt));
        child.set_clip_rect(pane.rect.intersect(ui.clip_rect()));
        let focused = self.focused_studio() == pane.studio;
        without_keyboard(&ctx, !focused, || match pane.studio {
            StudioTab::Photo => {
                if let Some(host) = &mut self.photo {
                    host.draw_embedded(&mut child, frame);
                }
            }
            StudioTab::Illustration => {
                if let Some(host) = &mut self.vector {
                    host.set_alone(!self.split_enabled);
                    host.draw_embedded(&mut child);
                }
            }
            StudioTab::DevelopRaw => {
                if let Some(host) = &mut self.light {
                    host.draw_embedded(&mut child);
                }
            }
        });
    }

    fn draw_split_body(&mut self, ui: &mut Ui, frame: &eframe::Frame, area: Rect, secondary: StudioTab) {
        let usable_w = (area.width() - SPLIT_DIVIDER_WIDTH).max(2.0);
        let left_w = (usable_w * self.split_ratio).clamp(usable_w * 0.20, usable_w * 0.80).round();
        let left_rect = Rect::from_min_max(area.min, pos2(area.left() + left_w, area.bottom()));
        let div_rect = Rect::from_min_max(pos2(left_rect.right(), area.top()), pos2(left_rect.right() + SPLIT_DIVIDER_WIDTH, area.bottom()));
        let right_rect = Rect::from_min_max(pos2(div_rect.right(), area.top()), area.max);
        let panes = [Pane { studio: self.active_tab, rect: left_rect }, Pane { studio: secondary, rect: right_rect }];
        self.split_panes = Some(panes);

        self.draw_studio_pane(ui, frame, panes[0], "cocut_split_left");
        self.draw_studio_pane(ui, frame, panes[1], "cocut_split_right");

        let div_resp = ui.interact(div_rect, egui::Id::unique("cocut_canvas_split_divider"), Sense::drag());
        if div_resp.dragged() {
            self.split_ratio = ((left_w + div_resp.drag_delta().x) / usable_w).clamp(0.20, 0.80);
        }
        let t = Tokens::get(ui.ctx());
        draw_handle(ui, div_rect, &div_resp, &t);
        // The pane with the keyboard has a thin accent rule along its top.
        let focus_rect = panes[usize::from(self.split_focused_secondary)].rect;
        ui.painter().hline(focus_rect.x_range(), focus_rect.top() + 0.5, Stroke::new(1.0, t.accent));
    }

    /// The Still Tools drawer at the end of `body`; returns the room left for the studios.
    fn draw_drawer(&mut self, ui: &mut Ui, body: Rect) -> Rect {
        let max_drawer = (body.width() * 0.55).max(DRAWER_MIN);
        let width = self.drawer_width.clamp(DRAWER_MIN, max_drawer).round();
        let handle_rect = Rect::from_min_max(pos2(body.right() - width - DRAWER_RESIZE_WIDTH, body.top()), pos2(body.right() - width, body.bottom()));
        let drawer_rect = Rect::from_min_max(pos2(handle_rect.right(), body.top()), body.max);
        let handle_resp = ui.interact(handle_rect, egui::Id::unique("cocut_canvas_drawer_handle"), Sense::drag());
        if handle_resp.dragged() {
            self.drawer_width = (self.drawer_width - handle_resp.drag_delta().x).clamp(DRAWER_MIN, max_drawer);
        }
        draw_handle(ui, handle_rect, &handle_resp, &Tokens::get(ui.ctx()));

        let mut drawer_ui = ui.new_child(UiBuilder::new().max_rect(drawer_rect).id_salt("cocut_canvas_still_tools"));
        drawer_ui.set_clip_rect(drawer_rect.intersect(ui.clip_rect()));
        self.still_tools.show(&mut drawer_ui);
        Rect::from_min_max(body.min, pos2(handle_rect.left(), body.bottom()))
    }

    fn draw(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        let t = Tokens::get(ui.ctx());
        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0.0, t.canvas);

        let row_hidden = self.row_hidden();
        let row = if row_hidden { 0.0 } else { menu_row::HEIGHT };
        let row_rect = Rect::from_min_max(full.min, pos2(full.right(), (full.top() + row).min(full.bottom())));
        if !row_hidden {
            self.row_revealed = false;
            self.draw_menu_row(ui, row_rect);
        }

        let body = Rect::from_min_max(pos2(full.left(), row_rect.bottom()), full.max);
        let studios = if self.drawer_open && !row_hidden { self.draw_drawer(ui, body) } else { body };
        match self.secondary() {
            Some(secondary) => self.draw_split_body(ui, frame, studios, secondary),
            None => {
                self.split_panes = None;
                self.draw_studio_pane(ui, frame, Pane { studio: self.active_tab, rect: studios }, "cocut_canvas_primary");
            }
        }
        if row_hidden {
            self.draw_revealed_row(ui, full);
        }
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
        // Before the runtime reads the input: the press that changes the pane is that pane's.
        self.focus_pressed_pane(ctx, raw_input);
        embed::before_input(ctx, |output: FrameOutput| self.build_frame_input(ctx, output, raw_input));
        let focused = self.focused_studio();
        for studio in self.shown_studios() {
            if studio == focused {
                self.forward_raw_input(ctx, raw_input, studio);
            } else {
                // The other pane sees the pointer, never the keys or the files dropped on this one.
                let files = std::mem::take(&mut raw_input.dropped_files);
                let taken = Taken::from(&mut raw_input.events);
                self.forward_raw_input(ctx, raw_input, studio);
                taken.put_back(&mut raw_input.events);
                raw_input.dropped_files = files;
            }
        }
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        embed::logic(ctx, || self.close_decision());
        let focused = self.focused_studio();
        for studio in self.shown_studios() {
            without_keyboard(ctx, studio != focused, || self.tick_studio(ctx, frame, studio));
        }
        // Photo behind another studio still finishes its saves, keeps its preferences and follows the system's theme.
        if !self.shown_studios().any(|studio| studio == StudioTab::Photo) && self.photo.as_ref().is_some_and(PhotoHost::is_initialized) {
            without_keyboard(ctx, true, || self.tick_studio(ctx, frame, StudioTab::Photo));
        }
        self.follow_theme(ctx);
        self.sync_full_screen(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        #[cfg(not(target_arch = "wasm32"))]
        embed::before_ui(ui.ctx(), frame);
        self.draw(ui, frame);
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

/// The pane `pos` is in.
fn pane_at(panes: &[Pane; 2], pos: Pos2) -> Option<usize> {
    panes.iter().position(|pane| pane.rect.contains(pos))
}

/// Whether `event` comes from the keyboard: keys, text, and the clipboard keys egui turns into events of their own.
fn is_keyboard(event: &egui::Event) -> bool {
    use egui::Event;
    matches!(event, Event::Key { .. } | Event::Text(_) | Event::Ime(_) | Event::Copy | Event::Cut | Event::Paste(_))
}

/// Where the pointer is as of `raw`.
fn last_position(ctx: &egui::Context, raw: &egui::RawInput) -> Option<Pos2> {
    let moved = raw.events.iter().rev().find_map(|event| match event {
        egui::Event::PointerMoved(pos) | egui::Event::PointerButton { pos, .. } => Some(*pos),
        _ => None,
    });
    moved.or_else(|| ctx.input_for(egui::ViewportId::ROOT, |i| i.pointer.latest_pos()))
}

/// A frame's events without the keyboard's, and how to put them back.
struct Taken {
    all: Vec<egui::Event>,
    rest: Vec<egui::Event>,
}

impl Taken {
    fn from(events: &mut Vec<egui::Event>) -> Self {
        let all = std::mem::take(events);
        *events = all.iter().filter(|event| !is_keyboard(event)).cloned().collect();
        Self { all, rest: events.clone() }
    }

    /// The events in their own order. Where the other pane took pointer events, the keys follow what it left.
    fn put_back(self, events: &mut Vec<egui::Event>) {
        if *events == self.rest {
            *events = self.all;
        } else {
            events.extend(self.all.into_iter().filter(is_keyboard));
        }
    }
}

/// Runs `body` with no key of this frame in the context's input while `hide` is set: the pane beside the focused one
/// draws without acting on what is typed there. The modifiers stay, since pointer gestures read them.
fn without_keyboard<R>(ctx: &egui::Context, hide: bool, body: impl FnOnce() -> R) -> R {
    if !hide {
        return body();
    }
    let (taken, held) = ctx.input_mut(|i| (Taken::from(&mut i.events), std::mem::take(&mut i.keys_down)));
    let out = body();
    ctx.input_mut(|i| {
        taken.put_back(&mut i.events);
        i.keys_down = held;
    });
    out
}

/// A resize handle between two regions: a quiet strip that shows the accent under the pointer.
fn draw_handle(ui: &Ui, rect: Rect, response: &egui::Response, t: &Tokens) {
    let active = response.hovered() || response.dragged();
    if active {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
    }
    ui.painter().rect_filled(rect, 0.0, if active { t.accent } else { t.separator });
}

#[cfg(test)]
#[path = "app_tests.rs"]
mod tests;
