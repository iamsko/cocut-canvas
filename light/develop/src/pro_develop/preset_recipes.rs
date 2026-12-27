//! 11. Live Preset Recipe Library + `.xmp` Sidecar Import/Export.
//!
//! Portable JSON + Adobe Camera Raw (`crs:`) / CoCut (`cocut:`) compatible `.xmp` sidecar
//! serializer and deserializer for all Develop recipes, curated built-in studio presets,
//! full pipeline evaluation, and a fast thumbnail-strip preview helper.

use serde::{Deserialize, Serialize};

use super::atmosphere::{AtmosphereConfig, DepthMistConfig, GoldenHourConfig, SunGlowConfig, apply_atmosphere};
use super::color_sculptor::{BandAdjustment, ColorSculptorConfig, SkinProtectConfig, apply_color_sculptor};
use super::color_wheels::{ColorWheel, ColorWheelsConfig, apply_color_wheels};
use super::film_lab::{FilmLabConfig, FilmStock, apply_film_lab};
use super::gallery_frame::{GalleryFrameConfig, compose_gallery_frame};
use super::lens_upright::{LensUprightDehazeConfig, apply_lens_upright_dehaze};
use super::local_masks::{LocalMaskStack, apply_local_masks};
use super::wavelet_denoise::{WaveletConfig, apply_wavelet_denoise};
use super::{RgbFrame, clamp01, luma_rec709, map_rgb_strided, normalize_stride, sanitize_f32};

/// Core Adobe-compatible (`crs:`) Develop tone & white-balance parameters.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CoreToneParams {
    /// Exposure in EV (`-5.0..=5.0`).
    pub exposure: f32,
    /// Contrast (`-100..=100`).
    pub contrast: f32,
    /// Highlights (`-100..=100`).
    pub highlights: f32,
    /// Shadows (`-100..=100`).
    pub shadows: f32,
    /// Whites (`-100..=100`).
    pub whites: f32,
    /// Blacks (`-100..=100`).
    pub blacks: f32,
    /// White-balance temperature in Kelvin (`2000..=50000`, default `6500`).
    pub temp: f32,
    /// Green/Magenta white-balance tint (`-150..=150`).
    pub tint: f32,
    /// Vibrance (`-100..=100`).
    pub vibrance: f32,
    /// Saturation (`-100..=100`).
    pub saturation: f32,
    /// Clarity (`-100..=100`).
    pub clarity: f32,
    /// Atmospheric Dehaze (`-100..=100`).
    pub dehaze: f32,
}

impl Default for CoreToneParams {
    fn default() -> Self {
        Self {
            exposure: 0.0,
            contrast: 0.0,
            highlights: 0.0,
            shadows: 0.0,
            whites: 0.0,
            blacks: 0.0,
            temp: 6500.0,
            tint: 0.0,
            vibrance: 0.0,
            saturation: 0.0,
            clarity: 0.0,
            dehaze: 0.0,
        }
    }
}

/// Complete portable Develop & Pro Develop recipe.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProDevelopRecipe {
    pub id: String,
    pub name: String,
    pub category: String,
    pub core: CoreToneParams,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub film: Option<FilmLabConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub masks: Option<LocalMaskStack>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wheels: Option<ColorWheelsConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lens: Option<LensUprightDehazeConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wavelet: Option<WaveletConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sculptor: Option<ColorSculptorConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub atmosphere: Option<AtmosphereConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gallery_frame: Option<GalleryFrameConfig>,
}

impl ProDevelopRecipe {
    /// Serialize to formatted portable JSON.
    pub fn to_json_string(&self) -> Result<String, String> {
        serde_json::to_string_pretty(self).map_err(|e| format!("failed to serialize recipe JSON: {e}"))
    }

    /// Deserialize from portable JSON.
    pub fn from_json_str(json: &str) -> Result<Self, String> {
        serde_json::from_str(json).map_err(|e| format!("failed to parse recipe JSON: {e}"))
    }

