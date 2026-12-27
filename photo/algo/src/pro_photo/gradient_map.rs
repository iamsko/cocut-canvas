//! Non-Destructive Gradient Maps, Duotone & Split-Tone Lab.
//!
//! Precomputes a 256-entry luminance-to-RGB LUT for blazing-fast 1080p/4K weak-laptop execution,
//! featuring studio neon/coral duotone presets, cyberpunk & editorial multi-stop gradient maps,
//! Highlights/Shadows Split-Tone balance, and optional luminance preservation / gradient dithering.

use photocraft_geom::Rect;
use photocraft_raster::{AllocationError, Surface};
use serde::{Deserialize, Serialize};

use crate::pro_photo::{RgbaBuffer, hash2d_f32, hsv_to_rgb, lerp, luma};

/// One luminance stop (`pos` in `0.0..=1.0`) in a gradient map.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GradientStop {
    pub pos: f32,
    pub color: [f32; 3],
}

/// Built-in studio duotone & editorial gradient map presets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GradientMapPreset {
    DuotoneNeon,
    DuotoneCoral,
    CyberpunkMagentaCyan,
    EditorialGoldNoir,
    EmeraldSunset,
    CobaltPeach,
    SepiaArchive,
    InfraredThermal,
}

impl GradientMapPreset {
    pub const ALL: [Self; 8] = [
        Self::DuotoneNeon,
        Self::DuotoneCoral,
        Self::CyberpunkMagentaCyan,
        Self::EditorialGoldNoir,
        Self::EmeraldSunset,
        Self::CobaltPeach,
        Self::SepiaArchive,
        Self::InfraredThermal,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::DuotoneNeon => "duotoneNeon",
            Self::DuotoneCoral => "duotoneCoral",
            Self::CyberpunkMagentaCyan => "cyberpunkMagentaCyan",
            Self::EditorialGoldNoir => "editorialGoldNoir",
            Self::EmeraldSunset => "emeraldSunset",
            Self::CobaltPeach => "cobaltPeach",
            Self::SepiaArchive => "sepiaArchive",
            Self::InfraredThermal => "infraredThermal",
        }
    }

    pub fn from_id(s: &str) -> Option<Self> {
        let norm: String = s.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect();
        match norm.as_str() {
            "duotoneneon" | "neon" => Some(Self::DuotoneNeon),
            "duotonecoral" | "coral" => Some(Self::DuotoneCoral),
            "cyberpunkmagentacyan" | "cyberpunk" => Some(Self::CyberpunkMagentaCyan),
            "editorialgoldnoir" | "editorial" | "goldnoir" => Some(Self::EditorialGoldNoir),
            "emeraldsunset" | "emerald" => Some(Self::EmeraldSunset),
            "cobaltpeach" | "cobalt" => Some(Self::CobaltPeach),
            "sepiaarchive" | "sepia" => Some(Self::SepiaArchive),
            "infraredthermal" | "thermal" | "infrared" => Some(Self::InfraredThermal),
            _ => None,
        }
    }

    pub fn stops(self) -> Vec<GradientStop> {
        match self {
            Self::DuotoneNeon => vec![
                GradientStop { pos: 0.0, color: [0.09, 0.05, 0.30] },
                GradientStop { pos: 1.0, color: [0.12, 0.92, 0.48] },
            ],
            Self::DuotoneCoral => vec![
                GradientStop { pos: 0.0, color: [0.15, 0.07, 0.28] },
                GradientStop { pos: 0.55, color: [0.92, 0.24, 0.42] },
                GradientStop { pos: 1.0, color: [1.0, 0.85, 0.52] },
            ],
            Self::CyberpunkMagentaCyan => vec![
                GradientStop { pos: 0.0, color: [0.05, 0.02, 0.14] },
                GradientStop { pos: 0.45, color: [0.85, 0.10, 0.62] },
                GradientStop { pos: 0.82, color: [0.10, 0.88, 0.96] },
                GradientStop { pos: 1.0, color: [0.96, 1.0, 1.0] },
            ],
            Self::EditorialGoldNoir => vec![
                GradientStop { pos: 0.0, color: [0.05, 0.05, 0.06] },
                GradientStop { pos: 0.52, color: [0.58, 0.42, 0.22] },
                GradientStop { pos: 0.88, color: [0.95, 0.80, 0.48] },
                GradientStop { pos: 1.0, color: [0.99, 0.97, 0.90] },
            ],
            Self::EmeraldSunset => vec![
                GradientStop { pos: 0.0, color: [0.03, 0.18, 0.16] },
                GradientStop { pos: 0.5, color: [0.12, 0.52, 0.45] },
                GradientStop { pos: 1.0, color: [1.0, 0.62, 0.34] },
            ],
            Self::CobaltPeach => vec![
                GradientStop { pos: 0.0, color: [0.06, 0.14, 0.48] },
                GradientStop { pos: 1.0, color: [1.0, 0.74, 0.62] },
            ],
            Self::SepiaArchive => vec![
                GradientStop { pos: 0.0, color: [0.10, 0.07, 0.04] },
                GradientStop { pos: 0.5, color: [0.52, 0.38, 0.25] },
                GradientStop { pos: 1.0, color: [0.96, 0.90, 0.78] },
            ],
            Self::InfraredThermal => vec![
                GradientStop { pos: 0.0, color: [0.06, 0.02, 0.22] },
                GradientStop { pos: 0.35, color: [0.68, 0.08, 0.56] },
                GradientStop { pos: 0.7, color: [0.98, 0.46, 0.08] },
                GradientStop { pos: 1.0, color: [1.0, 0.98, 0.78] },
            ],
        }
    }
}

