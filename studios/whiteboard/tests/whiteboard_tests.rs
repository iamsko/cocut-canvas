//! Thorough verification tests for CoCut Whiteboard Explainer Studio.
//!
//! No wildcard imports (`use super::*;` / `use foo::*;` forbidden by workspace lints).

use cocut_whiteboard::brushes::{BrushStyle, NibKind, evaluate_grain_mask, evaluate_nib_stamp};
use cocut_whiteboard::camera::{
    CameraConfig, CriticallyDampedSpring, evaluate_camera_at, evaluate_stylus_at,
};
use cocut_whiteboard::commands::{
    WhiteboardSession, execute_studio_command, list_studio_commands, render_preview_rgba,
};
use cocut_whiteboard::glyphs::{layout_text_polylines, measure_text_width};
use cocut_whiteboard::kinematics::{
    KinematicsConfig, Point2D, minimum_jerk, minimum_jerk_velocity, natural_pen_lift_pause, plan_stroke,
};
use cocut_whiteboard::planner::{
    DiagramNode, DiagramNodeKind, WhiteboardBoard, build_sample_explainer_board,
};
use cocut_whiteboard::renderer::{RenderOptions, render_frame_at, render_frame_with_options};
use cocut_whiteboard::surfaces::{BoardSurface, all_surfaces, render_surface_buffer, surface_pixel_rgb};
use serde_json::json;

fn count_diff_pixels(a: &[u8], b: &[u8], threshold: i32) -> usize {
    let mut diff = 0usize;
    for (pa, pb) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
        let dr = (i32::from(pa[0]) - i32::from(pb[0])).abs();
        let dg = (i32::from(pa[1]) - i32::from(pb[1])).abs();
        let db = (i32::from(pa[2]) - i32::from(pb[2])).abs();
        if dr + dg + db > threshold {
            diff += 1;
        }
    }
    diff
}

#[test]
fn minimum_jerk_satisfies_boundary_and_monotonicity() {
    assert!((minimum_jerk(0.0) - 0.0).abs() < 1e-6);
    assert!((minimum_jerk(0.5) - 0.5).abs() < 1e-6);
    assert!((minimum_jerk(1.0) - 1.0).abs() < 1e-6);
    assert!(minimum_jerk_velocity(0.0).abs() < 1e-6);
    assert!(minimum_jerk_velocity(1.0).abs() < 1e-6);
    assert!((minimum_jerk_velocity(0.5) - 1.875).abs() < 1e-4);

    let mut prev = -1.0_f32;
    for i in 0..=40 {
        let t = i as f32 / 40.0;
        let v = minimum_jerk(t);
        assert!(v >= prev, "minimum_jerk must be monotonically non-decreasing at t={t}");
        prev = v;
    }
}

#[test]
fn corner_velocity_slows_down_under_two_thirds_power_law() {
    let cfg = KinematicsConfig { micro_jitter: 0.0, ..KinematicsConfig::default() };
    // Crisp 90-degree L-shaped corner spanning 200x200 world units.
    let pts = vec![
        Point2D::new(100.0, 200.0),
        Point2D::new(300.0, 200.0),
        Point2D::new(300.0, 400.0),
    ];
    let plan = plan_stroke(&pts, 1.0, 7, &cfg);
    assert!(plan.samples.len() > 20);

    let corner_sample = plan
        .samples
        .iter()
        .max_by(|a, b| a.curvature.total_cmp(&b.curvature))
        .unwrap();
    let straight_samples: Vec<_> = plan
        .samples
        .iter()
        .filter(|s| s.arc_t > 0.2 && s.arc_t < 0.35)
        .collect();
    let avg_straight_speed: f32 =
        straight_samples.iter().map(|s| s.speed_norm).sum::<f32>() / (straight_samples.len().max(1) as f32);

    assert!(corner_sample.curvature > 0.05, "expected high curvature at 90-degree corner");
    assert!(
        corner_sample.speed_norm < avg_straight_speed * 0.85,
        "corner speed ({}) must slow markedly below straight segment speed ({})",
        corner_sample.speed_norm,
        avg_straight_speed
    );
}

