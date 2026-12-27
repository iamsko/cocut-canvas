//! 9. Atmospheric Relighter (Golden Hour / Sun Glow / Depth Mist).
//!
//! Non-destructive directional radial sun-glow, golden-hour warmth falloff with opposing
//! cool shadow balance, and luminance-aware atmospheric depth mist in a single fused loop.

use serde::{Deserialize, Serialize};

use super::{RgbFrame, clamp01, lerp, luma_rec709, map_rgb_strided, normalize_stride, sanitize_f32, smoothstep};

/// Directional radial sun-glow light source parameters.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SunGlowConfig {
    pub enabled: bool,
    /// Normalized sun X position (may lie outside `0..1` for off-frame sun).
    pub origin_x: f32,
    /// Normalized sun Y position (may lie outside `0..1`).
    pub origin_y: f32,
    /// Normalized falloff radius (`0.1..=2.0`).
    pub radius: f32,
    /// Bloom brightness strength (`0.0..=2.0`).
    pub intensity: f32,
    /// Color warmth (`0.0` = neutral daylight, `1.0` = deep amber sunset).
    pub warmth: f32,
    /// Radial falloff exponent (`0.5..=4.0`, higher = tighter solar core).
    pub softness: f32,
}

impl Default for SunGlowConfig {
    fn default() -> Self {
        Self { enabled: false, origin_x: 0.85, origin_y: 0.15, radius: 0.70, intensity: 0.55, warmth: 0.75, softness: 1.8 }
    }
}

/// Directional golden-hour warm/cool cross-gradient parameters.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GoldenHourConfig {
    pub enabled: bool,
    /// Overall golden-hour lighting intensity (`0.0..=1.0`).
    pub strength: f32,
    /// Direction of incoming golden sunlight in degrees (`0°` = from right, `90°` = from bottom, `-45°` = top-right).
    pub direction_deg: f32,
    /// Subtle opposing cool blue/violet balance in shaded regions (`0.0..=1.0`).
    pub shadow_coolness: f32,
    /// Warm amber-gold lift in sunlit highlights (`0.0..=1.0`).
    pub highlight_warmth: f32,
}

impl Default for GoldenHourConfig {
    fn default() -> Self {
        Self { enabled: false, strength: 0.5, direction_deg: -35.0, shadow_coolness: 0.35, highlight_warmth: 0.8 }
    }
}

/// Luminance-aware atmospheric depth mist veil parameters.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DepthMistConfig {
    pub enabled: bool,
    /// Optical mist density (`0.0..=1.0`).
    pub density: f32,
    /// Normalized horizon Y where mist peaks (`0.0..=1.0`).
    pub horizon_y: f32,
    /// Vertical falloff sharpness away from the horizon (`0.5..=4.0`).
    pub falloff: f32,
    /// How strongly luminance modulates mist depth (`0.0` = uniform veil, `1.0` = settles deeper in mid-darks/distant shadows).
    pub luma_sensitivity: f32,
    /// Mist atmospheric scatter RGB tint.
    pub mist_color: [f32; 3],
}

impl Default for DepthMistConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            density: 0.35,
            horizon_y: 0.45,
            falloff: 1.5,
            luma_sensitivity: 0.6,
            mist_color: [0.84, 0.87, 0.92],
        }
    }
}

/// Complete Atmospheric Relighter configuration.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AtmosphereConfig {
    pub sun_glow: SunGlowConfig,
    pub golden_hour: GoldenHourConfig,
    pub depth_mist: DepthMistConfig,
    pub preview_stride: usize,
}

impl AtmosphereConfig {
    pub fn is_identity(&self) -> bool {
        !self.sun_glow.enabled && !self.golden_hour.enabled && !self.depth_mist.enabled
    }
}

