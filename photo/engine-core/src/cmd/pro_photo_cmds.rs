//! Studio-level Pro Photo commands (`photo.*`).
//!
//! Exposes all 11 pure-Rust Photo Power Tools ([`photocraft_algo::pro_photo`]) as first-class
//! engine commands with full Undo support, MCP/studio discovery, and strict parameter validation:
//! - `photo.mockup3d`
//! - `photo.subjectCutout`
//! - `photo.frequencySeparate`
//! - `photo.healPatch`
//! - `photo.layerStyles`
//! - `photo.thumbnailPop`
//! - `photo.planSlices`
//! - `photo.liquify`
//! - `photo.vanishingPointStamp`
//! - `photo.proceduralMaterial`
//! - `photo.gradientMap`
//! - `photo.paletteAndContrast`

#![allow(clippy::cognitive_complexity)]

use photocraft_algo::camera_3d::Camera3DParams;
use photocraft_algo::pro_photo::batch_slices::{
    BatchSliceSpec, ExportFormat, SliceRegion, SocialCropPreset, estimate_image_entropy, plan_batch_slices,
};
use photocraft_algo::pro_photo::gradient_map::{
    GradientMapParams, GradientMapPreset, GradientStop, SplitToneParams, apply_gradient_map_surface,
};
use photocraft_algo::pro_photo::layer_styles::{
    BevelEmbossStyle, GlassmorphismStyle, GlowStyle, LayerStyleStack, LongShadowStyle, PrintTextureStyle, StrokePosition, StrokeStyle,
    apply_layer_styles_surface,
};
use photocraft_algo::pro_photo::liquify::{LiquifyParams, LiquifyStroke, LiquifyToolKind, WarpMeshGrid, apply_liquify_surface};
use photocraft_algo::pro_photo::mockup_3d::{DeviceFrameKind, Mockup3DParams, MockupSurfaceKind, render_mockup_3d_surface};
use photocraft_algo::pro_photo::palette_variations::{
    check_wcag_contrast, extract_palette, generate_four_up_board_surface,
};
use photocraft_algo::pro_photo::procedural_materials::{
    ProceduralMaterialKind, ProceduralMaterialParams, generate_material_surface,
};
use photocraft_algo::pro_photo::retouch::{
    FreqBlurMode, FreqSepParams, HealPatchParams, frequency_separate_surface, heal_patch_surface,
};
use photocraft_algo::pro_photo::subject_cutout::{
    CutoutShadowSpec, RimLightSpec, SubjectCutoutParams, TrimapHint, TrimapStroke, extract_subject_cutout_surface,
};
use photocraft_algo::pro_photo::thumbnail_builder::{
    ThumbnailPopParams, ThumbnailPreset, TitlePlateSpec, build_thumbnail_pop_surface,
};
use photocraft_algo::pro_photo::vanishing_point::{
    PerspectiveMode, PerspectivePlane, PlaneBrushStroke, clone_on_perspective_plane, paint_on_perspective_plane, stamp_onto_perspective_plane,
};
use photocraft_algo::pro_photo::{RgbaBuffer, parse_hex_rgba};
use photocraft_color::BlendMode;
use photocraft_doc::{Layer, LayerContent, LayerId};
use serde_json::{Value, json};

use crate::camera_3d_cmds::source_surface_for_layer;
use crate::commands::{CommandSpec, layer_param};
use crate::{EngineError, Result, Session};

pub const PHOTO_MOCKUP_3D: &str = "photo.mockup3d";
pub const PHOTO_SUBJECT_CUTOUT: &str = "photo.subjectCutout";
pub const PHOTO_FREQUENCY_SEPARATE: &str = "photo.frequencySeparate";
pub const PHOTO_HEAL_PATCH: &str = "photo.healPatch";
pub const PHOTO_LAYER_STYLES: &str = "photo.layerStyles";
pub const PHOTO_THUMBNAIL_POP: &str = "photo.thumbnailPop";
pub const PHOTO_PLAN_SLICES: &str = "photo.planSlices";
pub const PHOTO_LIQUIFY: &str = "photo.liquify";
pub const PHOTO_VANISHING_POINT_STAMP: &str = "photo.vanishingPointStamp";
pub const PHOTO_PROCEDURAL_MATERIAL: &str = "photo.proceduralMaterial";
pub const PHOTO_GRADIENT_MAP: &str = "photo.gradientMap";
pub const PHOTO_PALETTE_AND_CONTRAST: &str = "photo.paletteAndContrast";

