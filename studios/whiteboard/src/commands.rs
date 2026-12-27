//! JSON command catalog and dispatcher for CoCut Whiteboard Explainer Studio.
//!
//! Commands:
//! - `whiteboard.newBoard`
//! - `whiteboard.addStroke`
//! - `whiteboard.addDiagramNode`
//! - `whiteboard.syncToVoiceover`
//! - `whiteboard.setSurface`
//! - `whiteboard.renderFrame`
//! - `whiteboard.listSurfaces`

use std::time::Instant;

use cocut_mods::{command_descriptor_json, encode_base64};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::brushes::{BrushStyle, NibKind};
use crate::kinematics::Point2D;
use crate::planner::{
    DiagramNode, DiagramNodeKind, VoiceoverMarker, WhiteboardBoard, build_sample_explainer_board,
};
use crate::renderer::{RenderOptions, render_frame_with_options};
use crate::surfaces::{BoardSurface, all_surfaces};

/// Persistent studio document and runtime cache for CoCut Whiteboard.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WhiteboardSession {
    pub board: WhiteboardBoard,
    pub playhead_s: f32,
    pub show_stylus: bool,
    pub active_nib: NibKind,
    #[serde(skip)]
    pub last_render_ms: f32,
}

impl Default for WhiteboardSession {
    fn default() -> Self {
        let board = build_sample_explainer_board(BoardSurface::FrostedLightboardGlass);
        let playhead_s = (board.total_duration_s * 0.55).max(0.0);
        Self {
            board,
            playhead_s,
            show_stylus: true,
            active_nib: NibKind::ArchivalFountainInk,
            last_render_ms: 0.0,
        }
    }
}

impl WhiteboardSession {
    /// Trim transient caches when low-spec mode or `TrimCaches` IPC runs.
    pub fn trim_caches(&mut self) {
        self.last_render_ms = 0.0;
    }
}

/// Return the JSON descriptor catalog for all Whiteboard studio commands.
pub fn list_studio_commands() -> Value {
    json!({
        "commands": [
            command_descriptor_json(
                "whiteboard.newBoard",
                "Create New Whiteboard Explainer",
                "title?, surface?, load_sample?",
                true,
            ),
            command_descriptor_json(
                "whiteboard.addStroke",
                "Add Kinematic Hand-Drawn Stroke",
                "id?, group_id?, points, nib?, width?, color_hex?, opacity?, duration_s?, start_time_s?",
                true,
            ),
            command_descriptor_json(
                "whiteboard.addDiagramNode",
                "Add Hand-Drawn Diagram Node",
                "id?, label, x, y, width?, height?, kind?, nib?, color_hex?, start_time_s?, duration_s?",
                true,
            ),
            command_descriptor_json(
                "whiteboard.syncToVoiceover",
                "Sync Diagram Clusters to Voiceover Markers",
                "markers: [{id?, time_s, duration_s, label?}]",
                true,
            ),
            command_descriptor_json(
                "whiteboard.setSurface",
                "Set Procedural Board Surface",
                "surface, adapt_ink_contrast?",
                true,
            ),
            command_descriptor_json(
                "whiteboard.renderFrame",
                "Render Anti-Aliased RGBA Frame at Time",
                "time_s?, width?, height?, show_stylus?, include_rgba_base64?",
                false,
            ),
            command_descriptor_json(
                "whiteboard.listSurfaces",
                "List Procedural Surfaces & Nib Models",
                "",
                false,
            ),
        ]
    })
}

/// Execute one JSON command against `session`.
pub fn execute_studio_command(
    session: &mut WhiteboardSession,
    command: &str,
    params: Value,
) -> Result<Value, String> {
    match command {
        "whiteboard.newBoard" => cmd_new_board(session, &params),
        "whiteboard.addStroke" => cmd_add_stroke(session, &params),
        "whiteboard.addDiagramNode" => cmd_add_diagram_node(session, &params),
        "whiteboard.syncToVoiceover" => cmd_sync_to_voiceover(session, &params),
        "whiteboard.setSurface" => cmd_set_surface(session, &params),
        "whiteboard.renderFrame" => cmd_render_frame(session, &params),
        "whiteboard.listSurfaces" => Ok(cmd_list_surfaces()),
        other => Err(format!("unknown whiteboard command: {other}")),
    }
}

