//! Comprehensive unit & weak-laptop stress tests for all 11 Pro Develop modules.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use lightcraft_develop::DevelopSettings;
use lightcraft_develop::pro_develop::atmosphere::{
    AtmosphereConfig, DepthMistConfig, GoldenHourConfig, SunGlowConfig, apply_atmosphere,
};
use lightcraft_develop::pro_develop::color_sculptor::{
    BandAdjustment, ColorSculptorConfig, SkinProtectConfig, apply_color_sculptor, compute_band_weights,
    compute_skin_tone_weight,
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
    apply_dehaze, apply_lens_upright_dehaze,
};
use lightcraft_develop::pro_develop::local_masks::{
    LocalMask, LocalMaskAdjustments, LocalMaskShape, LocalMaskStack, MaskOverlayConfig, apply_local_masks,
    evaluate_mask_weight, render_mask_overlay,
};
use lightcraft_develop::pro_develop::lut_export::{
    Lut3D, LutInterpolation, SplitWipeConfig, SplitWipeOrientation, apply_lut3d, compose_split_wipe,
};
use lightcraft_develop::pro_develop::preset_recipes::{
    CoreToneParams, ProDevelopRecipe, apply_pro_recipe, builtin_preset_recipes, generate_preset_strip,
};
use lightcraft_develop::pro_develop::wavelet_denoise::{WaveletConfig, apply_wavelet_denoise};
use lightcraft_develop::pro_develop::{RgbFrame, clamp01, hash_signed_f32};

#[test]
fn test_01_film_lab_stocks_halation_and_grain() {
    for stock in FilmStock::ALL {
        let cfg = FilmLabConfig::for_stock(stock);
        let px = eval_film_tonal_pixel([0.75, 0.45, 0.25], &cfg);
        assert!(px.iter().all(|c| c.is_finite() && (0.0..=1.0).contains(c)));
        if stock.is_monochrome() {
            assert!((px[0] - px[1]).abs() < 0.01 && (px[1] - px[2]).abs() < 0.01);
        }
    }

    let mut frame = RgbFrame::filled(64, 64, [0.05, 0.05, 0.05]);
    for y in 28..36 {
        for x in 28..36 {
            frame.set(x, y, [1.0, 0.98, 0.96]);
        }
    }
    let cfg = FilmLabConfig {
        stock: FilmStock::CineStill800T,
        grain_amount: 0.0,
        halation_strength: 0.9,
        halation_threshold: 0.6,
        halation_radius: 8,
        ..FilmLabConfig::default()
    };
    apply_film_lab(&mut frame, &cfg);
    let halo = frame.get_clamped(24, 32);
    assert!(halo[0] > halo[2] + 0.02, "red-channel halation glow expected around highlight: {halo:?}");
}

#[test]
fn test_02_local_masks_linear_radial_luma_color_and_overlay() {
    let lin = LocalMask {
        shape: LocalMaskShape::LinearGradient { start: [0.0, 0.5], end: [1.0, 0.5], feather: 0.35 },
        ..LocalMask::default()
    };
    assert!(evaluate_mask_weight(&lin, 0.05, 0.5, [0.5; 3]) > 0.9);
    assert!(evaluate_mask_weight(&lin, 0.95, 0.5, [0.5; 3]) < 0.1);

    let mut inv = lin.clone();
    inv.invert = true;
    assert!(evaluate_mask_weight(&inv, 0.95, 0.5, [0.5; 3]) > 0.9);

    let luma = LocalMask {
        shape: LocalMaskShape::LuminanceRange { min_luma: 0.65, max_luma: 1.0, feather: 0.15 },
        ..LocalMask::default()
    };
    assert!(evaluate_mask_weight(&luma, 0.5, 0.5, [0.9, 0.9, 0.9]) > 0.8);
    assert!(evaluate_mask_weight(&luma, 0.5, 0.5, [0.1, 0.1, 0.1]) < 0.1);

    let color_m = LocalMask {
        shape: LocalMaskShape::ColorRange { target_hue_deg: 220.0, hue_width_deg: 35.0, min_sat: 0.2, feather: 0.25 },
        ..LocalMask::default()
    };
    assert!(evaluate_mask_weight(&color_m, 0.5, 0.5, [0.1, 0.35, 0.88]) > 0.7);
    assert!(evaluate_mask_weight(&color_m, 0.5, 0.5, [0.85, 0.15, 0.1]) < 0.05);

    let mut frame = RgbFrame::filled(32, 32, [0.28, 0.28, 0.28]);
    let radial = LocalMask {
        id: "center".into(),
        shape: LocalMaskShape::RadialEllipse { center: [0.5, 0.5], radius_x: 0.25, radius_y: 0.25, angle_deg: 0.0, feather: 0.3 },
        adjustments: LocalMaskAdjustments { exposure_ev: 1.2, ..LocalMaskAdjustments::default() },
        ..LocalMask::default()
    };
    let cov = apply_local_masks(
        &mut frame,
        &LocalMaskStack { masks: vec![radial.clone()], overlay: MaskOverlayConfig::default(), preview_stride: 1 },
    );
    assert!(cov > 0.05 && cov < 0.5);
    assert!(frame.get_clamped(16, 16)[0] > frame.get_clamped(0, 0)[0] + 0.15);

    let overlay = render_mask_overlay(&frame, &radial, [0.95, 0.1, 0.2], 0.5);
    assert!(overlay.get_clamped(16, 16)[0] > overlay.get_clamped(16, 16)[1]);
}

