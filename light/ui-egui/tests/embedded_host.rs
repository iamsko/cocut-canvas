//! Develop RAW hosted in another app's window: whose colours its chrome has, and where its menus are.

use lightcraft_ui_egui::headless::HeadlessView;
use lightcraft_ui_egui::panels::topbar;
use lightcraft_ui_egui::theme::{self, ThemeKind};
use lightcraft_ui_egui::{LightHost, LightcraftApp, Services, menubar};

fn host_colors(dark: bool, chrome: u8) -> theme::HostColors {
    let gray = egui::Color32::from_gray;
    theme::HostColors {
        dark,
        chrome: gray(chrome),
        canvas: gray(40),
        dock: gray(66),
        field: gray(69),
        field_border: gray(90),
        hover: gray(95),
        pressed: gray(60),
        selected: gray(107),
        separator: gray(56),
        text: gray(238),
        text_dim: gray(190),
        text_faint: gray(130),
        icon: gray(226),
    }
}

/// Develop draws its chrome in the host's colours and keeps its own for the photo's marks; a change of brightness
/// within one mode reaches the tokens, and the host's own style is left alone.
#[test]
fn host_colors_reach_the_chrome_and_follow_each_change() {
    let ctx = egui::Context::default();
    let fill_before = ctx.global_style().visuals.panel_fill;
    let mut host = LightHost::new();
    let medium = host_colors(true, 83);
    host.sync_host_colors(medium);
    host.app_mut().sync_theme(&ctx);
    let t = theme::Tokens::get(&ctx);
    assert_eq!((t.chrome, t.canvas, t.grid_bg, t.cell), (medium.chrome, medium.canvas, medium.canvas, medium.dock));
    assert_eq!((t.field, t.divider, t.text, t.icon), (medium.field, medium.separator, medium.text, medium.icon));
    assert_eq!((t.cell_selected, t.tool_active), (medium.selected, medium.selected));
    let own = theme::Tokens::for_kind(ThemeKind::Charcoal);
    assert_eq!((t.scope_red, t.star, t.reject), (own.scope_red, own.star, own.reject));
    assert!(t.top_bar_h < own.top_bar_h && t.bottom_bar_h < own.bottom_bar_h, "the host's bar heights");

    let darker = host_colors(true, 50);
    host.sync_host_colors(darker);
    host.app_mut().sync_theme(&ctx);
    assert_eq!(theme::Tokens::get(&ctx).chrome, darker.chrome, "another brightness of the same mode");
    assert_eq!(theme::shown_host_colors(&ctx), Some(darker));

    host.sync_host_colors(host_colors(false, 200));
    host.app_mut().sync_theme(&ctx);
    assert_eq!(theme::current(&ctx), Some(ThemeKind::Silver));

    host.sync_host_theme(true);
    host.app_mut().sync_theme(&ctx);
    assert_eq!(theme::shown_host_colors(&ctx), None);
    assert_eq!(theme::Tokens::get(&ctx).chrome, own.chrome, "without host colours Develop's own are back");
    assert_eq!(ctx.global_style().visuals.panel_fill, fill_before);
}

/// The texts `draw` paints once its layout has settled.
fn painted(app: &mut LightcraftApp, mut draw: impl FnMut(&mut LightcraftApp, &mut egui::Ui)) -> Vec<String> {
    let mut view = HeadlessView::new();
    // The runtime is the host's: an app that is not embedded installs it here.
    LightcraftApp::new(lightcraft_engine::Session::with_demo(), Services::default()).install_framework(&view.ctx);
    for frame in 0..3 {
        let raw = HeadlessView::raw_input(egui::vec2(1600.0, 900.0), 1.0, f64::from(frame) / 60.0, vec![]);
        view.run(raw, |ui| draw(app, ui));
    }
    view.painted_text()
}

/// Embedded, the menus are in the host's menu row and not a second time in Develop's own top bar.
#[test]
fn the_menus_are_in_the_hosts_row_only() {
    let has_menus = |texts: &[String]| ["File", "Edit", "View"].iter().all(|title| texts.iter().any(|text| text == title));
    let mut alone = LightcraftApp::new(lightcraft_engine::Session::with_demo(), Services::default());
    alone.native_menu = false;
    assert!(has_menus(&painted(&mut alone, topbar::show)), "in its own window the top bar holds them");

    let mut host = LightHost::new();
    host.app_mut().native_menu = false;
    let bar = painted(host.app_mut(), topbar::show);
    assert!(!bar.iter().any(|text| text == "File" || text == "Edit"), "{bar:?}");
    let row = painted(host.app_mut(), |app, ui| {
        menubar::show_in_window(app, ui, ui.available_width());
    });
    assert!(has_menus(&row), "{row:?}");
}