/// Render a preview RGBA8 frame clamped inside `(max_width, max_height)`.
pub fn render_preview_rgba(session: &mut WhiteboardSession, max_width: u32, max_height: u32) -> (u32, u32, Vec<u8>) {
    let w = if max_width == 0 { 640 } else { max_width.clamp(64, 1920) };
    let h = if max_height == 0 { 360 } else { max_height.clamp(64, 1080) };
    let start = Instant::now();
    let opts = RenderOptions {
        width: w,
        height: h,
        show_stylus: session.show_stylus,
        camera_override: None,
        camera_config: crate::camera::CameraConfig::default(),
    };
    let frame = render_frame_with_options(&session.board, session.playhead_s, &opts);
    session.last_render_ms = start.elapsed().as_secs_f32() * 1000.0;
    (frame.width, frame.height, frame.pixels)
}

fn cmd_new_board(session: &mut WhiteboardSession, params: &Value) -> Result<Value, String> {
    let title = params.get("title").and_then(Value::as_str).unwrap_or("Untitled Explainer");
    let surface = match params.get("surface").and_then(Value::as_str) {
        Some(raw) => BoardSurface::from_slug(raw).ok_or_else(|| format!("unknown surface: {raw}"))?,
        None => session.board.surface,
    };
    let load_sample = params.get("load_sample").and_then(Value::as_bool).unwrap_or(false);
    session.board = if load_sample {
        let mut b = build_sample_explainer_board(surface);
        b.title = title.to_string();
        b
    } else {
        WhiteboardBoard::new(title, surface)
    };
    session.playhead_s = 0.0;
    Ok(json!({
        "title": session.board.title,
        "surface": session.board.surface.slug(),
        "stroke_count": session.board.strokes.len(),
        "total_duration_s": session.board.total_duration_s,
    }))
}

fn cmd_add_stroke(session: &mut WhiteboardSession, params: &Value) -> Result<Value, String> {
    let raw_pts = params
        .get("points")
        .and_then(Value::as_array)
        .ok_or_else(|| "missing `points` array".to_string())?;
    let mut points = Vec::with_capacity(raw_pts.len());
    for entry in raw_pts {
        points.push(parse_point(entry)?);
    }
    if points.is_empty() {
        return Err("`points` array must not be empty".into());
    }

    let id = params
        .get("id")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| format!("stroke_{}", session.board.strokes.len() + 1));
    let group_id = params.get("group_id").and_then(Value::as_str).unwrap_or("manual").to_string();
    let nib = parse_nib_param(params.get("nib"), session.active_nib)?;
    let width = params.get("width").and_then(Value::as_f64).unwrap_or(3.2) as f32;
    let opacity = params.get("opacity").and_then(Value::as_f64).unwrap_or(1.0) as f32;
    let color_rgba = parse_color_rgba(params.get("color_hex"), session.board.default_ink_rgba())?;
    let duration_s = params.get("duration_s").and_then(Value::as_f64).unwrap_or(0.65) as f32;
    let seed = (session.board.strokes.len() as u64).wrapping_mul(31).wrapping_add(11);
    let brush = BrushStyle::new(nib, width, color_rgba).with_opacity(opacity).with_seed(seed);

    let start_opt = params.get("start_time_s").and_then(Value::as_f64).map(|v| v as f32);
    let added = match start_opt {
        Some(start) => session.board.insert_stroke_at(id, group_id, points, brush, start, duration_s),
        None => session.board.add_stroke(id, group_id, points, brush, duration_s),
    };
    Ok(json!({
        "id": added.id,
        "group_id": added.group_id,
        "start_time_s": added.start_time_s,
        "duration_s": added.duration_s,
        "sample_count": added.plan.samples.len(),
        "total_duration_s": session.board.total_duration_s,
    }))
}

