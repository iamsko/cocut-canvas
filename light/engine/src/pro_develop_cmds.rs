//! Studio-level Pro Develop engine commands wired into `Session::execute`, MCP, and embedded hosts.
//!
//! Exposes all 12 Pro Develop commands:
//! - `light.filmEmulate`
//! - `light.localMask`
//! - `light.colorWheels`
//! - `light.lensUprightDehaze`
//! - `light.exportCubeLut`
//! - `light.importCubeLut`
//! - `light.cullBatchSync`
//! - `light.waveletDenoise`
//! - `light.skinProtectSculpt`
//! - `light.atmosphereRelight`
//! - `light.galleryFrameExport`
//! - `light.presetRecipeXmp`

use std::sync::Arc;

use lightcraft_catalog::{ColorLabel, Flag, Op, PhotoId};
use lightcraft_develop::pro_develop::atmosphere::{
    AtmosphereConfig, DepthMistConfig, GoldenHourConfig, SunGlowConfig, apply_atmosphere,
};
use lightcraft_develop::pro_develop::color_sculptor::{
    BAND_NAMES, BandAdjustment, ColorSculptorConfig, SkinProtectConfig, apply_color_sculptor, eval_color_sculptor_pixel,
};
use lightcraft_develop::pro_develop::color_wheels::{
    ColorWheel, ColorWheelsConfig, RgbPrimaryCalibration, apply_color_wheels, eval_color_wheels_pixel,
};
use lightcraft_develop::pro_develop::cull_batch::{
    CullCatalog, CullColorLabel, CullFilter, CullFlag, CullRecord, SyncModules, sync_develop_settings_modules,
};
use lightcraft_develop::pro_develop::film_lab::{FilmLabConfig, FilmStock, apply_film_lab, eval_film_tonal_pixel};
use lightcraft_develop::pro_develop::gallery_frame::{
    ExifStampInfo, GalleryFrameConfig, GalleryFrameStyle, WatermarkConfig, WatermarkPosition, compose_gallery_frame,
};
use lightcraft_develop::pro_develop::lens_upright::{
    ChromaticAberrationConfig, DehazeConfig, LensDistortionConfig, LensUprightDehazeConfig, UprightConfig,
    apply_lens_upright_dehaze,
};
use lightcraft_develop::pro_develop::local_masks::{
    LocalMask, LocalMaskAdjustments, LocalMaskShape, LocalMaskStack, MaskCombineOp, MaskOverlayConfig, apply_local_masks,
};
use lightcraft_develop::pro_develop::lut_export::{
    Lut3D, LutInterpolation, SplitWipeConfig, SplitWipeOrientation, apply_lut3d, compose_split_wipe,
};
use lightcraft_develop::pro_develop::preset_recipes::{
    CoreToneParams, ProDevelopRecipe, apply_pro_recipe, builtin_preset_recipes, eval_core_tone_pixel, generate_preset_strip,
};
use lightcraft_develop::pro_develop::wavelet_denoise::{WaveletConfig, apply_wavelet_denoise};
use lightcraft_develop::pro_develop::{RgbFrame, normalize_stride};
use serde_json::{Value, json};

use crate::cmd::{CommandSpec, always, bad};
use crate::{EngineError, Result, Session};

/// Canonical list of all 12 Pro Develop studio command IDs.
pub const PRO_DEVELOP_COMMAND_IDS: [&str; 12] = [
    "light.filmEmulate",
    "light.localMask",
    "light.colorWheels",
    "light.lensUprightDehaze",
    "light.exportCubeLut",
    "light.importCubeLut",
    "light.cullBatchSync",
    "light.waveletDenoise",
    "light.skinProtectSculpt",
    "light.atmosphereRelight",
    "light.galleryFrameExport",
    "light.presetRecipeXmp",
];

/// True if `id` is one of the 12 Pro Develop studio commands.
pub fn is_pro_develop_command(id: &str) -> bool {
    PRO_DEVELOP_COMMAND_IDS.contains(&id)
}

