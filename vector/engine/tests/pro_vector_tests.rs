//! Comprehensive unit & stress tests for all 11 Studio-Level `pro_vector` tools
//! and headless `studio::execute_doc_command` / `studio::list_engine_commands` integration.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use vectorcraft_engine::pro_vector::auto_layout::{
    AutoLayoutChild, AutoLayoutFrame, AxisSizing, ConstraintH, ConstraintV, Constraints, CrossAlign, LayoutDirection, MainAlign, Padding,
    apply_constraints, solve_auto_layout,
};
use vectorcraft_engine::pro_vector::brand_harmony::{
    HarmonyRule, HarmonySpace, contrast_ratio, generate_harmony, recolor_document_colors, recolor_illustration, relative_luminance,
};
use vectorcraft_engine::pro_vector::components::{
    ComponentInstance, ComponentNode, ComponentRegistry, ComponentVariant, MasterComponent, NodePatch,
};
use vectorcraft_engine::pro_vector::envelope_type::{EnvelopePreset, EnvelopeWarpConfig, VariableFontAxes, warp_polygons};
use vectorcraft_engine::pro_vector::geom2d::{
    Rect2D, Rgba8, StyledPolygon, Vec2D, append_styled_group_to_doc, polygon_signed_area,
};
use vectorcraft_engine::pro_vector::isometric::{
    AxonometricMode, IsoPlane, generate_iso_grid, project_3d, snap_polygon_to_plane, unsnap_polygon_from_plane,
};
use vectorcraft_engine::pro_vector::mesh_gradient::{ColorPin, FreeformGradient, MeshGradient};
use vectorcraft_engine::pro_vector::shape_builder::{ShapeBuilderOp, ShapeBuilderScene};
use vectorcraft_engine::pro_vector::strokes_corners::{
    CornerMode, OffsetJoin, OffsetLayerSpec, WidthProfileKind, expand_tapered_stroke, offset_polygon, round_polygon_corners, stacked_offset_paths,
};
use vectorcraft_engine::pro_vector::symmetry_pattern::{
    PatternConfig, PatternLayout, SymmetryConfig, apply_symmetry, generate_pattern, symmetry_transforms,
};
use vectorcraft_engine::pro_vector::vector_3d::{Camera3D, Light3D, Mode3D, generate_vector_3d};
use vectorcraft_engine::pro_vector::vector_halftone::{HalftoneStyle, LuminanceField, generate_halftone};
use vectorcraft_engine::studio::{execute_doc_command, list_engine_commands, new_doc_json, new_document};

fn rect_poly(x: f64, y: f64, w: f64, h: f64) -> Vec<Vec2D> {
    vec![Vec2D::new(x, y), Vec2D::new(x + w, y), Vec2D::new(x + w, y + h), Vec2D::new(x, y + h)]
}

#[test]
fn shape_builder_subdivides_merges_and_subtracts_overlapping_shapes() {
    let a = rect_poly(0.0, 0.0, 100.0, 100.0);
    let b = rect_poly(50.0, 0.0, 100.0, 100.0);
    let scene = ShapeBuilderScene::from_polygons(&[a, b]);

    assert_eq!(scene.regions.len(), 3, "two overlapping rects must produce 3 faces");
    let total_area: f64 = scene.regions.iter().map(|r| r.area).sum();
    assert!((total_area - 15_000.0).abs() < 1.0, "total area {total_area}");
    assert!(scene.regions.iter().any(|r| r.sources.len() == 2), "overlap region must have 2 sources");

    // Swipe across all 3 regions to merge them into one unified 150x100 shape.
    let merged = scene.swipe_merge(&[Vec2D::new(10.0, 50.0), Vec2D::new(140.0, 50.0)]);
    assert_eq!(merged.op, ShapeBuilderOp::Merge);
    assert_eq!(merged.touched_region_ids.len(), 3);
    assert_eq!(merged.merged_polygons.len(), 1);
    let merged_area = polygon_signed_area(&merged.merged_polygons[0]).abs();
    assert!((merged_area - 15_000.0).abs() < 1.0, "merged area {merged_area}");
    assert!(merged.remaining_regions.is_empty());

    // Swipe-subtract just the middle overlap region (x=50..100).
    let punched = scene.swipe_subtract(&[Vec2D::new(75.0, 50.0)]);
    assert_eq!(punched.op, ShapeBuilderOp::Subtract);
    assert_eq!(punched.touched_region_ids.len(), 1);
    assert_eq!(punched.remaining_regions.len(), 2);
    let rem_area: f64 = punched.remaining_regions.iter().map(|r| r.area).sum();
    assert!((rem_area - 10_000.0).abs() < 1.0, "remaining area {rem_area}");
}

