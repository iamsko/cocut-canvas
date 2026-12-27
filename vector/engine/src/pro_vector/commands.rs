//! Headless JSON command dispatch for all 11 Studio-Level `pro_vector` tools.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use vectorcraft_doc::Document;

use super::auto_layout::{
    AutoLayoutChild, AutoLayoutFrame, AxisSizing, Constraints, CrossAlign, LayoutDirection, MainAlign, Padding, solve_auto_layout,
};
use super::brand_harmony::{HarmonyRule, HarmonySpace, generate_harmony, recolor_document_colors, recolor_illustration};
use super::components::{ComponentInstance, ComponentNode, ComponentRegistry, ComponentVariant, MasterComponent, NodePatch};
use super::envelope_type::{EnvelopePreset, EnvelopeWarpConfig, VariableFontAxes, warp_polygons};
use super::geom2d::{Rect2D, Rgba8, StyledPolygon, Vec2D, append_styled_group_to_doc, polygon_to_svg_d};
use super::isometric::{AxonometricMode, IsoPlane, generate_iso_grid, snap_polygon_to_plane, unsnap_polygon_from_plane};
use super::mesh_gradient::{ColorPin, FreeformGradient, MeshGradient};
use super::shape_builder::{ShapeBuilderOp, ShapeBuilderScene};
use super::strokes_corners::{CornerMode, OffsetJoin, OffsetLayerSpec, WidthProfileKind, expand_tapered_stroke, round_polygon_corners, stacked_offset_paths};
use super::symmetry_pattern::{PatternConfig, PatternLayout, SymmetryConfig, apply_symmetry, generate_pattern};
use super::vector_3d::{Camera3D, Light3D, Mode3D, generate_vector_3d};
use super::vector_halftone::{HalftoneStyle, LuminanceField, generate_halftone};

/// Metadata descriptor for one studio command listed in `list_engine_commands`.
pub struct ProCommandSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub params: &'static str,
}

/// Static list of all 11 Pro Vector Studio commands.
pub const PRO_VECTOR_COMMANDS: &[ProCommandSpec] = &[
    ProCommandSpec {
        id: "vector.shapeBuilder",
        label: "Live Shape Builder (Merge / Subtract)",
        params: r#"{"polygons":[[[x,y]...]], "drag":[[x,y]...], "op":"merge"|"subtract", "insertIntoDoc":bool=true}"#,
    },
    ProCommandSpec {
        id: "vector.3dInflateExtrude",
        label: "Live 3D Inflate, Extrude & Revolve",
        params: r##"{"contour":[[x,y]...], "mode":"extrude"|"inflate"|"revolve", "depth":f64=24, "bevel":f64=4, "height":f64=28, "rings":usize=6, "yaw":f64=-24, "pitch":f64=18, "color":"#5ca2ff", "insertIntoDoc":bool=true}"##,
    },
    ProCommandSpec {
        id: "vector.meshGradient",
        label: "Freeform & Coons-Patch Mesh Gradient",
        params: r##"{"mode":"mesh"|"freeform", "rows":usize=3, "cols":usize=3, "corners":["#hex"...], "pins":[{"x":f64,"y":f64,"color":"#hex","radius":f64}], "previewWidth":u32=32, "previewHeight":u32=32}"##,
    },
    ProCommandSpec {
        id: "vector.symmetryPattern",
        label: "Live Symmetry, Radial Repeat & Seamless Pattern",
        params: r#"{"mode":"symmetry"|"pattern", "polygons":[[[x,y]...]], "axes":u32=6, "kaleidoscope":bool=true, "layout":"grid"|"brickRow"|"brickColumn"|"hexRow"|"hexColumn", "cols":usize=4, "rows":usize=4, "insertIntoDoc":bool=true}"#,
    },
    ProCommandSpec {
        id: "vector.envelopeWarp",
        label: "Variable Font Axes & Envelope Text Warp",
        params: r#"{"polygons":[[[x,y]...]], "preset":"arc"|"flag"|"wave"|"bulge"|"fish"|"perspectiveQuad", "bend":f64=0.35, "weight":f64=400, "width":f64=100, "slant":f64=0, "opticalSize":f64=14, "insertIntoDoc":bool=true}"#,
    },
    ProCommandSpec {
        id: "vector.harmonyRecolor",
        label: "Brand Kit & OKLCH/HSL Color Harmony Recolor",
        params: r##"{"seed":"#3b82f6", "rule":"complementary"|"analogous"|"triadic"|"splitComplementary"|"tetradic"|"monochromatic", "space":"oklch"|"hsl", "colors":["#hex"...], "preserveLuminance":bool=true, "applyToDoc":bool=true}"##,
    },
    ProCommandSpec {
        id: "vector.autoLayout",
        label: "Auto-Layout Frames & Responsive Constraints",
        params: r#"{"frame":{AutoLayoutFrame}, "insertIntoDoc":bool=false}"#,
    },
    ProCommandSpec {
        id: "vector.componentSync",
        label: "Master Components & Live Variants Sync",
        params: r#"{"registry":{ComponentRegistry}, "patchMaster":{"masterId":str,"nodeId":str,"patch":{NodePatch}}?}"#,
    },
    ProCommandSpec {
        id: "vector.halftoneEngrave",
        label: "Vector Halftone, Woodcut Engraving & Stipple",
        params: r##"{"style":"circleGrid"|"woodcut"|"stipple", "bounds":[x,y,w,h], "spacing":f64=12, "dotCount":usize=250, "angle":f64=30, "ink":"#111111", "insertIntoDoc":bool=true}"##,
    },
    ProCommandSpec {
        id: "vector.isometricSnap",
        label: "Isometric / Axonometric Grid & Plane Snap",
        params: r#"{"polygons":[[[x,y]...]], "mode":"isometric"|"dimetric"|"trimetric", "plane":"top"|"left"|"right", "unsnap":bool=false, "includeGrid":bool=true, "spacing":f64=32, "insertIntoDoc":bool=true}"#,
    },
    ProCommandSpec {
        id: "vector.taperOffsetCorners",
        label: "Tapered Strokes, Live Corners & Stacked Offsets",
        params: r#"{"mode":"taper"|"corners"|"offset", "points":[[x,y]...], "width":f64=14, "profile":"taperBoth"|"pinch"|"swell"|"calligraphy", "radius":f64=12, "distances":[6,12], "insertIntoDoc":bool=true}"#,
    },
];

