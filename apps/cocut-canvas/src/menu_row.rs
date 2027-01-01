//! The window's one menu row: the focused studio's menus at the start, and the studio selector with the window's own
//! controls at the end. A narrow window folds the end into one menu; the menus fold their titles into "…" themselves.

use craft::behavior::IconId;
use craft::theme::ControlSize;
use craft::ui::buttons::{Button, IconButton, ToggleButton};
use craft::ui::choice::Segmented;
use craft::ui::contract::{Bind, Entry, Gap, Props as _, Show as _, ShowContainer as _, Trigger};
use craft::ui::display::Divider;
use craft::ui::layout_components::Row;
use craft::ui::menu::{Menu, MenuItem};
use craft::ui::style::{GlyphRole, Variant};
use egui::{Color32, CornerRadius, Rect, Sense, Stroke, Ui, UiBuilder, pos2, vec2};
use photocraft_ui_egui::theme::{AppTheme, Tokens};

use crate::app::StudioTab;
use crate::appearance;

pub const HEIGHT: f32 = 28.0;
/// The room the menus keep before the controls at the end fold into one menu.
const MENUS_MIN: f32 = 560.0;
const EDGE: f32 = 6.0;
const MARK_SIDE: f32 = 16.0;
const BRAND_BLUE: Color32 = Color32::from_rgb(0x3B, 0x82, 0xF6);

/// What the row shows of the window.
pub struct State<'a> {
    pub studio: StudioTab,
    /// The second studio while Split View is on.
    pub secondary: Option<StudioTab>,
    pub tools_open: bool,
    pub theme: &'a AppTheme,
    /// A message of the host's own; empty most of the time.
    pub notice: &'a str,
}

/// What was picked in the row this pass.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Studio(StudioTab),
    Secondary(StudioTab),
    Split(bool),
    Tools(bool),
    Theme(AppTheme),
    DismissNotice,
}

/// The measured width of the controls at the end, from the last pass that showed them whole.
#[derive(Clone, Copy, Debug, Default)]
pub struct Measured {
    full: Option<f32>,
}

/// Draws the row in `rect`; `menus` draws the focused studio's menu bar in the room it gets.
pub fn show(ui: &mut Ui, rect: Rect, state: &State<'_>, measured: &mut Measured, menus: impl FnOnce(&mut Ui)) -> Vec<Action> {
    let t = Tokens::get(ui.ctx());
    ui.painter().rect_filled(rect, 0.0, t.chrome);
    let pixel = 1.0 / ui.ctx().pixels_per_point();
    ui.painter().rect_filled(Rect::from_min_max(pos2(rect.left(), rect.bottom() - pixel), rect.max), 0.0, t.separator);

    let mut actions = Vec::new();
    let inner = Rect::from_min_max(pos2(rect.left() + EDGE, rect.top()), pos2(rect.right() - EDGE, rect.bottom() - pixel));
    let full = measured.full.unwrap_or(0.0);
    let compact = folds(inner.width(), full);

    let mut end = ui.new_child(UiBuilder::new().max_rect(inner).id_salt("cocut-menu-row-end").layout(egui::Layout::right_to_left(egui::Align::Center)));
    end.set_clip_rect(rect.intersect(ui.clip_rect()));
    if compact {
        folded(&mut end, state, &mut actions);
    } else {
        whole(&mut end, state, &mut actions);
    }
    let end_left = end.min_rect().left().min(inner.right());
    if !compact {
        let width = inner.right() - end_left;
        if measured.full.is_none_or(|known| (known - width).abs() > 0.5) {
            measured.full = Some(width);
            ui.ctx().request_repaint();
        }
    }

    let mark = Rect::from_center_size(pos2(inner.left() + MARK_SIDE / 2.0, inner.center().y), vec2(MARK_SIDE, MARK_SIDE));
    brand_mark(ui, mark);
    let room = Rect::from_min_max(pos2(mark.right() + EDGE, inner.top()), pos2((end_left - EDGE).max(mark.right() + EDGE), inner.bottom()));
    let mut start = ui.new_child(UiBuilder::new().max_rect(room).id_salt("cocut-menu-row-menus").layout(egui::Layout::left_to_right(egui::Align::Center)));
    start.set_clip_rect(room.intersect(ui.clip_rect()));
    menus(&mut start);
    if !state.notice.is_empty() {
        notice(&mut start, state.notice, &t, &mut actions);
    }
    actions
}

/// Whether the controls at the end fold into one menu: whole, they would leave the menus too little room.
fn folds(row: f32, controls: f32) -> bool {
    controls > 0.0 && row - controls < MENUS_MIN
}