#[test]
fn test_03_color_wheels_and_primary_calibration_white_balance() {
    let cal = RgbPrimaryCalibration {
        shadows_tint: 0.0,
        red_hue: 0.5,
        red_sat: 0.3,
        green_hue: -0.4,
        green_sat: 0.2,
        blue_hue: -0.6,
        blue_sat: 0.4,
    };
    let mat = cal.build_calibration_matrix();
    for row in mat {
        let sum = row[0] + row[1] + row[2];
        assert!((sum - 1.0).abs() < 1e-5, "calibration must preserve D65 white");
    }

    let cfg = ColorWheelsConfig {
        shadows: ColorWheel { hue_deg: 240.0, saturation: 0.8, luminance: 0.0 },
        highlights: ColorWheel { hue_deg: 35.0, saturation: 0.8, luminance: 0.0 },
        calibration: cal,
        ..ColorWheelsConfig::default()
    };
    let dark = eval_color_wheels_pixel([0.12, 0.12, 0.12], &cfg);
    let bright = eval_color_wheels_pixel([0.84, 0.84, 0.84], &cfg);
    assert!(dark[2] > dark[0] + 0.04);
    assert!(bright[0] > bright[2] + 0.04);

    let mut frame = RgbFrame::filled(16, 16, [0.5, 0.5, 0.5]);
    apply_color_wheels(&mut frame, &cfg);
    assert!(frame.pixels.iter().all(|p| p.iter().all(|c| c.is_finite() && (0.0..=1.0).contains(c))));
}

#[test]
fn test_04_lens_distortion_ca_upright_and_dehaze() {
    let mut hazy = RgbFrame::from_fn(48, 32, |x, y| {
        let base = if (x / 8 + y / 8) % 2 == 0 { [0.15, 0.22, 0.18] } else { [0.68, 0.58, 0.48] };
        let haze = 0.62;
        [
            base[0] * (1.0 - haze) + 0.88 * haze,
            base[1] * (1.0 - haze) + 0.90 * haze,
            base[2] * (1.0 - haze) + 0.92 * haze,
        ]
    });
    let before = (hazy.get_clamped(2, 2)[0] - hazy.get_clamped(10, 2)[0]).abs();
    apply_dehaze(&mut hazy, &DehazeConfig { strength: 0.85, patch_radius: 3, ..DehazeConfig::default() }, 1);
    let after = (hazy.get_clamped(2, 2)[0] - hazy.get_clamped(10, 2)[0]).abs();
    assert!(after > before * 1.15, "dehaze must boost local contrast: before={before}, after={after}");

    let cfg = LensUprightDehazeConfig {
        distortion: LensDistortionConfig { k1: -0.2, k2: 0.05, ..LensDistortionConfig::default() },
        ca: ChromaticAberrationConfig { red_cyan: 0.015, blue_yellow: -0.012 },
        upright: UprightConfig { vertical: 0.22, horizontal: -0.1, rotate_deg: 2.0, scale: 1.06, ..UprightConfig::default() },
        dehaze: DehazeConfig { strength: 0.25, ..DehazeConfig::default() },
        preview_stride: 1,
    };
    let warped = apply_lens_upright_dehaze(&hazy, &cfg);
    assert_eq!((warped.width, warped.height), (48, 32));
    assert!(warped.pixels.iter().all(|p| p.iter().all(|c| c.is_finite() && (0.0..=1.0).contains(c))));
}