/// Return JSON descriptors for `studio::list_engine_commands`.
pub fn pro_vector_command_entries() -> Vec<Value> {
    PRO_VECTOR_COMMANDS
        .iter()
        .map(|spec| {
            json!({
                "id": spec.id,
                "label": spec.label,
                "params": spec.params,
                "enabled": true,
            })
        })
        .collect()
}

/// Dispatch one of the 11 `vector.*` pro commands. Returns `Ok(None)` if `id` is not a pro command.
pub fn try_execute_pro_vector_command(doc_json: &mut Value, id: &str, params: &Value) -> Result<Option<Value>, String> {
    if !PRO_VECTOR_COMMANDS.iter().any(|c| c.id == id) {
        return Ok(None);
    }
    let mut doc = crate::studio::document_from_json(doc_json)?;
    let (result, mutated) = match id {
        "vector.shapeBuilder" => run_shape_builder(&mut doc, params)?,
        "vector.3dInflateExtrude" => run_3d_inflate_extrude(&mut doc, params)?,
        "vector.meshGradient" => run_mesh_gradient(params)?,
        "vector.symmetryPattern" => run_symmetry_pattern(&mut doc, params)?,
        "vector.envelopeWarp" => run_envelope_warp(&mut doc, params)?,
        "vector.harmonyRecolor" => run_harmony_recolor(&mut doc, params)?,
        "vector.autoLayout" => run_auto_layout(&mut doc, params)?,
        "vector.componentSync" => run_component_sync(params)?,
        "vector.halftoneEngrave" => run_halftone_engrave(&mut doc, params)?,
        "vector.isometricSnap" => run_isometric_snap(&mut doc, params)?,
        "vector.taperOffsetCorners" => run_taper_offset_corners(&mut doc, params)?,
        _ => return Ok(None),
    };
    if mutated {
        *doc_json = crate::studio::document_to_json(&doc);
    }
    Ok(Some(result))
}

fn parse_point(v: &Value) -> Option<Vec2D> {
    if let Some(arr) = v.as_array()
        && arr.len() >= 2
    {
        let x = arr[0].as_f64()?;
        let y = arr[1].as_f64()?;
        if x.is_finite() && y.is_finite() {
            return Some(Vec2D::new(x, y));
        }
    }
    if let Some(obj) = v.as_object() {
        let x = obj.get("x").and_then(Value::as_f64)?;
        let y = obj.get("y").and_then(Value::as_f64)?;
        if x.is_finite() && y.is_finite() {
            return Some(Vec2D::new(x, y));
        }
    }
    None
}

fn parse_polyline(v: Option<&Value>) -> Vec<Vec2D> {
    v.and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(parse_point).collect())
        .unwrap_or_default()
}

fn parse_polygons(v: Option<&Value>) -> Vec<Vec<Vec2D>> {
    v.and_then(Value::as_array)
        .map(|arr| arr.iter().map(|p| parse_polyline(Some(p))).filter(|p| p.len() >= 2).collect())
        .unwrap_or_default()
}

fn parse_rect(v: Option<&Value>, fallback: Rect2D) -> Rect2D {
    if let Some(arr) = v.and_then(Value::as_array)
        && arr.len() >= 4
    {
        let (x, y, w, h) = (
            arr[0].as_f64().unwrap_or(fallback.x),
            arr[1].as_f64().unwrap_or(fallback.y),
            arr[2].as_f64().unwrap_or(fallback.width),
            arr[3].as_f64().unwrap_or(fallback.height),
        );
        return Rect2D::new(x, y, w.max(1.0), h.max(1.0));
    }
    fallback
}

fn f64_param(p: &Value, key: &str, default: f64) -> f64 {
    p.get(key).and_then(Value::as_f64).filter(|v| v.is_finite()).unwrap_or(default)
}

