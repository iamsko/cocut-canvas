//! Searchable, tagged zero-network creative asset catalog.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Errors emitted by AssetVault generation or lookup.
#[derive(Debug, Error)]
pub enum VaultError {
    #[error("asset `{0}` not found in vault")]
    NotFound(String),
    #[error("asset `{0}` does not support output kind `{1}`")]
    UnsupportedOutput(String, String),
    #[error("invalid parameter: {0}")]
    InvalidParam(String),
}

/// Top-level creative categories inside the built-in Asset Vault.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AssetCategory {
    FilmBurn,
    HalationGrain,
    ArchivalPaper,
    MotionArrow,
    LowerThird,
    Primitive3D,
    FoleyStem,
}

impl AssetCategory {
    pub const fn label(self) -> &'static str {
        match self {
            Self::FilmBurn => "Film Burns",
            Self::HalationGrain => "Halation & Grain",
            Self::ArchivalPaper => "Archival Paper",
            Self::MotionArrow => "Arrows & Callouts",
            Self::LowerThird => "Lower-Thirds",
            Self::Primitive3D => "3D Primitives",
            Self::FoleyStem => "Foley Stems",
        }
    }

    pub const fn all() -> [Self; 7] {
        [
            Self::FilmBurn,
            Self::HalationGrain,
            Self::ArchivalPaper,
            Self::MotionArrow,
            Self::LowerThird,
            Self::Primitive3D,
            Self::FoleyStem,
        ]
    }
}

/// Primary generated artifact type for an asset entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AssetOutputKind {
    RgbaOverlay,
    SvgVector,
    AudioWav48k,
}

/// Single catalog descriptor for a procedural, vector, or Foley asset.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetEntry {
    pub id: String,
    pub name: String,
    pub category: AssetCategory,
    pub output_kind: AssetOutputKind,
    pub tags: Vec<String>,
    pub description: String,
}

/// Built-in zero-network vault catalog.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VaultCatalog {
    pub entries: Vec<AssetEntry>,
}

impl Default for VaultCatalog {
    fn default() -> Self {
        Self::builtin()
    }
}