#[test]
fn vector_3d_extrude_inflate_and_revolve_produce_sorted_shaded_facets() {
    let badge = rect_poly(0.0, 0.0, 100.0, 100.0);
    let cam = Camera3D::default();
    let light = Light3D::default();

    let ext = generate_vector_3d(&badge, Mode3D::Extrude { depth: 30.0, bevel: 5.0 }, cam, light);
    assert!(ext.facets.len() >= 6);
    assert_eq!(ext.motion_handoff.mode, "extrude");
    assert!(ext.svg.starts_with("<svg") && ext.svg.contains("<path d="));
    for w in ext.facets.windows(2) {
        assert!(w[0].depth_z <= w[1].depth_z + 1e-9, "facets must be painter-sorted");
    }

    let inf = generate_vector_3d(&badge, Mode3D::Inflate { height: 24.0, rings: 5 }, cam, light);
    assert!(inf.facets.len() >= 16);
    assert_eq!(inf.motion_handoff.mode, "inflate");

    let bottle_profile = vec![
        Vec2D::new(100.0, 0.0),
        Vec2D::new(125.0, 20.0),
        Vec2D::new(135.0, 80.0),
        Vec2D::new(115.0, 120.0),
    ];
    let rev = generate_vector_3d(
        &bottle_profile,
        Mode3D::Revolve { axis_x: 100.0, angle_deg: 360.0, segments: 12 },
        cam,
        light,
    );
    assert!(rev.facets.len() >= 12);
    assert_eq!(rev.motion_handoff.mode, "revolve");
}

#[test]
fn mesh_and_freeform_gradients_evaluate_smooth_colors_and_previews() {
    let bounds = Rect2D::new(0.0, 0.0, 200.0, 200.0);
    let c00 = Rgba8::new(255, 0, 0, 255);
    let c10 = Rgba8::new(0, 255, 0, 255);
    let c01 = Rgba8::new(0, 0, 255, 255);
    let c11 = Rgba8::new(255, 255, 0, 255);
    let mesh = MeshGradient::from_corners(bounds, 4, 4, [c00, c10, c01, c11]);
    assert_eq!(mesh.vertices.len(), 16);
    assert_eq!(mesh.sample_uv(0.0, 0.0).1, c00);
    assert_eq!(mesh.sample_uv(1.0, 0.0).1, c10);
    assert_eq!(mesh.sample_uv(0.0, 1.0).1, c01);
    assert_eq!(mesh.sample_uv(1.0, 1.0).1, c11);

    let (w, h, rgba) = mesh.render_preview_rgba(32, 32);
    assert_eq!((w, h, rgba.len()), (32, 32, 32 * 32 * 4));

    let ff = FreeformGradient::new(vec![
        ColorPin { pos: Vec2D::new(20.0, 20.0), color: Rgba8::new(255, 40, 80, 255), radius: 80.0, strength: 1.0 },
        ColorPin { pos: Vec2D::new(180.0, 180.0), color: Rgba8::new(40, 140, 255, 255), radius: 80.0, strength: 1.0 },
    ]);
    assert_eq!(ff.sample_xy(Vec2D::new(20.0, 20.0)), Rgba8::new(255, 40, 80, 255));
    let mid = ff.sample_xy(Vec2D::new(100.0, 100.0));
    assert!(mid.r > 80 && mid.b > 80);
    let (fw, fh, fbuf) = ff.render_preview_rgba(bounds, 24, 24);
    assert_eq!((fw, fh, fbuf.len()), (24, 24, 24 * 24 * 4));
}

