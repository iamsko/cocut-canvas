//! End-to-end integration tests for all 12 Pro Develop engine commands via `Session::execute`
//! and embedded studio dispatch helpers.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use lightcraft_engine::{
    Session, find_command, is_pro_develop_command, list_engine_commands, list_pro_develop_commands, pro_develop_command_ids,
};
use serde_json::json;

#[test]
fn all_12_pro_develop_commands_are_registered_and_discoverable() {
    let session = Session::new();
    let ids = pro_develop_command_ids();
    assert_eq!(ids.len(), 12);
    for &id in ids {
        assert!(is_pro_develop_command(id));
        assert!(find_command(id).is_some(), "command `{id}` must be in registry");
    }
    let pro_list = list_pro_develop_commands(&session);
    assert_eq!(pro_list.as_array().map(Vec::len), Some(12));

    let all_list = list_engine_commands(&session);
    let all_ids: Vec<&str> = all_list
        .as_array()
        .map(|arr| arr.iter().filter_map(|v| v.get("id").and_then(serde_json::Value::as_str)).collect())
        .unwrap_or_default();
    for &id in ids {
        assert!(all_ids.contains(&id), "command `{id}` missing from list_engine_commands");
    }
}

#[test]
fn execute_all_12_pro_develop_commands_end_to_end() {
    let mut session = Session::with_demo();

    // 1. Film Emulation & Halation Lab
    let r1 = session.execute(
        "light.filmEmulate",
        &json!({"stock": "cineStill800T", "halationStrength": 0.7, "grainAmount": 0.2, "previewStride": 2, "width": 64, "height": 48}),
    );
    assert!(r1.is_ok(), "light.filmEmulate failed: {r1:?}");

    // 2. Local Masks
    let r2 = session.execute(
        "light.localMask",
        &json!({"kind": "radial", "exposure": 0.8, "feather": 0.4, "showOverlay": true, "width": 48, "height": 48}),
    );
    assert!(r2.is_ok(), "light.localMask failed: {r2:?}");
    if let Ok(v) = r2 {
        assert_eq!(v["maskCount"], 1);
    }

    // 3. Color Wheels + Calibration (also persisting to active demo photo)
    let r3 = session.execute(
        "light.colorWheels",
        &json!({
            "shadows": {"hue": 220.0, "sat": 0.25, "lum": -0.05},
            "highlights": {"hue": 42.0, "sat": 0.2, "lum": 0.05},
            "calibration": {"redHue": 0.2, "blueSat": 0.15},
            "applyToPhoto": true,
            "width": 48,
            "height": 48
        }),
    );
    assert!(r3.is_ok(), "light.colorWheels failed: {r3:?}");

    // 4. Lens Distortion + CA + Upright + De-Haze
    let r4 = session.execute(
        "light.lensUprightDehaze",
        &json!({"k1": -0.15, "caRedCyan": 0.01, "vertical": 0.2, "rotateDeg": 1.5, "dehaze": 0.4, "width": 48, "height": 32}),
    );
    assert!(r4.is_ok(), "light.lensUprightDehaze failed: {r4:?}");

    // 5 & 6. Export 17³ .cube 3D LUT -> Import & Apply with Split Wipe
    let r5 = session.execute(
        "light.exportCubeLut",
        &json!({
            "title": "Demo Studio LUT",
            "size": 17,
            "wheels": {"shadows": {"hue": 215.0, "sat": 0.2, "lum": 0.0}}
        }),
    );
    assert!(r5.is_ok(), "light.exportCubeLut failed: {r5:?}");
    if let Ok(exported) = r5 {
        assert_eq!(exported["size"], 17);
        assert_eq!(exported["entryCount"], 17 * 17 * 17);
        let cube_text = exported["cubeText"].as_str().unwrap_or("");
        assert!(cube_text.contains("LUT_3D_SIZE 17"));

        let r6 = session.execute(
            "light.importCubeLut",
            &json!({
                "cubeText": cube_text,
                "interpolation": "tetrahedral",
                "intensity": 0.9,
                "splitWipe": {"orientation": "vertical", "position": 0.5, "dividerWidthPx": 2},
                "width": 48,
                "height": 32
            }),
        );
        assert!(r6.is_ok(), "light.importCubeLut failed: {r6:?}");
        if let Ok(imp) = r6 {
            assert_eq!(imp["title"], "Demo Studio LUT");
            assert_eq!(imp["size"], 17);
        }
    }

    // 7. Rapid Cull & Batch Grade Sync
    let demo_ids: Vec<u64> = session.catalog.photos().map(|p| p.id.0).take(3).collect();
    let src_id = demo_ids.first().copied().unwrap_or(1);
    let r7 = session.execute(
        "light.cullBatchSync",
        &json!({
            "photoId": src_id,
            "flag": "pick",
            "rating": 5,
            "label": "green",
            "sourceId": src_id,
            "targetIds": demo_ids,
            "modules": ["exposure", "color", "wheels"]
        }),
    );
    assert!(r7.is_ok(), "light.cullBatchSync failed: {r7:?}");

    // 8. Wavelet Multi-Scale Denoise & Micro-Contrast
    let r8 = session.execute(
        "light.waveletDenoise",
        &json!({"lumaDenoise": 0.4, "chromaDenoise": 0.6, "microContrast": 0.2, "structure": 0.15, "clarity": 0.1, "previewStride": 2, "width": 64, "height": 48}),
    );
    assert!(r8.is_ok(), "light.waveletDenoise failed: {r8:?}");

    // 9. Targeted Color Sculptor + Skin-Tone Protect
    let r9 = session.execute(
        "light.skinProtectSculpt",
        &json!({
            "bands": {"blue": {"hueShiftDeg": -25.0, "saturation": 0.3}, "orange": {"hueShiftDeg": 20.0, "saturation": 0.2}},
            "skinProtect": {"enabled": true, "strength": 0.9},
            "vibrance": 0.15,
            "width": 48,
            "height": 32
        }),
    );
    assert!(r9.is_ok(), "light.skinProtectSculpt failed: {r9:?}");

    // 10. Atmospheric Relighter
    let r10 = session.execute(
        "light.atmosphereRelight",
        &json!({
            "sunGlow": {"enabled": true, "originX": 0.85, "originY": 0.15, "intensity": 0.6},
            "goldenHour": {"enabled": true, "strength": 0.5},
            "depthMist": {"enabled": true, "density": 0.3},
            "width": 48,
            "height": 32
        }),
    );
    assert!(r10.is_ok(), "light.atmosphereRelight failed: {r10:?}");

    // 11. Gallery Borders, Film Frames, EXIF Print Stamp & Watermark
    let r11 = session.execute(
        "light.galleryFrameExport",
        &json!({
            "style": "filmSprocket35mm",
            "showExifStamp": true,
            "exif": {"camera": "Nikon Z 8", "lens": "50mm", "focal_mm": 50.0, "aperture": 1.8, "shutter": "1/250s", "iso": 200},
            "watermark": {"text": "COCUT", "opacity": 0.35, "position": "bottomRight"},
            "width": 80,
            "height": 60
        }),
    );
    assert!(r11.is_ok(), "light.galleryFrameExport failed: {r11:?}");
    if let Ok(gf) = r11 {
        assert!(gf["outputDimensions"][0].as_u64().unwrap_or(0) > 80);
        assert!(gf["exifCaption"].as_str().unwrap_or("").contains("NIKON Z 8"));
    }

    // 12. Preset Recipe Library + .xmp Sidecar Round-trip + Preview Strip
    let r12_list = session.execute_pro_develop("light.presetRecipeXmp", &json!({"mode": "listBuiltins"}));
    assert!(r12_list.is_ok(), "light.presetRecipeXmp listBuiltins failed: {r12_list:?}");

    let r12_exp = session.execute_pro_develop(
        "light.presetRecipeXmp",
        &json!({"mode": "exportXmp", "recipeId": "test-xmp", "name": "Test XMP", "exposure": 0.5, "contrast": 15.0}),
    );
    assert!(r12_exp.is_ok(), "light.presetRecipeXmp exportXmp failed: {r12_exp:?}");
    if let Ok(exp) = r12_exp {
        let xmp = exp["xmpText"].as_str().unwrap_or("");
        assert!(xmp.contains("crs:Exposure2012=\"0.50\""));
        let r12_imp = session.execute_pro_develop("light.presetRecipeXmp", &json!({"mode": "importXmp", "xmpText": xmp}));
        assert!(r12_imp.is_ok(), "light.presetRecipeXmp importXmp failed: {r12_imp:?}");
    }

    let r12_strip = session.execute_pro_develop(
        "light.presetRecipeXmp",
        &json!({"mode": "previewStrip", "thumbMaxEdge": 32, "width": 64, "height": 48}),
    );
    assert!(r12_strip.is_ok(), "light.presetRecipeXmp previewStrip failed: {r12_strip:?}");
}
