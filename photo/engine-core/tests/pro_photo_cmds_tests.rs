//! End-to-end tests for all 12 Pro Photo engine commands in [`photocraft_engine_core::pro_photo_cmds`]:
//! registration, `param_schema` round-trip & unknown-key rejection, pixel execution, and Undo.

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Layer, Size};
use photocraft_engine_core::pro_photo_cmds::{
    PHOTO_FREQUENCY_SEPARATE, PHOTO_GRADIENT_MAP, PHOTO_HEAL_PATCH, PHOTO_LAYER_STYLES, PHOTO_LIQUIFY, PHOTO_MOCKUP_3D,
    PHOTO_PALETTE_AND_CONTRAST, PHOTO_PLAN_SLICES, PHOTO_PROCEDURAL_MATERIAL, PHOTO_SUBJECT_CUTOUT, PHOTO_THUMBNAIL_POP,
    PHOTO_VANISHING_POINT_STAMP,
};
use photocraft_engine_core::{Session, check_command_parameter_keys, param_schema};
use photocraft_geom::Rect;
use serde_json::json;

const ALL_PRO_PHOTO_IDS: [&str; 12] = [
    PHOTO_MOCKUP_3D,
    PHOTO_SUBJECT_CUTOUT,
    PHOTO_FREQUENCY_SEPARATE,
    PHOTO_HEAL_PATCH,
    PHOTO_LAYER_STYLES,
    PHOTO_THUMBNAIL_POP,
    PHOTO_PLAN_SLICES,
    PHOTO_LIQUIFY,
    PHOTO_VANISHING_POINT_STAMP,
    PHOTO_PROCEDURAL_MATERIAL,
    PHOTO_GRADIENT_MAP,
    PHOTO_PALETTE_AND_CONTRAST,
];

fn make_session_with_test_layer(w: u32, h: u32) -> (Session, photocraft_doc::LayerId) {
    let _ = photocraft_engine_core::install();
    let mut session = Session::new();
    let mut doc = Document::new("ProPhotoTest", Size::new(w, h), ColorMode::Rgb, SampleType::U8);
    let mut layer = Layer::raster("Hero", PixelFormat::RGBA8);
    let layer_id = layer.id;
    if let Some(surf) = layer.surface_mut() {
        surf.fill_rect(Rect::from_xywh(0, 0, w, h), &[0.12, 0.25, 0.78, 1.0]);
        surf.fill_rect(Rect::from_xywh(w as i32 / 4, h as i32 / 4, w / 2, h / 2), &[0.92, 0.42, 0.14, 1.0]);
    }
    doc.layers.push(layer);
    session.add_document(doc, None);
    (session, layer_id)
}

#[test]
fn all_twelve_pro_photo_commands_are_registered_and_have_valid_closed_param_schemas() {
    let _ = photocraft_engine_core::install();
    let specs = photocraft_engine_core::command_specs();
    for id in ALL_PRO_PHOTO_IDS {
        let found = specs.iter().find(|s| s.id == id);
        assert!(found.is_some(), "missing command {id}");
        if let Some(spec) = found {
            let parsed = param_schema::Params::parse(spec.params);
            assert!(parsed.is_some(), "param_schema failed to parse for {id}: {}", spec.params);
            if let Some(schema) = parsed {
                assert!(!schema.open(), "{id} should have a closed schema");
                assert_eq!(schema.render(), spec.params, "{id} param_schema render round-trip mismatch");
            }
            // Typo key must be rejected by strict param_check.
            let typo = check_command_parameter_keys(id, &json!({"zzUnknownParam": 1}));
            assert!(typo.is_err(), "{id} should reject unknown parameter key");
        }
    }
}