#[test]
fn symmetry_kaleidoscope_and_seamless_patterns_generate_exact_instances() {
    let cfg = SymmetryConfig { center: Vec2D::new(100.0, 100.0), axes: 16, kaleidoscope: true, rotation_deg: 15.0 };
    let xfs = symmetry_transforms(&cfg);
    assert_eq!(xfs.len(), 32);

    let petal = vec![vec![Vec2D::new(120.0, 100.0), Vec2D::new(150.0, 90.0), Vec2D::new(140.0, 115.0)]];
    let sym = apply_symmetry(&petal, &cfg);
    assert_eq!(sym.len(), 32);
    // Every transformed copy preserves radial distance from center.
    let expected_r = petal[0][0].dist(cfg.center);
    for inst in &sym {
        assert!((inst[0].dist(cfg.center) - expected_r).abs() < 1e-6);
    }

    for layout in [
        PatternLayout::Grid,
        PatternLayout::BrickRow { offset_ratio: 0.5 },
        PatternLayout::BrickColumn { offset_ratio: 0.5 },
        PatternLayout::HexRow,
        PatternLayout::HexColumn,
    ] {
        let pcfg = PatternConfig { tile_width: 40.0, tile_height: 40.0, cols: 3, rows: 3, layout, scale: 1.0, rotation_deg: 0.0 };
        let res = generate_pattern(&petal, &pcfg, "tile-test");
        assert_eq!(res.transforms.len(), 9);
        assert_eq!(res.instances.len(), 9);
        assert!(res.svg_pattern_def.contains("id=\"tile-test\""));
    }
}

#[test]
fn variable_font_axes_and_envelope_warp_presets_map_cleanly() {
    let axes = VariableFontAxes { weight: 750.0, width: 125.0, slant: -12.0, optical_size: 48.0 };
    assert!((axes.width_scale() - 1.25).abs() < 1e-9);
    assert!(axes.slant_shear() > 0.15);
    assert!(axes.stem_delta() > 0.5);

    let glyph = vec![rect_poly(10.0, 20.0, 180.0, 60.0)];
    let presets = [
        EnvelopePreset::Arc { bend: 0.4 },
        EnvelopePreset::Flag { amplitude: 0.3, cycles: 1.0 },
        EnvelopePreset::Wave { amplitude: 0.3, cycles: 2.0 },
        EnvelopePreset::Bulge { bend: 0.35 },
        EnvelopePreset::Fish { bend: 0.4 },
        EnvelopePreset::PerspectiveQuad {
            top_left: Vec2D::new(40.0, 10.0),
            top_right: Vec2D::new(160.0, 20.0),
            bottom_right: Vec2D::new(220.0, 120.0),
            bottom_left: Vec2D::new(0.0, 110.0),
        },
    ];
    for preset in presets {
        let cfg = EnvelopeWarpConfig { preset, horizontal_distortion: 0.05, vertical_distortion: -0.05, subdivide_steps: 4 };
        let res = warp_polygons(&glyph, axes, &cfg, true);
        assert_eq!(res.polygons.len(), 1);
        assert_eq!(res.polygons[0].len(), 16);
        assert!(res.polygons[0].iter().all(|p| p.is_finite()));
        assert!(res.svg_paths[0].starts_with('M'));
    }
}

#[test]
fn brand_harmony_and_luminance_preserving_recolor_work_on_palettes_and_docs() {
    let seed = Rgba8::new(59, 130, 246, 255);
    for rule in [
        HarmonyRule::Complementary,
        HarmonyRule::Analogous,
        HarmonyRule::Triadic,
        HarmonyRule::SplitComplementary,
        HarmonyRule::Tetradic,
        HarmonyRule::Monochromatic,
    ] {
        let p_ok = generate_harmony(seed, rule, HarmonySpace::Oklch, 30.0);
        let p_hsl = generate_harmony(seed, rule, HarmonySpace::Hsl, 30.0);
        assert!(p_ok.swatches.len() >= 3);
        assert_eq!(p_ok.swatches.len(), p_hsl.swatches.len());
    }

    assert!(contrast_ratio(Rgba8::new(0, 0, 0, 255), Rgba8::new(255, 255, 255, 255)) > 20.5);

    // Luminance hierarchy must remain strictly ordered after recoloring.
    let dark = Rgba8::new(30, 50, 95, 255);
    let mid = Rgba8::new(70, 130, 210, 255);
    let light = Rgba8::new(175, 210, 250, 255);
    let target = vec![Rgba8::new(230, 80, 50, 255), Rgba8::new(250, 180, 60, 255)];
    let recolored = recolor_illustration(&[dark, mid, light], &target, true, 1.0);
    assert_eq!(recolored.len(), 3);
    assert!(relative_luminance(recolored[0]) < relative_luminance(recolored[1]));
    assert!(relative_luminance(recolored[1]) < relative_luminance(recolored[2]));

    // Recolor directly inside a vectorcraft_doc::Document.
    let mut doc = new_document("Recolor", 300.0, 300.0);
    let items = vec![StyledPolygon { points: rect_poly(10.0, 10.0, 80.0, 80.0), closed: true, fill: Some(mid), stroke: None }];
    let gid = append_styled_group_to_doc(&mut doc, "Art", &items);
    assert!(gid.is_some());
    let changed = recolor_document_colors(&mut doc, &target, true, 1.0);
    assert_eq!(changed, 1);
}

