//! Comprehensive unit & weak-laptop 1080p stress test suite for all 11 Studio Photo Power Tools
//! in [`photocraft_algo::pro_photo`].

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use photocraft_algo::camera_3d::Camera3DParams;
use photocraft_algo::pro_photo::batch_slices::{
    BatchSliceSpec, ExportFormat, SliceRegion, SocialCropPreset, estimate_encoded_bytes, estimate_image_entropy, plan_batch_slices,
};
use photocraft_algo::pro_photo::gradient_map::{GradientMapParams, GradientMapPreset, SplitToneParams, apply_gradient_map};
use photocraft_algo::pro_photo::layer_styles::{
    BevelEmbossStyle, GlassmorphismStyle, GlowStyle, LayerStyleStack, LongShadowStyle, PrintTextureStyle, StrokePosition, StrokeStyle, apply_layer_styles,
};
use photocraft_algo::pro_photo::liquify::{DisplacementField, LiquifyParams, LiquifyStroke, LiquifyToolKind, WarpMeshGrid, apply_liquify};
use photocraft_algo::pro_photo::mockup_3d::{DeviceFrameKind, Mockup3DParams, MockupSurfaceKind, render_mockup_3d};
use photocraft_algo::pro_photo::palette_variations::{WcagLevel, check_wcag_contrast, extract_palette, generate_four_up_variation_board};
use photocraft_algo::pro_photo::procedural_materials::{ProceduralMaterialKind, ProceduralMaterialParams, generate_material};
use photocraft_algo::pro_photo::retouch::{
    FreqBlurMode, FreqSepParams, HealPatchParams, frequency_separate, heal_patch, recombine_frequency_separation,
};
use photocraft_algo::pro_photo::subject_cutout::{CutoutShadowSpec, RimLightSpec, SubjectCutoutParams, TrimapHint, TrimapStroke, extract_subject_cutout};
use photocraft_algo::pro_photo::thumbnail_builder::{ThumbnailPopParams, ThumbnailPreset, TitlePlateSpec, build_thumbnail_pop, compute_layout_guides};
use photocraft_algo::pro_photo::vanishing_point::{
    PerspectiveMode, PerspectivePlane, PlaneBrushStroke, clone_on_perspective_plane, paint_on_perspective_plane, stamp_onto_perspective_plane,
};
use photocraft_algo::pro_photo::RgbaBuffer;

fn synthetic_checker(w: usize, h: usize) -> RgbaBuffer {
    let mut buf = RgbaBuffer::new(w, h);
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let odd = ((x / 32) ^ (y / 32)) & 1 == 0;
            buf.pixels[row + x] = if odd { [0.90, 0.32, 0.18, 1.0] } else { [0.16, 0.42, 0.86, 1.0] };
        }
    }
    buf
}

#[test]
fn stress_1080p_mockup_3d_all_geometries() {
    let src = synthetic_checker(1920, 1080);
    // Weak-laptop preview stride 2 on 1080p cylinder + camera orbit + shadow.
    let cyl = render_mockup_3d(
        &src,
        &Mockup3DParams {
            surface: MockupSurfaceKind::Cylinder { arc_deg: 132.0, radius_ratio: 0.72, vertical_curve: 0.06 },
            camera: Camera3DParams { pitch_deg: 10.0, yaw_deg: -16.0, distance: 1.12, ..Default::default() },
            cast_shadow: true,
            preview_stride: 2,
            ..Default::default()
        },
    );
    assert_eq!((cyl.width, cyl.height), (1920, 1080));
    assert!(cyl.get(960, 540)[3] > 0.85);
    assert!(cyl.get(8, 8)[3] < 0.05);

    // Exercise curved display, box, phone, laptop, and cloth on compact graphic.
    let small = synthetic_checker(128, 128);
    for surface in [
        MockupSurfaceKind::CurvedDisplay { curvature: 0.25, bezel_px: 8.0 },
        MockupSurfaceKind::BoxPackaging { split_ratio: 0.66, side_angle_deg: 32.0, top_fold: 0.08 },
        MockupSurfaceKind::DeviceFrame { device: DeviceFrameKind::Phone, corner_radius: 18.0, bezel_color: [0.08, 0.08, 0.10, 1.0] },
        MockupSurfaceKind::DeviceFrame { device: DeviceFrameKind::Laptop, corner_radius: 14.0, bezel_color: [0.08, 0.09, 0.11, 1.0] },
        MockupSurfaceKind::ClothDisplace { wave_freq_x: 3.0, wave_freq_y: 2.0, amplitude_px: 12.0, phase: 0.2, custom_height: None },
    ] {
        let out = render_mockup_3d(&small, &Mockup3DParams { surface, ..Default::default() });
        assert!(out.get(64, 64)[3] > 0.6);
        assert!(out.pixels.iter().all(|p| p.iter().all(|v| v.is_finite())));
    }
}