/// Highlights / Shadows Split-Tone color grading parameters.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SplitToneParams {
    #[serde(default = "default_sh_hue")]
    pub shadow_hue_deg: f32,
    #[serde(default = "default_sh_sat")]
    pub shadow_sat: f32,
    #[serde(default = "default_hi_hue")]
    pub highlight_hue_deg: f32,
    #[serde(default = "default_hi_sat")]
    pub highlight_sat: f32,
    /// Balance pivot (`-1.0` favors shadows, `+1.0` favors highlights, `0.0` = neutral).
    #[serde(default)]
    pub balance: f32,
}

fn default_sh_hue() -> f32 { 215.0 }
fn default_sh_sat() -> f32 { 0.35 }
fn default_hi_hue() -> f32 { 38.0 }
fn default_hi_sat() -> f32 { 0.35 }

impl Default for SplitToneParams {
    fn default() -> Self {
        Self {
            shadow_hue_deg: default_sh_hue(),
            shadow_sat: default_sh_sat(),
            highlight_hue_deg: default_hi_hue(),
            highlight_sat: default_hi_sat(),
            balance: 0.0,
        }
    }
}

/// Complete Gradient Map / Duotone / Split-Tone parameters.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GradientMapParams {
    #[serde(default)]
    pub stops: Vec<GradientStop>,
    #[serde(default)]
    pub preset: Option<GradientMapPreset>,
    #[serde(default)]
    pub split_tone: Option<SplitToneParams>,
    /// Mix amount (`0.0..=1.0`, default `1.0`).
    #[serde(default = "default_one")]
    pub intensity: f32,
    /// Preserve original luminance when applying split-tone or gradient map.
    #[serde(default)]
    pub preserve_luminance: bool,
    /// Add subtle 1/255 dithering to prevent 8-bit banding on smooth gradients.
    #[serde(default = "default_true")]
    pub dither: bool,
}

fn default_one() -> f32 { 1.0 }
fn default_true() -> bool { true }

impl Default for GradientMapParams {
    fn default() -> Self {
        Self {
            stops: Vec::new(),
            preset: Some(GradientMapPreset::DuotoneNeon),
            split_tone: None,
            intensity: 1.0,
            preserve_luminance: false,
            dither: true,
        }
    }
}