#[test]
fn auto_layout_solves_1000_nodes_stress_and_responsive_constraints() {
    // Responsive constraints check.
    let old_p = Rect2D::new(0.0, 0.0, 200.0, 100.0);
    let new_p = Rect2D::new(0.0, 0.0, 400.0, 200.0);
    let pinned = apply_constraints(
        Rect2D::new(20.0, 10.0, 160.0, 80.0),
        old_p,
        new_p,
        Constraints { horizontal: ConstraintH::LeftAndRight, vertical: ConstraintV::TopAndBottom },
    );
    assert!((pinned.x - 20.0).abs() < 1e-9 && (pinned.width - 360.0).abs() < 1e-9);
    assert!((pinned.y - 10.0).abs() < 1e-9 && (pinned.height - 180.0).abs() < 1e-9);

    // 1,000-node auto-layout O(N) stress test.
    let mut children = Vec::with_capacity(1_000);
    for i in 0..1_000usize {
        if i % 5 == 0 {
            children.push(AutoLayoutChild::fill(format!("fill-{i}"), 20.0, 32.0));
        } else {
            children.push(AutoLayoutChild::fixed(format!("fixed-{i}"), 24.0, 32.0));
        }
    }
    let frame = AutoLayoutFrame {
        id: "stress-1000".to_owned(),
        origin: Vec2D::new(10.0, 20.0),
        width_mode: AxisSizing::Fixed { size: 40_000.0 },
        height_mode: AxisSizing::Hug,
        direction: LayoutDirection::Horizontal,
        padding: Padding::uniform(16.0),
        gap: 4.0,
        main_align: MainAlign::Start,
        cross_align: CrossAlign::Center,
        children,
    };
    let sol = solve_auto_layout(&frame);
    assert_eq!(sol.children.len(), 1_000);
    assert!((sol.frame_rect.height - 64.0).abs() < 1e-6);
    for w in sol.children.windows(2) {
        assert!(w[1].rect.x >= w[0].rect.max_x() + 3.99, "children must not overlap");
    }
    if let Some(last) = sol.children.last() {
        assert!((last.rect.max_x() - (10.0 + 40_000.0 - 16.0)).abs() < 1e-4);
    }
}