/// Register all 12 Pro Develop studio commands into the engine command registry.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        make_spec(
            "light.filmEmulate",
            "Film Emulation & Halation Lab",
            "{stock?: portra400|cinestill800t|velvia50|trix400|kodachrome64, strength?, contrast?, fade?, grainAmount?, grainSize?, grainRoughness?, grainColor?, halationStrength?, halationThreshold?, halationRadius?, previewStride?, photoId?, maxEdge?}",
            run_film_emulate,
            false,
        ),
        make_spec(
            "light.localMask",
            "Local Adjustment Mask Stack",
            "{masks?: LocalMask[], kind?: linear|radial|luminance|colorRange, feather?, invert?, opacity?, exposure?, contrast?, temperature?, tint?, saturation?, showOverlay?, previewStride?, photoId?, maxEdge?}",
            run_local_mask,
            false,
        ),
        make_spec(
            "light.colorWheels",
            "3-Way Color Grading Wheels & RGB Calibration",
            "{shadows?: {hue,sat,lum}, midtones?: {hue,sat,lum}, highlights?: {hue,sat,lum}, global?: {hue,sat,lum}, balance?, blending?, calibration?: {shadowsTint,redHue,redSat,greenHue,greenSat,blueHue,blueSat}, applyToPhoto?, previewStride?, photoId?, maxEdge?}",
            run_color_wheels,
            false,
        ),
        make_spec(
            "light.lensUprightDehaze",
            "Lens Distortion, CA, Upright & Atmospheric De-Haze",
            "{k1?, k2?, k3?, autoScale?, caRedCyan?, caBlueYellow?, vertical?, horizontal?, rotateDeg?, aspect?, scale?, dehaze?, skyProtect?, patchRadius?, previewStride?, photoId?, maxEdge?}",
            run_lens_upright_dehaze,
            false,
        ),
        make_spec(
            "light.exportCubeLut",
            "Export .cube 3D LUT",
            "{title?, size?: 17|33, recipe?: ProDevelopRecipe, film?: FilmLabConfig, wheels?: ColorWheelsConfig, sculptor?: ColorSculptorConfig, photoId?}",
            run_export_cube_lut,
            true,
        ),
        make_spec(
            "light.importCubeLut",
            "Import & Apply .cube 3D LUT (with Split Wipe)",
            "{cubeText: string, interpolation?: trilinear|tetrahedral, intensity?, splitWipe?: {orientation,position,dividerWidthPx}, previewStride?, photoId?, maxEdge?}",
            run_import_cube_lut,
            false,
        ),
        make_spec(
            "light.cullBatchSync",
            "Rapid Culling & Selective Batch Grade Sync",
            "{photoId?, flag?: pick|reject|unflagged, rating?: 0..5, label?: none|red|yellow|green|blue|purple, sourceId?, targetIds?: number[], modules?: string[], records?: CullRecord[], filter?: CullFilter}",
            run_cull_batch_sync,
            false,
        ),
        make_spec(
            "light.waveletDenoise",
            "Wavelet Multi-Scale Denoise & Micro-Contrast Lab",
            "{lumaDenoise?, chromaDenoise?, edgePreserve?, microContrast?, structure?, clarity?, haloProtect?, previewStride?, photoId?, maxEdge?}",
            run_wavelet_denoise,
            false,
        ),
        make_spec(
            "light.skinProtectSculpt",
            "Targeted 8-Band Color Sculptor + Skin-Tone Protect",
            "{bands?: object|array, skinProtect?: {enabled,strength,hueCenterDeg,hueHalfWidthDeg,visualizeMask}, vibrance?, previewStride?, photoId?, maxEdge?}",
            run_skin_protect_sculpt,
            false,
        ),
        make_spec(
            "light.atmosphereRelight",
            "Atmospheric Relighter (Golden Hour / Sun Glow / Depth Mist)",
            "{sunGlow?: {enabled,originX,originY,radius,intensity,warmth,softness}, goldenHour?: {enabled,strength,directionDeg,shadowCoolness,highlightWarmth}, depthMist?: {enabled,density,horizonY,falloff,lumaSensitivity}, previewStride?, photoId?, maxEdge?}",
            run_atmosphere_relight,
            false,
        ),
        make_spec(
            "light.galleryFrameExport",
            "Gallery Borders, 35mm Film Frames, EXIF Print Stamp & Watermark",
            "{style?: museumMatte|polaroid|filmSprocket35mm, borderRatio?, accentLine?, showExifStamp?, exif?: ExifStampInfo, watermark?: WatermarkConfig, photoId?, maxEdge?}",
            run_gallery_frame_export,
            false,
        ),
        make_spec(
            "light.presetRecipeXmp",
            "Live Preset Recipe Library & .xmp Sidecar Import/Export",
            "{mode?: listBuiltins|exportXmp|importXmp|exportJson|importJson|previewStrip|applyRecipe, recipe?: ProDevelopRecipe, xmpText?: string, jsonText?: string, thumbMaxEdge?, previewStride?, photoId?, maxEdge?}",
            run_preset_recipe_xmp,
            false,
        ),
    ]
}

fn make_spec(
    id: &'static str,
    label: &'static str,
    params: &'static str,
    run: fn(&mut Session, &Value) -> Result<Value>,
    read_only: bool,
) -> CommandSpec {
    CommandSpec {
        id,
        label,
        menu: &[],
        shortcut: None,
        params,
        enabled: always,
        run,
        journal: !read_only,
        explicit_targets: true,
        read_only,
    }
}

/// Direct studio dispatch helper for embedded hosts (`LightHost`) & MCP.
pub fn dispatch_pro_develop(session: &mut Session, id: &str, params: &Value) -> Result<Value> {
    if !is_pro_develop_command(id) {
        return Err(EngineError::UnknownCommand(id.to_string()));
    }
    session.execute(id, params)
}

// ---------------------------------------------------------------------------
// Shared parameter & working-frame helpers
// ---------------------------------------------------------------------------

fn f32_or(p: &Value, key: &str, default: f32) -> f32 {
    p.get(key).and_then(Value::as_f64).map(|v| v as f32).unwrap_or(default)
}

fn usize_or(p: &Value, key: &str, default: usize) -> usize {
    p.get(key).and_then(Value::as_u64).and_then(|v| usize::try_from(v).ok()).unwrap_or(default)
}

