//! 4 clean procedural board surfaces with calibrated contrast and restrained texture.

use serde::{Deserialize, Serialize};

use crate::kinematics::hash_signed_unit;

/// Procedural physical surfaces for CoCut Whiteboard Explainer Studio.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BoardSurface {
    /// Warm cotton rag paper (`#F6F3EC`) — editorial ink aesthetics.
    #[default]
    WarmCottonPaper,
    /// Obsidian mineral slate chalkboard (`#11141A`) — high-contrast chalk lectures.
    ObsidianSlateChalkboard,
    /// Frosted dark studio lightboard glass (`#0B0E14`) — luminous clean explainers.
    FrostedLightboardGlass,
    /// Architect cyanotype blueprint (`#0E1E33`) — crisp engineering diagrams.
    ArchitectBlueprint,
}

/// Descriptive metadata and calibrated palette for a procedural board surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct SurfaceSpec {
    pub surface: BoardSurface,
    pub slug: &'static str,
    pub name: &'static str,
    pub bg_hex: &'static str,
    pub bg_rgb: [u8; 3],
    pub default_ink_rgb: [u8; 3],
    pub accent_rgb: [u8; 3],
    pub is_dark: bool,
    pub description: &'static str,
}

impl BoardSurface {
    pub const fn all() -> [Self; 4] {
        [
            Self::WarmCottonPaper,
            Self::ObsidianSlateChalkboard,
            Self::FrostedLightboardGlass,
            Self::ArchitectBlueprint,
        ]
    }

    pub const fn spec(self) -> SurfaceSpec {
        match self {
            Self::WarmCottonPaper => SurfaceSpec {
                surface: self,
                slug: "warm-cotton-paper",
                name: "Warm Cotton Paper",
                bg_hex: "#F6F3EC",
                bg_rgb: [0xF6, 0xF3, 0xEC],
                default_ink_rgb: [0x1C, 0x20, 0x28],
                accent_rgb: [0x2B, 0x5B, 0xA8],
                is_dark: false,
                description: "Archival warm cotton rag fiber texture calibrated for dark ink.",
            },
            Self::ObsidianSlateChalkboard => SurfaceSpec {
                surface: self,
                slug: "obsidian-slate-chalkboard",
                name: "Obsidian Slate Chalkboard",
                bg_hex: "#11141A",
                bg_rgb: [0x11, 0x14, 0x1A],
                default_ink_rgb: [0xEC, 0xEF, 0xF4],
                accent_rgb: [0x60, 0xA5, 0xFA],
                is_dark: true,
                description: "Fine matte mineral slate with whisper-subtle chalk dust grain.",
            },
            Self::FrostedLightboardGlass => SurfaceSpec {
                surface: self,
                slug: "frosted-lightboard-glass",
                name: "Frosted Lightboard Glass",
                bg_hex: "#0B0E14",
                bg_rgb: [0x0B, 0x0E, 0x14],
                default_ink_rgb: [0xF0, 0xF5, 0xFA],
                accent_rgb: [0x3B, 0x82, 0xF6],
                is_dark: true,
                description: "Quiet-luxury dark optical glass with soft edge illumination.",
            },
            Self::ArchitectBlueprint => SurfaceSpec {
                surface: self,
                slug: "architect-blueprint",
                name: "Architect Blueprint",
                bg_hex: "#0E1E33",
                bg_rgb: [0x0E, 0x1E, 0x33],
                default_ink_rgb: [0xE6, 0xF1, 0xFC],
                accent_rgb: [0x67, 0xB8, 0xF2],
                is_dark: true,
                description: "Precision cyanotype drafting grid for technical explainers.",
            },
        }
    }

    pub const fn slug(self) -> &'static str {
        self.spec().slug
    }

    pub fn from_slug(raw: &str) -> Option<Self> {
        let key = raw.trim().to_ascii_lowercase();
        match key.as_str() {
            "warm-cotton-paper" | "paper" | "cotton" | "warm" => Some(Self::WarmCottonPaper),
            "obsidian-slate-chalkboard" | "chalkboard" | "slate" | "obsidian" => {
                Some(Self::ObsidianSlateChalkboard)
            }
            "frosted-lightboard-glass" | "lightboard" | "glass" | "frosted" => {
                Some(Self::FrostedLightboardGlass)
            }
            "architect-blueprint" | "blueprint" | "architect" => Some(Self::ArchitectBlueprint),
            _ => None,
        }
    }
}

/// Return metadata for all 4 procedural whiteboard surfaces.
pub fn all_surfaces() -> Vec<SurfaceSpec> {
    BoardSurface::all().into_iter().map(BoardSurface::spec).collect()
}