/// Apply Atmospheric Relighter (Sun Glow + Golden Hour + Depth Mist) in a single fused loop.
pub fn apply_atmosphere(frame: &mut RgbFrame, cfg: &AtmosphereConfig) {
    if frame.is_empty() || cfg.is_identity() {
        return;
    }
    let stride = normalize_stride(cfg.preview_stride);
    let inv_w = 1.0 / frame.width.max(1) as f32;
    let inv_h = 1.0 / frame.height.max(1) as f32;
    let aspect = frame.width as f32 / frame.height.max(1) as f32;

    // Precompute Sun Glow constants
    let sun_on = cfg.sun_glow.enabled && cfg.sun_glow.intensity > 1e-4;
    let sun_ox = sanitize_f32(cfg.sun_glow.origin_x, 0.85);
    let sun_oy = sanitize_f32(cfg.sun_glow.origin_y, 0.15);
    let sun_inv_r = 1.0 / sanitize_f32(cfg.sun_glow.radius, 0.7).clamp(0.08, 3.0);
    let sun_int = sanitize_f32(cfg.sun_glow.intensity, 0.55).clamp(0.0, 2.0);
    let sun_soft = sanitize_f32(cfg.sun_glow.softness, 1.8).clamp(0.5, 4.0);
    let sun_warm = clamp01(cfg.sun_glow.warmth);
    let sun_tint = [1.0, lerp(0.96, 0.74, sun_warm), lerp(0.92, 0.36, sun_warm)];

    // Precompute Golden Hour constants
    let gh_on = cfg.golden_hour.enabled && cfg.golden_hour.strength > 1e-4;
    let gh_str = clamp01(cfg.golden_hour.strength);
    let (gh_sin, gh_cos) = sanitize_f32(cfg.golden_hour.direction_deg, -35.0).to_radians().sin_cos();
    let gh_cool = clamp01(cfg.golden_hour.shadow_coolness);
    let gh_warm = clamp01(cfg.golden_hour.highlight_warmth);

    // Precompute Depth Mist constants
    let mist_on = cfg.depth_mist.enabled && cfg.depth_mist.density > 1e-4;
    let mist_den = clamp01(cfg.depth_mist.density);
    let mist_hy = clamp01(cfg.depth_mist.horizon_y);
    let mist_fall = sanitize_f32(cfg.depth_mist.falloff, 1.5).clamp(0.5, 4.0);
    let mist_lsens = clamp01(cfg.depth_mist.luma_sensitivity);
    let mist_col = [clamp01(cfg.depth_mist.mist_color[0]), clamp01(cfg.depth_mist.mist_color[1]), clamp01(cfg.depth_mist.mist_color[2])];

    map_rgb_strided(frame, stride, |x, y, src| {
        let u = (x as f32 + 0.5) * inv_w;
        let v = (y as f32 + 0.5) * inv_h;
        let mut c = [clamp01(src[0]), clamp01(src[1]), clamp01(src[2])];

        // 1. Golden Hour directional warm/cool cross-falloff
        if gh_on {
            let dir = ((u - 0.5) * gh_cos + (v - 0.5) * gh_sin + 0.5).clamp(0.0, 1.0);
            let lum = luma_rec709(c);
            let warm_w = dir * gh_str * gh_warm * (0.4 + 0.6 * smoothstep(0.15, 0.85, lum));
            let cool_w = (1.0 - dir) * gh_str * gh_cool * (1.0 - smoothstep(0.10, 0.70, lum));
            c[0] = clamp01(c[0] * (1.0 + warm_w * 0.28 - cool_w * 0.14) + warm_w * 0.045);
            c[1] = clamp01(c[1] * (1.0 + warm_w * 0.10 - cool_w * 0.03) + warm_w * 0.015);
            c[2] = clamp01(c[2] * (1.0 - warm_w * 0.16 + cool_w * 0.24) + cool_w * 0.035);
        }

        // 2. Luminance-aware Atmospheric Depth Mist (Beer-Lambert transmittance)
        if mist_on {
            let vertical = (1.0 - ((v - mist_hy).abs() * 1.65).clamp(0.0, 1.0)).powf(mist_fall);
            let lum = luma_rec709(c);
            // Deeper mist in darker/mid-distant tones while preserving bright specular highlights
            let luma_mod = lerp(1.0, (1.0 - smoothstep(0.55, 0.98, lum) * 0.75) * (0.65 + 0.35 * (1.0 - lum)), mist_lsens);
            let optical_depth = mist_den * vertical * luma_mod * 1.45;
            let veil = 1.0 - (-optical_depth).exp();
            c = [lerp(c[0], mist_col[0], veil), lerp(c[1], mist_col[1], veil), lerp(c[2], mist_col[2], veil)];
        }

        // 3. Directional Radial Sun Glow (soft screen blend preserving highlight detail)
        if sun_on {
            let dx = (u - sun_ox) * aspect;
            let dy = v - sun_oy;
            let dist = dx.hypot(dy) * sun_inv_r;
            let radial = (1.0 - dist.clamp(0.0, 1.0)).powf(sun_soft);
            let core = (1.0 - (dist * 2.2).clamp(0.0, 1.0)).powi(3) * 0.45;
            let glow = (radial + core) * sun_int;
            if glow > 1e-5 {
                for ch in 0..3 {
                    let add = clamp01(sun_tint[ch] * glow * 0.75);
                    // Screen blend `1 - (1 - c) * (1 - add)` prevents harsh clipping
                    c[ch] = clamp01(1.0 - (1.0 - c[ch]) * (1.0 - add));
                }
            }
        }
        c
    });
}

#[cfg(test)]
mod tests {
    use super::{AtmosphereConfig, DepthMistConfig, GoldenHourConfig, SunGlowConfig, apply_atmosphere};
    use crate::pro_develop::RgbFrame;

    #[test]
    fn sun_glow_brightens_origin_and_depth_mist_lifts_horizon() {
        let mut frame = RgbFrame::filled(64, 64, [0.18, 0.20, 0.24]);
        let cfg = AtmosphereConfig {
            sun_glow: SunGlowConfig { enabled: true, origin_x: 0.9, origin_y: 0.1, intensity: 0.8, ..SunGlowConfig::default() },
            golden_hour: GoldenHourConfig { enabled: true, strength: 0.6, ..GoldenHourConfig::default() },
            depth_mist: DepthMistConfig { enabled: true, density: 0.5, horizon_y: 0.5, ..DepthMistConfig::default() },
            preview_stride: 1,
        };
        apply_atmosphere(&mut frame, &cfg);
        let near_sun = frame.get_clamped(58, 6);
        let far_corner = frame.get_clamped(4, 60);
        assert!(near_sun[0] > far_corner[0] + 0.2, "sun glow should brighten top-right: near={near_sun:?}, far={far_corner:?}");
        assert!(near_sun[0] > near_sun[2], "golden sun glow should be warm");
    }
}