fn bool_or(p: &Value, key: &str, default: bool) -> bool {
    p.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn resolve_photo_id(session: &Session, p: &Value) -> Option<PhotoId> {
    p.get("photoId")
        .or_else(|| p.get("id"))
        .and_then(Value::as_u64)
        .map(PhotoId)
        .or_else(|| session.active())
}

/// Obtain a linear working `RgbFrame` from the active/named catalog photo if renderable,
/// otherwise build a deterministic calibration test chart of `(width, height)` for headless preview/MCP.
fn acquire_working_frame(session: &mut Session, p: &Value) -> (RgbFrame, Option<u64>) {
    let max_edge = usize_or(p, "maxEdge", 256).clamp(16, 2048);
    if let Some(pid) = resolve_photo_id(session, p)
        && let Some((w, h, rgba)) = session.render_developed_rgba(pid.0, max_edge as u32)
        && let Some(frame) = RgbFrame::from_srgb_rgba8(w as usize, h as usize, &rgba)
    {
        return (frame, Some(pid.0));
    }
    let w = usize_or(p, "width", 64).clamp(4, 1920);
    let h = usize_or(p, "height", 48).clamp(4, 1080);
    let synthetic = RgbFrame::from_fn(w, h, |x, y| {
        let u = x as f32 / w.saturating_sub(1).max(1) as f32;
        let v = y as f32 / h.saturating_sub(1).max(1) as f32;
        [0.12 + u * 0.78, 0.14 + v * 0.68, 0.20 + (1.0 - u) * 0.58]
    });
    (synthetic, None)
}

fn frame_summary(frame: &RgbFrame, photo_id: Option<u64>, stride: usize) -> Value {
    let mean = frame.mean_rgb();
    json!({
        "photoId": photo_id,
        "width": frame.width,
        "height": frame.height,
        "previewStride": normalize_stride(stride),
        "meanRgb": [mean[0], mean[1], mean[2]],
    })
}

// ---------------------------------------------------------------------------
// 1. light.filmEmulate
// ---------------------------------------------------------------------------

fn run_film_emulate(s: &mut Session, p: &Value) -> Result<Value> {
    let mut cfg = if let Some(stock_str) = p.get("stock").and_then(Value::as_str) {
        let stock = FilmStock::parse(stock_str)
            .ok_or_else(|| bad("light.filmEmulate", format!("unknown film stock `{stock_str}`")))?;
        FilmLabConfig::for_stock(stock)
    } else {
        FilmLabConfig::default()
    };
    cfg.strength = f32_or(p, "strength", cfg.strength);
    cfg.contrast = f32_or(p, "contrast", cfg.contrast);
    cfg.fade = f32_or(p, "fade", cfg.fade);
    cfg.grain_amount = f32_or(p, "grainAmount", cfg.grain_amount);
    cfg.grain_size = f32_or(p, "grainSize", cfg.grain_size);
    cfg.grain_roughness = f32_or(p, "grainRoughness", cfg.grain_roughness);
    cfg.grain_color = bool_or(p, "grainColor", cfg.grain_color);
    cfg.halation_strength = f32_or(p, "halationStrength", cfg.halation_strength);
    cfg.halation_threshold = f32_or(p, "halationThreshold", cfg.halation_threshold);
    cfg.halation_radius = usize_or(p, "halationRadius", cfg.halation_radius);
    cfg.preview_stride = usize_or(p, "previewStride", cfg.preview_stride).max(1);

    let (mut frame, pid) = acquire_working_frame(s, p);
    apply_film_lab(&mut frame, &cfg);
    Ok(json!({
        "command": "light.filmEmulate",
        "config": cfg,
        "result": frame_summary(&frame, pid, cfg.preview_stride),
    }))
}

// ---------------------------------------------------------------------------
// 2. light.localMask
// ---------------------------------------------------------------------------

fn parse_single_mask(p: &Value) -> LocalMask {
    let kind = p.get("kind").and_then(Value::as_str).unwrap_or("radial");
    let feather = f32_or(p, "feather", 0.35);
    let shape = match kind.to_ascii_lowercase().as_str() {
        "linear" | "lineargradient" => LocalMaskShape::LinearGradient {
            start: [f32_or(p, "startX", 0.0), f32_or(p, "startY", 0.0)],
            end: [f32_or(p, "endX", 0.0), f32_or(p, "endY", 1.0)],
            feather,
        },
        "luminance" | "luminancerange" => LocalMaskShape::LuminanceRange {
            min_luma: f32_or(p, "minLuma", 0.5),
            max_luma: f32_or(p, "maxLuma", 1.0),
            feather,
        },
        "color" | "colorrange" => LocalMaskShape::ColorRange {
            target_hue_deg: f32_or(p, "targetHueDeg", 210.0),
            hue_width_deg: f32_or(p, "hueWidthDeg", 35.0),
            min_sat: f32_or(p, "minSat", 0.15),
            feather,
        },
        _ => LocalMaskShape::RadialEllipse {
            center: [f32_or(p, "centerX", 0.5), f32_or(p, "centerY", 0.5)],
            radius_x: f32_or(p, "radiusX", 0.35),
            radius_y: f32_or(p, "radiusY", 0.35),
            angle_deg: f32_or(p, "angleDeg", 0.0),
            feather,
        },
    };
    LocalMask {
        id: p.get("maskId").and_then(Value::as_str).unwrap_or("mask-1").to_string(),
        name: p.get("name").and_then(Value::as_str).unwrap_or("Local Mask").to_string(),
        enabled: bool_or(p, "enabled", true),
        invert: bool_or(p, "invert", false),
        opacity: f32_or(p, "opacity", 1.0),
        combine: MaskCombineOp::Add,
        shape,
        adjustments: LocalMaskAdjustments {
            exposure_ev: f32_or(p, "exposure", 0.0),
            contrast: f32_or(p, "contrast", 0.0),
            temperature: f32_or(p, "temperature", 0.0),
            tint: f32_or(p, "tint", 0.0),
            saturation: f32_or(p, "saturation", 0.0),
        },
    }
}

fn run_local_mask(s: &mut Session, p: &Value) -> Result<Value> {
    let masks: Vec<LocalMask> = if let Some(arr) = p.get("masks") {
        serde_json::from_value(arr.clone()).map_err(|e| bad("light.localMask", format!("invalid `masks`: {e}")))?
    } else {
        vec![parse_single_mask(p)]
    };
    let stride = usize_or(p, "previewStride", 1).max(1);
    let stack = LocalMaskStack {
        masks,
        overlay: MaskOverlayConfig {
            enabled: bool_or(p, "showOverlay", false),
            opacity: f32_or(p, "overlayOpacity", 0.45),
            ..MaskOverlayConfig::default()
        },
        preview_stride: stride,
    };
    let (mut frame, pid) = acquire_working_frame(s, p);
    let coverage = apply_local_masks(&mut frame, &stack);
    Ok(json!({
        "command": "light.localMask",
        "maskCount": stack.masks.len(),
        "meanCoverage": coverage,
        "overlayEnabled": stack.overlay.enabled,
        "result": frame_summary(&frame, pid, stride),
    }))
}

// ---------------------------------------------------------------------------
// 3. light.colorWheels
// ---------------------------------------------------------------------------

fn parse_wheel(v: Option<&Value>) -> ColorWheel {
    let Some(obj) = v else { return ColorWheel::default() };
    ColorWheel {
        hue_deg: f32_or(obj, "hue", f32_or(obj, "hueDeg", 0.0)),
        saturation: f32_or(obj, "sat", f32_or(obj, "saturation", 0.0)),
        luminance: f32_or(obj, "lum", f32_or(obj, "luminance", 0.0)),
    }
}

fn parse_calibration(v: Option<&Value>) -> RgbPrimaryCalibration {
    let Some(obj) = v else { return RgbPrimaryCalibration::default() };
    RgbPrimaryCalibration {
        shadows_tint: f32_or(obj, "shadowsTint", 0.0),
        red_hue: f32_or(obj, "redHue", 0.0),
        red_sat: f32_or(obj, "redSat", 0.0),
        green_hue: f32_or(obj, "greenHue", 0.0),
        green_sat: f32_or(obj, "greenSat", 0.0),
        blue_hue: f32_or(obj, "blueHue", 0.0),
        blue_sat: f32_or(obj, "blueSat", 0.0),
    }
}

fn parse_wheels_config(p: &Value) -> ColorWheelsConfig {
    ColorWheelsConfig {
        shadows: parse_wheel(p.get("shadows")),
        midtones: parse_wheel(p.get("midtones")),
        highlights: parse_wheel(p.get("highlights")),
        global: parse_wheel(p.get("global")),
        balance: f32_or(p, "balance", 0.0),
        blending: f32_or(p, "blending", 0.5),
        calibration: parse_calibration(p.get("calibration")),
        preview_stride: usize_or(p, "previewStride", 1).max(1),
    }
}

fn run_color_wheels(s: &mut Session, p: &Value) -> Result<Value> {
    let cfg = parse_wheels_config(p);
    let mat = cfg.calibration.build_calibration_matrix();

    // Optionally persist onto the active catalog photo's DevelopSettings grading/calibration
    if bool_or(p, "applyToPhoto", false)
        && let Some(pid) = resolve_photo_id(s, p)
        && let Some(cur) = s.develop_of(pid)
    {
        let mut next = (*cur).clone();
        next.grading.shadows = lightcraft_develop::Wheel {
            hue: cfg.shadows.hue_deg as f64,
            sat: (cfg.shadows.saturation * 100.0) as f64,
            lum: (cfg.shadows.luminance * 100.0) as f64,
        };
        next.grading.midtones = lightcraft_develop::Wheel {
            hue: cfg.midtones.hue_deg as f64,
            sat: (cfg.midtones.saturation * 100.0) as f64,
            lum: (cfg.midtones.luminance * 100.0) as f64,
        };
        next.grading.highlights = lightcraft_develop::Wheel {
            hue: cfg.highlights.hue_deg as f64,
            sat: (cfg.highlights.saturation * 100.0) as f64,
            lum: (cfg.highlights.luminance * 100.0) as f64,
        };
        next.grading.balance = (cfg.balance * 100.0) as f64;
        next.grading.blending = (cfg.blending * 100.0) as f64;
        next.calibration.shadows_tint = (cfg.calibration.shadows_tint * 100.0) as f64;
        next.calibration.red_hue = (cfg.calibration.red_hue * 100.0) as f64;
        next.calibration.red_sat = (cfg.calibration.red_sat * 100.0) as f64;
        next.calibration.green_hue = (cfg.calibration.green_hue * 100.0) as f64;
        next.calibration.green_sat = (cfg.calibration.green_sat * 100.0) as f64;
        next.calibration.blue_hue = (cfg.calibration.blue_hue * 100.0) as f64;
        next.calibration.blue_sat = (cfg.calibration.blue_sat * 100.0) as f64;
        s.set_develop(pid, next, "Color Wheels & Calibration")?;
    }

    let (mut frame, pid) = acquire_working_frame(s, p);
    apply_color_wheels(&mut frame, &cfg);
    Ok(json!({
        "command": "light.colorWheels",
        "calibrationMatrix": mat,
        "config": cfg,
        "result": frame_summary(&frame, pid, cfg.preview_stride),
    }))
}

// ---------------------------------------------------------------------------
// 4. light.lensUprightDehaze
// ---------------------------------------------------------------------------

fn run_lens_upright_dehaze(s: &mut Session, p: &Value) -> Result<Value> {
    let cfg = LensUprightDehazeConfig {
        distortion: LensDistortionConfig {
            k1: f32_or(p, "k1", 0.0),
            k2: f32_or(p, "k2", 0.0),
            k3: f32_or(p, "k3", 0.0),
            center_x: f32_or(p, "centerX", 0.5),
            center_y: f32_or(p, "centerY", 0.5),
            auto_scale: bool_or(p, "autoScale", true),
        },
        ca: ChromaticAberrationConfig {
            red_cyan: f32_or(p, "caRedCyan", 0.0),
            blue_yellow: f32_or(p, "caBlueYellow", 0.0),
        },
        upright: UprightConfig {
            vertical: f32_or(p, "vertical", 0.0),
            horizontal: f32_or(p, "horizontal", 0.0),
            rotate_deg: f32_or(p, "rotateDeg", 0.0),
            aspect: f32_or(p, "aspect", 0.0),
            scale: f32_or(p, "scale", 1.0),
            offset_x: f32_or(p, "offsetX", 0.0),
            offset_y: f32_or(p, "offsetY", 0.0),
        },
        dehaze: DehazeConfig {
            strength: f32_or(p, "dehaze", 0.0),
            patch_radius: usize_or(p, "patchRadius", 5),
            omega: f32_or(p, "omega", 0.92),
            min_transmission: f32_or(p, "minTransmission", 0.15),
            sky_protect: f32_or(p, "skyProtect", 0.35),
        },
        preview_stride: usize_or(p, "previewStride", 1).max(1),
    };
    let homography = cfg.upright.build_inverse_homography();
    let (src, pid) = acquire_working_frame(s, p);
    let out = apply_lens_upright_dehaze(&src, &cfg);
    Ok(json!({
        "command": "light.lensUprightDehaze",
        "inverseHomography": homography,
        "result": frame_summary(&out, pid, cfg.preview_stride),
    }))
}

// ---------------------------------------------------------------------------
// 5 & 6. light.exportCubeLut & light.importCubeLut
// ---------------------------------------------------------------------------

fn run_export_cube_lut(s: &mut Session, p: &Value) -> Result<Value> {
    let title = p.get("title").and_then(Value::as_str).unwrap_or("CoCut Develop Grade");
    let size = usize_or(p, "size", 33);
    let recipe: ProDevelopRecipe = if let Some(rv) = p.get("recipe") {
        serde_json::from_value(rv.clone()).map_err(|e| bad("light.exportCubeLut", format!("invalid `recipe`: {e}")))?
    } else {
        let mut r = ProDevelopRecipe::default();
        if let Some(pid) = resolve_photo_id(s, p)
            && let Some(d) = s.develop_of(pid)
        {
            r.core.exposure = d.light.exposure as f32;
            r.core.contrast = d.light.contrast as f32;
            r.core.highlights = d.light.highlights as f32;
            r.core.shadows = d.light.shadows as f32;
            r.core.saturation = d.color.saturation as f32;
        }
        if let Some(fv) = p.get("film") {
            r.film = serde_json::from_value(fv.clone()).ok();
        }
        if let Some(wv) = p.get("wheels") {
            r.wheels = Some(parse_wheels_config(wv));
        }
        if let Some(sv) = p.get("sculptor") {
            r.sculptor = serde_json::from_value(sv.clone()).ok();
        }
        r
    };

    let lut = Lut3D::bake_from_fn(title, size, |mut rgb| {
        rgb = eval_core_tone_pixel(rgb, &recipe.core);
        if let Some(cw) = &recipe.wheels {
            rgb = eval_color_wheels_pixel(rgb, cw);
        }
        if let Some(sc) = &recipe.sculptor {
            rgb = eval_color_sculptor_pixel(rgb, sc);
        }
        if let Some(fl) = &recipe.film {
            rgb = eval_film_tonal_pixel(rgb, fl);
        }
        rgb
    })
    .map_err(|e| bad("light.exportCubeLut", e.to_string()))?;

    let cube_text = lut.to_cube_string();
    Ok(json!({
        "command": "light.exportCubeLut",
        "title": lut.title,
        "size": lut.size,
        "entryCount": lut.table.len(),
        "cubeText": cube_text,
    }))
}

fn run_import_cube_lut(s: &mut Session, p: &Value) -> Result<Value> {
    let cube_text = p
        .get("cubeText")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("light.importCubeLut", "missing required `cubeText` string"))?;
    let lut = Lut3D::parse_cube(cube_text).map_err(|e| bad("light.importCubeLut", e.to_string()))?;
    let mode = match p.get("interpolation").and_then(Value::as_str).unwrap_or("tetrahedral") {
        "trilinear" => LutInterpolation::Trilinear,
        _ => LutInterpolation::Tetrahedral,
    };
    let intensity = f32_or(p, "intensity", 1.0);
    let stride = usize_or(p, "previewStride", 1).max(1);

    let (before, pid) = acquire_working_frame(s, p);
    let mut after = before.clone();
    apply_lut3d(&mut after, &lut, intensity, mode, stride);

    let final_frame = if let Some(sw) = p.get("splitWipe") {
        let orient = match sw.get("orientation").and_then(Value::as_str).unwrap_or("vertical") {
            "horizontal" => SplitWipeOrientation::Horizontal,
            "diagonal" => SplitWipeOrientation::Diagonal,
            _ => SplitWipeOrientation::Vertical,
        };
        let cfg = SplitWipeConfig {
            orientation: orient,
            position: f32_or(sw, "position", 0.5),
            divider_width_px: usize_or(sw, "dividerWidthPx", 2),
            swap: bool_or(sw, "swap", false),
            ..SplitWipeConfig::default()
        };
        compose_split_wipe(&before, &after, &cfg)
    } else {
        after
    };

    Ok(json!({
        "command": "light.importCubeLut",
        "title": lut.title,
        "size": lut.size,
        "entryCount": lut.table.len(),
        "domainMin": lut.domain_min,
        "domainMax": lut.domain_max,
        "interpolation": mode,
        "result": frame_summary(&final_frame, pid, stride),
    }))
}