const MOCKUP3D_DOC: &str = r#"{"mode":"cylinder|curvedDisplay|box|phone|laptop|cloth"="cylinder","arcDeg":deg=130,"radiusRatio":number=0.72,"curvature":number=0.24,"bezelPx":px=10,"splitRatio":number=0.68,"sideAngle":deg=32,"cornerRadius":px=24,"amplitude":px=14,"pitch":deg=0,"yaw":deg=0,"roll":deg=0,"focalLength":mm=50,"distance":number=1,"lightAzimuth":deg=-35,"lightElevation":deg=42,"specular":number=0.38,"ambient":number=0.42,"castShadow":bool=true,"shadowOpacity":number=0.32,"shadowBlur":int=12,"previewStride":int=1,"layer":id?} → {ok,layer,mode}"#;
const CUTOUT_DOC: &str = r##"{"sensitivity":number=0.5,"edgeRefineRadius":int=4,"decontaminate":number=0.65,"feather":px=0.5,"fgStrokes":json?,"bgStrokes":json?,"rimLight":bool=false,"rimColor":hex="#40D1FF","rimWidth":px=6,"rimIntensity":number=0.85,"dropShadow":bool=false,"shadowOpacity":number=0.42,"shadowBlur":int=14,"previewStride":int=1,"layer":id?} → {ok,layer,coverage,boundingBox}"##;
const FREQ_SEP_DOC: &str = r#"{"radius":px=6,"blurMode":"gaussian|box"="gaussian","previewStride":int=1,"layer":id?} → {ok,lowLayer,highLayer,radius}"#;
const HEAL_PATCH_DOC: &str = r#"{"x":number,"y":number,"radius":px=18,"sourceX":number?,"sourceY":number?,"feather":number=0.35,"iterations":int=24,"texturePreserve":number=0.9,"layer":id?} → {ok,layer,chosenSource,healedPixels}"#;
const LAYER_STYLES_DOC: &str = r##"{"bevel":bool=false,"bevelSize":px=8,"bevelDepth":number=0.85,"strokes":json?,"strokeWidth":px?,"strokeColor":hex?,"innerGlow":bool=false,"outerGlow":bool=false,"glowColor":hex="#40D9FF","glowRadius":px=12,"longShadow":bool=false,"shadowLength":int=36,"shadowAngle":deg=45,"glassmorphism":bool=false,"glassBlur":px=10,"printTexture":"none|halftone|risograph"="none","dotSize":px=6,"previewStride":int=1,"layer":id?} → {ok,layer}"##;
const THUMBNAIL_POP_DOC: &str = r##"{"preset":"youtube|shorts|square|banner"="youtube","resizeToPreset":bool=false,"rimColor":hex="#FFC726","rimWidth":px=7,"rimIntensity":number=0.75,"edgePop":number=0.55,"vignette":number=0.28,"scrim":number=0,"drawGuides":bool=false,"previewStride":int=1,"layer":id?} → {ok,layer,guides}"##;
const PLAN_SLICES_DOC: &str = r#"{"baseName":str?,"slices":json?,"scales":json?,"socialCrops":json?,"formats":json?,"quality":int=85,"hasAlpha":bool=false,"layer":id?} → {ok,totalFiles,totalEstimatedBytes,entropy,items}"#;
const LIQUIFY_DOC: &str = r#"{"strokes":json?,"mesh":json?,"previewStride":int=1,"layer":id?} → {ok,layer,strokeCount}"#;
const VP_STAMP_DOC: &str = r#"{"corners":json,"mode":"onePoint|twoPoint|threePoint"="twoPoint","op":"stamp|paint|clone"="stamp","sourceLayer":id?,"uvRect":json?,"opacity":number=1,"strokes":json?,"srcUv":json?,"dstUv":json?,"radiusUv":number=0.12,"layer":id?} → {ok,layer,vanishingPoints}"#;
const PROC_MAT_DOC: &str = r#"{"kind":"brushedMetal|liquidChrome|holographicFoil|crumpledPaper|plasticWrap|bayerDither|floydSteinberg|filmGrain"="brushedMetal","seed":u32=1337,"opacity":number=1,"scale":number?,"angle":deg=0,"amount":number?,"levels":int=4,"blendWithSource":bool=false,"newLayer":bool=false,"previewStride":int=1,"layer":id?} → {ok,layer,kind}"#;
const GRADIENT_MAP_DOC: &str = r#"{"preset":"duotoneNeon|duotoneCoral|cyberpunkMagentaCyan|editorialGoldNoir|emeraldSunset|cobaltPeach|sepiaArchive|infraredThermal"?,"stops":json?,"splitTone":bool=false,"shadowHue":deg=215,"shadowSat":number=0.35,"highlightHue":deg=38,"highlightSat":number=0.35,"balance":number=0,"intensity":number=1,"preserveLuminance":bool=false,"dither":bool=true,"layer":id?} → {ok,layer}"#;
const PALETTE_CONTRAST_DOC: &str = r#"{"count":int=6,"fg":hex?,"bg":hex?,"createBoard":bool=false,"gutter":int=8,"layer":id?} → {ok,palette,contrast,boardLayer}"#;

fn enabled_layer(s: &Session) -> std::result::Result<(), String> {
    let st = s.active().ok_or("no document open")?;
    let id = st.active_layer.ok_or("no active layer")?;
    let layer = st.doc.layer(id).ok_or("no active layer")?;
    if layer.locks.all || layer.locks.pixels {
        return Err("the target layer is locked".into());
    }
    Ok(())
}

fn enabled_doc(s: &Session) -> std::result::Result<(), String> {
    let _ = s.active().ok_or("no document open")?;
    Ok(())
}

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

fn f32_param(p: &Value, key: &str, default: f32) -> f32 {
    p.get(key).and_then(Value::as_f64).map(|v| v as f32).unwrap_or(default)
}

fn f64_param(p: &Value, key: &str, default: f64) -> f64 {
    p.get(key).and_then(Value::as_f64).unwrap_or(default)
}

fn u32_param(p: &Value, key: &str, default: u32) -> u32 {
    p.get(key).and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok()).unwrap_or(default)
}

fn bool_param(p: &Value, key: &str, default: bool) -> bool {
    p.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn hex_param(p: &Value, key: &str, default: [f32; 4]) -> [f32; 4] {
    p.get(key).and_then(Value::as_str).and_then(parse_hex_rgba).unwrap_or(default)
}

fn check_unlocked(s: &Session, target: LayerId) -> Result<()> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let layer = st.doc.layer(target).ok_or(EngineError::NoLayer(target))?;
    if layer.locks.all || layer.locks.pixels {
        return Err(EngineError::Other("the target layer is locked".into()));
    }
    Ok(())
}

fn commit_layer_surface(s: &mut Session, label: &str, target: LayerId, surface: photocraft_raster::Surface) -> Result<()> {
    s.edit(label, |doc, active| {
        let layer = doc.layer_mut(target).ok_or(EngineError::NoLayer(target))?;
        layer.content = LayerContent::Raster(surface);
        layer.locks.transparency = false;
        layer.locks.position = false;
        *active = Some(target);
        Ok(())
    })
}