#[test]
fn test_05_stress_cube_33_roundtrip_and_split_wipe() {
    let wheels = ColorWheelsConfig {
        shadows: ColorWheel { hue_deg: 210.0, saturation: 0.28, luminance: -0.04 },
        midtones: ColorWheel { hue_deg: 32.0, saturation: 0.14, luminance: 0.03 },
        highlights: ColorWheel { hue_deg: 48.0, saturation: 0.22, luminance: 0.04 },
        ..ColorWheelsConfig::default()
    };
    let baked = Lut3D::bake_from_fn("CoCut Cinema 33", 33, |rgb| eval_color_wheels_pixel(rgb, &wheels));
    assert!(baked.is_ok());
    if let Ok(lut) = baked {
        let cube_text = lut.to_cube_string();
        assert!(cube_text.contains("LUT_3D_SIZE 33"));
        let parsed = Lut3D::parse_cube(&cube_text);
        assert!(parsed.is_ok());
        if let Ok(reloaded) = parsed {
            assert_eq!(reloaded.size, 33);
            assert_eq!(reloaded.table.len(), 33 * 33 * 33);
            for probe in [[0.08, 0.12, 0.16], [0.35, 0.55, 0.72], [0.5, 0.5, 0.5], [0.85, 0.65, 0.45]] {
                let exact = eval_color_wheels_pixel(probe, &wheels);
                let tri = reloaded.sample(probe, LutInterpolation::Trilinear);
                let tet = reloaded.sample(probe, LutInterpolation::Tetrahedral);
                for ch in 0..3 {
                    assert!((tri[ch] - exact[ch]).abs() < 0.01);
                    assert!((tet[ch] - exact[ch]).abs() < 0.01);
                }
            }
            let before = RgbFrame::filled(32, 16, [0.45, 0.45, 0.45]);
            let mut after = before.clone();
            apply_lut3d(&mut after, &reloaded, 1.0, LutInterpolation::Tetrahedral, 1);
            let wipe = compose_split_wipe(
                &before,
                &after,
                &SplitWipeConfig { orientation: SplitWipeOrientation::Vertical, position: 0.5, divider_width_px: 0, ..SplitWipeConfig::default() },
            );
            assert!((wipe.get_clamped(4, 8)[0] - before.pixels[0][0]).abs() < 1e-4);
            assert!((wipe.get_clamped(28, 8)[0] - after.pixels[0][0]).abs() < 1e-4);
        }
    }
}

#[test]
fn test_06_cull_catalog_and_selective_batch_sync() {
    let mut cat = CullCatalog::new();
    let src_recipe = ProDevelopRecipe {
        core: CoreToneParams { exposure: 0.85, temp: 5700.0, ..CoreToneParams::default() },
        film: Some(FilmLabConfig::for_stock(FilmStock::Portra400)),
        ..ProDevelopRecipe::default()
    };
    cat.upsert(CullRecord { photo_id: 10, flag: CullFlag::Pick, rating: 5, label: CullColorLabel::Green, recipe: src_recipe });
    cat.upsert(CullRecord { photo_id: 11, flag: CullFlag::Pick, rating: 4, label: CullColorLabel::Blue, ..CullRecord::default() });
    cat.upsert(CullRecord { photo_id: 12, flag: CullFlag::Reject, rating: 1, label: CullColorLabel::Red, ..CullRecord::default() });

    let picks = cat.query(&CullFilter { flag: Some(CullFlag::Pick), min_rating: Some(4), ..CullFilter::default() });
    assert_eq!(picks, vec![10, 11]);
    let stats = cat.stats();
    assert_eq!((stats.total, stats.picked, stats.rejected), (3, 2, 1));

    let report = cat.batch_sync_recipes(10, &[11, 12], &SyncModules { exposure: true, film: true, ..SyncModules::default() });
    assert_eq!(report.synced_photo_ids, vec![11, 12]);
    if let Some(p11) = cat.records.get(&11) {
        assert!((p11.recipe.core.exposure - 0.85).abs() < 1e-5);
        assert_eq!(p11.recipe.film.as_ref().map(|f| f.stock), Some(FilmStock::Portra400));
        assert!((p11.recipe.core.temp - 6500.0).abs() < 1e-5);
    }

    let mut d_src = DevelopSettings::default();
    d_src.light.exposure = 1.25;
    d_src.color.saturation = 25.0;
    let mut d_dst = DevelopSettings::default();
    sync_develop_settings_modules(&d_src, &mut d_dst, &SyncModules { exposure: true, ..SyncModules::default() });
    assert_eq!(d_dst.light.exposure, 1.25);
    assert_eq!(d_dst.color.saturation, 0.0);
}