// ---------------------------------------------------------------------------
// 7. light.cullBatchSync
// ---------------------------------------------------------------------------

fn to_catalog_flag(f: CullFlag) -> Flag {
    match f {
        CullFlag::Pick => Flag::Pick,
        CullFlag::Reject => Flag::Reject,
        CullFlag::Unflagged => Flag::None,
    }
}

fn to_catalog_label(l: CullColorLabel) -> Option<ColorLabel> {
    match l {
        CullColorLabel::None => None,
        CullColorLabel::Red => Some(ColorLabel::Red),
        CullColorLabel::Yellow => Some(ColorLabel::Yellow),
        CullColorLabel::Green => Some(ColorLabel::Green),
        CullColorLabel::Blue => Some(ColorLabel::Blue),
        CullColorLabel::Purple => Some(ColorLabel::Purple),
    }
}

fn parse_sync_modules(p: &Value) -> SyncModules {
    if let Some(arr) = p.get("modules").and_then(Value::as_array) {
        let names: Vec<String> = arr.iter().filter_map(|v| v.as_str().map(str::to_string)).collect();
        return SyncModules::from_names(&names);
    }
    SyncModules::grade_only()
}

fn apply_catalog_cull_and_sync(s: &mut Session, p: &Value, modules: &SyncModules) -> Result<Vec<u64>> {
    let mut ops: Vec<Op> = Vec::new();
    if let Some(pid) = resolve_photo_id(s, p)
        && s.catalog.photo(pid).is_some()
    {
        if let Some(flag_str) = p.get("flag").and_then(Value::as_str) {
            let f = CullFlag::parse(flag_str).ok_or_else(|| bad("light.cullBatchSync", format!("invalid flag `{flag_str}`")))?;
            ops.push(Op::SetFlag { id: pid, flag: to_catalog_flag(f) });
        }
        if let Some(r) = p.get("rating").and_then(Value::as_u64) {
            ops.push(Op::SetRating { id: pid, rating: r.min(5) as u8 });
        }
        if let Some(lbl_str) = p.get("label").and_then(Value::as_str) {
            let l = CullColorLabel::parse(lbl_str).ok_or_else(|| bad("light.cullBatchSync", format!("invalid label `{lbl_str}`")))?;
            ops.push(Op::SetLabel { id: pid, label: to_catalog_label(l) });
        }
    }

    let mut catalog_synced: Vec<u64> = Vec::new();
    if let Some(src_u64) = p.get("sourceId").and_then(Value::as_u64)
        && let Some(src_dev) = s.develop_of(PhotoId(src_u64))
        && let Some(targets) = p.get("targetIds").and_then(Value::as_array)
    {
        for tv in targets {
            if let Some(tid_u64) = tv.as_u64()
                && tid_u64 != src_u64
                && let Some(dst_dev) = s.develop_of(PhotoId(tid_u64))
            {
                let mut next = (*dst_dev).clone();
                sync_develop_settings_modules(&src_dev, &mut next, modules);
                ops.push(Op::SetDevelop {
                    id: PhotoId(tid_u64),
                    settings: Arc::new(next),
                    label: "Batch Grade Sync".into(),
                    edited: Some((s.clock)()),
                });
                catalog_synced.push(tid_u64);
            }
        }
    }
    if !ops.is_empty() {
        s.commit("Rapid Cull & Batch Sync", Op::Batch { ops })?;
    }
    Ok(catalog_synced)
}