fn bool_param(p: &Value, key: &str, default: bool) -> bool {
    p.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn usize_param(p: &Value, key: &str, default: usize) -> usize {
    p.get(key).and_then(Value::as_u64).map_or(default, |v| v as usize)
}

fn color_param(p: &Value, key: &str, default: Rgba8) -> Rgba8 {
    p.get(key).and_then(Value::as_str).and_then(Rgba8::from_hex).unwrap_or(default)
}

fn default_square(x: f64, y: f64, s: f64) -> Vec<Vec2D> {
    vec![Vec2D::new(x, y), Vec2D::new(x + s, y), Vec2D::new(x + s, y + s), Vec2D::new(x, y + s)]
}

fn run_shape_builder(doc: &mut Document, p: &Value) -> Result<(Value, bool), String> {
    let mut polys = parse_polygons(p.get("polygons"));
    if polys.is_empty() {
        polys = vec![default_square(0.0, 0.0, 100.0), default_square(50.0, 25.0, 100.0)];
    }
    let scene = ShapeBuilderScene::from_polygons(&polys);
    let drag = parse_polyline(p.get("drag"));
    let op = match p.get("op").and_then(Value::as_str).unwrap_or("merge") {
        "subtract" | "erase" => ShapeBuilderOp::Subtract,
        _ => ShapeBuilderOp::Merge,
    };
    let result = if drag.is_empty() {
        let all_ids: Vec<usize> = scene.regions.iter().map(|r| r.id).collect();
        scene.apply_op(&all_ids, op)
    } else {
        match op {
            ShapeBuilderOp::Merge => scene.swipe_merge(&drag),
            ShapeBuilderOp::Subtract => scene.swipe_subtract(&drag),
        }
    };

    let fill = color_param(p, "color", Rgba8::new(72, 148, 255, 255));
    let mut node_id = None;
    let mut mutated = false;
    if bool_param(p, "insertIntoDoc", true) {
        let mut items = Vec::new();
        for poly in &result.merged_polygons {
            items.push(StyledPolygon { points: poly.clone(), closed: true, fill: Some(fill), stroke: None });
        }
        for rem in &result.remaining_regions {
            items.push(StyledPolygon { points: rem.polygon.clone(), closed: true, fill: Some(fill), stroke: None });
        }
        node_id = append_styled_group_to_doc(doc, "Shape Builder", &items).map(|id| id.0);
        mutated = node_id.is_some();
    }

    Ok((
        json!({
            "regionCount": scene.regions.len(),
            "touchedIds": result.touched_region_ids,
            "mergedCount": result.merged_polygons.len(),
            "remainingCount": result.remaining_regions.len(),
            "svgPaths": result.svg_paths,
            "groupId": node_id,
        }),
        mutated,
    ))
}

fn run_3d_inflate_extrude(doc: &mut Document, p: &Value) -> Result<(Value, bool), String> {
    let mut contour = parse_polyline(p.get("contour"));
    if contour.len() < 2 {
        contour = default_square(100.0, 100.0, 120.0);
    }
    let mode = match p.get("mode").and_then(Value::as_str).unwrap_or("extrude") {
        "inflate" => Mode3D::Inflate { height: f64_param(p, "height", 28.0), rings: usize_param(p, "rings", 6) },
        "revolve" => Mode3D::Revolve {
            axis_x: f64_param(p, "axisX", 100.0),
            angle_deg: f64_param(p, "angle", 360.0),
            segments: usize_param(p, "segments", 18),
        },
        _ => Mode3D::Extrude { depth: f64_param(p, "depth", 24.0), bevel: f64_param(p, "bevel", 4.0) },
    };
    let cam = Camera3D {
        yaw_deg: f64_param(p, "yaw", -24.0),
        pitch_deg: f64_param(p, "pitch", 18.0),
        roll_deg: f64_param(p, "roll", 0.0),
        focal_length: f64_param(p, "focalLength", 900.0),
    };
    let light = Light3D { base_color: color_param(p, "color", Rgba8::new(92, 162, 255, 255)), ..Light3D::default() };
    let res = generate_vector_3d(&contour, mode, cam, light);

    let mut group_id = None;
    let mut mutated = false;
    if bool_param(p, "insertIntoDoc", true) {
        let styled: Vec<StyledPolygon> = res
            .facets
            .iter()
            .map(|f| StyledPolygon { points: f.polygon.clone(), closed: true, fill: Some(f.color), stroke: None })
            .collect();
        group_id = append_styled_group_to_doc(doc, "Vector 3D", &styled).map(|id| id.0);
        mutated = group_id.is_some();
    }

    Ok((
        json!({
            "facetCount": res.facets.len(),
            "bounds": res.bounds,
            "motionHandoff": res.motion_handoff,
            "svg": res.svg,
            "groupId": group_id,
        }),
        mutated,
    ))
}

fn run_freeform_gradient_cmd(p: &Value, bounds: Rect2D, pw: u32, ph: u32) -> Value {
    let mut pins: Vec<ColorPin> = p
        .get("pins")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let x = item.get("x").and_then(Value::as_f64)?;
                    let y = item.get("y").and_then(Value::as_f64)?;
                    let color = item.get("color").and_then(Value::as_str).and_then(Rgba8::from_hex).unwrap_or_default();
                    let radius = item.get("radius").and_then(Value::as_f64).unwrap_or(96.0);
                    let strength = item.get("strength").and_then(Value::as_f64).unwrap_or(1.0);
                    Some(ColorPin { pos: Vec2D::new(x, y), color, radius, strength })
                })
                .collect()
        })
        .unwrap_or_default();
    if pins.is_empty() {
        pins = vec![
            ColorPin { pos: Vec2D::new(32.0, 32.0), color: Rgba8::new(255, 80, 120, 255), radius: 120.0, strength: 1.0 },
            ColorPin { pos: Vec2D::new(220.0, 220.0), color: Rgba8::new(50, 160, 255, 255), radius: 120.0, strength: 1.0 },
        ];
    }
    let grad = FreeformGradient { pins, smoothness: f64_param(p, "smoothness", 2.0) };
    let (w, h, rgba) = grad.render_preview_rgba(bounds, pw, ph);
    let center = grad.sample_xy(bounds.center());
    json!({
        "mode": "freeform",
        "pinCount": grad.pins.len(),
        "centerColor": center.to_hex(),
        "previewWidth": w,
        "previewHeight": h,
        "previewBytes": rgba.len(),
    })
}

