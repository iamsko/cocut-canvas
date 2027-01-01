#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unimplemented,
        clippy::todo,
        clippy::unreachable
    )
)]

mod app;
mod appearance;
mod mcp_server;
mod menu_row;
mod photo_services;
mod still_tools;

fn wants_mcp_mode() -> bool {
    matches!(
        std::env::args_os().nth(1).and_then(|s| s.into_string().ok()).as_deref(),
        Some("mcp" | "--mcp")
    )
}

fn main() -> eframe::Result {
    if wants_mcp_mode() {
        if let Err(err) = mcp_server::run_stdio() {
            eprintln!("CoCut Canvas MCP error: {err}");
            std::process::exit(1);
        }
        return Ok(());
    }

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("CoCut Canvas")
            .with_app_id("com.cocut.canvas")
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([960.0, 600.0]),
        ..Default::default()
    };

    eframe::run_native(
        "CoCut Canvas",
        native_options,
        Box::new(|cc| Ok(Box::new(app::CocutCanvasApp::new(cc)))),
    )
}