#[test]
fn components_propagate_master_and_variant_changes_while_keeping_overrides() {
    let mut reg = ComponentRegistry::new();
    let mut lg_hover = BTreeMap::new();
    lg_hover.insert("size".to_owned(), "lg".to_owned());
    lg_hover.insert("state".to_owned(), "hover".to_owned());

    let mut variant_patches = BTreeMap::new();
    variant_patches.insert(
        "bg".to_owned(),
        NodePatch { bounds: Some(Rect2D::new(0.0, 0.0, 180.0, 56.0)), fill_hex: Some("#1d4ed8".to_owned()), ..NodePatch::default() },
    );

    let rev1 = reg.register_master(MasterComponent {
        id: "cta-btn".to_owned(),
        name: "CTA Button".to_owned(),
        revision: 0,
        base_nodes: vec![
            ComponentNode {
                id: "bg".to_owned(),
                name: "Bg".to_owned(),
                bounds: Rect2D::new(0.0, 0.0, 120.0, 40.0),
                fill_hex: Some("#3b82f6".to_owned()),
                stroke_hex: None,
                text: None,
                visible: true,
            },
            ComponentNode {
                id: "label".to_owned(),
                name: "Label".to_owned(),
                bounds: Rect2D::new(10.0, 10.0, 100.0, 20.0),
                fill_hex: Some("#ffffff".to_owned()),
                stroke_hex: None,
                text: Some("Buy".to_owned()),
                visible: true,
            },
        ],
        variants: vec![ComponentVariant { axes: lg_hover.clone(), node_patches: variant_patches }],
    });
    assert_eq!(rev1, 1);

    assert!(reg
        .create_instance(ComponentInstance {
            id: "inst-a".to_owned(),
            master_id: "cta-btn".to_owned(),
            position: Vec2D::new(50.0, 50.0),
            scale: Vec2D::new(1.0, 1.0),
            variant: lg_hover,
            overrides: BTreeMap::new(),
        })
        .is_ok());
    assert!(reg
        .set_instance_override(
            "inst-a",
            "label",
            NodePatch { text: Some("Start Free".to_owned()), ..NodePatch::default() }
        )
        .is_ok());

    // Mutate master stroke and verify propagation preserves instance text override.
    let rev2 = reg.patch_master_node(
        "cta-btn",
        "bg",
        &NodePatch { stroke_hex: Some("#93c5fd".to_owned()), ..NodePatch::default() },
    );
    assert_eq!(rev2, Ok(2));

    let synced = reg.sync_all_instances();
    assert_eq!(synced.len(), 1);
    assert_eq!(synced[0].master_revision, 2);
    assert_eq!(synced[0].matched_variants, 1);
    assert_eq!(synced[0].nodes[0].fill_hex.as_deref(), Some("#1d4ed8"));
    assert_eq!(synced[0].nodes[0].stroke_hex.as_deref(), Some("#93c5fd"));
    assert!((synced[0].nodes[0].bounds.width - 180.0).abs() < 1e-6);
    assert_eq!(synced[0].nodes[1].text.as_deref(), Some("Start Free"));
}

#[test]
fn halftone_generates_500_dot_svg_stress_plus_woodcut_and_circle_grid() {
    let bounds = Rect2D::new(0.0, 0.0, 400.0, 400.0);
    let field = LuminanceField::LinearGradient { angle_deg: 35.0, min_luma: 0.05, max_luma: 0.90 };

    // 500-dot Blue-Noise Stipple stress test.
    let stipple = generate_halftone(
        bounds,
        &field,
        HalftoneStyle::BlueNoiseStipple { dot_count: 500, dot_radius: 2.2, seed: 1337 },
        "#0f172a",
    );
    assert_eq!(stipple.dots.len(), 500);
    assert_eq!(stipple.svg_paths.len(), 500);
    assert!(stipple.svg_document.starts_with("<svg") && stipple.svg_document.ends_with("</svg>"));
    assert!(stipple.dots.iter().all(|d| bounds.contains(d.center) && d.radius > 0.0));

    // Circle halftone grid >= 500 dots stress test.
    let grid = generate_halftone(
        bounds,
        &field,
        HalftoneStyle::CircleGrid { spacing: 15.0, angle_deg: 22.5, min_radius: 0.6, max_radius: 6.5, invert: false },
        "#111111",
    );
    assert!(grid.dots.len() >= 500, "expected >= 500 halftone dots, got {}", grid.dots.len());
    assert_eq!(grid.svg_paths.len(), grid.dots.len());

    // Woodcut engraving ribbons.
    let woodcut = generate_halftone(
        bounds,
        &field,
        HalftoneStyle::WoodcutEngraving {
            line_spacing: 16.0,
            angle_deg: 10.0,
            wave_amplitude: 4.0,
            wave_freq: 2.0,
            min_width: 0.8,
            max_width: 5.0,
            sample_step: 10.0,
        },
        "#111111",
    );
    assert!(woodcut.ribbons.len() >= 15);
    assert!(woodcut.svg_paths.iter().all(|d| d.starts_with('M') && d.ends_with('Z')));
}

