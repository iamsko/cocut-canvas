//! Collapsible Still Tools side drawer hosting TypeForge, Layout & Deck,
//! CreatorPack, AssetVault, and Whiteboard through their native `egui` panels
//! and real JSON command dispatchers.

use cocut_assetvault::{AssetVaultSession, AssetVaultUiState, show_assetvault_panel};
use cocut_creatorpack::{CreatorPackSession, CreatorPackUiState, show_creatorpack_studio};
use cocut_layoutdeck::{LayoutDeckUi, PagePreset};
use cocut_typeforge::{TypeForgeSession, TypeForgeUiState, show_typeforge_panel};
use cocut_whiteboard::{WhiteboardSession, WhiteboardUiState, show_whiteboard_studio};
use egui::{Color32, CornerRadius, Margin, RichText, ScrollArea, Stroke, StrokeKind, Ui, vec2};
use serde_json::{Value, json};

const BAR_DARK: Color32 = Color32::from_rgb(0x0E, 0x10, 0x14);
const PANEL_DARK: Color32 = Color32::from_rgb(0x12, 0x15, 0x1C);
const BORDER_DARK: Color32 = Color32::from_rgb(0x20, 0x24, 0x2E);
const INK_DARK: Color32 = Color32::from_rgb(0xEC, 0xEF, 0xF4);
const MUTED_DARK: Color32 = Color32::from_rgb(0x8E, 0x97, 0xA8);

const BAR_LIGHT: Color32 = Color32::from_rgb(0xF3, 0xF4, 0xF6);
const PANEL_LIGHT: Color32 = Color32::from_rgb(0xFF, 0xFF, 0xFF);
const BORDER_LIGHT: Color32 = Color32::from_rgb(0xD4, 0xD8, 0xE0);
const INK_LIGHT: Color32 = Color32::from_rgb(0x18, 0x1B, 0x22);
const MUTED_LIGHT: Color32 = Color32::from_rgb(0x5B, 0x64, 0x74);

const COBALT: Color32 = Color32::from_rgb(0x3B, 0x82, 0xF6);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StillToolKind {
    #[default]
    TypeForge,
    LayoutDeck,
    CreatorPack,
    AssetVault,
    Whiteboard,
}

impl StillToolKind {
    pub const ALL: [Self; 5] = [
        Self::TypeForge,
        Self::LayoutDeck,
        Self::CreatorPack,
        Self::AssetVault,
        Self::Whiteboard,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::TypeForge => "TypeForge",
            Self::LayoutDeck => "Layout",
            Self::CreatorPack => "CreatorPack",
            Self::AssetVault => "AssetVault",
            Self::Whiteboard => "Whiteboard",
        }
    }

    pub const fn default_command(self) -> &'static str {
        match self {
            Self::TypeForge => "typeforge.listGlyphs",
            Self::LayoutDeck => "layout.runPreflight",
            Self::CreatorPack => "creator.listStudios",
            Self::AssetVault => "assetvault.listCategories",
            Self::Whiteboard => "whiteboard.listSurfaces",
        }
    }

    pub fn list_commands(self) -> Value {
        match self {
            Self::TypeForge => cocut_typeforge::list_studio_commands(),
            Self::LayoutDeck => cocut_layoutdeck::list_engine_commands(),
            Self::CreatorPack => cocut_creatorpack::list_studio_commands(),
            Self::AssetVault => cocut_assetvault::list_studio_commands(),
            Self::Whiteboard => cocut_whiteboard::list_studio_commands(),
        }
    }
}

pub struct StillToolsDrawer {
    active: StillToolKind,
    typeforge: Option<TypeForgeUiState>,
    layoutdeck: Option<LayoutDeckUi>,
    creatorpack: Option<CreatorPackUiState>,
    assetvault: Option<AssetVaultUiState>,
    whiteboard: Option<WhiteboardUiState>,
    command_id: String,
    command_params: String,
    command_output: String,
    command_error: bool,
}

impl Default for StillToolsDrawer {
    fn default() -> Self {
        let active = StillToolKind::TypeForge;
        Self {
            active,
            typeforge: None,
            layoutdeck: None,
            creatorpack: None,
            assetvault: None,
            whiteboard: None,
            command_id: active.default_command().to_owned(),
            command_params: "{}".to_owned(),
            command_output: String::new(),
            command_error: false,
        }
    }
}

impl StillToolsDrawer {
    pub fn show(&mut self, ui: &mut Ui, dark: bool) {
        let (bar_bg, panel_bg, border, ink, muted) = if dark {
            (BAR_DARK, PANEL_DARK, BORDER_DARK, INK_DARK, MUTED_DARK)
        } else {
            (BAR_LIGHT, PANEL_LIGHT, BORDER_LIGHT, INK_LIGHT, MUTED_LIGHT)
        };

        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0.0, panel_bg);

