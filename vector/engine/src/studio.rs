//! Headless Vector studio integration helpers for CoCut's engine, live timeline sources,
//! cross-studio workflows (Photo->Vector tracing, Vector->Motion 3D SVG handoff) and MCP.

use std::sync::Arc;

use serde_json::{Value, json};
use vectorcraft_color::{Color, Paint};
use vectorcraft_doc::{Appearance, AppearanceItem, Document, FillLayer, LayerColor, LineCap, LineJoin, Node, StrokeLayer};
use vectorcraft_render::{AntiAlias, RenderOptions, Renderer, raster_size};
use vectorcraft_svg::ExportOptions;
use vectorcraft_trace::{Mode as TraceMode, Palette as TracePalette, Raster as TraceRaster, TraceParams};

use crate::Session;

/// Default canvas dimensions (points) when deserializing an empty/null envelope.
const DEFAULT_WIDTH: f64 = 1080.0;
const DEFAULT_HEIGHT: f64 = 1080.0;

/// Maximum anchor count produced by one-click Photo->Vector tracing so weak laptops stay responsive.
const STUDIO_TRACE_MAX_ANCHORS: usize = 1_000_000;

/// Create a fresh vector document with one artboard of `width` x `height` points and return its
/// JSON representation matching `cocut_project::VectorDocEnvelope::doc`.
pub fn new_doc_json(name: &str, width: f64, height: f64) -> Value {
    let doc = new_document(name, width, height);
    document_to_json(&doc)
}

/// Construct a clean `Document` titled `name` with one artboard of `(width, height)`.
pub fn new_document(name: &str, width: f64, height: f64) -> Document {
    let w = if width.is_finite() && width > 0.0 { width } else { DEFAULT_WIDTH };
    let h = if height.is_finite() && height > 0.0 { height } else { DEFAULT_HEIGHT };
    let mut doc = Document::new(w, h);
    if !name.trim().is_empty() {
        doc.title = name.to_owned();
    }
    doc
}

/// Serialize `doc` into the JSON form stored inside `VectorDocEnvelope::doc`.
/// Transient edit-mode working copies are stripped and embedded binary image bytes are omitted by
/// `ImageBlob`'s serde attributes.
pub fn document_to_json(doc: &Document) -> Value {
    let clean = doc.without_edit_modes();
    serde_json::to_value(clean.as_ref()).unwrap_or(Value::Null)
}

/// Deserialize a `Document` from `VectorDocEnvelope::doc`.
///
/// Accepts:
/// - `null` or `{}` -> a fresh default document (matches `VectorDocEnvelope::blank`)
/// - a native `.vectorcraft` wrapper object `{"document": {...}}`
/// - a direct serialized `vectorcraft_doc::Document` object
pub fn document_from_json(value: &Value) -> Result<Document, String> {
    if value.is_null() {
        return Ok(Document::new(DEFAULT_WIDTH, DEFAULT_HEIGHT));
    }
    if let Some(obj) = value.as_object() {
        if obj.is_empty() {
            return Ok(Document::new(DEFAULT_WIDTH, DEFAULT_HEIGHT));
        }
        if let Some(inner) = obj.get("document")
            && obj.contains_key("format")
        {
            return serde_json::from_value::<Document>(inner.clone()).map_err(|e| format!("invalid vector document: {e}"));
        }
    }
    serde_json::from_value::<Document>(value.clone()).map_err(|e| format!("invalid vector document: {e}"))
}

/// Number of artboards in a serialized vector document JSON value.
pub fn doc_artboard_count(doc: &Value) -> usize {
    document_from_json(doc).map(|d| d.artboards.len()).unwrap_or(0)
}

/// Dimensions `(width, height)` in document points of `artboard_idx` in a serialized document.
pub fn doc_artboard_size(doc: &Value, artboard_idx: usize) -> Option<(f64, f64)> {
    let parsed = document_from_json(doc).ok()?;
    let ab = parsed.artboards.get(artboard_idx)?;
    Some((ab.rect.width().abs().max(1.0), ab.rect.height().abs().max(1.0)))
}

/// Render `artboard_idx` of `doc` at `scale` pixels-per-point into straight-alpha RGBA8 pixels
/// using `renderer`. Returns `None` if the artboard index is out of range or the scale is invalid.
pub fn render_artboard_rgba_with(renderer: &mut Renderer, doc: &Document, artboard_idx: usize, scale: f64) -> Option<(u32, u32, Vec<u8>)> {
    let ab = doc.artboards.get(artboard_idx)?;
    let region = ab.rect;
    if !(scale.is_finite() && scale > 0.0) || raster_size(region, scale).is_err() {
        return None;
    }
    let filled = ab.color.is_some().then(|| doc.with_artboard_fills([artboard_idx])).flatten();
    let target = filled.as_ref().unwrap_or(doc);
    let opts = RenderOptions {
        background: None,
        skip_templates: true,
        anti_alias: AntiAlias::Art,
        ..Default::default()
    };
    let rendered = renderer.render_region_with(target, region, scale, &opts);
    Some((rendered.width, rendered.height, rendered.to_straight()))
}