#[test]
fn subject_cutout_hair_refinement_and_trimap_work() {
    let (w, h) = (128, 128);
    let mut src = RgbaBuffer::filled(w, h, [0.12, 0.28, 0.78, 1.0]);
    for y in 24..104 {
        for x in 32..96 {
            src.set(x, y, [0.92, 0.44, 0.16, 1.0]);
        }
    }
    let res = extract_subject_cutout(
        &src,
        &SubjectCutoutParams {
            sensitivity: 0.55,
            edge_refine_radius: 4,
            decontaminate_strength: 0.7,
            feather_px: 0.5,
            trimap: TrimapHint {
                fg_strokes: vec![TrimapStroke { x: 64.0, y: 64.0, radius: 12.0 }],
                bg_strokes: vec![TrimapStroke { x: 8.0, y: 8.0, radius: 8.0 }],
            },
            rim_light: Some(RimLightSpec::default()),
            drop_shadow: Some(CutoutShadowSpec::default()),
            preview_stride: 1,
        },
    );
    assert!(res.alpha_mask[64 * w + 64] > 0.92);
    assert!(res.alpha_mask[4 * w + 4] < 0.08);
    assert!(res.subject_coverage > 0.2 && res.subject_coverage < 0.6);
}

#[test]
fn frequency_separation_round_trip_and_patch_healing() {
    let (w, h) = (160, 120);
    let mut src = RgbaBuffer::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let base = 0.3 + 0.4 * (x as f32 / w as f32);
            let grain = if (x + y * 3) % 7 == 0 { 0.09 } else { -0.04 };
            src.set(x, y, [(base + grain).clamp(0.05, 0.95), (base * 0.85).clamp(0.05, 0.95), 0.45, 1.0]);
        }
    }
    let split = frequency_separate(&src, &FreqSepParams { radius_px: 6.0, blur_mode: FreqBlurMode::GaussianApprox, preview_stride: 1 });
    let recon = recombine_frequency_separation(&split.low, &split.high);
    let mut max_err = 0.0f32;
    for (a, b) in src.pixels.iter().zip(recon.pixels.iter()) {
        for c in 0..4 {
            max_err = max_err.max((a[c] - b[c]).abs());
        }
    }
    assert!(max_err < 1e-4, "round-trip error {max_err}");

    // Stamp dark blemish & verify auto-matched Poisson healing restores surrounding tone.
    for y in 55..65 {
        for x in 75..85 {
            src.set(x, y, [0.05, 0.05, 0.05, 1.0]);
        }
    }
    let healed = heal_patch(
        &src,
        &HealPatchParams {
            target_x: 80.0,
            target_y: 60.0,
            radius_px: 10.0,
            source_offset: None,
            feather: 0.3,
            poisson_iterations: 28,
            texture_preserve: 0.9,
        },
    );
    assert!(healed.healed_pixels > 100);
    assert!(healed.image.get(80, 60)[0] > 0.35);
}

#[test]
fn layer_styles_stack_and_thumbnail_builder_produce_expected_effects() {
    let mut shape = RgbaBuffer::new(128, 72);
    for y in 18..54 {
        for x in 42..86 {
            shape.set(x, y, [0.22, 0.56, 0.94, 1.0]);
        }
    }
    let bg = RgbaBuffer::filled(128, 72, [0.18, 0.65, 0.48, 1.0]);
    let styled = apply_layer_styles(
        &shape,
        Some(&bg),
        &LayerStyleStack {
            bevel_emboss: Some(BevelEmbossStyle::default()),
            strokes: vec![
                StrokeStyle { width_px: 3.0, color: [1.0, 1.0, 1.0, 1.0], position: StrokePosition::Outside, opacity: 1.0 },
                StrokeStyle { width_px: 2.0, color: [0.95, 0.2, 0.4, 1.0], position: StrokePosition::Inside, opacity: 1.0 },
            ],
            inner_glow: Some(GlowStyle::default()),
            outer_glow: Some(GlowStyle::default()),
            long_shadow: Some(LongShadowStyle { length_px: 14, angle_deg: 45.0, ..Default::default() }),
            glassmorphism: Some(GlassmorphismStyle::default()),
            print_texture: Some(PrintTextureStyle::Halftone { dot_size_px: 4.0, angle_deg: 45.0, contrast: 0.4 }),
            preview_stride: 1,
        },
    );
    assert!(styled.get(40, 36)[3] > 0.8, "outside stroke should expand alpha");

    let guides = compute_layout_guides(ThumbnailPreset::YouTubeHd, None);
    assert_eq!((guides.width, guides.height), (1280, 720));
    let thumb = build_thumbnail_pop(
        &shape,
        None,
        &ThumbnailPopParams {
            preset: ThumbnailPreset::YouTubeHd,
            resize_to_preset: false,
            title_plate: Some(TitlePlateSpec::default()),
            draw_guides: true,
            ..Default::default()
        },
    );
    assert_eq!((thumb.image.width, thumb.image.height), (128, 72));
}