        egui::Frame::new()
            .fill(bar_bg)
            .inner_margin(Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                    for tool in StillToolKind::ALL {
                        let selected = self.active == tool;
                        let resp = draw_tool_chip(ui, tool.label(), selected, ink, muted);
                        if resp.clicked() && self.active != tool {
                            self.active = tool;
                            self.command_id = tool.default_command().to_owned();
                            self.command_params = "{}".to_owned();
                            self.command_output.clear();
                            self.command_error = false;
                        }
                    }
                });
            });

        let line_y = ui.cursor().top();
        ui.painter().hline(full.x_range(), line_y, Stroke::new(1.0, border));

        self.show_command_bar(ui, border, ink, muted);

        let sep_y = ui.cursor().top();
        ui.painter().hline(full.x_range(), sep_y, Stroke::new(1.0, border));

        ScrollArea::both()
            .id_salt(("still_tools_body", self.active.label()))
            .auto_shrink([false, false])
            .show(ui, |ui| match self.active {
                StillToolKind::TypeForge => {
                    let state = self.typeforge.get_or_insert_with(TypeForgeUiState::default);
                    if let Some(action) = show_typeforge_panel(ui, state) {
                        match action {
                            cocut_typeforge::TypeForgeAction::ExportTtfBytes { filename, bytes } => {
                                state.status_line = format!("Built {filename} ({} bytes)", bytes.len());
                            }
                        }
                    }
                }
                StillToolKind::LayoutDeck => {
                    let state = self.layoutdeck.get_or_insert_with(LayoutDeckUi::default);
                    state.show(ui);
                }
                StillToolKind::CreatorPack => {
                    let state = self.creatorpack.get_or_insert_with(CreatorPackUiState::default);
                    if let Some(action) = show_creatorpack_studio(ui, state) {
                        match action {
                            cocut_creatorpack::CreatorPackAction::ExportHtml { filename, content } => {
                                state.status_line = format!("Prepared {filename} ({} bytes)", content.len());
                            }
                            cocut_creatorpack::CreatorPackAction::ExportJson { filename, content } => {
                                state.status_line = format!("Prepared {filename} ({} bytes)", content.len());
                            }
                        }
                    }
                }
                StillToolKind::AssetVault => {
                    let state = self.assetvault.get_or_insert_with(AssetVaultUiState::default);
                    show_assetvault_panel(ui, state);
                }
                StillToolKind::Whiteboard => {
                    let state = self.whiteboard.get_or_insert_with(WhiteboardUiState::default);
                    if let Some(action) = show_whiteboard_studio(ui, state) {
                        match action {
                            cocut_whiteboard::WhiteboardAction::ExportFrameRgba { width, height, pixels } => {
                                state.status_line = format!("Rendered {width}x{height} frame ({} bytes)", pixels.len());
                            }
                            cocut_whiteboard::WhiteboardAction::BoardChanged => {
                                state.dirty = true;
                            }
                        }
                    }
                }
            });
    }

    fn show_command_bar(&mut self, ui: &mut Ui, border: Color32, ink: Color32, muted: Color32) {
        let count = command_count(&self.active.list_commands());
        egui::Frame::new()
            .inner_margin(Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(self.active.label()).size(12.0).strong().color(ink));
                    ui.label(RichText::new(format!("{count} commands")).size(11.0).color(muted));
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.command_id)
                            .desired_width((ui.available_width() - 56.0).max(120.0))
                            .hint_text("command.id"),
                    );
                    if ui.button("Run").clicked() {
                        self.run_active_command();
                    }
                });
                ui.add_space(4.0);
                ui.add(
                    egui::TextEdit::singleline(&mut self.command_params)
                        .desired_width(ui.available_width())
                        .hint_text("{\"key\": \"value\"}"),
                );
                if !self.command_output.is_empty() {
                    ui.add_space(4.0);
                    let text_color = if self.command_error {
                        Color32::from_rgb(0xE0, 0x6C, 0x75)
                    } else {
                        muted
                    };
                    egui::Frame::new()
                        .corner_radius(CornerRadius::same(4))
                        .stroke(Stroke::new(1.0, border))
                        .inner_margin(Margin::same(6))
                        .show(ui, |ui| {
                            ui.label(RichText::new(&self.command_output).monospace().size(10.5).color(text_color));
                        });
                }
            });
    }

    fn run_active_command(&mut self) {
        let params: Value = serde_json::from_str(self.command_params.trim()).unwrap_or_else(|_| json!({}));
        let id = self.command_id.trim().to_owned();
        let result = match self.active {
            StillToolKind::TypeForge => {
                let state = self.typeforge.get_or_insert_with(TypeForgeUiState::default);
                let res = cocut_typeforge::execute_studio_command(&mut state.session, &id, params);
                if res.is_ok() {
                    state.mark_dirty();
                }
                res
            }
            StillToolKind::LayoutDeck => {
                let state = self.layoutdeck.get_or_insert_with(LayoutDeckUi::default);
                let mut doc_json = cocut_layoutdeck::document_to_json(&state.doc);
                let res = cocut_layoutdeck::execute_doc_command(&mut doc_json, &id, params);
                if res.is_ok()
                    && let Ok(updated) = cocut_layoutdeck::document_from_json(&doc_json)
                {
                    state.doc = updated;
                }
                res
            }
            StillToolKind::CreatorPack => {
                let state = self.creatorpack.get_or_insert_with(CreatorPackUiState::default);
                cocut_creatorpack::execute_studio_command(&mut state.session, &id, params)
            }
            StillToolKind::AssetVault => {
                let state = self.assetvault.get_or_insert_with(AssetVaultUiState::default);
                cocut_assetvault::execute_studio_command(&mut state.session, &id, params)
            }
            StillToolKind::Whiteboard => {
                let state = self.whiteboard.get_or_insert_with(WhiteboardUiState::default);
                let res = cocut_whiteboard::execute_studio_command(&mut state.session, &id, params);
                if res.is_ok() {
                    state.dirty = true;
                }
                res
            }
        };

        match result {
            Ok(val) => {
                self.command_error = false;
                let summary = serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string());
                self.command_output = truncate_output(&summary, 420);
            }
            Err(err) => {
                self.command_error = true;
                self.command_output = err;
            }
        }
    }

    pub fn trim_caches(&mut self) {
        if let Some(tf) = &mut self.typeforge {
            tf.session.trim_caches();
        }
        if let Some(av) = &mut self.assetvault {
            av.session.trim_caches();
        }
        if let Some(wb) = &mut self.whiteboard {
            wb.session.trim_caches();
        }
    }
}