#[test]
fn pen_lift_micro_pauses_scale_with_travel_distance() {
    let cfg = KinematicsConfig::default();
    let short = natural_pen_lift_pause(Point2D::new(0.0, 0.0), Point2D::new(20.0, 0.0), &cfg);
    let medium = natural_pen_lift_pause(Point2D::new(0.0, 0.0), Point2D::new(320.0, 0.0), &cfg);
    let huge = natural_pen_lift_pause(Point2D::new(0.0, 0.0), Point2D::new(5000.0, 0.0), &cfg);

    assert!(short >= cfg.base_lift_pause_s);
    assert!(medium > short, "longer travel distance must produce longer pen-lift pause");
    assert!((huge - cfg.max_lift_pause_s).abs() < 1e-5, "pause must clamp to max_lift_pause_s");
}

#[test]
fn all_five_physical_nibs_have_distinct_modulation_and_grain() {
    let nibs = NibKind::all();
    assert_eq!(nibs.len(), 5);
    let sample_slow = plan_stroke(
        &[Point2D::new(0.0, 0.0), Point2D::new(100.0, 0.0)],
        1.0,
        12,
        &KinematicsConfig::default(),
    )
    .sample_at_time(0.5)
    .unwrap();

    let mut stamps = Vec::new();
    for nib in nibs {
        let style = BrushStyle::new(nib, 6.0, [240, 240, 245, 255]);
        stamps.push((nib, evaluate_nib_stamp(&style, &sample_slow)));
        assert_eq!(NibKind::from_slug(nib.slug()), Some(nib));
    }

    // Chalk grain must have noticeably stronger modulation than technical fineliner.
    let chalk_stamp = stamps.iter().find(|(n, _)| *n == NibKind::PressedSlateChalk).unwrap().1;
    let fine_stamp = stamps.iter().find(|(n, _)| *n == NibKind::TechnicalFineliner).unwrap().1;
    assert!(chalk_stamp.grain_strength > fine_stamp.grain_strength * 5.0);

    // Chisel marker width must change substantially between horizontal and orthogonal strokes.
    let chisel = BrushStyle::new(NibKind::ChiselBoardMarker, 8.0, [255, 255, 255, 255]);
    let mut s_perp = sample_slow;
    s_perp.tangent_rad = chisel.chisel_angle_rad + std::f32::consts::FRAC_PI_2;
    let mut s_para = sample_slow;
    s_para.tangent_rad = chisel.chisel_angle_rad;
    let r_perp = evaluate_nib_stamp(&chisel, &s_perp).radius;
    let r_para = evaluate_nib_stamp(&chisel, &s_para).radius;
    assert!(r_perp > r_para * 1.8, "chisel tip must be wider perpendicular to nib angle");

    // Grain mask remains bounded in 0..=1 across coordinates.
    for x in 0..16 {
        let g = evaluate_grain_mask(NibKind::PressedSlateChalk, x, x * 3, 99, chalk_stamp.grain_strength);
        assert!((0.0..=1.0).contains(&g));
    }
}

#[test]
fn all_four_procedural_surfaces_match_hex_palettes_and_render_texture() {
    let specs = all_surfaces();
    assert_eq!(specs.len(), 4);
    assert_eq!(BoardSurface::WarmCottonPaper.spec().bg_hex, "#F6F3EC");
    assert_eq!(BoardSurface::ObsidianSlateChalkboard.spec().bg_hex, "#11141A");
    assert_eq!(BoardSurface::FrostedLightboardGlass.spec().bg_hex, "#0B0E14");
    assert_eq!(BoardSurface::ArchitectBlueprint.spec().bg_hex, "#0E1E33");

    for spec in specs {
        assert_eq!(BoardSurface::from_slug(spec.slug), Some(spec.surface));
        let buf = render_surface_buffer(spec.surface, 160, 96);
        assert_eq!(buf.len(), 160 * 96 * 4);
        assert!(buf.chunks_exact(4).all(|px| px[3] == 255));

        let center = surface_pixel_rgb(spec.surface, 80, 48, 160, 96);
        for c in 0..3 {
            let delta = (i32::from(center[c]) - i32::from(spec.bg_rgb[c])).abs();
            assert!(delta <= 25, "surface {} deviated too far from base color", spec.slug);
        }
    }

    // Blueprint grid must produce brighter grid lines at major multiples of 128.
    let grid_px = surface_pixel_rgb(BoardSurface::ArchitectBlueprint, 128, 64, 256, 128);
    let inner_px = surface_pixel_rgb(BoardSurface::ArchitectBlueprint, 129, 64, 256, 128);
    assert!(grid_px[2] >= inner_px[2], "blueprint major grid line should brighten cyan channel");
}

