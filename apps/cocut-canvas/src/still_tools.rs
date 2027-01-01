//! Collapsible Still Tools side drawer hosting TypeForge, Layout & Deck,
//! CreatorPack, AssetVault, and Whiteboard through their native `egui` panels
//! and real JSON command dispatchers.

use cocut_assetvault::{AssetVaultSession, AssetVaultUiState, show_assetvault_panel};
use cocut_creatorpack::{CreatorPackSession, CreatorPackUiState, show_creatorpack_studio};
use cocut_layoutdeck::{LayoutDeckUi, PagePreset};
use cocut_typeforge::{TypeForgeSession, TypeForgeUiState, show_typeforge_panel};
use cocut_whiteboard::{WhiteboardSession, WhiteboardUiState, show_whiteboard_studio};
use egui::{Margin, RichText, ScrollArea, Stroke, Ui, vec2};
use photocraft_ui_egui::theme::Tokens;
use serde_json::{Value, json};

/// The height of a panel group's tab strip.
const TAB_HEIGHT: f32 = 25.0;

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
    pub fn show(&mut self, ui: &mut Ui) {
        let t = Tokens::get(ui.ctx());
        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0.0, t.dock);
        ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
        // The tools take their colours from the visuals: here their ground is the dock, not the window's chrome.
        ui.visuals_mut().panel_fill = t.dock;

        // The tool tabs, as a panel group's: one flush strip, the active tab continuous with the panel under it.
        let strip = egui::Rect::from_min_size(full.min, vec2(full.width(), TAB_HEIGHT));
        ui.painter().rect_filled(strip, 0.0, t.tab_strip);
        ui.scope_builder(egui::UiBuilder::new().max_rect(strip).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for tool in StillToolKind::ALL {
                let selected = self.active == tool;
                if tool_tab(ui, tool.label(), selected, &t).clicked() && !selected {
                    self.active = tool;
                    self.command_id = tool.default_command().to_owned();
                    self.command_params = "{}".to_owned();
                    self.command_output.clear();
                    self.command_error = false;
                }
            }
        });

        self.show_command_bar(ui, &t);
        ui.painter().hline(full.x_range(), ui.cursor().top(), Stroke::new(1.0, t.separator));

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

    fn show_command_bar(&mut self, ui: &mut Ui, t: &Tokens) {
        let count = command_count(&self.active.list_commands());
        egui::Frame::new()
            .inner_margin(Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(self.active.label()).size(12.0).strong().color(t.text));
                    ui.label(RichText::new(format!("{count} commands")).size(11.0).color(t.text_dim));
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
                    let text_color = if self.command_error { t.danger } else { t.text_dim };
                    egui::Frame::new()
                        .fill(t.field)
                        .stroke(Stroke::new(1.0, t.field_border))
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

fn tool_tab(ui: &mut Ui, label: &str, selected: bool, t: &Tokens) -> egui::Response {
    let font = egui::FontId::proportional(11.5);
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, if selected { t.text } else { t.text_dim });
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 16.0, TAB_HEIGHT), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, selected, label));
    if selected {
        ui.painter().rect_filled(rect, 0.0, t.dock);
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, 0.0, t.hover);
    }
    ui.painter().vline(rect.right() - 0.5, rect.y_range(), Stroke::new(1.0, t.separator));
    let at = rect.center() - galley.size() / 2.0;
    ui.painter().galley(at, galley, t.text);
    if resp.has_focus() {
        ui.painter().rect_stroke(rect, 0.0, Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
    }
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