impl VaultCatalog {
    pub fn builtin() -> Self {
        let entries = vec![
            entry("burn.16mm_amber", "16mm Amber Gate Burn", AssetCategory::FilmBurn, AssetOutputKind::RgbaOverlay, &["16mm", "burn", "amber", "leak", "transition"], "Organic warm tungsten edge flare for documentary splices"),
            entry("burn.35mm_crimson", "35mm Crimson Flash Burn", AssetCategory::FilmBurn, AssetOutputKind::RgbaOverlay, &["35mm", "burn", "crimson", "flare", "cinema"], "Wide 35mm leader flash with sprocket bloom"),
            entry("burn.golden_sweep", "Golden Diagonal Light Leak", AssetCategory::FilmBurn, AssetOutputKind::RgbaOverlay, &["leak", "gold", "warm", "overlay"], "Soft golden diagonal anamorphic light wash"),
            entry("grain.kodak_halation", "Kodak Halation & Fine Grain", AssetCategory::HalationGrain, AssetOutputKind::RgbaOverlay, &["grain", "halation", "kodak", "plate", "35mm"], "Red-orange halation bloom paired with luminance-weighted film grain"),
            entry("grain.fine_monochrome", "Fine 16mm Monochrome Grain", AssetCategory::HalationGrain, AssetOutputKind::RgbaOverlay, &["grain", "mono", "16mm", "texture"], "Clean fine silver-halide emulsion texture plate"),
            entry("paper.torn_archival", "Torn Archival Paper Edge", AssetCategory::ArchivalPaper, AssetOutputKind::RgbaOverlay, &["paper", "torn", "archival", "collage", "mask"], "Fibrous deckle-torn paper sheet with subtle crease shading"),
            entry("paper.masking_tape", "Translucent Tape & Torn Edge", AssetCategory::ArchivalPaper, AssetOutputKind::RgbaOverlay, &["tape", "paper", "evidence", "board"], "Archival paper corner anchored with semi-transparent masking tape"),
            entry("paper.torn_svg", "Torn Paper Clip Path SVG", AssetCategory::ArchivalPaper, AssetOutputKind::SvgVector, &["paper", "svg", "clip", "torn"], "Scalable jagged paper border SVG path"),
            entry("arrow.doc_curved", "Documentary Curved Arrow", AssetCategory::MotionArrow, AssetOutputKind::SvgVector, &["arrow", "curve", "doc", "svg", "motion"], "Clean editorial curved pointer arrow with balanced head"),
            entry("arrow.double_bracket", "Callout Bracket Arrow", AssetCategory::MotionArrow, AssetOutputKind::SvgVector, &["arrow", "bracket", "callout", "svg"], "Minimal double-elbow bracket annotation"),
            entry("arrow.reticle_callout", "Target Reticle Callout", AssetCategory::MotionArrow, AssetOutputKind::SvgVector, &["callout", "reticle", "focus", "svg"], "Precision corner reticle and leader line"),
            entry("arrow.dashed_arc", "Dashed Route Indicator", AssetCategory::MotionArrow, AssetOutputKind::SvgVector, &["arrow", "dashed", "route", "map", "svg"], "Dashed swooping motion path arrow"),
            entry("lower.obsidian_cobalt", "Obsidian Cobalt Lower-Third", AssetCategory::LowerThird, AssetOutputKind::RgbaOverlay, &["lower-third", "title", "obsidian", "cobalt"], "Quiet-luxury dark bar with crisp cobalt left rule"),
            entry("lower.editorial_ochre", "Editorial Ochre Name Plate", AssetCategory::LowerThird, AssetOutputKind::RgbaOverlay, &["lower-third", "editorial", "ochre", "interview"], "Muted documentary interview plate with warm ochre rule"),
            entry("lower.minimal_svg", "Minimal Line Lower-Third SVG", AssetCategory::LowerThird, AssetOutputKind::SvgVector, &["lower-third", "svg", "minimal", "clean"], "Hairline animated rule & mask SVG frame"),
            entry("prim3d.beveled_cube", "3D Beveled Obsidian Cube", AssetCategory::Primitive3D, AssetOutputKind::RgbaOverlay, &["3d", "cube", "bevel", "primitive"], "Software-shaded beveled cube with dual rim light"),
            entry("prim3d.torus_ring", "3D Brushed Torus Ring", AssetCategory::Primitive3D, AssetOutputKind::RgbaOverlay, &["3d", "torus", "ring", "primitive"], "Ray-marched brushed metallic torus loop"),
            entry("prim3d.pedestal", "3D Studio Pedestal", AssetCategory::Primitive3D, AssetOutputKind::RgbaOverlay, &["3d", "pedestal", "stage", "product"], "Cylindrical stepped hero display pedestal"),
            entry("prim3d.studio_backdrop", "3D Cyclorama Backdrop", AssetCategory::Primitive3D, AssetOutputKind::RgbaOverlay, &["3d", "backdrop", "cyclorama", "studio"], "Smooth curved obsidian infinity sweep with key falloff"),
            entry("foley.whoosh_crisp", "Crisp Cinema Whoosh (48k)", AssetCategory::FoleyStem, AssetOutputKind::AudioWav48k, &["foley", "whoosh", "transition", "wav", "48k"], "Band-swept air whoosh stem for rapid cuts"),
            entry("foley.riser_tension", "Harmonic Tension Riser (48k)", AssetCategory::FoleyStem, AssetOutputKind::AudioWav48k, &["foley", "riser", "tension", "build", "wav"], "Ascending dual-oscillator & filtered noise riser"),
            entry("foley.sub_drop", "Clean Sub-Drop Impact (48k)", AssetCategory::FoleyStem, AssetOutputKind::AudioWav48k, &["foley", "sub", "drop", "impact", "bass"], "Weighted pitch-dropping sub-bass impact stem"),
            entry("foley.shutter_tick", "Precision Shutter Tick (48k)", AssetCategory::FoleyStem, AssetOutputKind::AudioWav48k, &["foley", "shutter", "click", "tick", "camera"], "Crisp mechanical transient for freeze-frames & flashes"),
        ];
        Self { entries }
    }

    pub fn find(&self, id: &str) -> Option<&AssetEntry> {
        self.entries.iter().find(|e| e.id == id)
    }

    /// Filter catalog entries by case-insensitive substring query and optional category.
    pub fn search(&self, query: &str, category: Option<AssetCategory>) -> Vec<&AssetEntry> {
        let q = query.trim().to_ascii_lowercase();
        self.entries
            .iter()
            .filter(|e| category.is_none_or(|c| e.category == c))
            .filter(|e| {
                if q.is_empty() {
                    return true;
                }
                e.id.to_ascii_lowercase().contains(&q)
                    || e.name.to_ascii_lowercase().contains(&q)
                    || e.description.to_ascii_lowercase().contains(&q)
                    || e.tags.iter().any(|t| t.to_ascii_lowercase().contains(&q))
            })
            .collect()
    }
}

fn entry(
    id: &str,
    name: &str,
    category: AssetCategory,
    output_kind: AssetOutputKind,
    tags: &[&str],
    description: &str,
) -> AssetEntry {
    AssetEntry {
        id: id.into(),
        name: name.into(),
        category,
        output_kind,
        tags: tags.iter().map(|t| (*t).to_string()).collect(),
        description: description.into(),
    }
}