fn run_mesh_gradient(p: &Value) -> Result<(Value, bool), String> {
    let bounds = parse_rect(p.get("bounds"), Rect2D::new(0.0, 0.0, 256.0, 256.0));
    let pw = usize_param(p, "previewWidth", 16).clamp(2, 128) as u32;
    let ph = usize_param(p, "previewHeight", 16).clamp(2, 128) as u32;
    if p.get("mode").and_then(Value::as_str) == Some("freeform") {
        return Ok((run_freeform_gradient_cmd(p, bounds, pw, ph), false));
    }

    let rows = usize_param(p, "rows", 3);
    let cols = usize_param(p, "cols", 3);
    let mut corners = [
        Rgba8::new(255, 92, 120, 255),
        Rgba8::new(255, 200, 72, 255),
        Rgba8::new(72, 118, 255, 255),
        Rgba8::new(40, 224, 180, 255),
    ];
    if let Some(arr) = p.get("corners").and_then(Value::as_array) {
        for (i, v) in arr.iter().take(4).enumerate() {
            if let Some(c) = v.as_str().and_then(Rgba8::from_hex) {
                corners[i] = c;
            }
        }
    }
    let mesh = MeshGradient::from_corners(bounds, rows, cols, corners);
    let (w, h, rgba) = mesh.render_preview_rgba(pw, ph);
    let (_, center) = mesh.sample_uv(0.5, 0.5);
    Ok((
        json!({
            "mode": "mesh",
            "rows": mesh.rows,
            "cols": mesh.cols,
            "vertexCount": mesh.vertices.len(),
            "centerColor": center.to_hex(),
            "previewWidth": w,
            "previewHeight": h,
            "previewBytes": rgba.len(),
        }),
        false,
    ))
}

fn run_symmetry_pattern(doc: &mut Document, p: &Value) -> Result<(Value, bool), String> {
    let mut polys = parse_polygons(p.get("polygons"));
    if polys.is_empty() {
        polys = vec![vec![Vec2D::new(20.0, 10.0), Vec2D::new(60.0, 20.0), Vec2D::new(40.0, 50.0)]];
    }
    let fill = color_param(p, "color", Rgba8::new(124, 92, 255, 255));
    let mode = p.get("mode").and_then(Value::as_str).unwrap_or("symmetry");

    if mode == "pattern" {
        let layout = match p.get("layout").and_then(Value::as_str).unwrap_or("grid") {
            "brickRow" => PatternLayout::BrickRow { offset_ratio: f64_param(p, "offsetRatio", 0.5) },
            "brickColumn" => PatternLayout::BrickColumn { offset_ratio: f64_param(p, "offsetRatio", 0.5) },
            "hexRow" => PatternLayout::HexRow,
            "hexColumn" => PatternLayout::HexColumn,
            _ => PatternLayout::Grid,
        };
        let cfg = PatternConfig {
            tile_width: f64_param(p, "tileWidth", 64.0),
            tile_height: f64_param(p, "tileHeight", 64.0),
            cols: usize_param(p, "cols", 4),
            rows: usize_param(p, "rows", 4),
            layout,
            scale: f64_param(p, "scale", 1.0),
            rotation_deg: f64_param(p, "rotation", 0.0),
        };
        let pat = generate_pattern(&polys, &cfg, p.get("patternId").and_then(Value::as_str).unwrap_or("cocut-pat"));
        let mut group_id = None;
        let mut mutated = false;
        if bool_param(p, "insertIntoDoc", true) {
            let styled: Vec<StyledPolygon> = pat
                .instances
                .iter()
                .map(|poly| StyledPolygon { points: poly.clone(), closed: true, fill: Some(fill), stroke: None })
                .collect();
            group_id = append_styled_group_to_doc(doc, "Seamless Pattern", &styled).map(|id| id.0);
            mutated = group_id.is_some();
        }
        return Ok((
            json!({
                "mode": "pattern",
                "transformCount": pat.transforms.len(),
                "instanceCount": pat.instances.len(),
                "svgPatternDef": pat.svg_pattern_def,
                "groupId": group_id,
            }),
            mutated,
        ));
    }

    let cfg = SymmetryConfig {
        center: parse_point(p.get("center").unwrap_or(&Value::Null)).unwrap_or(Vec2D::new(200.0, 200.0)),
        axes: usize_param(p, "axes", 6).clamp(1, 16) as u32,
        kaleidoscope: bool_param(p, "kaleidoscope", true),
        rotation_deg: f64_param(p, "rotation", 0.0),
    };
    let out = apply_symmetry(&polys, &cfg);
    let svg_paths: Vec<String> = out.iter().map(|poly| polygon_to_svg_d(poly, true)).collect();
    let mut group_id = None;
    let mut mutated = false;
    if bool_param(p, "insertIntoDoc", true) {
        let styled: Vec<StyledPolygon> = out
            .iter()
            .map(|poly| StyledPolygon { points: poly.clone(), closed: true, fill: Some(fill), stroke: None })
            .collect();
        group_id = append_styled_group_to_doc(doc, "Symmetry Repeat", &styled).map(|id| id.0);
        mutated = group_id.is_some();
    }
    Ok((
        json!({
            "mode": "symmetry",
            "axes": cfg.axes,
            "kaleidoscope": cfg.kaleidoscope,
            "instanceCount": out.len(),
            "svgPaths": svg_paths,
            "groupId": group_id,
        }),
        mutated,
    ))
}