fn build_cull_catalog(s: &Session, p: &Value) -> Result<CullCatalog> {
    let mut cull_cat = CullCatalog::new();
    if let Some(recs_val) = p.get("records") {
        let recs: Vec<CullRecord> =
            serde_json::from_value(recs_val.clone()).map_err(|e| bad("light.cullBatchSync", format!("invalid `records`: {e}")))?;
        for r in recs {
            cull_cat.upsert(r);
        }
        return Ok(cull_cat);
    }
    for ph in s.catalog.photos() {
        let flag = match ph.flag {
            Flag::Pick => CullFlag::Pick,
            Flag::Reject => CullFlag::Reject,
            Flag::None => CullFlag::Unflagged,
        };
        let label = match ph.label {
            None => CullColorLabel::None,
            Some(ColorLabel::Red) => CullColorLabel::Red,
            Some(ColorLabel::Yellow) => CullColorLabel::Yellow,
            Some(ColorLabel::Green) => CullColorLabel::Green,
            Some(ColorLabel::Blue) => CullColorLabel::Blue,
            Some(ColorLabel::Purple) => CullColorLabel::Purple,
        };
        cull_cat.upsert(CullRecord { photo_id: ph.id.0, flag, rating: ph.rating, label, ..CullRecord::default() });
    }
    Ok(cull_cat)
}