fn run_mockup_3d(s: &mut Session, p: &Value) -> Result<Value> {
    let target = layer_param(s, p)?;
    check_unlocked(s, target)?;
    let mode = p.get("mode").and_then(Value::as_str).unwrap_or("cylinder");
    let surface_kind = match mode {
        "cylinder" => MockupSurfaceKind::Cylinder {
            arc_deg: f64_param(p, "arcDeg", 130.0),
            radius_ratio: f64_param(p, "radiusRatio", 0.72),
            vertical_curve: 0.06,
        },
        "curvedDisplay" => MockupSurfaceKind::CurvedDisplay {
            curvature: f64_param(p, "curvature", 0.24),
            bezel_px: f32_param(p, "bezelPx", 10.0),
        },
        "box" => MockupSurfaceKind::BoxPackaging {
            split_ratio: f64_param(p, "splitRatio", 0.68),
            side_angle_deg: f64_param(p, "sideAngle", 32.0),
            top_fold: 0.08,
        },
        "phone" => MockupSurfaceKind::DeviceFrame {
            device: DeviceFrameKind::Phone,
            corner_radius: f32_param(p, "cornerRadius", 24.0),
            bezel_color: [0.09, 0.10, 0.12, 1.0],
        },
        "laptop" => MockupSurfaceKind::DeviceFrame {
            device: DeviceFrameKind::Laptop,
            corner_radius: f32_param(p, "cornerRadius", 16.0),
            bezel_color: [0.09, 0.10, 0.12, 1.0],
        },
        "cloth" => MockupSurfaceKind::ClothDisplace {
            wave_freq_x: 3.5,
            wave_freq_y: 2.2,
            amplitude_px: f32_param(p, "amplitude", 14.0),
            phase: 0.0,
            custom_height: None,
        },
        other => return Err(bad(PHOTO_MOCKUP_3D, format!("unknown mockup mode `{other}`"))),
    };

    let camera = Camera3DParams {
        pitch_deg: f64_param(p, "pitch", 0.0),
        yaw_deg: f64_param(p, "yaw", 0.0),
        roll_deg: f64_param(p, "roll", 0.0),
        focal_length_mm: f64_param(p, "focalLength", 50.0),
        distance: f64_param(p, "distance", 1.0),
        shift_x: 0.0,
        shift_y: 0.0,
        shadow_lift: false,
    };

    let params = Mockup3DParams {
        surface: surface_kind,
        camera,
        light_azimuth_deg: f32_param(p, "lightAzimuth", -35.0),
        light_elevation_deg: f32_param(p, "lightElevation", 42.0),
        specular_strength: f32_param(p, "specular", 0.38),
        ambient: f32_param(p, "ambient", 0.42),
        cast_shadow: bool_param(p, "castShadow", true),
        shadow_opacity: f32_param(p, "shadowOpacity", 0.32),
        shadow_blur_px: u32_param(p, "shadowBlur", 12),
        preview_stride: u32_param(p, "previewStride", 1),
        ..Default::default()
    };

    let rendered = {
        let st = s.active().ok_or(EngineError::NoDocument)?;
        let canvas = st.doc.bounds();
        let layer = st.doc.layer(target).ok_or(EngineError::NoLayer(target))?;
        let src = source_surface_for_layer(&st.doc, layer, canvas);
        render_mockup_3d_surface(&src, canvas, &params).map_err(|e| EngineError::Other(e.to_string()))?
    };

    commit_layer_surface(s, "3D Surface Mockup Warp", target, rendered)?;
    Ok(json!({ "ok": true, "layer": target.0, "mode": mode }))
}

fn parse_trimap_strokes(v: Option<&Value>) -> Vec<TrimapStroke> {
    v.and_then(|val| serde_json::from_value::<Vec<TrimapStroke>>(val.clone()).ok()).unwrap_or_default()
}

fn run_subject_cutout(s: &mut Session, p: &Value) -> Result<Value> {
    let target = layer_param(s, p)?;
    check_unlocked(s, target)?;

    let rim_light = if bool_param(p, "rimLight", false) {
        Some(RimLightSpec {
            color: hex_param(p, "rimColor", [0.25, 0.82, 1.0, 1.0]),
            width_px: f32_param(p, "rimWidth", 6.0),
            intensity: f32_param(p, "rimIntensity", 0.85),
            ..Default::default()
        })
    } else {
        None
    };

    let drop_shadow = if bool_param(p, "dropShadow", false) {
        Some(CutoutShadowSpec {
            opacity: f32_param(p, "shadowOpacity", 0.42),
            blur_px: u32_param(p, "shadowBlur", 14),
            ..Default::default()
        })
    } else {
        None
    };

    let params = SubjectCutoutParams {
        sensitivity: f32_param(p, "sensitivity", 0.5),
        edge_refine_radius: u32_param(p, "edgeRefineRadius", 4),
        decontaminate_strength: f32_param(p, "decontaminate", 0.65),
        feather_px: f32_param(p, "feather", 0.5),
        trimap: TrimapHint {
            fg_strokes: parse_trimap_strokes(p.get("fgStrokes")),
            bg_strokes: parse_trimap_strokes(p.get("bgStrokes")),
        },
        rim_light,
        drop_shadow,
        preview_stride: u32_param(p, "previewStride", 1),
    };

    let (rendered, coverage, bbox) = {
        let st = s.active().ok_or(EngineError::NoDocument)?;
        let canvas = st.doc.bounds();
        let layer = st.doc.layer(target).ok_or(EngineError::NoLayer(target))?;
        let src = source_surface_for_layer(&st.doc, layer, canvas);
        let (surf, res) = extract_subject_cutout_surface(&src, canvas, &params).map_err(|e| EngineError::Other(e.to_string()))?;
        (surf, res.subject_coverage, res.bounding_box)
    };

    commit_layer_surface(s, "Subject Cutout & Edge Refine", target, rendered)?;
    Ok(json!({ "ok": true, "layer": target.0, "coverage": coverage, "boundingBox": bbox }))
}