fn run_envelope_warp(doc: &mut Document, p: &Value) -> Result<(Value, bool), String> {
    let mut polys = parse_polygons(p.get("polygons"));
    if polys.is_empty() {
        polys = vec![default_square(40.0, 80.0, 200.0)];
    }
    let axes = VariableFontAxes {
        weight: f64_param(p, "weight", 400.0),
        width: f64_param(p, "width", 100.0),
        slant: f64_param(p, "slant", 0.0),
        optical_size: f64_param(p, "opticalSize", 14.0),
    };
    let bend = f64_param(p, "bend", 0.35);
    let preset = match p.get("preset").and_then(Value::as_str).unwrap_or("arc") {
        "flag" => EnvelopePreset::Flag { amplitude: bend, cycles: f64_param(p, "cycles", 1.0) },
        "wave" => EnvelopePreset::Wave { amplitude: bend, cycles: f64_param(p, "cycles", 1.5) },
        "bulge" => EnvelopePreset::Bulge { bend },
        "fish" => EnvelopePreset::Fish { bend },
        "perspectiveQuad" => {
            let quad = parse_polyline(p.get("quad"));
            if quad.len() >= 4 {
                EnvelopePreset::PerspectiveQuad { top_left: quad[0], top_right: quad[1], bottom_right: quad[2], bottom_left: quad[3] }
            } else {
                EnvelopePreset::PerspectiveQuad {
                    top_left: Vec2D::new(60.0, 40.0),
                    top_right: Vec2D::new(220.0, 60.0),
                    bottom_right: Vec2D::new(260.0, 240.0),
                    bottom_left: Vec2D::new(20.0, 220.0),
                }
            }
        }
        _ => EnvelopePreset::Arc { bend },
    };
    let cfg = EnvelopeWarpConfig {
        preset,
        horizontal_distortion: f64_param(p, "horizontalDistortion", 0.0),
        vertical_distortion: f64_param(p, "verticalDistortion", 0.0),
        subdivide_steps: usize_param(p, "subdivideSteps", 6),
    };
    let res = warp_polygons(&polys, axes, &cfg, bool_param(p, "closed", true));
    let mut group_id = None;
    let mut mutated = false;
    if bool_param(p, "insertIntoDoc", true) {
        let fill = color_param(p, "color", Rgba8::new(235, 235, 245, 255));
        let styled: Vec<StyledPolygon> = res
            .polygons
            .iter()
            .map(|poly| StyledPolygon { points: poly.clone(), closed: true, fill: Some(fill), stroke: None })
            .collect();
        group_id = append_styled_group_to_doc(doc, "Envelope Warp", &styled).map(|id| id.0);
        mutated = group_id.is_some();
    }
    Ok((
        json!({
            "polygonCount": res.polygons.len(),
            "bounds": res.bounds,
            "svgPaths": res.svg_paths,
            "groupId": group_id,
        }),
        mutated,
    ))
}

fn run_harmony_recolor(doc: &mut Document, p: &Value) -> Result<(Value, bool), String> {
    let seed = color_param(p, "seed", Rgba8::new(59, 130, 246, 255));
    let rule = match p.get("rule").and_then(Value::as_str).unwrap_or("triadic") {
        "complementary" => HarmonyRule::Complementary,
        "analogous" => HarmonyRule::Analogous,
        "splitComplementary" => HarmonyRule::SplitComplementary,
        "tetradic" => HarmonyRule::Tetradic,
        "monochromatic" => HarmonyRule::Monochromatic,
        _ => HarmonyRule::Triadic,
    };
    let space = match p.get("space").and_then(Value::as_str).unwrap_or("oklch") {
        "hsl" => HarmonySpace::Hsl,
        _ => HarmonySpace::Oklch,
    };
    let palette = generate_harmony(seed, rule, space, f64_param(p, "spread", 30.0));
    let target_colors: Vec<Rgba8> = palette.swatches.iter().map(|s| s.color).collect();
    let preserve_luma = bool_param(p, "preserveLuminance", true);
    let strength = f64_param(p, "strength", 1.0);

    let input_colors: Vec<Rgba8> = p
        .get("colors")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(|v| v.as_str().and_then(Rgba8::from_hex)).collect())
        .unwrap_or_default();
    let recolored: Vec<String> = recolor_illustration(&input_colors, &target_colors, preserve_luma, strength)
        .into_iter()
        .map(Rgba8::to_hex)
        .collect();

    let mut doc_paints_recolored = 0usize;
    if bool_param(p, "applyToDoc", true) {
        doc_paints_recolored = recolor_document_colors(doc, &target_colors, preserve_luma, strength);
    }

    Ok((
        json!({
            "palette": palette,
            "recolored": recolored,
            "docPaintsRecolored": doc_paints_recolored,
        }),
        doc_paints_recolored > 0,
    ))
}