fn run_cull_batch_sync(s: &mut Session, p: &Value) -> Result<Value> {
    let modules = parse_sync_modules(p);
    let catalog_synced = apply_catalog_cull_and_sync(s, p, &modules)?;
    let mut cull_cat = build_cull_catalog(s, p)?;

    let recipe_sync_report = if let (Some(src_u64), Some(targets)) =
        (p.get("sourceId").and_then(Value::as_u64), p.get("targetIds").and_then(Value::as_array))
    {
        let tids: Vec<u64> = targets.iter().filter_map(Value::as_u64).collect();
        Some(cull_cat.batch_sync_recipes(src_u64, &tids, &modules))
    } else {
        None
    };

    let filtered = if let Some(fv) = p.get("filter") {
        let flt: CullFilter = serde_json::from_value(fv.clone()).map_err(|e| bad("light.cullBatchSync", format!("invalid `filter`: {e}")))?;
        Some(cull_cat.query(&flt))
    } else {
        None
    };

    Ok(json!({
        "command": "light.cullBatchSync",
        "catalogSyncedIds": catalog_synced,
        "modules": modules.enabled_names(),
        "stats": cull_cat.stats(),
        "filteredIds": filtered,
        "recipeSyncReport": recipe_sync_report,
    }))
}

// ---------------------------------------------------------------------------
// 8. light.waveletDenoise
// ---------------------------------------------------------------------------

fn run_wavelet_denoise(s: &mut Session, p: &Value) -> Result<Value> {
    let cfg = WaveletConfig {
        luma_denoise: f32_or(p, "lumaDenoise", 0.35),
        chroma_denoise: f32_or(p, "chromaDenoise", 0.5),
        edge_preserve: f32_or(p, "edgePreserve", 0.65),
        micro_contrast: f32_or(p, "microContrast", 0.0),
        structure: f32_or(p, "structure", 0.0),
        clarity: f32_or(p, "clarity", 0.0),
        halo_protect: f32_or(p, "haloProtect", 0.6),
        preview_stride: usize_or(p, "previewStride", 1).max(1),
    };
    let (mut frame, pid) = acquire_working_frame(s, p);
    apply_wavelet_denoise(&mut frame, &cfg);
    Ok(json!({
        "command": "light.waveletDenoise",
        "config": cfg,
        "result": frame_summary(&frame, pid, cfg.preview_stride),
    }))
}

// ---------------------------------------------------------------------------
// 9. light.skinProtectSculpt
// ---------------------------------------------------------------------------

fn parse_bands(v: Option<&Value>) -> [BandAdjustment; 8] {
    let mut bands = [BandAdjustment::default(); 8];
    let Some(val) = v else { return bands };
    if let Some(arr) = val.as_array() {
        for (i, item) in arr.iter().take(8).enumerate() {
            if let Ok(b) = serde_json::from_value::<BandAdjustment>(item.clone()) {
                bands[i] = b;
            }
        }
    } else if let Some(obj) = val.as_object() {
        for (i, name) in BAND_NAMES.iter().enumerate() {
            if let Some(entry) = obj.get(*name) {
                bands[i] = BandAdjustment {
                    hue_shift_deg: f32_or(entry, "hueShiftDeg", f32_or(entry, "hue", 0.0)),
                    saturation: f32_or(entry, "saturation", f32_or(entry, "sat", 0.0)),
                    luminance: f32_or(entry, "luminance", f32_or(entry, "lum", 0.0)),
                };
            }
        }
    }
    bands
}