fn cmd_add_diagram_node(session: &mut WhiteboardSession, params: &Value) -> Result<Value, String> {
    let label = params
        .get("label")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing `label` string".to_string())?;
    let x = params.get("x").and_then(Value::as_f64).ok_or_else(|| "missing `x`".to_string())? as f32;
    let y = params.get("y").and_then(Value::as_f64).ok_or_else(|| "missing `y`".to_string())? as f32;
    let width = params.get("width").and_then(Value::as_f64).unwrap_or(220.0) as f32;
    let height = params.get("height").and_then(Value::as_f64).unwrap_or(110.0) as f32;
    let id = params
        .get("id")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| format!("node_{}", session.board.nodes.len() + 1));
    let kind = match params.get("kind").and_then(Value::as_str) {
        Some(raw) => DiagramNodeKind::from_slug(raw).ok_or_else(|| format!("unknown node kind: {raw}"))?,
        None => DiagramNodeKind::RoundedCard,
    };
    let nib = parse_nib_param(params.get("nib"), session.active_nib)?;
    let color_rgba = parse_color_rgba(params.get("color_hex"), session.board.default_accent_rgba())?;
    let start_time_s = params
        .get("start_time_s")
        .and_then(Value::as_f64)
        .map(|v| v as f32)
        .unwrap_or(session.board.total_duration_s);
    let duration_s = params.get("duration_s").and_then(Value::as_f64).unwrap_or(1.4) as f32;

    let before_strokes = session.board.strokes.len();
    session.board.add_diagram_node(DiagramNode {
        id: id.clone(),
        label: label.to_string(),
        x,
        y,
        width,
        height,
        kind,
        color_rgba,
        nib,
        start_time_s,
        duration_s,
    });
    Ok(json!({
        "id": id,
        "added_strokes": session.board.strokes.len().saturating_sub(before_strokes),
        "node_count": session.board.nodes.len(),
        "total_duration_s": session.board.total_duration_s,
    }))
}

fn cmd_sync_to_voiceover(session: &mut WhiteboardSession, params: &Value) -> Result<Value, String> {
    let raw_markers = params
        .get("markers")
        .and_then(Value::as_array)
        .ok_or_else(|| "missing `markers` array".to_string())?;
    let mut markers = Vec::with_capacity(raw_markers.len());
    for (idx, m) in raw_markers.iter().enumerate() {
        let time_s = m
            .get("time_s")
            .and_then(Value::as_f64)
            .ok_or_else(|| format!("marker[{idx}] missing `time_s`"))? as f32;
        let duration_s = m.get("duration_s").and_then(Value::as_f64).unwrap_or(1.5) as f32;
        let id = m
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| format!("vo_{}", idx + 1));
        let label = m.get("label").and_then(Value::as_str).unwrap_or("").to_string();
        markers.push(VoiceoverMarker { id, time_s, duration_s, label });
    }
    session.board.sync_to_voiceover(markers);
    Ok(json!({
        "marker_count": session.board.voiceover_markers.len(),
        "total_duration_s": session.board.total_duration_s,
        "stroke_count": session.board.strokes.len(),
    }))
}

fn cmd_set_surface(session: &mut WhiteboardSession, params: &Value) -> Result<Value, String> {
    let raw = params
        .get("surface")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing `surface` string".to_string())?;
    let surface = BoardSurface::from_slug(raw).ok_or_else(|| format!("unknown surface: {raw}"))?;
    let adapt = params.get("adapt_ink_contrast").and_then(Value::as_bool).unwrap_or(true);
    session.board.set_surface(surface, adapt);
    let spec = surface.spec();
    Ok(json!({
        "surface": spec.slug,
        "name": spec.name,
        "bg_hex": spec.bg_hex,
        "is_dark": spec.is_dark,
    }))
}