fn run_frequency_separate(s: &mut Session, p: &Value) -> Result<Value> {
    let target = layer_param(s, p)?;
    let radius = f32_param(p, "radius", 6.0).clamp(0.5, 64.0);
    let blur_mode = match p.get("blurMode").and_then(Value::as_str).unwrap_or("gaussian") {
        "box" => FreqBlurMode::Box,
        _ => FreqBlurMode::GaussianApprox,
    };
    let params = FreqSepParams {
        radius_px: radius,
        blur_mode,
        preview_stride: u32_param(p, "previewStride", 1),
    };

    let (base_name, low_surf, high_surf) = {
        let st = s.active().ok_or(EngineError::NoDocument)?;
        let canvas = st.doc.bounds();
        let layer = st.doc.layer(target).ok_or(EngineError::NoLayer(target))?;
        let src = source_surface_for_layer(&st.doc, layer, canvas);
        let (lo, hi) = frequency_separate_surface(&src, canvas, &params).map_err(|e| EngineError::Other(e.to_string()))?;
        (layer.name.clone(), lo, hi)
    };

    let mut low_layer = Layer::new(format!("{base_name} — Low Freq"), LayerContent::Raster(low_surf));
    low_layer.blend = BlendMode::Normal;
    let low_id = low_layer.id;

    let mut high_layer = Layer::new(format!("{base_name} — High Freq"), LayerContent::Raster(high_surf));
    high_layer.blend = BlendMode::LinearLight;
    let high_id = high_layer.id;

    s.edit("Frequency Separation", |doc, active| {
        doc.layers.push(low_layer);
        doc.layers.push(high_layer);
        *active = Some(high_id);
        Ok(())
    })?;

    Ok(json!({ "ok": true, "lowLayer": low_id.0, "highLayer": high_id.0, "radius": radius }))
}

fn run_heal_patch(s: &mut Session, p: &Value) -> Result<Value> {
    let target = layer_param(s, p)?;
    check_unlocked(s, target)?;
    let x = p.get("x").and_then(Value::as_f64).ok_or_else(|| bad(PHOTO_HEAL_PATCH, "missing required parameter `x`"))? as f32;
    let y = p.get("y").and_then(Value::as_f64).ok_or_else(|| bad(PHOTO_HEAL_PATCH, "missing required parameter `y`"))? as f32;
    let source_offset = match (p.get("sourceX").and_then(Value::as_f64), p.get("sourceY").and_then(Value::as_f64)) {
        (Some(sx), Some(sy)) => Some([sx as f32 - x, sy as f32 - y]),
        _ => None,
    };
    let params = HealPatchParams {
        target_x: x,
        target_y: y,
        radius_px: f32_param(p, "radius", 18.0),
        source_offset,
        feather: f32_param(p, "feather", 0.35),
        poisson_iterations: u32_param(p, "iterations", 24),
        texture_preserve: f32_param(p, "texturePreserve", 0.9),
    };

    let (rendered, chosen_source, healed_pixels) = {
        let st = s.active().ok_or(EngineError::NoDocument)?;
        let canvas = st.doc.bounds();
        let layer = st.doc.layer(target).ok_or(EngineError::NoLayer(target))?;
        let src = source_surface_for_layer(&st.doc, layer, canvas);
        let (surf, res) = heal_patch_surface(&src, canvas, &params).map_err(|e| EngineError::Other(e.to_string()))?;
        (surf, res.chosen_source, res.healed_pixels)
    };

    commit_layer_surface(s, "Content-Aware Heal Patch", target, rendered)?;
    Ok(json!({ "ok": true, "layer": target.0, "chosenSource": chosen_source, "healedPixels": healed_pixels }))
}

fn run_layer_styles(s: &mut Session, p: &Value) -> Result<Value> {
    let target = layer_param(s, p)?;
    check_unlocked(s, target)?;

    let mut strokes: Vec<StrokeStyle> = p
        .get("strokes")
        .and_then(|v| serde_json::from_value::<Vec<StrokeStyle>>(v.clone()).ok())
        .unwrap_or_default();
    if let Some(sw) = p.get("strokeWidth").and_then(Value::as_f64)
        && sw > 0.0
    {
        strokes.push(StrokeStyle {
            width_px: sw as f32,
            color: hex_param(p, "strokeColor", [1.0, 1.0, 1.0, 1.0]),
            position: StrokePosition::Outside,
            opacity: 1.0,
        });
    }

    let glow_col = hex_param(p, "glowColor", [0.25, 0.85, 1.0, 1.0]);
    let glow_rad = f32_param(p, "glowRadius", 12.0);
    let print_texture = match p.get("printTexture").and_then(Value::as_str).unwrap_or("none") {
        "halftone" => Some(PrintTextureStyle::Halftone {
            dot_size_px: f32_param(p, "dotSize", 6.0),
            angle_deg: 45.0,
            contrast: 0.72,
        }),
        "risograph" => Some(PrintTextureStyle::Risograph {
            ink_a: [0.96, 0.22, 0.42],
            ink_b: [0.10, 0.45, 0.92],
            offset_px: 2.5,
            grain: 0.14,
        }),
        _ => None,
    };

    let stack = LayerStyleStack {
        bevel_emboss: bool_param(p, "bevel", false).then(|| BevelEmbossStyle {
            size_px: f32_param(p, "bevelSize", 8.0),
            depth: f32_param(p, "bevelDepth", 0.85),
            ..Default::default()
        }),
        strokes,
        inner_glow: bool_param(p, "innerGlow", false).then(|| GlowStyle { radius_px: glow_rad, color: glow_col, ..Default::default() }),
        outer_glow: bool_param(p, "outerGlow", false).then(|| GlowStyle { radius_px: glow_rad, color: glow_col, ..Default::default() }),
        long_shadow: bool_param(p, "longShadow", false).then(|| LongShadowStyle {
            length_px: u32_param(p, "shadowLength", 36),
            angle_deg: f32_param(p, "shadowAngle", 45.0),
            ..Default::default()
        }),
        glassmorphism: bool_param(p, "glassmorphism", false).then(|| GlassmorphismStyle {
            blur_px: f32_param(p, "glassBlur", 10.0),
            ..Default::default()
        }),
        print_texture,
        preview_stride: u32_param(p, "previewStride", 1),
    };

    let rendered = {
        let st = s.active().ok_or(EngineError::NoDocument)?;
        let canvas = st.doc.bounds();
        let layer = st.doc.layer(target).ok_or(EngineError::NoLayer(target))?;
        let src = source_surface_for_layer(&st.doc, layer, canvas);
        apply_layer_styles_surface(&src, None, canvas, &stack).map_err(|e| EngineError::Other(e.to_string()))?
    };

    commit_layer_surface(s, "Pro Layer Styles Stack", target, rendered)?;
    Ok(json!({ "ok": true, "layer": target.0 }))
}

