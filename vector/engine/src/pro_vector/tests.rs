//! In-crate unit test bridge for `pro_vector` (mirrors `tests/pro_vector_tests.rs` core checks).

use serde_json::json;

use super::auto_layout::{AutoLayoutChild, AutoLayoutFrame, AxisSizing, CrossAlign, LayoutDirection, MainAlign, Padding, solve_auto_layout};
use super::geom2d::{Rect2D, Vec2D};
use super::isometric::{AxonometricMode, IsoPlane, snap_polygon_to_plane, unsnap_polygon_from_plane};
use super::shape_builder::ShapeBuilderScene;
use super::vector_halftone::{HalftoneStyle, LuminanceField, generate_halftone};
use crate::studio::{execute_doc_command, list_engine_commands, new_doc_json};

#[test]
fn pro_vector_core_smoke_and_stress() {
    let a = vec![Vec2D::new(0.0, 0.0), Vec2D::new(100.0, 0.0), Vec2D::new(100.0, 100.0), Vec2D::new(0.0, 100.0)];
    let b = vec![Vec2D::new(50.0, 0.0), Vec2D::new(150.0, 0.0), Vec2D::new(150.0, 100.0), Vec2D::new(50.0, 100.0)];
    let scene = ShapeBuilderScene::from_polygons(&[a.clone(), b]);
    assert_eq!(scene.regions.len(), 3);

    let iso = snap_polygon_to_plane(&a, AxonometricMode::Isometric, IsoPlane::Top, Vec2D::ZERO);
    let back = unsnap_polygon_from_plane(&iso, AxonometricMode::Isometric, IsoPlane::Top, Vec2D::ZERO);
    assert!(back.is_some());

    let children: Vec<AutoLayoutChild> = (0..1_000).map(|i| AutoLayoutChild::fixed(format!("n{i}"), 16.0, 16.0)).collect();
    let frame = AutoLayoutFrame {
        id: "f".to_owned(),
        origin: Vec2D::ZERO,
        width_mode: AxisSizing::Hug,
        height_mode: AxisSizing::Hug,
        direction: LayoutDirection::Horizontal,
        padding: Padding::uniform(8.0),
        gap: 2.0,
        main_align: MainAlign::Start,
        cross_align: CrossAlign::Center,
        children,
    };
    assert_eq!(solve_auto_layout(&frame).children.len(), 1_000);

    let field = LuminanceField::LinearGradient { angle_deg: 0.0, min_luma: 0.1, max_luma: 0.9 };
    let ht = generate_halftone(
        Rect2D::new(0.0, 0.0, 300.0, 300.0),
        &field,
        HalftoneStyle::BlueNoiseStipple { dot_count: 500, dot_radius: 2.0, seed: 7 },
        "#111111",
    );
    assert_eq!(ht.dots.len(), 500);

    let cmds = list_engine_commands();
    assert!(cmds["commands"].as_array().is_some_and(|arr| arr.len() >= 11));
    let mut doc = new_doc_json("Smoke", 256.0, 256.0);
    assert!(execute_doc_command(&mut doc, "vector.shapeBuilder", json!({})).is_ok());
}