fn cmd_render_frame(session: &mut WhiteboardSession, params: &Value) -> Result<Value, String> {
    let time_s = params
        .get("time_s")
        .and_then(Value::as_f64)
        .map(|v| v as f32)
        .unwrap_or(session.playhead_s);
    let width = params.get("width").and_then(Value::as_u64).unwrap_or(640) as u32;
    let height = params.get("height").and_then(Value::as_u64).unwrap_or(360) as u32;
    let show_stylus = params.get("show_stylus").and_then(Value::as_bool).unwrap_or(session.show_stylus);
    let include_b64 = params.get("include_rgba_base64").and_then(Value::as_bool).unwrap_or(false);

    let start = Instant::now();
    let opts = RenderOptions {
        width,
        height,
        show_stylus,
        camera_override: None,
        camera_config: crate::camera::CameraConfig::default(),
    };
    let frame = render_frame_with_options(&session.board, time_s, &opts);
    let render_ms = start.elapsed().as_secs_f32() * 1000.0;
    session.last_render_ms = render_ms;
    session.playhead_s = frame.time_s;

    let mut out = json!({
        "width": frame.width,
        "height": frame.height,
        "time_s": frame.time_s,
        "progress": frame.progress,
        "active_stroke_id": frame.active_stroke_id,
        "pixel_bytes": frame.pixels.len(),
        "render_ms": render_ms,
        "camera": {
            "center_x": frame.camera.center_x,
            "center_y": frame.camera.center_y,
            "zoom": frame.camera.zoom,
        }
    });
    if include_b64 && let Some(obj) = out.as_object_mut() {
        obj.insert("rgba_base64".into(), Value::String(encode_base64(&frame.pixels)));
    }
    Ok(out)
}

fn cmd_list_surfaces() -> Value {
    let surfaces: Vec<Value> = all_surfaces()
        .into_iter()
        .map(|s| {
            json!({
                "slug": s.slug,
                "name": s.name,
                "bg_hex": s.bg_hex,
                "is_dark": s.is_dark,
                "description": s.description,
            })
        })
        .collect();
    let nibs: Vec<Value> = NibKind::all()
        .into_iter()
        .map(|n| {
            json!({
                "slug": n.slug(),
                "name": n.display_name(),
                "description": n.description(),
            })
        })
        .collect();
    json!({
        "surfaces": surfaces,
        "nibs": nibs,
    })
}

fn parse_point(val: &Value) -> Result<Point2D, String> {
    if let Some(arr) = val.as_array()
        && arr.len() >= 2
        && let (Some(x), Some(y)) = (arr[0].as_f64(), arr[1].as_f64())
    {
        return Ok(Point2D::new(x as f32, y as f32));
    }
    if let (Some(x), Some(y)) = (val.get("x").and_then(Value::as_f64), val.get("y").and_then(Value::as_f64)) {
        return Ok(Point2D::new(x as f32, y as f32));
    }
    Err("each point must be [x, y] or {\"x\": ..., \"y\": ...}".into())
}

fn parse_nib_param(val: Option<&Value>, fallback: NibKind) -> Result<NibKind, String> {
    match val.and_then(Value::as_str) {
        Some(raw) => NibKind::from_slug(raw).ok_or_else(|| format!("unknown nib: {raw}")),
        None => Ok(fallback),
    }
}

fn parse_color_rgba(val: Option<&Value>, fallback: [u8; 4]) -> Result<[u8; 4], String> {
    let Some(raw) = val.and_then(Value::as_str) else {
        return Ok(fallback);
    };
    let hex = raw.trim().trim_start_matches('#');
    if !hex.is_ascii() || (hex.len() != 6 && hex.len() != 8) {
        return Err(format!("invalid hex color `{raw}` (expected #RRGGBB or #RRGGBBAA)"));
    }
    let r = u8::from_str_radix(&hex[0..2], 16).map_err(|_| format!("invalid hex color `{raw}`"))?;
    let g = u8::from_str_radix(&hex[2..4], 16).map_err(|_| format!("invalid hex color `{raw}`"))?;
    let b = u8::from_str_radix(&hex[4..6], 16).map_err(|_| format!("invalid hex color `{raw}`"))?;
    let a = if hex.len() == 8 {
        u8::from_str_radix(&hex[6..8], 16).map_err(|_| format!("invalid hex color `{raw}`"))?
    } else {
        255
    };
    Ok([r, g, b, a])
}