#[test]
fn all_twelve_pro_photo_commands_execute_and_support_undo() {
    // 1. photo.mockup3d
    let (mut s, lid) = make_session_with_test_layer(64, 64);
    let r = s.execute(PHOTO_MOCKUP_3D, json!({"mode": "cylinder", "yaw": -12.0, "castShadow": true}));
    assert!(r.is_ok(), "mockup3d failed: {r:?}");
    assert!(s.undo());

    // 2. photo.subjectCutout
    let r = s.execute(PHOTO_SUBJECT_CUTOUT, json!({"sensitivity": 0.55, "rimLight": true, "dropShadow": true}));
    assert!(r.is_ok(), "subjectCutout failed: {r:?}");
    if let Ok(val) = r {
        assert_eq!(val["ok"], true);
    }
    assert!(s.undo());

    // 3. photo.frequencySeparate
    let r = s.execute(PHOTO_FREQUENCY_SEPARATE, json!({"radius": 4.0, "blurMode": "gaussian"}));
    assert!(r.is_ok(), "frequencySeparate failed: {r:?}");
    if let Ok(val) = r {
        assert!(val["lowLayer"].as_u64().is_some());
        assert!(val["highLayer"].as_u64().is_some());
    }
    assert!(s.undo());

    // 4. photo.healPatch
    let r = s.execute(PHOTO_HEAL_PATCH, json!({"x": 32.0, "y": 32.0, "radius": 8.0, "iterations": 16}));
    assert!(r.is_ok(), "healPatch failed: {r:?}");
    assert!(s.undo());

    // 5. photo.layerStyles
    let r = s.execute(
        PHOTO_LAYER_STYLES,
        json!({"bevel": true, "strokeWidth": 3.0, "strokeColor": "#FFFFFF", "outerGlow": true, "longShadow": true, "shadowLength": 10, "printTexture": "halftone"}),
    );
    assert!(r.is_ok(), "layerStyles failed: {r:?}");
    assert!(s.undo());

    // 6. photo.thumbnailPop
    let r = s.execute(PHOTO_THUMBNAIL_POP, json!({"preset": "youtube", "edgePop": 0.6, "scrim": 0.25, "drawGuides": true}));
    assert!(r.is_ok(), "thumbnailPop failed: {r:?}");
    assert!(s.undo());

    // 7. photo.planSlices (read-only)
    let r = s.execute(
        PHOTO_PLAN_SLICES,
        json!({"baseName": "poster", "scales": [1.0, 2.0, 3.0], "socialCrops": ["youtube", "reels"], "formats": ["png", "webp", "jxl", "avif", "jpeg"], "quality": 85}),
    );
    assert!(r.is_ok(), "planSlices failed: {r:?}");
    if let Ok(val) = r {
        assert_eq!(val["totalFiles"], 25);
    }

    // 8. photo.liquify
    let r = s.execute(
        PHOTO_LIQUIFY,
        json!({"strokes": [{"tool": "push", "x": 32.0, "y": 32.0, "dx": 8.0, "dy": -4.0, "radius": 18.0, "strength": 0.8}]}),
    );
    assert!(r.is_ok(), "liquify failed: {r:?}");
    assert!(s.undo());

    // 9. photo.vanishingPointStamp
    let r = s.execute(
        PHOTO_VANISHING_POINT_STAMP,
        json!({"corners": [[8.0, 8.0], [56.0, 16.0], [56.0, 48.0], [8.0, 56.0]], "mode": "twoPoint", "op": "stamp", "sourceLayer": lid.0, "opacity": 0.9}),
    );
    assert!(r.is_ok(), "vanishingPointStamp failed: {r:?}");
    assert!(s.undo());

    // 10. photo.proceduralMaterial
    let r = s.execute(PHOTO_PROCEDURAL_MATERIAL, json!({"kind": "holographicFoil", "seed": 7, "newLayer": true}));
    assert!(r.is_ok(), "proceduralMaterial failed: {r:?}");
    assert!(s.undo());

    // 11. photo.gradientMap
    let r = s.execute(PHOTO_GRADIENT_MAP, json!({"preset": "cyberpunkMagentaCyan", "splitTone": true, "intensity": 0.9}));
    assert!(r.is_ok(), "gradientMap failed: {r:?}");
    assert!(s.undo());

    // 12. photo.paletteAndContrast
    let r = s.execute(PHOTO_PALETTE_AND_CONTRAST, json!({"count": 6, "fg": "#FFFFFF", "bg": "#000000", "createBoard": true, "gutter": 4}));
    assert!(r.is_ok(), "paletteAndContrast failed: {r:?}");
    if let Ok(val) = r {
        let ratio = val["contrast"]["ratio"].as_f64().unwrap_or(0.0);
        assert!((ratio - 21.0).abs() < 1e-4, "expected 21.0 contrast ratio, got {ratio}");
        assert!(val["boardLayer"]["layer"].as_u64().is_some());
    }
    assert!(s.undo());
}