    /// Serialize to an Adobe Camera Raw (`crs:`) + CoCut (`cocut:`) compatible `.xmp` sidecar.
    pub fn to_xmp_sidecar(&self) -> String {
        let compact_json = serde_json::to_string(self).unwrap_or_else(|_| "{}".into());
        let escaped_json = xml_escape_attr(&compact_json);
        let escaped_name = xml_escape_attr(&self.name);
        let escaped_id = xml_escape_attr(&self.id);
        let c = &self.core;
        let mut out = String::with_capacity(escaped_json.len() + 640);
        out.push_str("<?xpacket begin=\"\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n");
        out.push_str("<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n");
        out.push_str(" <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n");
        out.push_str("  <rdf:Description rdf:about=\"\"\n");
        out.push_str("    xmlns:crs=\"http://ns.adobe.com/camera-raw-settings/1.0/\"\n");
        out.push_str("    xmlns:cocut=\"https://cocut.studio/ns/develop/1.0/\"\n");
        out.push_str("    crs:Version=\"16.0\"\n");
        out.push_str("    crs:ProcessVersion=\"15.4\"\n");
        out.push_str(&format!("    crs:Exposure2012=\"{:.2}\"\n", c.exposure));
        out.push_str(&format!("    crs:Contrast2012=\"{:.0}\"\n", c.contrast));
        out.push_str(&format!("    crs:Highlights2012=\"{:.0}\"\n", c.highlights));
        out.push_str(&format!("    crs:Shadows2012=\"{:.0}\"\n", c.shadows));
        out.push_str(&format!("    crs:Whites2012=\"{:.0}\"\n", c.whites));
        out.push_str(&format!("    crs:Blacks2012=\"{:.0}\"\n", c.blacks));
        out.push_str(&format!("    crs:Temperature=\"{:.0}\"\n", c.temp));
        out.push_str(&format!("    crs:Tint=\"{:.0}\"\n", c.tint));
        out.push_str(&format!("    crs:Vibrance=\"{:.0}\"\n", c.vibrance));
        out.push_str(&format!("    crs:Saturation=\"{:.0}\"\n", c.saturation));
        out.push_str(&format!("    crs:Clarity2012=\"{:.0}\"\n", c.clarity));
        out.push_str(&format!("    crs:Dehaze=\"{:.0}\"\n", c.dehaze));
        out.push_str(&format!("    cocut:RecipeId=\"{escaped_id}\"\n"));
        out.push_str(&format!("    cocut:RecipeName=\"{escaped_name}\"\n"));
        out.push_str(&format!("    cocut:ProRecipe=\"{escaped_json}\"/>\n"));
        out.push_str(" </rdf:RDF>\n");
        out.push_str("</x:xmpmeta>\n");
        out.push_str("<?xpacket end=\"w\"?>\n");
        out
    }

    /// Parse an Adobe `.xmp` sidecar (restoring full `cocut:ProRecipe` if present, and
    /// falling back gracefully to standard `crs:*` attributes for external Lightroom sidecars).
    pub fn from_xmp_sidecar(xmp: &str) -> Result<Self, String> {
        if !xmp.contains("rdf:Description") && !xmp.contains("crs:") && !xmp.contains("cocut:") {
            return Err("input does not look like an XMP sidecar".into());
        }
        let mut recipe = if let Some(raw) = extract_xml_attr(xmp, "cocut:ProRecipe") {
            let unescaped = xml_unescape_attr(&raw);
            Self::from_json_str(&unescaped)?
        } else {
            Self {
                id: extract_xml_attr(xmp, "cocut:RecipeId").map(|s| xml_unescape_attr(&s)).unwrap_or_else(|| "xmp-imported".into()),
                name: extract_xml_attr(xmp, "cocut:RecipeName").map(|s| xml_unescape_attr(&s)).unwrap_or_else(|| "Imported XMP".into()),
                category: "Imported".into(),
                ..Self::default()
            }
        };

        // Overlay standard Adobe crs:* values when present so external edits stay honored
        apply_crs_attr(xmp, "crs:Exposure2012", &mut recipe.core.exposure);
        apply_crs_attr(xmp, "crs:Contrast2012", &mut recipe.core.contrast);
        apply_crs_attr(xmp, "crs:Highlights2012", &mut recipe.core.highlights);
        apply_crs_attr(xmp, "crs:Shadows2012", &mut recipe.core.shadows);
        apply_crs_attr(xmp, "crs:Whites2012", &mut recipe.core.whites);
        apply_crs_attr(xmp, "crs:Blacks2012", &mut recipe.core.blacks);
        apply_crs_attr(xmp, "crs:Temperature", &mut recipe.core.temp);
        apply_crs_attr(xmp, "crs:Tint", &mut recipe.core.tint);
        apply_crs_attr(xmp, "crs:Vibrance", &mut recipe.core.vibrance);
        apply_crs_attr(xmp, "crs:Saturation", &mut recipe.core.saturation);
        apply_crs_attr(xmp, "crs:Clarity2012", &mut recipe.core.clarity);
        apply_crs_attr(xmp, "crs:Dehaze", &mut recipe.core.dehaze);
        Ok(recipe)
    }
}