/// Build a 256-entry RGB lookup table from sorted gradient stops.
pub fn build_gradient_lut(stops: &[GradientStop]) -> [[f32; 3]; 256] {
    let mut sorted = if stops.is_empty() {
        vec![
            GradientStop { pos: 0.0, color: [0.0, 0.0, 0.0] },
            GradientStop { pos: 1.0, color: [1.0, 1.0, 1.0] },
        ]
    } else {
        stops.to_vec()
    };
    for s in &mut sorted {
        s.pos = if s.pos.is_finite() { s.pos.clamp(0.0, 1.0) } else { 0.0 };
    }
    sorted.sort_by(|a, b| a.pos.total_cmp(&b.pos));

    let mut lut = [[0.0f32; 3]; 256];
    let first = sorted[0];
    let last = sorted[sorted.len() - 1];
    for (i, slot) in lut.iter_mut().enumerate() {
        let t = i as f32 / 255.0;
        if t <= first.pos {
            *slot = first.color;
            continue;
        }
        if t >= last.pos {
            *slot = last.color;
            continue;
        }
        let mut out = last.color;
        for w in sorted.windows(2) {
            if t >= w[0].pos && t <= w[1].pos {
                let span = (w[1].pos - w[0].pos).max(1e-6);
                let f = ((t - w[0].pos) / span).clamp(0.0, 1.0);
                out = [
                    lerp(w[0].color[0], w[1].color[0], f).clamp(0.0, 1.0),
                    lerp(w[0].color[1], w[1].color[1], f).clamp(0.0, 1.0),
                    lerp(w[0].color[2], w[1].color[2], f).clamp(0.0, 1.0),
                ];
                break;
            }
        }
        *slot = out;
    }
    lut
}

/// Apply non-destructive Gradient Map / Duotone and/or Split-Tone grading to `src`.
pub fn apply_gradient_map(src: &RgbaBuffer, params: &GradientMapParams) -> RgbaBuffer {
    if src.is_empty() {
        return src.clone();
    }
    let intensity = params.intensity.clamp(0.0, 1.0);
    if intensity <= 1e-5 {
        return src.clone();
    }

    let active_stops: Option<Vec<GradientStop>> = if !params.stops.is_empty() {
        Some(params.stops.clone())
    } else {
        params.preset.map(GradientMapPreset::stops)
    };
    let lut = active_stops.as_deref().map(build_gradient_lut);
    let split = params.split_tone.map(|st| {
        let sh_rgb = hsv_to_rgb(st.shadow_hue_deg, 1.0, 1.0);
        let hi_rgb = hsv_to_rgb(st.highlight_hue_deg, 1.0, 1.0);
        (st, sh_rgb, hi_rgb)
    });

    let mut out = RgbaBuffer::new(src.width, src.height);
    for y in 0..src.height {
        let row = y * src.width;
        for x in 0..src.width {
            let p = src.pixels[row + x];
            let orig_rgb = [p[0], p[1], p[2]];
            let orig_lum = luma(orig_rgb).clamp(0.0, 1.0);
            let mut rgb = orig_rgb;

            if let Some(table) = &lut {
                let dither_off = if params.dither { (hash2d_f32(x as i32, y as i32, 3037) - 0.5) / 255.0 } else { 0.0 };
                let pos = ((orig_lum + dither_off).clamp(0.0, 1.0)) * 255.0;
                let i0 = (pos.floor() as usize).min(255);
                let i1 = (i0 + 1).min(255);
                let frac = pos - i0 as f32;
                let c0 = table[i0];
                let c1 = table[i1];
                rgb = [lerp(c0[0], c1[0], frac), lerp(c0[1], c1[1], frac), lerp(c0[2], c1[2], frac)];
            }

            if let Some((st, sh_rgb, hi_rgb)) = &split {
                let pivot = (0.5 - st.balance.clamp(-1.0, 1.0) * 0.35).clamp(0.15, 0.85);
                let lum = luma(rgb).clamp(0.0, 1.0);
                let sh_w = if lum < pivot { (1.0 - lum / pivot) * st.shadow_sat.clamp(0.0, 1.0) * 0.55 } else { 0.0 };
                let hi_w = if lum > pivot { ((lum - pivot) / (1.0 - pivot)) * st.highlight_sat.clamp(0.0, 1.0) * 0.55 } else { 0.0 };
                for c in 0..3 {
                    let soft_sh = lerp(rgb[c], rgb[c] * 0.5 + sh_rgb[c] * 0.5, sh_w);
                    let soft_hi = lerp(soft_sh, soft_sh * 0.5 + hi_rgb[c] * 0.5, hi_w);
                    rgb[c] = soft_hi.clamp(0.0, 1.0);
                }
            }

            if params.preserve_luminance {
                let new_lum = luma(rgb).max(1e-5);
                let scale = (orig_lum / new_lum).clamp(0.0, 4.0);
                rgb = [(rgb[0] * scale).clamp(0.0, 1.0), (rgb[1] * scale).clamp(0.0, 1.0), (rgb[2] * scale).clamp(0.0, 1.0)];
            }

            out.pixels[row + x] = [
                lerp(orig_rgb[0], rgb[0], intensity).clamp(0.0, 1.0),
                lerp(orig_rgb[1], rgb[1], intensity).clamp(0.0, 1.0),
                lerp(orig_rgb[2], rgb[2], intensity).clamp(0.0, 1.0),
                p[3],
            ];
        }
    }
    out
}