fn draw_tool_chip(ui: &mut Ui, label: &str, selected: bool, ink: Color32, muted: Color32) -> egui::Response {
    let text_color = if selected { ink } else { muted };
    let (rect, resp) = ui.allocate_exact_size(vec2(74.0, 24.0), egui::Sense::click());
    if selected {
        ui.painter().rect_stroke(rect, CornerRadius::same(4), Stroke::new(1.0, COBALT), StrokeKind::Inside);
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(4), Color32::from_rgba_unmultiplied(255, 255, 255, 10));
    }
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(11.5),
        text_color,
    );
    resp
}

fn command_count(val: &Value) -> usize {
    val.get("commands")
        .and_then(Value::as_array)
        .map_or_else(|| val.as_array().map_or(0, Vec::len), Vec::len)
}

fn truncate_output(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(max_chars).collect();
    out.push_str("\n...");
    out
}

/// Lazily initialized headless sessions for the 5 built-in still studios.
#[derive(Default)]
pub struct StillSessions {
    typeforge: Option<TypeForgeSession>,
    layout_doc: Option<Value>,
    creatorpack: Option<CreatorPackSession>,
    assetvault: Option<AssetVaultSession>,
    whiteboard: Option<WhiteboardSession>,
}

/// Shared headless session dispatcher used by the stdio MCP server.
pub fn dispatch_headless_still(
    studio: &str,
    command: &str,
    params: Value,
    sessions: &mut StillSessions,
) -> Result<Value, String> {
    let list_only = matches!(command, "list" | "commands");
    match studio.to_ascii_lowercase().as_str() {
        "typeforge" => {
            if list_only {
                return Ok(cocut_typeforge::list_studio_commands());
            }
            let s = sessions.typeforge.get_or_insert_with(TypeForgeSession::default);
            cocut_typeforge::execute_studio_command(s, command, params)
        }
        "layoutdeck" | "layout" => {
            if list_only {
                return Ok(cocut_layoutdeck::list_engine_commands());
            }
            let doc = sessions
                .layout_doc
                .get_or_insert_with(|| cocut_layoutdeck::new_doc_json("CoCut Layout", PagePreset::A4Portrait));
            cocut_layoutdeck::execute_doc_command(doc, command, params)
        }
        "creatorpack" => {
            if list_only {
                return Ok(cocut_creatorpack::list_studio_commands());
            }
            let s = sessions.creatorpack.get_or_insert_with(CreatorPackSession::default);
            cocut_creatorpack::execute_studio_command(s, command, params)
        }
        "assetvault" => {
            if list_only {
                return Ok(cocut_assetvault::list_studio_commands());
            }
            let s = sessions.assetvault.get_or_insert_with(AssetVaultSession::default);
            cocut_assetvault::execute_studio_command(s, command, params)
        }
        "whiteboard" => {
            if list_only {
                return Ok(cocut_whiteboard::list_studio_commands());
            }
            let s = sessions.whiteboard.get_or_insert_with(WhiteboardSession::default);
            cocut_whiteboard::execute_studio_command(s, command, params)
        }
        other => Err(format!("unknown still studio `{other}` (expected typeforge, layoutdeck, creatorpack, assetvault, or whiteboard)")),
    }
}