fn run_thumbnail_pop(s: &mut Session, p: &Value) -> Result<Value> {
    let target = layer_param(s, p)?;
    check_unlocked(s, target)?;

    let preset_str = p.get("preset").and_then(Value::as_str).unwrap_or("youtube");
    let preset = ThumbnailPreset::from_id(preset_str).ok_or_else(|| bad(PHOTO_THUMBNAIL_POP, format!("unknown preset `{preset_str}`")))?;
    let scrim = f32_param(p, "scrim", 0.0);
    let params = ThumbnailPopParams {
        preset,
        resize_to_preset: bool_param(p, "resizeToPreset", false),
        rim_light_color: hex_param(p, "rimColor", [1.0, 0.78, 0.15, 1.0]),
        rim_light_width: f32_param(p, "rimWidth", 7.0),
        rim_light_intensity: f32_param(p, "rimIntensity", 0.75),
        edge_pop_strength: f32_param(p, "edgePop", 0.55),
        vignette_strength: f32_param(p, "vignette", 0.28),
        title_plate: (scrim > 1e-4).then(|| TitlePlateSpec { backdrop_scrim: scrim, ..Default::default() }),
        draw_guides: bool_param(p, "drawGuides", false),
        preview_stride: u32_param(p, "previewStride", 1),
    };

    let (rendered, guides) = {
        let st = s.active().ok_or(EngineError::NoDocument)?;
        let canvas = st.doc.bounds();
        let layer = st.doc.layer(target).ok_or(EngineError::NoLayer(target))?;
        let src = source_surface_for_layer(&st.doc, layer, canvas);
        build_thumbnail_pop_surface(&src, canvas, &params).map_err(|e| EngineError::Other(e.to_string()))?
    };

    commit_layer_surface(s, "Thumbnail & Poster Pop", target, rendered)?;
    Ok(json!({ "ok": true, "layer": target.0, "guides": guides }))
}

fn run_plan_slices(s: &mut Session, p: &Value) -> Result<Value> {
    let explicit_target = layer_param(s, p).ok();
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let canvas = st.doc.bounds();
    let base_name = p
        .get("baseName")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| st.doc.name.clone());

    let slices: Vec<SliceRegion> = p
        .get("slices")
        .and_then(|v| serde_json::from_value::<Vec<SliceRegion>>(v.clone()).ok())
        .unwrap_or_default();
    let scales: Vec<f32> = p
        .get("scales")
        .and_then(|v| serde_json::from_value::<Vec<f32>>(v.clone()).ok())
        .unwrap_or_else(|| vec![1.0, 2.0, 3.0]);
    let social_crops: Vec<SocialCropPreset> = p
        .get("socialCrops")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(|v| v.as_str().and_then(SocialCropPreset::from_id)).collect())
        .unwrap_or_default();
    let formats: Vec<ExportFormat> = p
        .get("formats")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(|v| v.as_str().and_then(ExportFormat::from_id)).collect())
        .filter(|v: &Vec<ExportFormat>| !v.is_empty())
        .unwrap_or_else(|| vec![ExportFormat::Png, ExportFormat::WebP, ExportFormat::Avif]);

    let entropy = if let Some(target_id) = explicit_target.or(st.active_layer)
        && let Some(layer) = st.doc.layer(target_id)
    {
        let src = source_surface_for_layer(&st.doc, layer, canvas);
        let buf = RgbaBuffer::from_surface(&src, canvas);
        estimate_image_entropy(&buf)
    } else {
        0.55
    };

    let spec = BatchSliceSpec {
        doc_width: canvas.width().max(1),
        doc_height: canvas.height().max(1),
        base_name,
        slices,
        scales,
        social_crops,
        formats,
        quality: u32_param(p, "quality", 85).clamp(1, 100) as u8,
        has_alpha: bool_param(p, "hasAlpha", false),
        entropy: Some(entropy),
    };

    let plan = plan_batch_slices(&spec);
    Ok(json!({
        "ok": true,
        "totalFiles": plan.total_files,
        "totalEstimatedBytes": plan.total_estimated_bytes,
        "entropy": plan.entropy_used,
        "items": plan.items,
    }))
}

fn parse_liquify_strokes(v: Option<&Value>) -> Vec<LiquifyStroke> {
    let Some(arr) = v.and_then(Value::as_array) else { return Vec::new() };
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        if let Ok(parsed) = serde_json::from_value::<LiquifyStroke>(item.clone()) {
            out.push(parsed);
            continue;
        }
        let tool = item.get("tool").and_then(Value::as_str).and_then(LiquifyToolKind::from_id).unwrap_or(LiquifyToolKind::Push);
        let x = item.get("x").and_then(Value::as_f64).unwrap_or(0.0) as f32;
        let y = item.get("y").and_then(Value::as_f64).unwrap_or(0.0) as f32;
        out.push(LiquifyStroke {
            tool,
            x,
            y,
            dx: item.get("dx").and_then(Value::as_f64).unwrap_or(0.0) as f32,
            dy: item.get("dy").and_then(Value::as_f64).unwrap_or(0.0) as f32,
            radius: item.get("radius").and_then(Value::as_f64).unwrap_or(48.0) as f32,
            strength: item.get("strength").and_then(Value::as_f64).unwrap_or(0.65) as f32,
            pressure: item.get("pressure").and_then(Value::as_f64).unwrap_or(1.0) as f32,
        });
    }
    out
}

