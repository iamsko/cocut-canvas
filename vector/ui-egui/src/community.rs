//! Community and project links (disabled in CoCut's integrated Vector studio).

use egui::Ui;

use crate::VectorcraftApp;

/// External community button (no-op in CoCut).
pub fn discord_button(_app: &mut VectorcraftApp, _ui: &mut Ui) {}

/// Project links (empty in CoCut).
pub fn link_urls(_app: &mut VectorcraftApp) -> [(&'static str, String); 0] {
    []
}
