use super::*;
use egui::{Event, Key, Modifiers, RawInput, vec2};

fn app(ctx: &egui::Context) -> CocutCanvasApp {
    CocutCanvasApp::with_photo(ctx, PhotoHost::new(ctx.clone()), None, None)
}

/// Runs one frame of the whole window, in eframe's order, with `events` arriving in it.
fn frame(app: &mut CocutCanvasApp, ctx: &egui::Context, events: Vec<Event>) {
    use eframe::App as _;
    let mut eframe_frame = eframe::Frame::_new_kittest();
    let mut raw = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))), events, focused: true, ..Default::default() };
    app.raw_input_hook(ctx, &mut raw);
    let mut output = ctx.run_ui(raw, |ui| {
        app.logic(ui.ctx(), &mut eframe_frame);
        app.draw(ui, &eframe_frame);
    });
    // No painter takes the textures here, and egui refuses to drop them unhandled.
    output.textures_delta.clear();
}

fn press(pos: Pos2) -> Event {
    Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }
}

fn release(pos: Pos2) -> Event {
    Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }
}

/// The first frame is already Pro Medium Gray, in the shared visuals and in the studios' tokens, and each pick in the
/// appearance menu reaches all of them at once and stays.
#[test]
fn the_pro_theme_is_on_screen_from_the_first_frame_and_after_every_pick() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    assert_eq!(Tokens::get(&ctx), AppTheme::pro_medium().tokens(), "before the first frame");
    frame(&mut app, &ctx, vec![]);
    assert_eq!(Tokens::get(&ctx), AppTheme::pro_medium().tokens(), "first frame");
    for studio in StudioTab::ALL {
        app.run(&ctx, Action::Studio(studio));
        frame(&mut app, &ctx, vec![]);
    }
    for theme in [AppTheme::pro_light(), AppTheme::pro(), AppTheme::pro_medium()] {
        app.run(&ctx, Action::Theme(theme.clone()));
        for _ in 0..3 {
            frame(&mut app, &ctx, vec![]);
        }
        assert!(app.theme == theme);
        assert_eq!(Tokens::get(&ctx), theme.tokens());
        assert_eq!(ctx.global_style().visuals.dark_mode, theme.is_dark());
        assert_eq!(app.vector.as_ref().unwrap().app().session.prefs.ui_brightness, appearance::illustration(&theme).id());
        assert_eq!(lightcraft_ui_egui::theme::shown_host_colors(&ctx), Some(appearance::develop(&theme)));
    }
}

/// The studio starts right under the one menu row and draws no menu strip of its own.
#[test]
fn nothing_repeats_the_menu_row() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    for _ in 0..2 {
        frame(&mut app, &ctx, vec![]);
    }
    assert!(menu_row::HEIGHT <= 30.0);
    assert!(!app.photo.as_mut().unwrap().app_mut().ui.panels.menu_bar);
}

#[test]
fn a_press_in_a_pane_gives_its_studio_the_keyboard_and_the_menus() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    app.run(&ctx, Action::Split(true));
    for _ in 0..2 {
        frame(&mut app, &ctx, vec![]);
    }
    let panes = app.split_panes.unwrap();
    assert_eq!(app.focused_studio(), StudioTab::Photo);
    let in_second = panes[1].rect.center();
    frame(&mut app, &ctx, vec![Event::PointerMoved(in_second), press(in_second)]);
    assert_eq!(app.focused_studio(), StudioTab::Illustration, "in the frame of the press itself");
    frame(&mut app, &ctx, vec![release(in_second)]);
    // The selector works on the focused pane, and Split View off keeps the studio the user is in.
    app.run(&ctx, Action::Studio(StudioTab::DevelopRaw));
    assert_eq!((app.active_tab, app.secondary()), (StudioTab::Photo, Some(StudioTab::DevelopRaw)));
    app.run(&ctx, Action::Split(false));
    assert_eq!((app.active_tab, app.secondary()), (StudioTab::DevelopRaw, None));
}

/// B picks Photo's Brush only while Photo has the keyboard.
#[test]
fn a_shortcut_reaches_only_the_focused_studio() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    app.run(&ctx, Action::Split(true));
    app.photo.as_mut().unwrap().app_mut().session.execute("file.new", serde_json::json!({"width": 64, "height": 48})).unwrap();
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    let key = |key: Key, text: &str| {
        let down = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
        vec![down(true), Event::Text(text.to_owned()), down(false)]
    };
    let tool = |app: &mut CocutCanvasApp| app.photo.as_mut().unwrap().app_mut().ui.tool;
    let before = tool(&mut app);
    app.split_focused_secondary = true;
    for events in [key(Key::B, "b"), vec![], vec![]] {
        frame(&mut app, &ctx, events);
    }
    assert_eq!(tool(&mut app), before, "typed in Illustration's pane");
    app.split_focused_secondary = false;
    for events in [vec![], key(Key::B, "b"), vec![], vec![]] {
        frame(&mut app, &ctx, events);
    }
    assert!(tool(&mut app).is_brushlike(), "typed in Photo's pane");
}

#[test]
fn the_keyboard_comes_back_whole_after_the_other_pane() {
    let ctx = egui::Context::default();
    let typed = Event::Text("v".into());
    let raw = RawInput { events: vec![Event::PointerMoved(pos2(4.0, 4.0)), typed.clone()], ..Default::default() };
    let mut output = ctx.run_ui(raw, |ui| {
        let ctx = ui.ctx();
        without_keyboard(ctx, true, || ctx.input(|i| assert!(!i.events.contains(&typed) && i.events.len() == 1)));
        ctx.input(|i| assert!(i.events.contains(&typed) && i.events.len() == 2));
        without_keyboard(ctx, false, || ctx.input(|i| assert!(i.events.contains(&typed))));
    });
    output.textures_delta.clear();
}

#[test]
fn full_screen_follows_the_mode_and_the_system() {
    let mut full = FullScreen::default();
    assert_eq!(full.step(false, Some(false)), FullScreenStep::Nothing);
    assert_eq!(full.step(true, Some(false)), FullScreenStep::Enter);
    assert_eq!(full.step(true, Some(false)), FullScreenStep::Nothing, "the system has not answered yet");
    assert_eq!(full.step(true, Some(true)), FullScreenStep::Nothing);
    assert_eq!(full.step(true, Some(false)), FullScreenStep::ResetMode, "left with the system's own control");
    assert_eq!(full.step(true, Some(false)), FullScreenStep::Enter);
    assert_eq!(full.step(false, Some(true)), FullScreenStep::Leave);
}