fn run_liquify(s: &mut Session, p: &Value) -> Result<Value> {
    let target = layer_param(s, p)?;
    check_unlocked(s, target)?;
    let strokes = parse_liquify_strokes(p.get("strokes"));
    let stroke_count = strokes.len();
    let mesh: Option<WarpMeshGrid> = p.get("mesh").and_then(|v| serde_json::from_value::<WarpMeshGrid>(v.clone()).ok());
    let params = LiquifyParams {
        strokes,
        mesh,
        preview_stride: u32_param(p, "previewStride", 1),
    };

    let rendered = {
        let st = s.active().ok_or(EngineError::NoDocument)?;
        let canvas = st.doc.bounds();
        let layer = st.doc.layer(target).ok_or(EngineError::NoLayer(target))?;
        let src = source_surface_for_layer(&st.doc, layer, canvas);
        apply_liquify_surface(&src, canvas, &params).map_err(|e| EngineError::Other(e.to_string()))?
    };

    commit_layer_surface(s, "Liquify & Warp Mesh", target, rendered)?;
    Ok(json!({ "ok": true, "layer": target.0, "strokeCount": stroke_count }))
}

fn run_vanishing_point_stamp(s: &mut Session, p: &Value) -> Result<Value> {
    let target = layer_param(s, p)?;
    check_unlocked(s, target)?;

    let corners: [[f64; 2]; 4] = p
        .get("corners")
        .and_then(|v| serde_json::from_value::<[[f64; 2]; 4]>(v.clone()).ok())
        .ok_or_else(|| bad(PHOTO_VANISHING_POINT_STAMP, "missing valid 4-corner `corners` array [[x,y]; 4]"))?;
    let mode = p
        .get("mode")
        .and_then(Value::as_str)
        .and_then(PerspectiveMode::from_id)
        .unwrap_or(PerspectiveMode::TwoPoint);
    let plane = PerspectivePlane { name: "Perspective Plane".into(), corners, mode };
    if plane.doc_to_plane().is_none() {
        return Err(bad(PHOTO_VANISHING_POINT_STAMP, "degenerate perspective plane quad"));
    }
    let vps = plane.vanishing_points();
    let op = p.get("op").and_then(Value::as_str).unwrap_or("stamp");
    let opacity = f32_param(p, "opacity", 1.0);
    let uv_rect: [f64; 4] = p
        .get("uvRect")
        .and_then(|v| serde_json::from_value::<[f64; 4]>(v.clone()).ok())
        .unwrap_or([0.0, 0.0, 1.0, 1.0]);

    let rendered = {
        let st = s.active().ok_or(EngineError::NoDocument)?;
        let canvas = st.doc.bounds();
        let dst_layer = st.doc.layer(target).ok_or(EngineError::NoLayer(target))?;
        let dst_surf = source_surface_for_layer(&st.doc, dst_layer, canvas);
        let dst_buf = RgbaBuffer::from_surface(&dst_surf, canvas);

        let out_buf = match op {
            "paint" => {
                let strokes: Vec<PlaneBrushStroke> = p
                    .get("strokes")
                    .and_then(|v| serde_json::from_value::<Vec<PlaneBrushStroke>>(v.clone()).ok())
                    .unwrap_or_default();
                paint_on_perspective_plane(&dst_buf, &plane, &strokes)
            }
            "clone" => {
                let src_uv: [f64; 2] = p
                    .get("srcUv")
                    .and_then(|v| serde_json::from_value::<[f64; 2]>(v.clone()).ok())
                    .unwrap_or([0.25, 0.5]);
                let dst_uv: [f64; 2] = p
                    .get("dstUv")
                    .and_then(|v| serde_json::from_value::<[f64; 2]>(v.clone()).ok())
                    .unwrap_or([0.75, 0.5]);
                let r_uv = f64_param(p, "radiusUv", 0.12);
                clone_on_perspective_plane(&dst_buf, &plane, src_uv, dst_uv, r_uv, opacity)
            }
            _ => {
                let src_id = p.get("sourceLayer").and_then(Value::as_u64).map(LayerId).unwrap_or(target);
                let src_layer = st.doc.layer(src_id).ok_or(EngineError::NoLayer(src_id))?;
                let src_surf = source_surface_for_layer(&st.doc, src_layer, canvas);
                let src_buf = RgbaBuffer::from_surface(&src_surf, canvas);
                stamp_onto_perspective_plane(&dst_buf, &src_buf, &plane, uv_rect, opacity)
            }
        };
        out_buf.to_surface(dst_surf.format(), canvas).map_err(|e| EngineError::Other(e.to_string()))?
    };

    commit_layer_surface(s, "Vanishing Point Perspective Stamp", target, rendered)?;
    Ok(json!({ "ok": true, "layer": target.0, "vanishingPoints": [vps.0, vps.1] }))
}