#[test]
fn test_07_stress_1080p_wavelet_denoise_and_film_halation() {
    let mut frame = RgbFrame::from_fn(1920, 1080, |x, y| {
        let u = x as f32 / 1920.0;
        let v = y as f32 / 1080.0;
        let highlight = if x > 920 && x < 1000 && y > 500 && y < 580 { 0.96 } else { 0.0 };
        let noise = hash_signed_f32(x as u32, y as u32, 13) * 0.04;
        [clamp01(u * 0.6 + highlight + noise), clamp01(v * 0.55 + highlight * 0.85), clamp01(0.2 + (1.0 - u) * 0.4)]
    });

    apply_wavelet_denoise(
        &mut frame,
        &WaveletConfig {
            luma_denoise: 0.5,
            chroma_denoise: 0.65,
            micro_contrast: 0.2,
            structure: 0.2,
            clarity: 0.15,
            preview_stride: 2,
            ..WaveletConfig::default()
        },
    );

    apply_film_lab(
        &mut frame,
        &FilmLabConfig {
            stock: FilmStock::CineStill800T,
            strength: 0.85,
            grain_amount: 0.2,
            halation_strength: 0.75,
            halation_radius: 12,
            preview_stride: 2,
            ..FilmLabConfig::default()
        },
    );

    assert_eq!(frame.pixels.len(), 1920 * 1080);
    for px in frame.pixels.iter().step_by(113) {
        assert!(px.iter().all(|c| c.is_finite() && (0.0..=1.0).contains(c)));
    }
}

#[test]
fn test_08_color_sculptor_skin_tone_protection_verification() {
    for deg in (0..360).step_by(15) {
        let sum: f32 = compute_band_weights(deg as f32).iter().sum();
        assert!((sum - 1.0).abs() < 1e-5);
    }

    let skin = [0.76_f32, 0.54, 0.42];
    let sky = [0.16_f32, 0.46, 0.86];
    let protect = SkinProtectConfig { enabled: true, strength: 0.95, ..SkinProtectConfig::default() };
    assert!(compute_skin_tone_weight(skin, &protect) > 0.7);
    assert!(compute_skin_tone_weight(sky, &protect) < 0.1);

    let mut bands = [BandAdjustment::default(); 8];
    bands[1] = BandAdjustment { hue_shift_deg: 55.0, saturation: 0.75, luminance: 0.0 };
    bands[5] = BandAdjustment { hue_shift_deg: -35.0, saturation: 0.55, luminance: -0.1 };

    let mut unprot = RgbFrame { width: 2, height: 1, pixels: vec![skin, sky] };
    let mut prot = unprot.clone();
    apply_color_sculptor(
        &mut unprot,
        &ColorSculptorConfig { bands, skin_protect: SkinProtectConfig { enabled: false, ..protect }, ..ColorSculptorConfig::default() },
    );
    apply_color_sculptor(&mut prot, &ColorSculptorConfig { bands, skin_protect: protect, ..ColorSculptorConfig::default() });

    let shift_unprot = (unprot.pixels[0][0] - skin[0]).abs() + (unprot.pixels[0][1] - skin[1]).abs() + (unprot.pixels[0][2] - skin[2]).abs();
    let shift_prot = (prot.pixels[0][0] - skin[0]).abs() + (prot.pixels[0][1] - skin[1]).abs() + (prot.pixels[0][2] - skin[2]).abs();
    assert!(shift_prot < shift_unprot * 0.25, "skin must stay protected: prot={shift_prot}, unprot={shift_unprot}");
}