fn run_skin_protect_sculpt(s: &mut Session, p: &Value) -> Result<Value> {
    let sp = p.get("skinProtect");
    let skin_protect = SkinProtectConfig {
        enabled: sp.is_none_or(|v| bool_or(v, "enabled", true)),
        strength: sp.map_or(0.85, |v| f32_or(v, "strength", 0.85)),
        hue_center_deg: sp.map_or(22.0, |v| f32_or(v, "hueCenterDeg", 22.0)),
        hue_half_width_deg: sp.map_or(24.0, |v| f32_or(v, "hueHalfWidthDeg", 24.0)),
        min_sat: sp.map_or(0.08, |v| f32_or(v, "minSat", 0.08)),
        max_sat: sp.map_or(0.82, |v| f32_or(v, "maxSat", 0.82)),
        visualize_mask: sp.is_some_and(|v| bool_or(v, "visualizeMask", false)),
    };
    let cfg = ColorSculptorConfig {
        bands: parse_bands(p.get("bands")),
        skin_protect,
        global_vibrance: f32_or(p, "vibrance", 0.0),
        preview_stride: usize_or(p, "previewStride", 1).max(1),
    };
    let (mut frame, pid) = acquire_working_frame(s, p);
    let mean_skin = apply_color_sculptor(&mut frame, &cfg);
    Ok(json!({
        "command": "light.skinProtectSculpt",
        "meanSkinCoverage": mean_skin,
        "skinProtect": cfg.skin_protect,
        "result": frame_summary(&frame, pid, cfg.preview_stride),
    }))
}

// ---------------------------------------------------------------------------
// 10. light.atmosphereRelight
// ---------------------------------------------------------------------------

fn run_atmosphere_relight(s: &mut Session, p: &Value) -> Result<Value> {
    let sg = p.get("sunGlow");
    let gh = p.get("goldenHour");
    let dm = p.get("depthMist");
    let cfg = AtmosphereConfig {
        sun_glow: SunGlowConfig {
            enabled: sg.is_some_and(|v| bool_or(v, "enabled", true)),
            origin_x: sg.map_or(0.85, |v| f32_or(v, "originX", 0.85)),
            origin_y: sg.map_or(0.15, |v| f32_or(v, "originY", 0.15)),
            radius: sg.map_or(0.7, |v| f32_or(v, "radius", 0.7)),
            intensity: sg.map_or(0.55, |v| f32_or(v, "intensity", 0.55)),
            warmth: sg.map_or(0.75, |v| f32_or(v, "warmth", 0.75)),
            softness: sg.map_or(1.8, |v| f32_or(v, "softness", 1.8)),
        },
        golden_hour: GoldenHourConfig {
            enabled: gh.is_some_and(|v| bool_or(v, "enabled", true)),
            strength: gh.map_or(0.5, |v| f32_or(v, "strength", 0.5)),
            direction_deg: gh.map_or(-35.0, |v| f32_or(v, "directionDeg", -35.0)),
            shadow_coolness: gh.map_or(0.35, |v| f32_or(v, "shadowCoolness", 0.35)),
            highlight_warmth: gh.map_or(0.8, |v| f32_or(v, "highlightWarmth", 0.8)),
        },
        depth_mist: DepthMistConfig {
            enabled: dm.is_some_and(|v| bool_or(v, "enabled", true)),
            density: dm.map_or(0.35, |v| f32_or(v, "density", 0.35)),
            horizon_y: dm.map_or(0.45, |v| f32_or(v, "horizonY", 0.45)),
            falloff: dm.map_or(1.5, |v| f32_or(v, "falloff", 1.5)),
            luma_sensitivity: dm.map_or(0.6, |v| f32_or(v, "lumaSensitivity", 0.6)),
            mist_color: [0.84, 0.87, 0.92],
        },
        preview_stride: usize_or(p, "previewStride", 1).max(1),
    };
    let (mut frame, pid) = acquire_working_frame(s, p);
    apply_atmosphere(&mut frame, &cfg);
    Ok(json!({
        "command": "light.atmosphereRelight",
        "config": cfg,
        "result": frame_summary(&frame, pid, cfg.preview_stride),
    }))
}

// ---------------------------------------------------------------------------
// 11. light.galleryFrameExport
// ---------------------------------------------------------------------------

fn exif_from_session(s: &Session, pid: Option<PhotoId>) -> ExifStampInfo {
    let Some(ph) = pid.and_then(|id| s.catalog.photo(id)) else {
        return ExifStampInfo::default();
    };
    ExifStampInfo {
        camera: ph.meta.camera_name().unwrap_or_else(|| ph.meta.camera.clone()),
        lens: ph.meta.lens.clone(),
        focal_mm: ph.meta.focal_mm,
        aperture: ph.meta.aperture,
        shutter: ph.meta.shutter.clone(),
        iso: ph.meta.iso,
        title: ph.file_name.clone(),
        frame_number: Some((ph.id.0 % 36 + 1) as u32),
    }
}

fn parse_watermark(v: Option<&Value>) -> Option<WatermarkConfig> {
    let obj = v?;
    let text = obj.get("text").and_then(Value::as_str).unwrap_or("").to_string();
    if text.is_empty() {
        return None;
    }
    let pos = match obj.get("position").and_then(Value::as_str).unwrap_or("bottomRight") {
        "bottomLeft" => WatermarkPosition::BottomLeft,
        "topRight" => WatermarkPosition::TopRight,
        "topLeft" => WatermarkPosition::TopLeft,
        "center" => WatermarkPosition::Center,
        "tiled" => WatermarkPosition::Tiled,
        _ => WatermarkPosition::BottomRight,
    };
    Some(WatermarkConfig {
        text,
        opacity: f32_or(obj, "opacity", 0.35),
        scale: usize_or(obj, "scale", 2),
        position: pos,
        margin_px: usize_or(obj, "marginPx", 16),
        ..WatermarkConfig::default()
    })
}