/// Evaluate one procedural surface pixel `[r, g, b]` at `(x, y)` inside `width x height`.
#[inline]
pub fn surface_pixel_rgb(surface: BoardSurface, x: u32, y: u32, width: u32, height: u32) -> [u8; 3] {
    let base = surface.spec().bg_rgb;
    let nx = if width > 1 { x as f32 / (width - 1) as f32 } else { 0.5 };
    let ny = if height > 1 { y as f32 / (height - 1) as f32 } else { 0.5 };
    let vig = radial_vignette(nx, ny);
    let grain = fine_grain(x, y);

    match surface {
        BoardSurface::WarmCottonPaper => cotton_paper_pixel(base, x, y, grain, vig),
        BoardSurface::ObsidianSlateChalkboard => slate_pixel(base, x, y, grain, vig),
        BoardSurface::FrostedLightboardGlass => lightboard_pixel(base, nx, ny, grain, vig),
        BoardSurface::ArchitectBlueprint => blueprint_pixel(base, x, y, grain, vig),
    }
}

/// Render a full straight-alpha RGBA8 buffer for the chosen surface.
pub fn render_surface_buffer(surface: BoardSurface, width: u32, height: u32) -> Vec<u8> {
    let len = (width as usize).saturating_mul(height as usize).saturating_mul(4);
    let mut out = vec![255u8; len];
    for y in 0..height {
        let row_off = (y as usize) * (width as usize) * 4;
        for x in 0..width {
            let rgb = surface_pixel_rgb(surface, x, y, width, height);
            let idx = row_off + (x as usize) * 4;
            out[idx] = rgb[0];
            out[idx + 1] = rgb[1];
            out[idx + 2] = rgb[2];
            out[idx + 3] = 255;
        }
    }
    out
}

#[inline]
fn radial_vignette(nx: f32, ny: f32) -> f32 {
    let dx = (nx - 0.5) * 2.0;
    let dy = (ny - 0.5) * 2.0;
    (dx * dx + dy * dy).clamp(0.0, 2.0)
}

#[inline]
fn fine_grain(x: u32, y: u32) -> f32 {
    let h = (u64::from(x).wrapping_mul(374_761_393)) ^ (u64::from(y).wrapping_mul(668_265_263));
    hash_signed_unit(0x5A17_F00D, h)
}

#[inline]
fn shade_rgb(base: [u8; 3], delta: f32) -> [u8; 3] {
    [
        (f32::from(base[0]) + delta).clamp(0.0, 255.0) as u8,
        (f32::from(base[1]) + delta).clamp(0.0, 255.0) as u8,
        (f32::from(base[2]) + delta).clamp(0.0, 255.0) as u8,
    ]
}

fn cotton_paper_pixel(base: [u8; 3], x: u32, y: u32, grain: f32, vig: f32) -> [u8; 3] {
    let fiber_h = ((y as f32 * 0.35 + (x as f32 * 0.04).sin() * 2.0).sin()) * 1.4;
    let fiber_v = ((x as f32 * 0.27 + (y as f32 * 0.03).cos() * 1.8).cos()) * 1.0;
    let delta = grain * 3.0 + (fiber_h + fiber_v) * 0.55 - vig * 7.5;
    shade_rgb(base, delta)
}

fn slate_pixel(base: [u8; 3], x: u32, y: u32, grain: f32, vig: f32) -> [u8; 3] {
    // Whisper-soft mineral eraser cloud variation so dark slate feels tangible.
    let cloud = ((x as f32 * 0.011).sin() * (y as f32 * 0.009).cos()) * 2.6;
    let delta = grain * 2.6 + cloud - vig * 3.2;
    shade_rgb(base, delta)
}

fn lightboard_pixel(base: [u8; 3], nx: f32, ny: f32, grain: f32, vig: f32) -> [u8; 3] {
    // Cool restrained studio key illumination from top-center.
    let glow = (1.0 - ((nx - 0.5) * 1.6).powi(2) - ((ny - 0.22) * 1.35).powi(2)).max(0.0);
    let r = f32::from(base[0]) + glow * 5.0 + grain * 1.1 - vig * 2.0;
    let g = f32::from(base[1]) + glow * 7.5 + grain * 1.1 - vig * 2.0;
    let b = f32::from(base[2]) + glow * 12.5 + grain * 1.3 - vig * 1.8;
    [r.clamp(0.0, 255.0) as u8, g.clamp(0.0, 255.0) as u8, b.clamp(0.0, 255.0) as u8]
}

fn blueprint_pixel(base: [u8; 3], x: u32, y: u32, grain: f32, vig: f32) -> [u8; 3] {
    let minor = x.is_multiple_of(32) || y.is_multiple_of(32);
    let major = x.is_multiple_of(128) || y.is_multiple_of(128);
    let grid = if major {
        11.0
    } else if minor {
        4.8
    } else {
        0.0
    };
    let r = f32::from(base[0]) + grid * 0.75 + grain * 1.8 - vig * 3.5;
    let g = f32::from(base[1]) + grid * 1.05 + grain * 1.8 - vig * 3.5;
    let b = f32::from(base[2]) + grid * 1.45 + grain * 2.1 - vig * 3.0;
    [r.clamp(0.0, 255.0) as u8, g.clamp(0.0, 255.0) as u8, b.clamp(0.0, 255.0) as u8]
}
