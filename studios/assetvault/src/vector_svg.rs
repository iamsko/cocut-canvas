//! Crisp SVG vector path generator for documentary motion arrows, callouts,
//! lower-thirds, and torn archival paper clip paths.

use serde::{Deserialize, Serialize};

use crate::catalog::VaultError;

/// Generated SVG document descriptor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SvgAsset {
    pub id: String,
    pub view_box: String,
    pub path_data: String,
    pub svg_markup: String,
}

/// Generate a standalone SVG string and path data for a vector asset ID.
pub fn generate_svg_asset(asset_id: &str) -> Result<SvgAsset, VaultError> {
    let (view_box, path_data, stroke_hex, fill_hex) = match asset_id {
        "arrow.doc_curved" => (
            "0 0 240 120",
            "M 20 95 Q 90 12 206 54 M 186 38 L 210 55 L 182 68",
            "#ECEFF4",
            "none",
        ),
        "arrow.double_bracket" => (
            "0 0 240 120",
            "M 36 24 L 20 24 L 20 96 L 36 96 M 204 24 L 220 24 L 220 96 L 204 96 M 28 60 L 212 60",
            "#3B82F6",
            "none",
        ),
        "arrow.reticle_callout" => (
            "0 0 240 140",
            "M 24 44 L 24 24 L 44 24 M 116 24 L 136 24 L 136 44 M 136 96 L 136 116 L 116 116 M 44 116 L 24 116 L 24 96 M 136 68 L 218 42",
            "#D49B4B",
            "none",
        ),
        "arrow.dashed_arc" => (
            "0 0 240 120",
            "M 18 90 C 60 10, 165 12, 214 68 M 196 58 L 216 70 L 202 88",
            "#60A5FA",
            "none",
        ),
        "lower.minimal_svg" => (
            "0 0 480 120",
            "M 24 28 L 24 92 M 24 92 L 320 92",
            "#3B82F6",
            "none",
        ),
        "paper.torn_svg" => (
            "0 0 320 180",
            "M 18 14 L 302 14 L 298 34 L 305 56 L 296 78 L 304 102 L 298 128 L 306 154 L 298 168 L 22 168 L 16 146 L 24 120 L 14 96 L 22 72 L 15 44 Z",
            "#8C96A8",
            "#F6F3EC",
        ),
        other => return Err(VaultError::UnsupportedOutput(other.into(), "svg".into())),
    };
    let svg_markup = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{view_box}" fill="none"><path d="{path_data}" stroke="{stroke_hex}" stroke-width="3" stroke-linecap="round" stroke-linejoin="round" fill="{fill_hex}"/></svg>"##
    );
    Ok(SvgAsset {
        id: asset_id.into(),
        view_box: view_box.into(),
        path_data: path_data.into(),
        svg_markup,
    })
}