/// Headless render of `artboard_idx` from a serialized `VectorDocEnvelope::doc` JSON value at
/// `scale` pixels-per-point into straight-alpha RGBA8 `(width, height, pixels)`.
pub fn render_doc_artboard_rgba(doc: &Value, artboard_idx: usize, scale: f64) -> Option<(u32, u32, Vec<u8>)> {
    let parsed = document_from_json(doc).ok()?;
    let mut renderer = Renderer::new();
    render_artboard_rgba_with(&mut renderer, &parsed, artboard_idx, scale)
}

/// Export `artboard_idx` of `doc` as standalone SVG 1.1 text suitable for Vector->Motion 3D
/// handoff (text converted to outlines for clean 3D extrusion).
pub fn export_document_artboard_svg(doc: &Document, artboard_idx: usize) -> Option<String> {
    if artboard_idx >= doc.artboards.len() {
        return None;
    }
    let opts = ExportOptions {
        artboard: Some(artboard_idx),
        artboard_title: true,
        outline_text: true,
        ..ExportOptions::default()
    };
    Some(vectorcraft_svg::export(doc, &opts))
}

/// Headless SVG export of `artboard_idx` from a serialized `VectorDocEnvelope::doc` JSON value.
pub fn export_doc_artboard_svg(doc: &Value, artboard_idx: usize) -> Option<String> {
    let parsed = document_from_json(doc).ok()?;
    export_document_artboard_svg(&parsed, artboard_idx)
}

/// Default Image Trace parameters tuned for one-click Photo->Vector conversion.
fn default_studio_trace_params() -> TraceParams {
    TraceParams {
        mode: TraceMode::Color,
        palette: TracePalette::Limited,
        colors: 16,
        paths: 60.0,
        corners: 75.0,
        noise: 4,
        ignore_white: false,
        fills: true,
        strokes: false,
        ..TraceParams::default()
    }
}

/// Downsample straight-alpha RGBA8 pixels to `(nw, nh)` using nearest-cell box sampling when an
/// input raster exceeds `vectorcraft_trace::MAX_PIXELS`.
fn downsample_rgba(rgba: &[u8], w: u32, h: u32, nw: u32, nh: u32) -> Vec<u8> {
    let mut out = vec![0u8; nw as usize * nh as usize * 4];
    for y in 0..nh {
        let sy = (u64::from(y) * u64::from(h) / u64::from(nh)).min(u64::from(h - 1)) as usize;
        for x in 0..nw {
            let sx = (u64::from(x) * u64::from(w) / u64::from(nw)).min(u64::from(w - 1)) as usize;
            let src = (sy * w as usize + sx) * 4;
            let dst = (y as usize * nw as usize + x as usize) * 4;
            if let (Some(s), Some(d)) = (rgba.get(src..src + 4), out.get_mut(dst..dst + 4)) {
                d.copy_from_slice(s);
            }
        }
    }
    out
}