fn run_procedural_material(s: &mut Session, p: &Value) -> Result<Value> {
    let kind_str = p.get("kind").and_then(Value::as_str).unwrap_or("brushedMetal");
    let angle = f32_param(p, "angle", 0.0);
    let levels = u32_param(p, "levels", 4).clamp(2, 16) as u8;
    let kind = match kind_str {
        "brushedMetal" => ProceduralMaterialKind::BrushedMetal {
            angle_deg: angle,
            streak_scale: f32_param(p, "scale", 28.0),
            roughness: f32_param(p, "amount", 0.35),
            base_color: [0.74, 0.77, 0.81],
        },
        "liquidChrome" => ProceduralMaterialKind::LiquidChrome {
            wave_scale: f32_param(p, "scale", 4.2),
            distortion: f32_param(p, "amount", 1.4),
            tint: [0.88, 0.92, 0.98],
        },
        "holographicFoil" => ProceduralMaterialKind::HolographicFoil {
            frequency: f32_param(p, "scale", 3.2),
            iridescence: f32_param(p, "amount", 0.88),
            angle_deg: angle,
        },
        "crumpledPaper" => ProceduralMaterialKind::CrumpledPaper {
            crease_scale: f32_param(p, "scale", 6.5),
            contrast: f32_param(p, "amount", 0.55),
            base_color: [0.95, 0.93, 0.89],
        },
        "plasticWrap" => ProceduralMaterialKind::PlasticWrap {
            highlight_scale: f32_param(p, "scale", 5.5),
            gloss: f32_param(p, "amount", 0.82),
        },
        "bayerDither" => ProceduralMaterialKind::BayerDither { levels, matrix_size: 8 },
        "floydSteinberg" => ProceduralMaterialKind::FloydSteinbergDither { levels, serpentine: true },
        "filmGrain" => ProceduralMaterialKind::FilmGrain {
            amount: f32_param(p, "amount", 0.18),
            size_px: f32_param(p, "scale", 1.5),
            monochromatic: true,
            warmth: 0.0,
        },
        other => return Err(bad(PHOTO_PROCEDURAL_MATERIAL, format!("unknown material kind `{other}`"))),
    };

    let new_layer = bool_param(p, "newLayer", false);
    let blend_with_source = bool_param(p, "blendWithSource", false);
    let params = ProceduralMaterialParams {
        kind,
        seed: u32_param(p, "seed", 1337),
        opacity: f32_param(p, "opacity", 1.0),
        blend_with_source,
        preview_stride: u32_param(p, "previewStride", 1),
    };

    if new_layer {
        let generated = {
            let st = s.active().ok_or(EngineError::NoDocument)?;
            let canvas = st.doc.bounds();
            let src = if blend_with_source
                && let Some(id) = st.active_layer
                && let Some(l) = st.doc.layer(id)
            {
                Some(source_surface_for_layer(&st.doc, l, canvas))
            } else {
                None
            };
            generate_material_surface(src.as_ref(), st.doc.pixel_format(), canvas, &params)
                .map_err(|e| EngineError::Other(e.to_string()))?
        };
        let layer = Layer::new(format!("Material — {kind_str}"), LayerContent::Raster(generated));
        let new_id = layer.id;
        s.edit("Procedural Studio Material", |doc, active| {
            doc.layers.push(layer);
            *active = Some(new_id);
            Ok(())
        })?;
        return Ok(json!({ "ok": true, "layer": new_id.0, "kind": kind_str }));
    }

    let target = layer_param(s, p)?;
    check_unlocked(s, target)?;
    let rendered = {
        let st = s.active().ok_or(EngineError::NoDocument)?;
        let canvas = st.doc.bounds();
        let layer = st.doc.layer(target).ok_or(EngineError::NoLayer(target))?;
        let src = source_surface_for_layer(&st.doc, layer, canvas);
        generate_material_surface(Some(&src), src.format(), canvas, &params).map_err(|e| EngineError::Other(e.to_string()))?
    };

    commit_layer_surface(s, "Procedural Studio Material", target, rendered)?;
    Ok(json!({ "ok": true, "layer": target.0, "kind": kind_str }))
}

fn run_gradient_map(s: &mut Session, p: &Value) -> Result<Value> {
    let target = layer_param(s, p)?;
    check_unlocked(s, target)?;

    let preset = match p.get("preset").and_then(Value::as_str) {
        Some(name) => Some(
            GradientMapPreset::from_id(name).ok_or_else(|| bad(PHOTO_GRADIENT_MAP, format!("unknown gradient map preset `{name}`")))?,
        ),
        None => None,
    };
    let stops: Vec<GradientStop> = p
        .get("stops")
        .and_then(|v| serde_json::from_value::<Vec<GradientStop>>(v.clone()).ok())
        .unwrap_or_default();
    let split_tone = bool_param(p, "splitTone", false).then(|| SplitToneParams {
        shadow_hue_deg: f32_param(p, "shadowHue", 215.0),
        shadow_sat: f32_param(p, "shadowSat", 0.35),
        highlight_hue_deg: f32_param(p, "highlightHue", 38.0),
        highlight_sat: f32_param(p, "highlightSat", 0.35),
        balance: f32_param(p, "balance", 0.0),
    });

    let effective_preset = if stops.is_empty() && preset.is_none() && split_tone.is_none() {
        Some(GradientMapPreset::DuotoneNeon)
    } else {
        preset
    };

    let params = GradientMapParams {
        stops,
        preset: effective_preset,
        split_tone,
        intensity: f32_param(p, "intensity", 1.0),
        preserve_luminance: bool_param(p, "preserveLuminance", false),
        dither: bool_param(p, "dither", true),
    };

    let rendered = {
        let st = s.active().ok_or(EngineError::NoDocument)?;
        let canvas = st.doc.bounds();
        let layer = st.doc.layer(target).ok_or(EngineError::NoLayer(target))?;
        let src = source_surface_for_layer(&st.doc, layer, canvas);
        apply_gradient_map_surface(&src, canvas, &params).map_err(|e| EngineError::Other(e.to_string()))?
    };

    commit_layer_surface(s, "Gradient Map & Split-Tone", target, rendered)?;
    Ok(json!({ "ok": true, "layer": target.0 }))
}