fn run_gallery_frame_export(s: &mut Session, p: &Value) -> Result<Value> {
    let style = p
        .get("style")
        .and_then(Value::as_str)
        .map(|st| {
            GalleryFrameStyle::parse(st)
                .ok_or_else(|| bad("light.galleryFrameExport", format!("unknown gallery frame style `{st}`")))
        })
        .transpose()?
        .unwrap_or(GalleryFrameStyle::MuseumMatte);

    let pid_opt = resolve_photo_id(s, p);
    let exif = if let Some(ev) = p.get("exif") {
        serde_json::from_value(ev.clone()).map_err(|e| bad("light.galleryFrameExport", format!("invalid `exif`: {e}")))?
    } else {
        exif_from_session(s, pid_opt)
    };
    let caption = exif.format_caption();
    let cfg = GalleryFrameConfig {
        style,
        border_ratio: f32_or(p, "borderRatio", 0.08),
        accent_line: bool_or(p, "accentLine", true),
        show_exif_stamp: bool_or(p, "showExifStamp", true),
        exif,
        watermark: parse_watermark(p.get("watermark")),
        ..GalleryFrameConfig::default()
    };
    let (photo, pid) = acquire_working_frame(s, p);
    let framed = compose_gallery_frame(&photo, &cfg);
    Ok(json!({
        "command": "light.galleryFrameExport",
        "style": cfg.style,
        "exifCaption": caption,
        "sourceDimensions": [photo.width, photo.height],
        "outputDimensions": [framed.width, framed.height],
        "result": frame_summary(&framed, pid, 1),
    }))
}

// ---------------------------------------------------------------------------
// 12. light.presetRecipeXmp
// ---------------------------------------------------------------------------

fn recipe_from_params(p: &Value) -> Result<ProDevelopRecipe> {
    if let Some(rv) = p.get("recipe") {
        serde_json::from_value(rv.clone()).map_err(|e| bad("light.presetRecipeXmp", format!("invalid `recipe`: {e}")))
    } else {
        Ok(ProDevelopRecipe {
            id: p.get("recipeId").and_then(Value::as_str).unwrap_or("custom").to_string(),
            name: p.get("name").and_then(Value::as_str).unwrap_or("Custom Recipe").to_string(),
            category: p.get("category").and_then(Value::as_str).unwrap_or("User").to_string(),
            core: CoreToneParams {
                exposure: f32_or(p, "exposure", 0.0),
                contrast: f32_or(p, "contrast", 0.0),
                temp: f32_or(p, "temp", 6500.0),
                ..CoreToneParams::default()
            },
            ..ProDevelopRecipe::default()
        })
    }
}

fn run_preset_recipe_xmp(s: &mut Session, p: &Value) -> Result<Value> {
    let mode = p.get("mode").and_then(Value::as_str).unwrap_or("listBuiltins");
    match mode {
        "listBuiltins" => {
            let list = builtin_preset_recipes();
            Ok(json!({ "command": "light.presetRecipeXmp", "mode": mode, "count": list.len(), "presets": list }))
        }
        "exportXmp" => {
            let recipe = recipe_from_params(p)?;
            let xmp_text = recipe.to_xmp_sidecar();
            Ok(json!({ "command": "light.presetRecipeXmp", "mode": mode, "recipeId": recipe.id, "xmpText": xmp_text }))
        }
        "importXmp" => {
            let xmp_text = p
                .get("xmpText")
                .and_then(Value::as_str)
                .ok_or_else(|| bad("light.presetRecipeXmp", "missing `xmpText`"))?;
            let recipe = ProDevelopRecipe::from_xmp_sidecar(xmp_text).map_err(|e| bad("light.presetRecipeXmp", e))?;
            Ok(json!({ "command": "light.presetRecipeXmp", "mode": mode, "recipe": recipe }))
        }
        "exportJson" => {
            let recipe = recipe_from_params(p)?;
            let json_text = recipe.to_json_string().map_err(|e| bad("light.presetRecipeXmp", e))?;
            Ok(json!({ "command": "light.presetRecipeXmp", "mode": mode, "jsonText": json_text }))
        }
        "importJson" => {
            let json_text = p
                .get("jsonText")
                .and_then(Value::as_str)
                .ok_or_else(|| bad("light.presetRecipeXmp", "missing `jsonText`"))?;
            let recipe = ProDevelopRecipe::from_json_str(json_text).map_err(|e| bad("light.presetRecipeXmp", e))?;
            Ok(json!({ "command": "light.presetRecipeXmp", "mode": mode, "recipe": recipe }))
        }
        "previewStrip" => {
            let (src, pid) = acquire_working_frame(s, p);
            let max_edge = usize_or(p, "thumbMaxEdge", 48).clamp(16, 256);
            let presets = builtin_preset_recipes();
            let strip = generate_preset_strip(&src, &presets, max_edge);
            let items: Vec<Value> = strip
                .iter()
                .map(|it| {
                    let m = it.thumbnail.mean_rgb();
                    json!({
                        "id": it.id,
                        "name": it.name,
                        "category": it.category,
                        "width": it.thumbnail.width,
                        "height": it.thumbnail.height,
                        "meanRgb": [m[0], m[1], m[2]],
                    })
                })
                .collect();
            Ok(json!({ "command": "light.presetRecipeXmp", "mode": mode, "photoId": pid, "items": items }))
        }
        "applyRecipe" => {
            let recipe = recipe_from_params(p)?;
            let stride = usize_or(p, "previewStride", 1).max(1);
            let (src, pid) = acquire_working_frame(s, p);
            let out = apply_pro_recipe(&src, &recipe, stride);
            Ok(json!({
                "command": "light.presetRecipeXmp",
                "mode": mode,
                "recipeId": recipe.id,
                "result": frame_summary(&out, pid, stride),
            }))
        }
        other => Err(bad(
            "light.presetRecipeXmp",
            format!("unknown mode `{other}` (expected listBuiltins|exportXmp|importXmp|exportJson|importJson|previewStrip|applyRecipe)"),
        )),
    }
}
