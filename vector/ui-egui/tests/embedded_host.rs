//! Illustration hosted in another app's window: its brightness, and the bars it draws itself.

use std::sync::Arc;

use craft::host::target::ShellInfo;
use craft::ui::runtime::InstallSpec;
use craft::ui::runtime::env::{Env, RootEnv};
use craft::ui::runtime::frame::{FrameInput, FrameOutput};
use craft::ui::shell::embed;
use egui::{Rect, Shape, vec2};
use vectorcraft_ui_egui::VectorHost;
use vectorcraft_ui_egui::theme::{Brightness, root_theme};

/// The host's brightness sets the theme, the level View › Interface Brightness shows and the saved preference.
#[test]
fn host_brightness_reaches_the_theme_and_the_preference() {
    let mut host = VectorHost::new();
    let mut ids = Vec::new();
    for brightness in Brightness::ALL {
        host.sync_host_brightness(brightness);
        let app = host.app();
        assert_eq!(app.ui.brightness, brightness);
        assert_eq!(app.session.prefs.ui_brightness, brightness.id());
        let (theme, mode, _) = root_theme(&app.session.prefs);
        ids.push((theme.as_str().to_owned(), format!("{mode:?}")));
    }
    ids.dedup();
    assert_eq!(ids.len(), 4, "four brightnesses, four looks: {ids:?}");
    host.sync_host_theme(true);
    assert_eq!(host.app().ui.brightness, Brightness::MediumDark);
    host.sync_host_theme(false);
    assert_eq!(host.app().ui.brightness, Brightness::Light);
}

/// The texts of `shape` with the places they are drawn at.
fn texts(shape: &Shape, out: &mut Vec<(String, Rect)>) {
    match shape {
        Shape::Text(text) => out.push((text.galley.text().to_owned(), text.visual_bounding_rect())),
        Shape::Vec(shapes) => shapes.iter().for_each(|shape| texts(shape, out)),
        Shape::PaintChunk(chunk) => chunk.iter().for_each(|clipped| texts(&clipped.shape, out)),
        _ => {}
    }
}

const SIZE: egui::Vec2 = vec2(1600.0, 900.0);

/// A context with the runtime installed, as a host installs it.
fn context() -> egui::Context {
    let ctx = egui::Context::default();
    let spec = InstallSpec::new(ShellInfo::default(), Arc::new(craft::window::system::NoWindows));
    embed::install(&ctx, spec, &vectorcraft_ui_egui::ui_fonts()).unwrap();
    ctx
}

/// Runs four frames of the host's window with `events` in the first, and gives the texts of the last with their places
/// and clips.
fn frames(ctx: &egui::Context, host: &mut VectorHost, mut events: Vec<egui::Event>) -> Vec<(String, Rect, Rect)> {
    let mut shown = Vec::new();
    for _ in 0..4 {
        let time = ctx.input(|i| i.time) + 1.0 / 60.0;
        let mut raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, SIZE)),
            time: Some(time),
            focused: true,
            events: std::mem::take(&mut events),
            ..Default::default()
        };
        embed::before_input(ctx, |out: FrameOutput| FrameInput::new(RootEnv::new()).commands(host.command_input_embedded(ctx, out)));
        host.raw_input_embedded(ctx, &mut raw);
        let mut out = ctx.run_ui(raw, |ui| {
            host.logic_embedded(ui.ctx());
            host.draw_embedded(ui);
        });
        out.textures_delta.clear();
        shown.clear();
        for clipped in &out.shapes {
            let mut found = Vec::new();
            texts(&clipped.shape, &mut found);
            shown.extend(found.into_iter().map(|(text, rect)| (text, rect, clipped.clip_rect)));
        }
    }
    shown
}

/// The status bar's text stands whole and centred in its strip at the window's bottom, and no menu strip is drawn over
/// the workspace: the menus are the host's.
#[test]
fn the_bars_hold_their_contents_and_the_menus_stay_with_the_host() {
    let ctx = context();
    let mut host = VectorHost::with_document("Bars", 320.0, 240.0);
    host.app_mut().ui.status = "Ready for the status bar".into();
    let shown = frames(&ctx, &mut host, vec![]);
    assert!(!shown.iter().any(|(text, ..)| matches!(text.as_str(), "File" | "Object" | "Effect")), "the menus are the host's");
    let (_, at, clip) = shown.iter().find(|(text, ..)| text.starts_with("Ready for the status")).expect("the status message shows");
    assert!(at.top() >= clip.top() && at.bottom() <= clip.bottom(), "{at:?} whole in {clip:?}");
    let strip = Env::of_root(&ctx).tokens.size.bar.status;
    assert!((SIZE.y - strip / 2.0 - at.center().y).abs() <= 2.0, "{at:?} centred in the strip");
}

/// Alone in the host's window, Illustration shows its own dialogs: Ctrl+N opens New Document.
#[test]
fn a_dialog_shows_when_no_other_studio_draws_in_the_window() {
    let ctx = context();
    let mut host = VectorHost::new();
    host.set_alone(true);
    frames(&ctx, &mut host, vec![]);
    let modifiers = egui::Modifiers { ctrl: true, command: true, ..Default::default() };
    let key = |pressed| egui::Event::Key { key: egui::Key::N, physical_key: None, pressed, repeat: false, modifiers };
    let shown = frames(&ctx, &mut host, vec![key(true), key(false)]);
    assert!(shown.iter().any(|(text, ..)| text == "New Document"), "{:?}", shown.iter().map(|(text, ..)| text).collect::<Vec<_>>());
}