#[test]
fn partial_reveal_stroke_progression_increases_monotonically() {
    let mut board = WhiteboardBoard::new("Reveal Test", BoardSurface::WarmCottonPaper);
    let brush = BrushStyle::new(NibKind::ArchivalFountainInk, 7.0, [20, 24, 32, 255]);
    board.insert_stroke_at(
        "s1",
        "g1",
        vec![Point2D::new(140.0, 360.0), Point2D::new(1140.0, 360.0)],
        brush,
        0.0,
        2.0,
    );

    let base_bg = render_surface_buffer(BoardSurface::WarmCottonPaper, 320, 180);
    let mut prev_ink = 0usize;
    for t in [0.0_f32, 0.4, 1.0, 1.6, 2.0] {
        let opts = RenderOptions {
            width: 320,
            height: 180,
            show_stylus: false,
            camera_override: Some(cocut_whiteboard::camera::CameraPose {
                center_x: 640.0,
                center_y: 360.0,
                zoom: 0.25,
            }),
            camera_config: CameraConfig::default(),
        };
        let frame = render_frame_with_options(&board, t, &opts);
        let ink_px = count_diff_pixels(&base_bg, &frame.pixels, 18);
        assert!(ink_px >= prev_ink, "ink pixels must grow monotonically (t={t}: {ink_px} < {prev_ink})");
        prev_ink = ink_px;
    }
    assert!(prev_ink > 120, "completed stroke should visibly mark the surface");
}

#[test]
fn stylus_lifts_between_strokes_and_camera_spring_avoids_overshoot() {
    let board = build_sample_explainer_board(BoardSurface::FrostedLightboardGlass);
    assert!(board.strokes.len() > 10);
    assert!(board.total_duration_s > 6.0);

    // Mid-stroke must have pen_down = true.
    let s0 = &board.strokes[0];
    let st_down = evaluate_stylus_at(&board, s0.start_time_s + s0.duration_s * 0.5);
    assert!(st_down.visible && st_down.pen_down);

    // Find a natural gap between consecutive strokes and verify pen_down = false.
    let mut saw_lift = false;
    for pair in board.strokes.windows(2) {
        let gap = pair[1].start_time_s - pair[0].end_time_s();
        if gap > 0.04 {
            let mid_gap = pair[0].end_time_s() + gap * 0.5;
            let st_lift = evaluate_stylus_at(&board, mid_gap);
            assert!(st_lift.visible && !st_lift.pen_down);
            saw_lift = true;
            break;
        }
    }
    assert!(saw_lift, "expected natural pen-lift gap between strokes");

    // Analytical critically-damped spring moving 0 -> 100 must never overshoot 100.
    let mut spring = CriticallyDampedSpring::new(0.0);
    for _ in 0..180 {
        spring.step(100.0, 4.0, 1.0 / 60.0);
        assert!(spring.value <= 100.001, "critically damped spring overshot: {}", spring.value);
    }
    assert!((spring.value - 100.0).abs() < 0.2);

    let cam = evaluate_camera_at(&board, 3.0, 640, 360, &CameraConfig::default());
    assert!(cam.zoom >= 0.35 && cam.zoom <= 1.55);
}