#[test]
fn batch_slices_planner_handles_all_formats_scales_and_social_crops() {
    let img = synthetic_checker(256, 256);
    let ent = estimate_image_entropy(&img);
    assert!(ent > 0.05 && ent <= 1.0);
    let plan = plan_batch_slices(&BatchSliceSpec {
        doc_width: 1920,
        doc_height: 1080,
        base_name: "campaign".into(),
        slices: vec![SliceRegion { name: "cta".into(), x: 0, y: 0, width: 400, height: 200 }],
        scales: vec![1.0, 2.0, 3.0],
        social_crops: vec![SocialCropPreset::YouTube16x9, SocialCropPreset::Reels9x16, SocialCropPreset::Instagram1x1],
        formats: ExportFormat::ALL.to_vec(),
        quality: 84,
        has_alpha: true,
        entropy: Some(ent),
    });
    assert_eq!(plan.total_files, 30);
    assert!(estimate_encoded_bytes(1920, 1080, ExportFormat::Avif, 84, false, ent) < estimate_encoded_bytes(1920, 1080, ExportFormat::Png, 84, false, ent));
}

#[test]
fn stress_1080p_liquify_displacement_and_mesh_warp() {
    let src = synthetic_checker(1920, 1080);
    let mut field = DisplacementField::new(1920, 1080, 4);
    field.apply_stroke(&LiquifyStroke {
        tool: LiquifyToolKind::Push,
        x: 960.0,
        y: 540.0,
        dx: 48.0,
        dy: -24.0,
        radius: 180.0,
        strength: 0.9,
        pressure: 1.0,
    });
    field.apply_stroke(&LiquifyStroke {
        tool: LiquifyToolKind::TwirlCw,
        x: 500.0,
        y: 540.0,
        dx: 0.0,
        dy: 0.0,
        radius: 150.0,
        strength: 0.75,
        pressure: 1.0,
    });
    let warped = field.warp_image(&src);
    assert_eq!((warped.width, warped.height), (1920, 1080));

    let mut mesh = WarpMeshGrid::new_uniform(4, 4);
    mesh.offset_point(1, 1, 0.05, 0.04);
    let combined = apply_liquify(&src, &LiquifyParams { strokes: Vec::new(), mesh: Some(mesh), preview_stride: 4 });
    assert_eq!((combined.width, combined.height), (1920, 1080));
}

#[test]
fn vanishing_point_procedural_materials_gradient_map_wcag_and_palette() {
    // Vanishing point stamp + paint + clone.
    let plane = PerspectivePlane {
        name: "Facade".into(),
        corners: [[20.0, 16.0], [108.0, 32.0], [108.0, 96.0], [20.0, 112.0]],
        mode: PerspectiveMode::TwoPoint,
    };
    let (vp_h, _) = plane.vanishing_points();
    assert!(vp_h.is_some());
    let canvas = RgbaBuffer::filled(128, 128, [0.1, 0.1, 0.12, 1.0]);
    let graphic = RgbaBuffer::filled(24, 24, [0.95, 0.2, 0.2, 1.0]);
    let stamped = stamp_onto_perspective_plane(&canvas, &graphic, &plane, [0.1, 0.1, 0.5, 0.5], 1.0);
    let painted = paint_on_perspective_plane(
        &stamped,
        &plane,
        &[PlaneBrushStroke { u: 0.75, v: 0.75, radius_uv: 0.1, color: [0.1, 0.85, 0.4, 1.0], hardness: 0.8 }],
    );
    let cloned = clone_on_perspective_plane(&painted, &plane, [0.3, 0.3], [0.75, 0.3], 0.1, 1.0);
    if let Some([cx, cy]) = plane.project_uv(0.75, 0.3) {
        assert!(cloned.get(cx as usize, cy as usize)[0] > 0.75);
    }

    // Procedural materials + Gradient map.
    let holo = generate_material(
        64,
        64,
        &ProceduralMaterialParams {
            kind: ProceduralMaterialKind::HolographicFoil { frequency: 3.0, iridescence: 0.9, angle_deg: 25.0 },
            seed: 9,
            opacity: 1.0,
            blend_with_source: false,
            preview_stride: 1,
        },
        None,
    );
    let duotone = apply_gradient_map(
        &holo,
        &GradientMapParams {
            stops: Vec::new(),
            preset: Some(GradientMapPreset::CyberpunkMagentaCyan),
            split_tone: Some(SplitToneParams::default()),
            intensity: 1.0,
            preserve_luminance: false,
            dither: true,
        },
    );
    assert_eq!((duotone.width, duotone.height), (64, 64));

    // Exact WCAG contrast ratios.
    let bw = check_wcag_contrast([1.0, 1.0, 1.0], [0.0, 0.0, 0.0]);
    assert!((bw.ratio - 21.0).abs() < 1e-6);
    assert_eq!(bw.level, WcagLevel::Aaa);
    let low = check_wcag_contrast([0.5, 0.5, 0.5], [0.6, 0.6, 0.6]);
    assert_eq!(low.level, WcagLevel::Fail);

    // 6-color palette extraction + 4-up variation board.
    let palette = extract_palette(&duotone, 6, 1);
    assert!(!palette.is_empty() && palette.len() <= 6);
    let board = generate_four_up_variation_board(&duotone, 4);
    assert_eq!(board.variants.len(), 4);
    assert_eq!((board.board.width, board.board.height), (64, 64));
}