fn apply_crs_attr(xmp: &str, attr: &str, target: &mut f32) {
    if let Some(raw) = extract_xml_attr(xmp, attr)
        && let Ok(v) = raw.trim().trim_start_matches('+').parse::<f32>()
        && v.is_finite()
    {
        *target = v;
    }
}

fn xml_escape_attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            _ => out.push(ch),
        }
    }
    out
}

fn xml_unescape_attr(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&#10;", "\n")
        .replace("&#13;", "\r")
        .replace("&amp;", "&")
}

fn extract_xml_attr(xml: &str, key: &str) -> Option<String> {
    let needle = format!("{key}=\"");
    let start = xml.find(&needle)? + needle.len();
    let rest = xml.get(start..)?;
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

/// Evaluate core exposure/contrast/white-balance/saturation on one pixel.
#[inline]
pub fn eval_core_tone_pixel(rgb: [f32; 3], core: &CoreToneParams) -> [f32; 3] {
    let ev = sanitize_f32(core.exposure, 0.0).clamp(-5.0, 5.0);
    let gain = 2.0_f32.powf(ev);
    let temp_shift = ((sanitize_f32(core.temp, 6500.0).clamp(2000.0, 50000.0) - 6500.0) / 4500.0).clamp(-1.0, 1.0);
    let tint_shift = (sanitize_f32(core.tint, 0.0).clamp(-150.0, 150.0) / 150.0).clamp(-1.0, 1.0);

    let mut c = [
        clamp01(rgb[0] * gain * (1.0 + temp_shift * 0.18 + tint_shift * 0.06)),
        clamp01(rgb[1] * gain * (1.0 - tint_shift * 0.12)),
        clamp01(rgb[2] * gain * (1.0 - temp_shift * 0.18 + tint_shift * 0.06)),
    ];

    let contrast = (sanitize_f32(core.contrast, 0.0) / 100.0).clamp(-1.0, 1.0);
    if contrast.abs() > 1e-4 {
        let s = 1.0 + contrast * 0.75;
        c = [clamp01((c[0] - 0.5) * s + 0.5), clamp01((c[1] - 0.5) * s + 0.5), clamp01((c[2] - 0.5) * s + 0.5)];
    }

    let hi = (sanitize_f32(core.highlights, 0.0) / 100.0).clamp(-1.0, 1.0);
    let sh = (sanitize_f32(core.shadows, 0.0) / 100.0).clamp(-1.0, 1.0);
    let y = luma_rec709(c);
    let delta = sh * 0.25 * (1.0 - y).powi(2) + hi * 0.25 * y.powi(2);
    if delta.abs() > 1e-5 {
        c = [clamp01(c[0] + delta), clamp01(c[1] + delta), clamp01(c[2] + delta)];
    }

    let sat = 1.0 + (sanitize_f32(core.saturation, 0.0) / 100.0).clamp(-1.0, 1.0);
    if (sat - 1.0).abs() > 1e-4 {
        let l = luma_rec709(c);
        c = [clamp01(l + (c[0] - l) * sat), clamp01(l + (c[1] - l) * sat), clamp01(l + (c[2] - l) * sat)];
    }
    c
}

/// Apply an entire [`ProDevelopRecipe`] non-destructively to `source` with optional preview stride.
pub fn apply_pro_recipe(source: &RgbFrame, recipe: &ProDevelopRecipe, preview_stride: usize) -> RgbFrame {
    if source.is_empty() {
        return source.clone();
    }
    let stride = normalize_stride(preview_stride);
    let mut frame = if let Some(lens) = &recipe.lens {
        let mut lcfg = lens.clone();
        lcfg.preview_stride = lcfg.preview_stride.max(stride);
        apply_lens_upright_dehaze(source, &lcfg)
    } else {
        source.clone()
    };

    map_rgb_strided(&mut frame, stride, |_, _, px| eval_core_tone_pixel(px, &recipe.core));

    if let Some(w) = &recipe.wavelet {
        let mut cfg = w.clone();
        cfg.preview_stride = cfg.preview_stride.max(stride);
        apply_wavelet_denoise(&mut frame, &cfg);
    }
    if let Some(cw) = &recipe.wheels {
        let mut cfg = cw.clone();
        cfg.preview_stride = cfg.preview_stride.max(stride);
        apply_color_wheels(&mut frame, &cfg);
    }
    if let Some(sc) = &recipe.sculptor {
        let mut cfg = sc.clone();
        cfg.preview_stride = cfg.preview_stride.max(stride);
        apply_color_sculptor(&mut frame, &cfg);
    }
    if let Some(ms) = &recipe.masks {
        let mut cfg = ms.clone();
        cfg.preview_stride = cfg.preview_stride.max(stride);
        apply_local_masks(&mut frame, &cfg);
    }
    if let Some(atmo) = &recipe.atmosphere {
        let mut cfg = atmo.clone();
        cfg.preview_stride = cfg.preview_stride.max(stride);
        apply_atmosphere(&mut frame, &cfg);
    }
    if let Some(film) = &recipe.film {
        let mut cfg = film.clone();
        cfg.preview_stride = cfg.preview_stride.max(stride);
        apply_film_lab(&mut frame, &cfg);
    }
    if let Some(gf) = &recipe.gallery_frame {
        frame = compose_gallery_frame(&frame, gf);
    }
    frame
}

/// Curated studio preset recipe library ready for live thumbnail-strip browsing.
pub fn builtin_preset_recipes() -> Vec<ProDevelopRecipe> {
    let mut teal_orange_bands = [BandAdjustment::default(); 8];
    teal_orange_bands[5] = BandAdjustment { hue_shift_deg: -24.0, saturation: 0.28, luminance: -0.08 };
    teal_orange_bands[1] = BandAdjustment { hue_shift_deg: -6.0, saturation: 0.18, luminance: 0.05 };

    vec![
        ProDevelopRecipe {
            id: "studio.portra-daylight".into(),
            name: "Portra 400 Daylight".into(),
            category: "Film".into(),
            core: CoreToneParams { exposure: 0.15, highlights: -20.0, shadows: 18.0, temp: 6700.0, ..CoreToneParams::default() },
            film: Some(FilmLabConfig::for_stock(FilmStock::Portra400)),
            ..ProDevelopRecipe::default()
        },
        ProDevelopRecipe {
            id: "studio.cinestill-night".into(),
            name: "CineStill 800T Neon".into(),
            category: "Film".into(),
            core: CoreToneParams { contrast: 14.0, temp: 5400.0, ..CoreToneParams::default() },
            film: Some(FilmLabConfig::for_stock(FilmStock::CineStill800T)),
            ..ProDevelopRecipe::default()
        },
        ProDevelopRecipe {
            id: "studio.velvia-landscape".into(),
            name: "Velvia 50 Vivid".into(),
            category: "Landscape".into(),
            core: CoreToneParams { contrast: 18.0, vibrance: 20.0, ..CoreToneParams::default() },
            film: Some(FilmLabConfig::for_stock(FilmStock::Velvia50)),
            ..ProDevelopRecipe::default()
        },
        ProDevelopRecipe {
            id: "studio.trix-street".into(),
            name: "Tri-X 400 Street B&W".into(),
            category: "Monochrome".into(),
            core: CoreToneParams { contrast: 24.0, clarity: 18.0, ..CoreToneParams::default() },
            film: Some(FilmLabConfig::for_stock(FilmStock::TriX400)),
            ..ProDevelopRecipe::default()
        },
        ProDevelopRecipe {
            id: "studio.golden-portrait".into(),
            name: "Golden Hour Skin-Safe".into(),
            category: "Portrait".into(),
            core: CoreToneParams { exposure: 0.1, shadows: 22.0, ..CoreToneParams::default() },
            sculptor: Some(ColorSculptorConfig {
                bands: teal_orange_bands,
                skin_protect: SkinProtectConfig { enabled: true, strength: 0.9, ..SkinProtectConfig::default() },
                global_vibrance: 0.15,
                preview_stride: 1,
            }),
            atmosphere: Some(AtmosphereConfig {
                sun_glow: SunGlowConfig { enabled: true, intensity: 0.42, ..SunGlowConfig::default() },
                golden_hour: GoldenHourConfig { enabled: true, strength: 0.45, ..GoldenHourConfig::default() },
                depth_mist: DepthMistConfig::default(),
                preview_stride: 1,
            }),
            ..ProDevelopRecipe::default()
        },
        ProDevelopRecipe {
            id: "studio.clean-editorial".into(),
            name: "Clean Editorial Clarity".into(),
            category: "Editorial".into(),
            core: CoreToneParams { contrast: 10.0, highlights: -15.0, shadows: 12.0, ..CoreToneParams::default() },
            wheels: Some(ColorWheelsConfig {
                shadows: ColorWheel { hue_deg: 215.0, saturation: 0.08, luminance: -0.02 },
                highlights: ColorWheel { hue_deg: 40.0, saturation: 0.06, luminance: 0.02 },
                ..ColorWheelsConfig::default()
            }),
            wavelet: Some(WaveletConfig {
                luma_denoise: 0.25,
                chroma_denoise: 0.45,
                micro_contrast: 0.18,
                structure: 0.15,
                ..WaveletConfig::default()
            }),
            ..ProDevelopRecipe::default()
        },
    ]
}

/// One rendered thumbnail preview in a live preset strip.
#[derive(Clone, Debug, PartialEq)]
pub struct PresetStripItem {
    pub id: String,
    pub name: String,
    pub category: String,
    pub thumbnail: RgbFrame,
}

/// Fast thumbnail-strip preview generator: downsamples `source` ONCE to `thumb_max_edge`
/// and applies each recipe onto the compact thumbnail (ideal for weak laptops).
pub fn generate_preset_strip(source: &RgbFrame, recipes: &[ProDevelopRecipe], thumb_max_edge: usize) -> Vec<PresetStripItem> {
    let base = source.fit_within(thumb_max_edge.clamp(16, 512));
    recipes
        .iter()
        .map(|r| {
            let mut stripped = r.clone();
            // Skip border expansion in compact preset strip previews
            stripped.gallery_frame = None;
            let thumb = apply_pro_recipe(&base, &stripped, 1);
            PresetStripItem { id: r.id.clone(), name: r.name.clone(), category: r.category.clone(), thumbnail: thumb }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{ProDevelopRecipe, builtin_preset_recipes, generate_preset_strip};
    use crate::pro_develop::RgbFrame;

    #[test]
    fn external_adobe_crs_xmp_imports_cleanly() {
        let adobe_xmp = r#"
<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
    crs:Exposure2012="+0.75"
    crs:Contrast2012="22"
    crs:Temperature="5400"
    crs:Dehaze="15"/>
 </rdf:RDF>
</x:xmpmeta>"#;
        let parsed = ProDevelopRecipe::from_xmp_sidecar(adobe_xmp);
        assert!(parsed.is_ok());
        if let Ok(r) = parsed {
            assert!((r.core.exposure - 0.75).abs() < 1e-4);
            assert!((r.core.contrast - 22.0).abs() < 1e-4);
            assert!((r.core.temp - 5400.0).abs() < 1e-4);
            assert!((r.core.dehaze - 15.0).abs() < 1e-4);
        }
    }

    #[test]
    fn builtin_presets_generate_thumbnails_rapidly() {
        let src = RgbFrame::from_fn(128, 96, |x, y| [x as f32 / 127.0, y as f32 / 95.0, 0.35]);
        let presets = builtin_preset_recipes();
        assert!(presets.len() >= 6);
        let strip = generate_preset_strip(&src, &presets, 32);
        assert_eq!(strip.len(), presets.len());
        assert!(strip.iter().all(|it| it.thumbnail.width == 32 && it.thumbnail.height == 24));
    }
}