#[test]
fn vector_glyphs_and_all_seven_commands_work_end_to_end() {
    let polys = layout_text_polylines("COCUT 1.0", Point2D::new(40.0, 50.0), 32.0);
    assert!(!polys.is_empty());
    assert!(measure_text_width("COCUT 1.0", 32.0) > 100.0);

    let catalog = list_studio_commands();
    let cmds = catalog.get("commands").and_then(|v| v.as_array()).unwrap();
    assert_eq!(cmds.len(), 7);

    let mut session = WhiteboardSession::default();

    // 1. listSurfaces
    let listed = execute_studio_command(&mut session, "whiteboard.listSurfaces", json!({})).unwrap();
    assert_eq!(listed["surfaces"].as_array().unwrap().len(), 4);
    assert_eq!(listed["nibs"].as_array().unwrap().len(), 5);

    // 2. newBoard
    let created = execute_studio_command(
        &mut session,
        "whiteboard.newBoard",
        json!({"title": "Explainer v1", "surface": "warm-cotton-paper", "load_sample": false}),
    )
    .unwrap();
    assert_eq!(created["stroke_count"], 0);
    assert_eq!(created["surface"], "warm-cotton-paper");

    // 3. addStroke
    let added_s = execute_studio_command(
        &mut session,
        "whiteboard.addStroke",
        json!({
            "id": "lead_line",
            "group_id": "intro",
            "points": [[100.0, 140.0], [320.0, 140.0], [320.0, 220.0]],
            "nib": "chisel-board-marker",
            "width": 5.0,
            "color_hex": "#1C2028",
            "duration_s": 0.8
        }),
    )
    .unwrap();
    assert!(added_s["sample_count"].as_u64().unwrap() > 10);

    // 4. addDiagramNode
    let added_n = execute_studio_command(
        &mut session,
        "whiteboard.addDiagramNode",
        json!({
            "id": "node_a",
            "label": "AUDIO",
            "x": 200.0,
            "y": 260.0,
            "width": 220.0,
            "height": 110.0,
            "kind": "rounded-card",
            "nib": "technical-fineliner"
        }),
    )
    .unwrap();
    assert!(added_n["added_strokes"].as_u64().unwrap() >= 2);
    assert_eq!(added_n["node_count"], 1);

    // 5. syncToVoiceover
    let synced = execute_studio_command(
        &mut session,
        "whiteboard.syncToVoiceover",
        json!({
            "markers": [
                {"id": "m1", "time_s": 0.5, "duration_s": 1.2, "label": "Lead"},
                {"id": "m2", "time_s": 2.0, "duration_s": 2.2, "label": "Audio Node"}
            ]
        }),
    )
    .unwrap();
    assert_eq!(synced["marker_count"], 2);
    assert!(synced["total_duration_s"].as_f64().unwrap() >= 4.0);

    // 6. setSurface
    let surf = execute_studio_command(
        &mut session,
        "whiteboard.setSurface",
        json!({"surface": "architect-blueprint", "adapt_ink_contrast": true}),
    )
    .unwrap();
    assert_eq!(surf["bg_hex"], "#0E1E33");

    // 7. renderFrame
    let rendered = execute_studio_command(
        &mut session,
        "whiteboard.renderFrame",
        json!({"time_s": 2.6, "width": 320, "height": 180, "show_stylus": true, "include_rgba_base64": true}),
    )
    .unwrap();
    assert_eq!(rendered["width"], 320);
    assert_eq!(rendered["height"], 180);
    assert_eq!(rendered["pixel_bytes"], 320 * 180 * 4);
    assert!(!rendered["rgba_base64"].as_str().unwrap().is_empty());

    // Helper check
    let direct = render_frame_at(&session.board, 2.6, 160, 90);
    assert_eq!(direct.pixels.len(), 160 * 90 * 4);
    let (pw, ph, pbuf) = render_preview_rgba(&mut session, 160, 90);
    assert_eq!((pw, ph), (160, 90));
    assert_eq!(pbuf.len(), 160 * 90 * 4);

    // Ensure unknown command / surface return crisp errors instead of panicking.
    assert!(execute_studio_command(&mut session, "whiteboard.nope", json!({})).is_err());
    assert!(execute_studio_command(&mut session, "whiteboard.setSurface", json!({"surface": "mars"})).is_err());

    // Sanity check DiagramNodeKind parsing.
    assert_eq!(DiagramNodeKind::from_slug("pill"), Some(DiagramNodeKind::Pill));
    let _ = DiagramNode {
        id: "check".into(),
        label: "OK".into(),
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 50.0,
        kind: DiagramNodeKind::Diamond,
        color_rgba: [255, 255, 255, 255],
        nib: NibKind::SketchGraphite,
        start_time_s: 0.0,
        duration_s: 1.0,
    };
}