fn run_auto_layout(doc: &mut Document, p: &Value) -> Result<(Value, bool), String> {
    let frame: AutoLayoutFrame = if let Some(fval) = p.get("frame") {
        serde_json::from_value(fval.clone()).map_err(|e| format!("invalid autoLayout frame: {e}"))?
    } else {
        AutoLayoutFrame {
            id: "frame-1".to_owned(),
            origin: Vec2D::ZERO,
            width_mode: AxisSizing::Fixed { size: 400.0 },
            height_mode: AxisSizing::Hug,
            direction: LayoutDirection::Horizontal,
            padding: Padding::uniform(16.0),
            gap: 12.0,
            main_align: MainAlign::Start,
            cross_align: CrossAlign::Center,
            children: vec![
                AutoLayoutChild::fixed("badge", 80.0, 40.0),
                AutoLayoutChild::fill("label", 120.0, 40.0),
                AutoLayoutChild {
                    id: "cta".to_owned(),
                    constraints: Constraints::default(),
                    ..AutoLayoutChild::fixed("cta", 96.0, 40.0)
                },
            ],
        }
    };
    let solution = solve_auto_layout(&frame);
    let mut group_id = None;
    let mut mutated = false;
    if bool_param(p, "insertIntoDoc", false) {
        let mut items = Vec::with_capacity(solution.children.len() + 1);
        let fr = solution.frame_rect;
        items.push(StyledPolygon {
            points: vec![
                Vec2D::new(fr.x, fr.y),
                Vec2D::new(fr.max_x(), fr.y),
                Vec2D::new(fr.max_x(), fr.max_y()),
                Vec2D::new(fr.x, fr.max_y()),
            ],
            closed: true,
            fill: Some(Rgba8::new(34, 38, 46, 255)),
            stroke: Some((Rgba8::new(90, 100, 120, 255), 1.0)),
        });
        for ch in &solution.children {
            let r = ch.rect;
            items.push(StyledPolygon {
                points: vec![
                    Vec2D::new(r.x, r.y),
                    Vec2D::new(r.max_x(), r.y),
                    Vec2D::new(r.max_x(), r.max_y()),
                    Vec2D::new(r.x, r.max_y()),
                ],
                closed: true,
                fill: Some(Rgba8::new(72, 132, 240, 255)),
                stroke: None,
            });
        }
        group_id = append_styled_group_to_doc(doc, "Auto-Layout Frame", &items).map(|id| id.0);
        mutated = group_id.is_some();
    }

    Ok((
        json!({
            "solution": solution,
            "groupId": group_id,
        }),
        mutated,
    ))
}

fn run_component_sync(p: &Value) -> Result<(Value, bool), String> {
    let mut registry: ComponentRegistry = if let Some(rval) = p.get("registry") {
        serde_json::from_value(rval.clone()).map_err(|e| format!("invalid component registry: {e}"))?
    } else {
        default_demo_registry()
    };

    if let Some(patch_obj) = p.get("patchMaster").and_then(Value::as_object) {
        let master_id = patch_obj.get("masterId").and_then(Value::as_str).unwrap_or("");
        let node_id = patch_obj.get("nodeId").and_then(Value::as_str).unwrap_or("");
        let patch: NodePatch = patch_obj
            .get("patch")
            .cloned()
            .map(serde_json::from_value)
            .transpose()
            .map_err(|e| format!("invalid node patch: {e}"))?
            .unwrap_or_default();
        registry.patch_master_node(master_id, node_id, &patch)?;
    }

    let resolved = registry.sync_all_instances();
    Ok((
        json!({
            "masterCount": registry.masters.len(),
            "instanceCount": resolved.len(),
            "resolvedInstances": resolved,
        }),
        false,
    ))
}

fn default_demo_registry() -> ComponentRegistry {
    let mut reg = ComponentRegistry::new();
    let mut hover_axes = BTreeMap::new();
    hover_axes.insert("state".to_owned(), "hover".to_owned());
    let mut hover_patches = BTreeMap::new();
    hover_patches.insert(
        "bg".to_owned(),
        NodePatch { fill_hex: Some("#2563eb".to_owned()), ..NodePatch::default() },
    );
    reg.register_master(MasterComponent {
        id: "btn".to_owned(),
        name: "Primary Button".to_owned(),
        revision: 0,
        base_nodes: vec![
            ComponentNode {
                id: "bg".to_owned(),
                name: "Background".to_owned(),
                bounds: Rect2D::new(0.0, 0.0, 120.0, 40.0),
                fill_hex: Some("#3b82f6".to_owned()),
                stroke_hex: None,
                text: None,
                visible: true,
            },
            ComponentNode {
                id: "label".to_owned(),
                name: "Label".to_owned(),
                bounds: Rect2D::new(16.0, 10.0, 88.0, 20.0),
                fill_hex: Some("#ffffff".to_owned()),
                stroke_hex: None,
                text: Some("Click".to_owned()),
                visible: true,
            },
        ],
        variants: vec![ComponentVariant { axes: hover_axes.clone(), node_patches: hover_patches }],
    });
    let _ = reg.create_instance(ComponentInstance {
        id: "btn-1".to_owned(),
        master_id: "btn".to_owned(),
        position: Vec2D::new(20.0, 20.0),
        scale: Vec2D::new(1.0, 1.0),
        variant: hover_axes,
        overrides: BTreeMap::new(),
    });
    reg
}

