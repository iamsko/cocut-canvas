//! 5 physical nib models with velocity-driven width modulation, tapered ends,
//! and dry-brush / chalk micro-grain.

use serde::{Deserialize, Serialize};

use crate::kinematics::{TimedSample, clamp_unit, hash_signed_unit, sanitize_f32};

/// Physical drawing nib models — zero synthetic flat uniform lines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NibKind {
    /// Calligraphic fountain pen: fluid pooling when slow, tapered flicks, subtle ink bleed.
    #[default]
    ArchivalFountainInk,
    /// Broad-edge whiteboard chisel marker: strong directional angle modulation and dry streaking.
    ChiselBoardMarker,
    /// Pressed mineral slate chalk: powdery tooth grain and broken dust scatter at speed.
    PressedSlateChalk,
    /// Fine sketch graphite pencil: warm tooth texture that layers naturally without harsh ink edges.
    SketchGraphite,
    /// Architectural technical fineliner: steady precision line with micro ink-settle at corners.
    TechnicalFineliner,
}

impl NibKind {
    pub const fn all() -> [Self; 5] {
        [
            Self::ArchivalFountainInk,
            Self::ChiselBoardMarker,
            Self::PressedSlateChalk,
            Self::SketchGraphite,
            Self::TechnicalFineliner,
        ]
    }

    pub const fn slug(self) -> &'static str {
        match self {
            Self::ArchivalFountainInk => "archival-fountain-ink",
            Self::ChiselBoardMarker => "chisel-board-marker",
            Self::PressedSlateChalk => "pressed-slate-chalk",
            Self::SketchGraphite => "sketch-graphite",
            Self::TechnicalFineliner => "technical-fineliner",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::ArchivalFountainInk => "Archival Fountain Ink",
            Self::ChiselBoardMarker => "Chisel Board Marker",
            Self::PressedSlateChalk => "Pressed Slate Chalk",
            Self::SketchGraphite => "Sketch Graphite",
            Self::TechnicalFineliner => "Technical Fineliner",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::ArchivalFountainInk => "Velocity-sensitive ink flow with tapered entry/exit flicks.",
            Self::ChiselBoardMarker => "Directional 40° chisel tip with subtle dry-stroke sheen.",
            Self::PressedSlateChalk => "Porous powdery slate texture with soft edge dust.",
            Self::SketchGraphite => "Layered tooth-grain pencil ideal for drafts and callouts.",
            Self::TechnicalFineliner => "Crisp precision nib with subtle corner ink settle.",
        }
    }

    pub fn from_slug(raw: &str) -> Option<Self> {
        let key = raw.trim().to_ascii_lowercase();
        match key.as_str() {
            "archival-fountain-ink" | "fountain" | "ink" => Some(Self::ArchivalFountainInk),
            "chisel-board-marker" | "chisel" | "marker" => Some(Self::ChiselBoardMarker),
            "pressed-slate-chalk" | "chalk" | "slate" => Some(Self::PressedSlateChalk),
            "sketch-graphite" | "graphite" | "pencil" => Some(Self::SketchGraphite),
            "technical-fineliner" | "fineliner" | "technical" => Some(Self::TechnicalFineliner),
            _ => None,
        }
    }
}

/// Complete brush style attached to a whiteboard stroke.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct BrushStyle {
    pub nib: NibKind,
    /// Nominal line width in world units.
    pub base_width: f32,
    /// Straight-alpha sRGB ink color `[r, g, b, a]`.
    pub color_rgba: [u8; 4],
    /// Global opacity multiplier `0.0..=1.0`.
    pub opacity: f32,
    /// Nib chisel orientation in radians (primarily used by `ChiselBoardMarker`).
    pub chisel_angle_rad: f32,
    /// Fraction of stroke length tapered at entry and exit (`0.0..=0.45`).
    pub taper_ratio: f32,
    /// Deterministic grain seed.
    pub seed: u64,
}

impl BrushStyle {
    pub const fn new(nib: NibKind, base_width: f32, color_rgba: [u8; 4]) -> Self {
        Self {
            nib,
            base_width,
            color_rgba,
            opacity: 1.0,
            chisel_angle_rad: 0.70, // ~40 degrees
            taper_ratio: 0.12,
            seed: 42,
        }
    }

    pub const fn with_seed(mut self, seed: u64) -> Self {
        self.seed = seed;
        self
    }

    pub const fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }
}

/// Evaluated physical nib deposit properties for a single sample point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NibStamp {
    pub radius: f32,
    pub alpha: f32,
    /// Edge softness multiplier (`0.5` sharp fineliner, `1.6` dusty chalk).
    pub edge_softness: f32,
    /// Dry-brush / grain intensity (`0.0` smooth, `1.0` heavy porous tooth).
    pub grain_strength: f32,
    /// Optional subtle edge darkening factor for fountain ink pooling.
    pub rim_pooling: f32,
}

/// Evaluate physical width, alpha, softness, and grain for a kinematic sample.
pub fn evaluate_nib_stamp(style: &BrushStyle, sample: &TimedSample) -> NibStamp {
    let base_w = sanitize_f32(style.base_width, 3.0).clamp(0.6, 48.0);
    let base_a = clamp_unit(style.opacity) * (f32::from(style.color_rgba[3]) / 255.0);
    let taper = compute_taper(sample.arc_t, style.taper_ratio.clamp(0.0, 0.45));
    let v = clamp_unit(sample.speed_norm);

    match style.nib {
        NibKind::ArchivalFountainInk => fountain_stamp(base_w, base_a, taper, v, sample.pressure),
        NibKind::ChiselBoardMarker => {
            chisel_stamp(base_w, base_a, taper, v, sample.tangent_rad, style.chisel_angle_rad)
        }
        NibKind::PressedSlateChalk => chalk_stamp(base_w, base_a, taper, v, sample.pressure),
        NibKind::SketchGraphite => graphite_stamp(base_w, base_a, taper, v, sample.pressure),
        NibKind::TechnicalFineliner => fineliner_stamp(base_w, base_a, taper, v),
    }
}