#[test]
fn isometric_projection_round_trips_all_three_planes_and_generates_grid() {
    let square = rect_poly(20.0, 30.0, 80.0, 60.0);
    let origin = Vec2D::new(100.0, 100.0);
    let modes = [
        AxonometricMode::Isometric,
        AxonometricMode::Dimetric { left_deg: 15.0, right_deg: 15.0 },
        AxonometricMode::Trimetric { left_deg: 20.0, right_deg: 38.0, scale_x: 1.0, scale_y: 0.85, scale_z: 1.1 },
    ];
    for mode in modes {
        for plane in [IsoPlane::Top, IsoPlane::Left, IsoPlane::Right] {
            let snapped = snap_polygon_to_plane(&square, mode, plane, origin);
            let recovered = unsnap_polygon_from_plane(&snapped, mode, plane, origin);
            assert!(recovered.is_some());
            if let Some(back) = recovered {
                assert_eq!(back.len(), square.len());
                for (orig, rec) in square.iter().zip(back.iter()) {
                    assert!(orig.dist(*rec) < 1e-9, "round-trip drift: {orig:?} vs {rec:?}");
                }
            }
        }
    }

    let p3 = project_3d(AxonometricMode::Isometric, origin, 50.0, 0.0, 50.0);
    assert!(p3.x > origin.x && p3.y < origin.y);

    let grid = generate_iso_grid(AxonometricMode::Isometric, Rect2D::new(0.0, 0.0, 300.0, 300.0), 32.0, origin);
    assert!(grid.lines.iter().any(|l| l.axis == 0));
    assert!(grid.lines.iter().any(|l| l.axis == 1));
    assert!(grid.lines.iter().any(|l| l.axis == 2));
    assert!(grid.svg_path.starts_with('M'));
}

#[test]
fn tapered_strokes_live_corners_and_stacked_offset_paths_work_cleanly() {
    let line = vec![Vec2D::new(0.0, 0.0), Vec2D::new(50.0, 0.0), Vec2D::new(100.0, 0.0)];
    let tapered = expand_tapered_stroke(&line, 20.0, &WidthProfileKind::TaperBoth);
    assert_eq!(tapered.len(), 6);
    let mid_span = (tapered[1].y - tapered[4].y).abs();
    let end_span = (tapered[0].y - tapered[5].y).abs();
    assert!(mid_span > end_span * 5.0, "TaperBoth should swell in center and taper at ends");

    let sq = rect_poly(0.0, 0.0, 100.0, 100.0);
    let filleted = round_polygon_corners(&sq, CornerMode::Fillet { radius: 15.0, segments: 6 }, None);
    assert!(filleted.len() >= 24);
    assert!(filleted.iter().all(|p| p.is_finite()));
    let chamfered = round_polygon_corners(&sq, CornerMode::Chamfer { distance: 12.0 }, Some(&[12.0, 0.0, 12.0, 0.0]));
    assert_eq!(chamfered.len(), 6);

    let outward = offset_polygon(&sq, 10.0, OffsetJoin::Miter { limit: 4.0 });
    assert!(polygon_signed_area(&outward).abs() > polygon_signed_area(&sq).abs() * 1.4);

    let layers = stacked_offset_paths(
        &sq,
        &[
            OffsetLayerSpec { distance: 6.0, join: OffsetJoin::Round { segments: 4 }, color: Rgba8::new(255, 255, 255, 255) },
            OffsetLayerSpec { distance: 14.0, join: OffsetJoin::Bevel, color: Rgba8::new(20, 20, 30, 255) },
        ],
    );
    assert_eq!(layers.len(), 2);
    assert!(layers[0].distance > layers[1].distance, "widest sticker layer comes first (back-to-front)");
}

#[test]
fn studio_registers_and_executes_all_11_pro_vector_commands() {
    let listed = list_engine_commands();
    let ids: Vec<String> = listed["commands"]
        .as_array()
        .map(|arr| arr.iter().filter_map(|c| c.get("id").and_then(Value::as_str).map(str::to_owned)).collect())
        .unwrap_or_default();

    let expected_cmds = [
        "vector.shapeBuilder",
        "vector.3dInflateExtrude",
        "vector.meshGradient",
        "vector.symmetryPattern",
        "vector.envelopeWarp",
        "vector.harmonyRecolor",
        "vector.autoLayout",
        "vector.componentSync",
        "vector.halftoneEngrave",
        "vector.isometricSnap",
        "vector.taperOffsetCorners",
    ];
    for cmd_id in expected_cmds {
        assert!(ids.iter().any(|x| x == cmd_id), "missing studio command `{cmd_id}`");
    }

    let mut doc = new_doc_json("Pro Vector Suite", 512.0, 512.0);
    for cmd_id in expected_cmds {
        let res = execute_doc_command(&mut doc, cmd_id, json!({}));
        assert!(res.is_ok(), "command `{cmd_id}` failed: {res:?}");
    }
}