fn run_halftone_engrave(doc: &mut Document, p: &Value) -> Result<(Value, bool), String> {
    let bounds = parse_rect(p.get("bounds"), Rect2D::new(0.0, 0.0, 200.0, 200.0));
    let field = match p.get("field").and_then(Value::as_str).unwrap_or("linear") {
        "radial" => LuminanceField::RadialGradient {
            center: bounds.center(),
            radius: bounds.width.max(bounds.height) * 0.55,
            inner_luma: f64_param(p, "minLuma", 0.05),
            outer_luma: f64_param(p, "maxLuma", 0.95),
        },
        _ => LuminanceField::LinearGradient {
            angle_deg: f64_param(p, "gradientAngle", 45.0),
            min_luma: f64_param(p, "minLuma", 0.05),
            max_luma: f64_param(p, "maxLuma", 0.95),
        },
    };
    let style = match p.get("style").and_then(Value::as_str).unwrap_or("circleGrid") {
        "woodcut" => HalftoneStyle::WoodcutEngraving {
            line_spacing: f64_param(p, "spacing", 10.0),
            angle_deg: f64_param(p, "angle", 15.0),
            wave_amplitude: f64_param(p, "waveAmplitude", 4.0),
            wave_freq: f64_param(p, "waveFreq", 2.0),
            min_width: f64_param(p, "minWidth", 0.6),
            max_width: f64_param(p, "maxWidth", 5.5),
            sample_step: f64_param(p, "sampleStep", 6.0),
        },
        "stipple" => HalftoneStyle::BlueNoiseStipple {
            dot_count: usize_param(p, "dotCount", 250),
            dot_radius: f64_param(p, "dotRadius", 2.0),
            seed: usize_param(p, "seed", 42) as u64,
        },
        _ => HalftoneStyle::CircleGrid {
            spacing: f64_param(p, "spacing", 14.0),
            angle_deg: f64_param(p, "angle", 30.0),
            min_radius: f64_param(p, "minRadius", 0.5),
            max_radius: f64_param(p, "maxRadius", 6.0),
            invert: bool_param(p, "invert", false),
        },
    };
    let ink_hex = p.get("ink").and_then(Value::as_str).unwrap_or("#111111");
    let res = generate_halftone(bounds, &field, style, ink_hex);

    let mut group_id = None;
    let mut mutated = false;
    if bool_param(p, "insertIntoDoc", true) && !res.ribbons.is_empty() {
        let ink = Rgba8::from_hex(ink_hex).unwrap_or(Rgba8::new(17, 17, 17, 255));
        let styled: Vec<StyledPolygon> = res
            .ribbons
            .iter()
            .map(|r| StyledPolygon { points: r.clone(), closed: true, fill: Some(ink), stroke: None })
            .collect();
        group_id = append_styled_group_to_doc(doc, "Vector Halftone", &styled).map(|id| id.0);
        mutated = group_id.is_some();
    }

    Ok((
        json!({
            "primitiveCount": res.primitive_count,
            "dotCount": res.dots.len(),
            "ribbonCount": res.ribbons.len(),
            "svgPaths": res.svg_paths,
            "svg": res.svg_document,
            "groupId": group_id,
        }),
        mutated,
    ))
}

fn run_isometric_snap(doc: &mut Document, p: &Value) -> Result<(Value, bool), String> {
    let mut polys = parse_polygons(p.get("polygons"));
    if polys.is_empty() {
        polys = vec![default_square(0.0, 0.0, 100.0)];
    }
    let mode = match p.get("mode").and_then(Value::as_str).unwrap_or("isometric") {
        "dimetric" => AxonometricMode::Dimetric { left_deg: f64_param(p, "leftDeg", 15.0), right_deg: f64_param(p, "rightDeg", 15.0) },
        "trimetric" => AxonometricMode::Trimetric {
            left_deg: f64_param(p, "leftDeg", 20.0),
            right_deg: f64_param(p, "rightDeg", 35.0),
            scale_x: f64_param(p, "scaleX", 1.0),
            scale_y: f64_param(p, "scaleY", 0.9),
            scale_z: f64_param(p, "scaleZ", 1.0),
        },
        _ => AxonometricMode::Isometric,
    };
    let plane = match p.get("plane").and_then(Value::as_str).unwrap_or("top") {
        "left" => IsoPlane::Left,
        "right" => IsoPlane::Right,
        _ => IsoPlane::Top,
    };
    let origin = parse_point(p.get("origin").unwrap_or(&Value::Null)).unwrap_or(Vec2D::ZERO);
    let unsnap = bool_param(p, "unsnap", false);

    let mapped: Vec<Vec<Vec2D>> = polys
        .iter()
        .map(|poly| {
            if unsnap {
                unsnap_polygon_from_plane(poly, mode, plane, origin).unwrap_or_else(|| poly.clone())
            } else {
                snap_polygon_to_plane(poly, mode, plane, origin)
            }
        })
        .collect();
    let svg_paths: Vec<String> = mapped.iter().map(|poly| polygon_to_svg_d(poly, true)).collect();

    let grid = if bool_param(p, "includeGrid", true) {
        let bounds = parse_rect(p.get("bounds"), Rect2D::new(0.0, 0.0, 400.0, 400.0));
        Some(generate_iso_grid(mode, bounds, f64_param(p, "spacing", 32.0), origin))
    } else {
        None
    };

    let mut group_id = None;
    let mut mutated = false;
    if bool_param(p, "insertIntoDoc", true) {
        let fill = color_param(p, "color", Rgba8::new(82, 196, 255, 255));
        let styled: Vec<StyledPolygon> = mapped
            .iter()
            .map(|poly| StyledPolygon { points: poly.clone(), closed: true, fill: Some(fill), stroke: None })
            .collect();
        group_id = append_styled_group_to_doc(doc, "Isometric Plane", &styled).map(|id| id.0);
        mutated = group_id.is_some();
    }

    Ok((
        json!({
            "polygons": mapped,
            "svgPaths": svg_paths,
            "gridLineCount": grid.as_ref().map_or(0, |g| g.lines.len()),
            "gridSvgPath": grid.map(|g| g.svg_path),
            "groupId": group_id,
        }),
        mutated,
    ))
}