/// Trace straight-alpha RGBA8 pixels (`width` x `height`) into vector paths and append them as a
/// grouped `"Traced Paths"` node in the active document of `session` (creating one if none is open).
pub fn trace_rgba_into_session(session: &mut Session, width: u32, height: u32, rgba: &[u8]) -> Result<Value, String> {
    if width == 0 || height == 0 {
        return Err("cannot trace an empty image".into());
    }
    let expected = (width as usize).checked_mul(height as usize).and_then(|n| n.checked_mul(4));
    if expected != Some(rgba.len()) {
        return Err(format!("expected {} RGBA bytes for {width}x{height}, got {}", expected.unwrap_or(0), rgba.len()));
    }
    let (tw, th) = vectorcraft_trace::fit_size(width, height, vectorcraft_trace::MAX_PIXELS);
    let raster = if (tw, th) == (width, height) {
        TraceRaster::new(width, height, rgba.to_vec())
    } else {
        TraceRaster::new(tw, th, downsample_rgba(rgba, width, height, tw, th))
    }
    .map_err(|e| e.to_string())?;

    let params = default_studio_trace_params();
    let traced = vectorcraft_trace::trace_within(&raster, &params, STUDIO_TRACE_MAX_ANCHORS).map_err(|e| e.to_string())?;
    let path_count = traced.paths.len();
    let anchor_count = traced.anchor_count();
    let color_count = traced.palette.len();

    if session.active().is_none() {
        let doc = new_document("Traced Artwork", f64::from(width), f64::from(height));
        session.add_document(doc, None);
    }

    let scale_x = f64::from(width) / f64::from(tw.max(1));
    let scale_y = f64::from(height) / f64::from(th.max(1));
    let scale_xf = if (tw, th) == (width, height) {
        None
    } else {
        Some(craft_geom::Affine::scale_non_uniform(scale_x, scale_y))
    };

    let group_id = session
        .edit("Trace Image", |doc, sel| {
            let mut children = Vec::with_capacity(traced.paths.len());
            for tp in &traced.paths {
                let path = match scale_xf {
                    Some(xf) => tp.path.transformed(xf),
                    None => tp.path.clone(),
                };
                let [r, g, b] = tp.color;
                let paint = Paint::solid(Color::rgb8(r, g, b));
                let item = match tp.stroke {
                    Some(sw) => {
                        let mut stroke = StrokeLayer::new(paint, sw * scale_x.max(scale_y));
                        stroke.cap = if tp.square_caps { LineCap::Square } else { LineCap::Round };
                        stroke.join = LineJoin::Round;
                        AppearanceItem::Stroke(stroke)
                    }
                    None => AppearanceItem::Fill(FillLayer::new(paint)),
                };
                let id = doc.alloc_id();
                let node = Node::path(id, path, Appearance { items: vec![item], ..Default::default() });
                children.push(Arc::new(node));
            }
            let gid = doc.alloc_id();
            let mut group = Node::group(gid, children);
            group.name = Some("Traced Paths".into());
            if doc.layers.is_empty() {
                let lid = doc.alloc_id();
                doc.layers.push(Arc::new(Node::layer(lid, "Layer 1", LayerColor::Preset(0))));
            }
            if let Some(layer) = doc.layers.last_mut()
                && let Some(ch) = Arc::make_mut(layer).children_mut()
            {
                ch.push(Arc::new(group));
            }
            sel.set([gid]);
            Ok(gid)
        })
        .map_err(|e| e.to_string())?;

    Ok(json!({
        "groupId": group_id.0,
        "paths": path_count,
        "anchors": anchor_count,
        "colors": color_count,
        "width": width,
        "height": height,
    }))
}

/// Headless Photo->Vector tracing: traces straight-alpha RGBA8 pixels into a brand-new
/// `VectorDocEnvelope::doc` JSON document and returns `(doc_json, trace_summary)`.
pub fn trace_rgba_to_doc(name: &str, width: u32, height: u32, rgba: &[u8]) -> Result<(Value, Value), String> {
    let mut session = Session::new();
    let doc = new_document(name, f64::from(width.max(1)), f64::from(height.max(1)));
    session.add_document(doc, None);
    let summary = trace_rgba_into_session(&mut session, width, height, rgba)?;
    let out_doc = session.active().map(|st| document_to_json(&st.doc)).unwrap_or(Value::Null);
    Ok((out_doc, summary))
}

/// Headless command execution against a serialized `VectorDocEnvelope::doc` JSON value.
/// Updates `doc` in place if the command mutated the document and returns the command result.
pub fn execute_doc_command(doc: &mut Value, id: &str, params: Value) -> Result<Value, String> {
    if let Some(res) = crate::pro_vector::try_execute_pro_vector_command(doc, id, &params)? {
        return Ok(res);
    }
    let parsed = document_from_json(doc)?;
    let mut session = Session::new();
    session.add_document(parsed, None);
    let rev_before = session.active().map(|st| st.revision).unwrap_or(0);
    let result = session.execute(id, &params).map_err(|e| e.to_string())?;
    if let Some(st) = session.active()
        && st.revision != rev_before
    {
        *doc = document_to_json(&st.doc);
    }
    Ok(result)
}

/// List all engine commands as JSON (for headless MCP `vector.commands`).
pub fn list_engine_commands() -> Value {
    let session = Session::new();
    let mut commands: Vec<Value> = session
        .commands()
        .into_iter()
        .map(|c| {
            json!({
                "id": c.id,
                "label": c.label,
                "params": c.params,
                "enabled": c.enabled,
            })
        })
        .collect();
    commands.extend(crate::pro_vector::pro_vector_command_entries());
    json!({ "commands": commands })
}

/// Trim undo history memory across open documents in `session`.
pub fn trim_session_histories(session: &mut Session) {
    session.trim_histories();
}