#[test]
fn test_09_atmosphere_relighter_sun_golden_mist() {
    let mut frame = RgbFrame::filled(64, 64, [0.18, 0.20, 0.25]);
    apply_atmosphere(
        &mut frame,
        &AtmosphereConfig {
            sun_glow: SunGlowConfig { enabled: true, origin_x: 0.9, origin_y: 0.1, intensity: 0.85, ..SunGlowConfig::default() },
            golden_hour: GoldenHourConfig { enabled: true, strength: 0.65, ..GoldenHourConfig::default() },
            depth_mist: DepthMistConfig { enabled: true, density: 0.45, horizon_y: 0.5, ..DepthMistConfig::default() },
            preview_stride: 1,
        },
    );
    let sun_corner = frame.get_clamped(58, 6);
    let opp_corner = frame.get_clamped(4, 60);
    assert!(sun_corner[0] > opp_corner[0] + 0.2);
    assert!(sun_corner[0] > sun_corner[2]);
}

#[test]
fn test_10_gallery_frame_styles_exif_and_watermark() {
    let photo = RgbFrame::filled(128, 84, [0.3, 0.38, 0.45]);
    let exif = ExifStampInfo {
        camera: "Sony A7R V".into(),
        lens: "35mm GM".into(),
        focal_mm: Some(35.0),
        aperture: Some(1.4),
        shutter: "1/500s".into(),
        iso: Some(100),
        title: String::new(),
        frame_number: Some(12),
    };
    let caption = exif.format_caption();
    assert!(caption.contains("SONY A7R V") && caption.contains("F/1.4") && caption.contains("ISO 100"));

    for style in [GalleryFrameStyle::MuseumMatte, GalleryFrameStyle::Polaroid, GalleryFrameStyle::FilmSprocket35mm] {
        let out = compose_gallery_frame(
            &photo,
            &GalleryFrameConfig {
                style,
                exif: exif.clone(),
                watermark: Some(WatermarkConfig {
                    text: "COCUT STUDIO".into(),
                    opacity: 0.35,
                    scale: 1,
                    position: WatermarkPosition::Tiled,
                    ..WatermarkConfig::default()
                }),
                ..GalleryFrameConfig::default()
            },
        );
        assert!(out.width > photo.width && out.height > photo.height);
        assert!(out.pixels.iter().all(|p| p.iter().all(|c| c.is_finite() && (0.0..=1.0).contains(c))));
    }
}

#[test]
fn test_11_preset_recipes_xmp_roundtrip_and_thumbnail_strip() {
    let recipe = ProDevelopRecipe {
        id: "pro.sunset-film".into(),
        name: "Sunset Film & Clarity".into(),
        category: "Cinema".into(),
        core: CoreToneParams {
            exposure: 0.35,
            contrast: 15.0,
            highlights: -20.0,
            shadows: 25.0,
            temp: 6100.0,
            tint: 5.0,
            clarity: 10.0,
            dehaze: 12.0,
            ..CoreToneParams::default()
        },
        film: Some(FilmLabConfig::for_stock(FilmStock::Kodachrome64)),
        wavelet: Some(WaveletConfig { luma_denoise: 0.2, micro_contrast: 0.15, ..WaveletConfig::default() }),
        ..ProDevelopRecipe::default()
    };

    let xmp = recipe.to_xmp_sidecar();
    assert!(xmp.contains("crs:Exposure2012=\"0.35\""));
    let restored = ProDevelopRecipe::from_xmp_sidecar(&xmp);
    assert!(restored.is_ok());
    if let Ok(back) = restored {
        assert_eq!(back.id, recipe.id);
        assert_eq!(back.name, recipe.name);
        assert!((back.core.exposure - 0.35).abs() < 1e-4);
        assert_eq!(back.film.as_ref().map(|f| f.stock), Some(FilmStock::Kodachrome64));
    }

    let src = RgbFrame::from_fn(192, 128, |x, y| [x as f32 / 191.0, y as f32 / 127.0, 0.38]);
    let full = apply_pro_recipe(&src, &recipe, 2);
    assert_eq!((full.width, full.height), (192, 128));

    let presets = builtin_preset_recipes();
    let strip = generate_preset_strip(&src, &presets, 48);
    assert_eq!(strip.len(), presets.len());
    assert!(strip.iter().all(|s| s.thumbnail.width <= 48 && s.thumbnail.height <= 48));
}