/// Every control, from the end of the row to its middle.
fn whole(ui: &mut Ui, state: &State<'_>, actions: &mut Vec<Action>) {
    let appearance = IconButton::new(IconId::new("contrast")).label("Interface brightness").glyphs(GlyphRole::Tool).size(ControlSize::Sm).show(ui);
    Menu::new("Interface brightness").opened_by(&appearance.response, Trigger::Click).show(ui, |ui, _| theme_rows(ui, state, actions));

    let mut tools = state.tools_open;
    ToggleButton::new("Still Tools", Bind::bound(&mut tools))
        .icon(IconId::new("panel_right"))
        .icon_only()
        .glyphs(GlyphRole::Tool)
        .variant(Variant::GHOST)
        .size(ControlSize::Sm)
        .tooltip("Still Tools: TypeForge, Layout, CreatorPack, AssetVault, Whiteboard")
        .show(ui);
    if tools != state.tools_open {
        actions.push(Action::Tools(tools));
    }

    if let Some(secondary) = state.secondary {
        let button = Button::new(secondary.label())
            .trailing_icon(IconId::new("chevron_down"))
            .variant(Variant::GHOST)
            .size(ControlSize::Sm)
            .tooltip("The studio in the other pane of Split View")
            .show(ui);
        Menu::new("Second studio").opened_by(&button.response, Trigger::Click).show(ui, |ui, _| secondary_rows(ui, state, actions));
    }
    let mut split = state.secondary.is_some();
    ToggleButton::new("Split View", Bind::bound(&mut split))
        .icon(IconId::new("split_vertical"))
        .icon_only()
        .glyphs(GlyphRole::Tool)
        .variant(Variant::GHOST)
        .size(ControlSize::Sm)
        .tooltip("Split View: two studios side by side")
        .show(ui);
    if split != state.secondary.is_some() {
        actions.push(Action::Split(split));
    }

    let entries = StudioTab::ALL.map(|studio| Entry::new(studio, studio.label()));
    let mut studio = state.studio;
    Row::new().gap(Gap::Item).show(ui, |ui, _| {
        Segmented::new("Studio", Bind::bound(&mut studio), &entries).size(ControlSize::Sm).show(ui);
    });
    if studio != state.studio {
        actions.push(Action::Studio(studio));
    }
}

/// The narrow row's one button, named by the studio, with everything in its menu.
fn folded(ui: &mut Ui, state: &State<'_>, actions: &mut Vec<Action>) {
    let button = Button::new(state.studio.label())
        .trailing_icon(IconId::new("chevron_down"))
        .variant(Variant::GHOST)
        .size(ControlSize::Sm)
        .tooltip("Studios and window options")
        .show(ui);
    Menu::new("Studios and window options").opened_by(&button.response, Trigger::Click).show(ui, |ui, _| {
        for studio in StudioTab::ALL {
            if MenuItem::new(studio.label()).radio_mark(studio == state.studio).show(ui).ran {
                actions.push(Action::Studio(studio));
            }
        }
        Divider::horizontal().show(ui);
        if MenuItem::new("Split View").check(state.secondary.is_some()).show(ui).ran {
            actions.push(Action::Split(state.secondary.is_none()));
        }
        if state.secondary.is_some() {
            Menu::submenu_row(ui, "Second Studio", |ui, _| secondary_rows(ui, state, actions));
        }
        if MenuItem::new("Still Tools").check(state.tools_open).show(ui).ran {
            actions.push(Action::Tools(!state.tools_open));
        }
        Menu::submenu_row(ui, "Interface Brightness", |ui, _| theme_rows(ui, state, actions));
    });
}

fn secondary_rows(ui: &mut Ui, state: &State<'_>, actions: &mut Vec<Action>) {
    for studio in StudioTab::ALL.into_iter().filter(|studio| *studio != state.studio) {
        if MenuItem::new(studio.label()).radio_mark(state.secondary == Some(studio)).show(ui).ran {
            actions.push(Action::Secondary(studio));
        }
    }
}

fn theme_rows(ui: &mut Ui, state: &State<'_>, actions: &mut Vec<Action>) {
    for theme in appearance::choices() {
        if MenuItem::new(appearance::label(&theme)).radio_mark(theme == *state.theme).show(ui).ran {
            actions.push(Action::Theme(theme));
        }
    }
}

/// The host's message after the menus; a click puts it away.
fn notice(ui: &mut Ui, text: &str, t: &Tokens, actions: &mut Vec<Action>) {
    ui.add_space(EDGE);
    let label = egui::Label::new(egui::RichText::new(text).size(11.0).color(t.text_dim)).truncate().sense(Sense::click());
    if ui.add(label).on_hover_text(text).clicked() {
        actions.push(Action::DismissNotice);
    }
}

fn brand_mark(ui: &Ui, rect: Rect) {
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(3), BRAND_BLUE);
    let inner = rect.shrink(4.0);
    painter.line_segment([inner.left_bottom(), inner.right_top()], Stroke::new(1.6, Color32::WHITE));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_controls_fold_only_when_the_menus_would_lose_their_room() {
        assert!(!folds(1428.0, 360.0));
        assert!(!folds(948.0, 360.0));
        assert!(folds(700.0, 360.0));
        assert!(!folds(500.0, 0.0), "nothing measured yet: the whole controls are drawn once to be measured");
    }
}