fn run_palette_and_contrast(s: &mut Session, p: &Value) -> Result<Value> {
    let target = layer_param(s, p)?;
    let count = u32_param(p, "count", 6).clamp(1, 16) as usize;
    let create_board = bool_param(p, "createBoard", false);
    let gutter = u32_param(p, "gutter", 8) as usize;

    let (palette, board_opt) = {
        let st = s.active().ok_or(EngineError::NoDocument)?;
        let canvas = st.doc.bounds();
        let layer = st.doc.layer(target).ok_or(EngineError::NoLayer(target))?;
        let src = source_surface_for_layer(&st.doc, layer, canvas);
        let buf = RgbaBuffer::from_surface(&src, canvas);
        let pal = extract_palette(&buf, count, 0);
        let board = if create_board {
            let (surf, meta) = generate_four_up_board_surface(&src, canvas, gutter).map_err(|e| EngineError::Other(e.to_string()))?;
            Some((surf, meta))
        } else {
            None
        };
        (pal, board)
    };

    let default_bg = palette.first().map(|sw| sw.rgb).unwrap_or([0.08, 0.08, 0.10]);
    let default_fg = palette.get(1).map(|sw| sw.rgb).unwrap_or([1.0, 1.0, 1.0]);
    let fg = p.get("fg").and_then(Value::as_str).and_then(parse_hex_rgba).map(|c| [c[0], c[1], c[2]]).unwrap_or(default_fg);
    let bg = p.get("bg").and_then(Value::as_str).and_then(parse_hex_rgba).map(|c| [c[0], c[1], c[2]]).unwrap_or(default_bg);
    let contrast = check_wcag_contrast(fg, bg);

    let board_layer = if let Some((surf, variants)) = board_opt {
        let layer = Layer::new("4-Up Variation Board", LayerContent::Raster(surf));
        let id = layer.id;
        s.edit("4-Up Variation Board", |doc, active| {
            doc.layers.push(layer);
            *active = Some(id);
            Ok(())
        })?;
        json!({ "layer": id.0, "variants": variants })
    } else {
        Value::Null
    };

    Ok(json!({
        "ok": true,
        "palette": palette,
        "contrast": contrast,
        "boardLayer": board_layer,
    }))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: PHOTO_MOCKUP_3D,
            label: "3D Surface & Product Mockup…",
            menu: &["Filter", "Pro Photo"],
            shortcut: None,
            params: MOCKUP3D_DOC,
            enabled: enabled_layer,
            run: run_mockup_3d,
            journal: true,
        },
        CommandSpec {
            id: PHOTO_SUBJECT_CUTOUT,
            label: "One-Click Subject Cutout…",
            menu: &["Select", "Pro Photo"],
            shortcut: None,
            params: CUTOUT_DOC,
            enabled: enabled_layer,
            run: run_subject_cutout,
            journal: true,
        },
        CommandSpec {
            id: PHOTO_FREQUENCY_SEPARATE,
            label: "Frequency Separation…",
            menu: &["Filter", "Pro Photo"],
            shortcut: None,
            params: FREQ_SEP_DOC,
            enabled: enabled_doc,
            run: run_frequency_separate,
            journal: true,
        },
        CommandSpec {
            id: PHOTO_HEAL_PATCH,
            label: "Content-Aware Heal Patch…",
            menu: &["Filter", "Pro Photo"],
            shortcut: None,
            params: HEAL_PATCH_DOC,
            enabled: enabled_layer,
            run: run_heal_patch,
            journal: true,
        },
        CommandSpec {
            id: PHOTO_LAYER_STYLES,
            label: "Pro Layer Styles Stack…",
            menu: &["Layer", "Pro Photo"],
            shortcut: None,
            params: LAYER_STYLES_DOC,
            enabled: enabled_layer,
            run: run_layer_styles,
            journal: true,
        },
        CommandSpec {
            id: PHOTO_THUMBNAIL_POP,
            label: "Thumbnail & Poster Pop…",
            menu: &["Filter", "Pro Photo"],
            shortcut: None,
            params: THUMBNAIL_POP_DOC,
            enabled: enabled_layer,
            run: run_thumbnail_pop,
            journal: true,
        },
        CommandSpec {
            id: PHOTO_PLAN_SLICES,
            label: "Plan Multi-Format Slices…",
            menu: &["File", "Export"],
            shortcut: None,
            params: PLAN_SLICES_DOC,
            enabled: enabled_doc,
            run: run_plan_slices,
            journal: false,
        },
        CommandSpec {
            id: PHOTO_LIQUIFY,
            label: "Liquify & Interactive Warp…",
            menu: &["Filter", "Pro Photo"],
            shortcut: None,
            params: LIQUIFY_DOC,
            enabled: enabled_layer,
            run: run_liquify,
            journal: true,
        },
        CommandSpec {
            id: PHOTO_VANISHING_POINT_STAMP,
            label: "Vanishing Point Perspective Stamp…",
            menu: &["Filter", "Pro Photo"],
            shortcut: None,
            params: VP_STAMP_DOC,
            enabled: enabled_layer,
            run: run_vanishing_point_stamp,
            journal: true,
        },
        CommandSpec {
            id: PHOTO_PROCEDURAL_MATERIAL,
            label: "Procedural Studio Material…",
            menu: &["Filter", "Pro Photo"],
            shortcut: None,
            params: PROC_MAT_DOC,
            enabled: enabled_doc,
            run: run_procedural_material,
            journal: true,
        },
        CommandSpec {
            id: PHOTO_GRADIENT_MAP,
            label: "Gradient Map & Split-Tone Lab…",
            menu: &["Image", "Adjustments"],
            shortcut: None,
            params: GRADIENT_MAP_DOC,
            enabled: enabled_layer,
            run: run_gradient_map,
            journal: true,
        },
        CommandSpec {
            id: PHOTO_PALETTE_AND_CONTRAST,
            label: "Palette, WCAG Contrast & 4-Up Board…",
            menu: &["Image", "Analysis"],
            shortcut: None,
            params: PALETTE_CONTRAST_DOC,
            enabled: enabled_doc,
            run: run_palette_and_contrast,
            journal: true,
        },
    ]
}