/// Evaluate deterministic grain attenuation at pixel coordinates `(px, py)` for dry nibs.
#[inline]
pub fn evaluate_grain_mask(nib: NibKind, px: i32, py: i32, seed: u64, grain_strength: f32) -> f32 {
    if grain_strength <= 0.01 {
        return 1.0;
    }
    let cell = ((px as i64).wrapping_mul(73_856_093) ^ (py as i64).wrapping_mul(19_349_663)) as u64;
    let n = hash_signed_unit(seed, cell) * 0.5 + 0.5;
    match nib {
        NibKind::PressedSlateChalk => {
            // Porous chalk skips micro-pits on slate tooth.
            let thresh = grain_strength * 0.48;
            if n < thresh { 0.16 + n } else { 0.68 + 0.32 * n }
        }
        NibKind::SketchGraphite => 0.45 + 0.55 * n.powf(0.85),
        NibKind::ChiselBoardMarker => {
            let streak = hash_signed_unit(seed, ((px + py) as i64) as u64) * 0.5 + 0.5;
            1.0 - grain_strength * 0.34 * (1.0 - streak)
        }
        NibKind::ArchivalFountainInk => 0.92 + 0.08 * n,
        NibKind::TechnicalFineliner => 0.97 + 0.03 * n,
    }
}

fn compute_taper(arc_t: f32, ratio: f32) -> f32 {
    if ratio <= 1e-4 {
        return 1.0;
    }
    let start = (arc_t / ratio).clamp(0.0, 1.0);
    let end = ((1.0 - arc_t) / ratio).clamp(0.0, 1.0);
    let edge = start.min(end);
    // Smooth cosine-like ramp so tapered ends never pinch abruptly.
    (0.32 + 0.68 * edge * edge * (3.0 - 2.0 * edge)).clamp(0.32, 1.0)
}

fn fountain_stamp(base_w: f32, base_a: f32, taper: f32, speed: f32, pressure: f32) -> NibStamp {
    // Slower strokes pool slightly wider ink; fast flicks thin gracefully.
    let velocity_mod = 1.24 - speed * 0.44;
    let radius = (base_w * 0.5 * taper * velocity_mod * (0.82 + 0.28 * pressure)).max(0.45);
    let alpha = (base_a * (0.84 + 0.16 * (1.0 - speed))).clamp(0.0, 1.0);
    NibStamp { radius, alpha, edge_softness: 0.72, grain_strength: 0.08, rim_pooling: 0.18 }
}

fn chisel_stamp(base_w: f32, base_a: f32, taper: f32, speed: f32, tangent: f32, chisel_angle: f32) -> NibStamp {
    // Broad edge is widest perpendicular to chisel angle, thinnest parallel to it.
    let rel = (tangent - chisel_angle).sin().abs();
    let dir_mod = 0.44 + 1.12 * rel;
    let dry_factor = 1.0 - speed * 0.14;
    let radius = (base_w * 0.5 * dir_mod * (0.7 + 0.3 * taper)).max(0.5);
    let alpha = (base_a * 0.90 * dry_factor).clamp(0.0, 1.0);
    NibStamp {
        radius,
        alpha,
        edge_softness: 0.55,
        grain_strength: 0.18 + speed * 0.32,
        rim_pooling: 0.05,
    }
}

fn chalk_stamp(base_w: f32, base_a: f32, taper: f32, speed: f32, pressure: f32) -> NibStamp {
    let radius = (base_w * 0.58 * (0.72 + 0.35 * pressure) * (0.75 + 0.25 * taper)).max(0.65);
    let alpha = (base_a * (0.68 + 0.22 * (1.0 - speed))).clamp(0.0, 1.0);
    NibStamp {
        radius,
        alpha,
        edge_softness: 1.45,
        grain_strength: 0.62 + speed * 0.26,
        rim_pooling: 0.0,
    }
}

fn graphite_stamp(base_w: f32, base_a: f32, taper: f32, speed: f32, pressure: f32) -> NibStamp {
    let radius = (base_w * 0.44 * taper * (0.75 + 0.40 * pressure)).max(0.45);
    let alpha = (base_a * (0.50 + 0.30 * pressure) * (1.0 - speed * 0.18)).clamp(0.0, 1.0);
    NibStamp {
        radius,
        alpha,
        edge_softness: 1.05,
        grain_strength: 0.52 + speed * 0.18,
        rim_pooling: 0.0,
    }
}

fn fineliner_stamp(base_w: f32, base_a: f32, taper: f32, speed: f32) -> NibStamp {
    let velocity_mod = 1.06 - speed * 0.10;
    let radius = (base_w * 0.46 * velocity_mod * (0.86 + 0.14 * taper)).max(0.45);
    let alpha = (base_a * 0.96).clamp(0.0, 1.0);
    NibStamp { radius, alpha, edge_softness: 0.48, grain_strength: 0.04, rim_pooling: 0.06 }
}