/// Surface wrapper for [`apply_gradient_map`].
pub fn apply_gradient_map_surface(src: &Surface, rect: Rect, params: &GradientMapParams) -> Result<Surface, AllocationError> {
    let buf = RgbaBuffer::from_surface(src, rect);
    let out = apply_gradient_map(&buf, params);
    out.to_surface(src.format(), rect)
}

#[cfg(test)]
mod tests {
    use super::{GradientMapParams, GradientMapPreset, SplitToneParams, apply_gradient_map};
    use crate::pro_photo::RgbaBuffer;

    #[test]
    fn gradient_map_lut_maps_black_and_white_endpoints_precisely() {
        let mut src = RgbaBuffer::new(32, 1);
        for x in 0..32 {
            let v = x as f32 / 31.0;
            src.set(x, 0, [v, v, v, 1.0]);
        }
        let out = apply_gradient_map(
            &src,
            &GradientMapParams {
                stops: Vec::new(),
                preset: Some(GradientMapPreset::DuotoneNeon),
                split_tone: None,
                intensity: 1.0,
                preserve_luminance: false,
                dither: false,
            },
        );
        let dark = out.get(0, 0);
        let bright = out.get(31, 0);
        assert!(dark[2] > dark[1] && dark[2] > 0.25, "dark end should map to deep indigo: {dark:?}");
        assert!(bright[1] > 0.88 && bright[0] < 0.2, "bright end should map to neon green: {bright:?}");
    }

    #[test]
    fn split_tone_tints_shadows_cool_and_highlights_warm() {
        let mut src = RgbaBuffer::new(2, 1);
        src.set(0, 0, [0.15, 0.15, 0.15, 1.0]);
        src.set(1, 0, [0.85, 0.85, 0.85, 1.0]);
        let out = apply_gradient_map(
            &src,
            &GradientMapParams {
                stops: Vec::new(),
                preset: None,
                split_tone: Some(SplitToneParams { shadow_hue_deg: 220.0, shadow_sat: 0.8, highlight_hue_deg: 35.0, highlight_sat: 0.8, balance: 0.0 }),
                intensity: 1.0,
                preserve_luminance: false,
                dither: false,
            },
        );
        assert!(out.get(0, 0)[2] > out.get(0, 0)[0], "shadows should shift blue");
        assert!(out.get(1, 0)[0] > out.get(1, 0)[2], "highlights should shift warm");
    }
}