fn build_taper_offset_polys(mode: &str, pts: &[Vec2D], fill: Rgba8, p: &Value) -> Vec<(Vec<Vec2D>, Rgba8)> {
    match mode {
        "corners" => {
            let radius = f64_param(p, "radius", 16.0);
            let corner_mode = match p.get("cornerStyle").and_then(Value::as_str).unwrap_or("fillet") {
                "chamfer" => CornerMode::Chamfer { distance: radius },
                "inverted" => CornerMode::InvertedFillet { radius, segments: usize_param(p, "segments", 8) },
                _ => CornerMode::Fillet { radius, segments: usize_param(p, "segments", 8) },
            };
            let per_vertex: Option<Vec<f64>> = p
                .get("radii")
                .and_then(Value::as_array)
                .map(|arr| arr.iter().filter_map(Value::as_f64).collect());
            vec![(round_polygon_corners(pts, corner_mode, per_vertex.as_deref()), fill)]
        }
        "offset" => {
            let join = match p.get("join").and_then(Value::as_str).unwrap_or("round") {
                "miter" => OffsetJoin::Miter { limit: f64_param(p, "miterLimit", 4.0) },
                "bevel" => OffsetJoin::Bevel,
                _ => OffsetJoin::Round { segments: usize_param(p, "segments", 6) },
            };
            let dists: Vec<f64> = p
                .get("distances")
                .and_then(Value::as_array)
                .map(|arr| arr.iter().filter_map(Value::as_f64).collect())
                .filter(|v: &Vec<f64>| !v.is_empty())
                .unwrap_or_else(|| vec![6.0, 14.0]);
            let specs: Vec<OffsetLayerSpec> = dists
                .into_iter()
                .enumerate()
                .map(|(i, distance)| OffsetLayerSpec {
                    distance,
                    join,
                    color: if i % 2 == 0 { Rgba8::new(255, 255, 255, 255) } else { fill },
                })
                .collect();
            stacked_offset_paths(pts, &specs).into_iter().map(|l| (l.polygon, l.color)).collect()
        }
        _ => {
            let profile = match p.get("profile").and_then(Value::as_str).unwrap_or("taperBoth") {
                "uniform" => WidthProfileKind::Uniform,
                "taperStart" => WidthProfileKind::TaperStart,
                "taperEnd" => WidthProfileKind::TaperEnd,
                "pinch" => WidthProfileKind::Pinch { min_factor: f64_param(p, "minFactor", 0.25) },
                "swell" => WidthProfileKind::Swell { max_factor: f64_param(p, "maxFactor", 2.0) },
                "calligraphy" => WidthProfileKind::Calligraphy {
                    angle_deg: f64_param(p, "angle", 45.0),
                    flatness: f64_param(p, "flatness", 0.2),
                },
                _ => WidthProfileKind::TaperBoth,
            };
            vec![(expand_tapered_stroke(pts, f64_param(p, "width", 14.0), &profile), fill)]
        }
    }
}

fn run_taper_offset_corners(doc: &mut Document, p: &Value) -> Result<(Value, bool), String> {
    let mut pts = parse_polyline(p.get("points"));
    if pts.len() < 3 {
        pts = default_square(40.0, 40.0, 120.0);
    }
    let fill = color_param(p, "color", Rgba8::new(255, 110, 64, 255));
    let mode = p.get("mode").and_then(Value::as_str).unwrap_or("taper");
    let out_polys = build_taper_offset_polys(mode, &pts, fill, p);

    let svg_paths: Vec<String> = out_polys.iter().map(|(poly, _)| polygon_to_svg_d(poly, true)).collect();
    let mut group_id = None;
    let mut mutated = false;
    if bool_param(p, "insertIntoDoc", true) {
        let styled: Vec<StyledPolygon> = out_polys
            .iter()
            .map(|(poly, col)| StyledPolygon { points: poly.clone(), closed: true, fill: Some(*col), stroke: None })
            .collect();
        group_id = append_styled_group_to_doc(doc, "Taper Offset Corners", &styled).map(|id| id.0);
        mutated = group_id.is_some();
    }

    Ok((
        json!({
            "mode": mode,
            "layerCount": out_polys.len(),
            "svgPaths": svg_paths,
            "groupId": group_id,
        }),
        mutated,
    ))
}
