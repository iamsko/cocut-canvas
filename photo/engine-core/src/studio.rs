//! Headless Photo studio bridge for embedded host integration, live timeline rendering,
//! cross-studio RGBA round-trips, and MCP command dispatch.

use std::path::Path;

use photocraft_color::{Color, ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Layer, LayerContent, Size};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::Session;

/// Re-exported for facade crates that do not depend on `serde_json` directly.
pub type JsonValue = Value;

/// Create a blank RGBA8 document manifest JSON (with a single empty/white layer) and store any
/// generated tiles in the content-addressed studio store.
pub fn new_blank_manifest(name: &str, width: u32, height: u32, studio_dir: Option<&Path>) -> std::result::Result<Value, String> {
    let w = width.clamp(1, photocraft_format::MAX_CANVAS_SIDE);
    let h = height.clamp(1, photocraft_format::MAX_CANVAS_SIDE);
    let doc_name = if name.trim().is_empty() { "Untitled" } else { name };
    let doc = Document::with_background(doc_name, Size::new(w, h), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    save_manifest_json(&doc, studio_dir)
}

/// Serialize `doc` into its `.pcraft` manifest JSON value while saving referenced tiles/blobs into
/// the shared content-addressed studio store (and `studio_dir` when provided).
pub fn save_manifest_json(doc: &Document, studio_dir: Option<&Path>) -> std::result::Result<Value, String> {
    photocraft_format::save_manifest_json(doc, studio_dir).map_err(|err| err.to_string())
}

/// Load a [`Document`] from a manifest JSON value.
///
/// Accepts full `.pcraft` manifests written by [`save_manifest_json`], as well as `Value::Null`
/// or minimal `{name, width, height}` envelopes created before the first edit.
pub fn load_manifest_json(manifest: &Value, studio_dir: Option<&Path>) -> std::result::Result<Document, String> {
    if manifest.is_null() || manifest.as_object().is_some_and(|obj| obj.is_empty()) {
        return Ok(Document::with_background("Untitled", Size::new(1920, 1080), ColorMode::Rgb, SampleType::U8, Color::WHITE));
    }
    if manifest.get("format_version").is_some() {
        return photocraft_format::load_manifest_json(manifest, studio_dir).map_err(|err| err.to_string());
    }
    let name = manifest.get("name").and_then(Value::as_str).filter(|s| !s.trim().is_empty()).unwrap_or("Untitled");
    let width = manifest.get("width").and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok()).unwrap_or(1920).clamp(1, photocraft_format::MAX_CANVAS_SIDE);
    let height = manifest.get("height").and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok()).unwrap_or(1080).clamp(1, photocraft_format::MAX_CANVAS_SIDE);
    Ok(Document::with_background(name, Size::new(width, height), ColorMode::Rgb, SampleType::U8, Color::WHITE))
}

/// Composite `doc` to straight-alpha RGBA8, fit inside `(max_w, max_h)` while preserving aspect
/// ratio (or full canvas size when either bound is `0`).
pub fn render_document_rgba(doc: &Document, max_w: u32, max_h: u32) -> Option<(u32, u32, Vec<u8>)> {
    let dw = doc.size.width;
    let dh = doc.size.height;
    if dw == 0 || dh == 0 {
        return None;
    }
    let (out_w, out_h) = if max_w == 0 || max_h == 0 {
        (dw, dh)
    } else {
        let scale = (f64::from(max_w) / f64::from(dw)).min(f64::from(max_h) / f64::from(dh)).min(1.0);
        (((f64::from(dw) * scale).round() as u32).clamp(1, dw), ((f64::from(dh) * scale).round() as u32).clamp(1, dh))
    };
    let img = if out_w == dw && out_h == dh {
        photocraft_compose::render(doc, doc.bounds()).to_rgba8()
    } else {
        photocraft_compose::render_reduced(doc, out_w, out_h).to_rgba8()
    };
    if img.width == 0 || img.height == 0 {
        return None;
    }
    Some((img.width, img.height, img.pixels))
}

/// Render a Photo manifest JSON directly to straight-alpha RGBA8 without opening a UI host.
pub fn render_manifest_rgba(manifest: &Value, studio_dir: Option<&Path>, max_w: u32, max_h: u32) -> Option<(u32, u32, Vec<u8>)> {
    let doc = load_manifest_json(manifest, studio_dir).ok()?;
    render_document_rgba(&doc, max_w, max_h)
}

/// Build a tiled [`Surface`] in `format` from straight-alpha RGBA8 bytes (`width * height * 4`).
pub fn surface_from_rgba8(format: PixelFormat, width: u32, height: u32, rgba: &[u8]) -> std::result::Result<Surface, String> {
    if width == 0 || height == 0 {
        return Err("RGBA image dimensions must be non-zero".into());
    }
    let expected = (width as usize).checked_mul(height as usize).and_then(|n| n.checked_mul(4)).ok_or_else(|| "RGBA image dimensions overflow".to_string())?;
    if rgba.len() != expected {
        return Err(format!("RGBA buffer length mismatch: expected {expected} bytes for {width}x{height}, got {}", rgba.len()));
    }
    let rect = Rect::from_xywh(0, 0, width, height);
    let mut surface = Surface::new(format);
    if format == PixelFormat::RGBA8 {
        surface.try_write_interleaved(rect, rgba).map_err(|err| err.to_string())?;
        return Ok(surface);
    }
    let ch = format.channels();
    let mut converted = vec![0.0f32; (width as usize) * (height as usize) * ch];
    for (idx, px) in rgba.chunks_exact(4).enumerate() {
        let src = [f32::from(px[0]) / 255.0, f32::from(px[1]) / 255.0, f32::from(px[2]) / 255.0, f32::from(px[3]) / 255.0];
        let base = idx * ch;
        if let Some(dst) = converted.get_mut(base..base + ch) {
            photocraft_raster::from_rgba_into(&format, src, dst);
        }
    }
    surface.write_region(rect, &converted);
    Ok(surface)
}

/// Add an RGBA8 raster layer to the active document in `session` (creating a matching document if
/// none is currently open), returning the new layer id.
pub fn import_rgba_layer_into_session(session: &mut Session, name: &str, width: u32, height: u32, rgba: &[u8]) -> std::result::Result<u64, String> {
    let layer_name = if name.trim().is_empty() { "Imported Image" } else { name };
    if session.active().is_none() {
        let mut doc = Document::new(layer_name, Size::new(width.max(1), height.max(1)), ColorMode::Rgb, SampleType::U8);
        let surface = surface_from_rgba8(doc.pixel_format(), width, height, rgba)?;
        let layer = Layer::new(layer_name, LayerContent::Raster(surface));
        let id = layer.id.0;
        doc.layers.push(layer);
        session.add_document(doc, None);
        return Ok(id);
    }
    let format = session.active().map(|st| st.doc.pixel_format()).unwrap_or(PixelFormat::RGBA8);
    let surface = surface_from_rgba8(format, width, height, rgba)?;
    let layer = Layer::new(layer_name, LayerContent::Raster(surface));
    let id = layer.id;
    session
        .edit("Import RGBA Layer", |doc, active| {
            doc.layers.push(layer);
            *active = Some(id);
            Ok(())
        })
        .map_err(|err| err.to_string())?;
    Ok(id.0)
}

/// Import an RGBA8 layer directly into a manifest JSON without opening a UI host.
/// Returns `(updated_manifest, new_layer_id)`.
pub fn import_rgba_layer_to_manifest(
    manifest: &Value,
    name: &str,
    width: u32,
    height: u32,
    rgba: &[u8],
    studio_dir: Option<&Path>,
) -> std::result::Result<(Value, u64), String> {
    let mut doc = if manifest.is_null() || manifest.as_object().is_some_and(|o| o.is_empty()) {
        let doc_name = if name.trim().is_empty() { "Imported Image" } else { name };
        Document::new(doc_name, Size::new(width.max(1), height.max(1)), ColorMode::Rgb, SampleType::U8)
    } else {
        load_manifest_json(manifest, studio_dir)?
    };
    let layer_name = if name.trim().is_empty() { "Imported Image" } else { name };
    let surface = surface_from_rgba8(doc.pixel_format(), width, height, rgba)?;
    let layer = Layer::new(layer_name, LayerContent::Raster(surface));
    let id = layer.id.0;
    doc.layers.push(layer);
    let saved = save_manifest_json(&doc, studio_dir)?;
    Ok((saved, id))
}

/// Export the active layer (or top-most layer if none is explicitly active) of `session` as
/// straight-alpha RGBA8 pixels at the document canvas bounds.
pub fn export_active_layer_rgba(session: &Session) -> Option<(u32, u32, Vec<u8>)> {
    let st = session.active()?;
    let layer = st.active_layer.and_then(|id| st.doc.layer(id)).or_else(|| st.doc.layers.last())?;
    export_layer_rgba_from_doc(&st.doc, layer)
}

/// Export `layer` rendered inside `doc` at document canvas bounds to straight-alpha RGBA8.
pub fn export_layer_rgba_from_doc(doc: &Document, layer: &Layer) -> Option<(u32, u32, Vec<u8>)> {
    let bounds = doc.bounds();
    if bounds.is_empty() {
        return None;
    }
    let img = photocraft_compose::render_layer_in(doc, layer, bounds).to_rgba8();
    if img.width == 0 || img.height == 0 {
        return None;
    }
    Some((img.width, img.height, img.pixels))
}

/// Export the top-most (active) layer of a manifest JSON to straight-alpha RGBA8.
pub fn export_active_layer_rgba_from_manifest(manifest: &Value, studio_dir: Option<&Path>) -> Option<(u32, u32, Vec<u8>)> {
    let doc = load_manifest_json(manifest, studio_dir).ok()?;
    let layer = doc.layers.last()?;
    export_layer_rgba_from_doc(&doc, layer)
}

/// Replace the active document in `session` without recording a local undo history step (used
/// when applying remote collaboration patches or CoCut-level undo/redo), or open `doc` if no
/// document is currently active.
pub fn replace_or_open_document(session: &mut Session, doc: Document) {
    if session.active().is_none() {
        session.add_document(doc, None);
        return;
    }
    let next_active = doc.layers.last().map(|l| l.id);
    let _ = session.edit_with("", false, |current, active| {
        let keep_active = active.filter(|id| doc.layer(*id).is_some()).or(next_active);
        *current = doc;
        *active = keep_active;
        Ok(())
    });
}

/// Execute an engine command against `manifest` in a short-lived session and return
/// `(updated_manifest, command_reply)`.
pub fn execute_manifest_command(manifest: &Value, id: &str, params: Value, studio_dir: Option<&Path>) -> std::result::Result<(Value, Value), String> {
    let mut session = Session::new();
    if !manifest.is_null() {
        let doc = load_manifest_json(manifest, studio_dir)?;
        session.add_document(doc, None);
    }
    let reply = session.execute(id, params).map_err(|err| err.to_string())?;
    let updated = match session.active() {
        Some(st) => save_manifest_json(&st.doc, studio_dir)?,
        None => Value::Null,
    };
    Ok((updated, reply))
}

/// List all registered Photo engine commands as a JSON array of descriptors for MCP discovery.
pub fn list_engine_commands() -> Value {
    let specs = crate::command_specs();
    Value::Array(
        specs
            .iter()
            .map(|spec| {
                json!({
                    "id": spec.id,
                    "label": spec.label,
                    "menu": spec.menu,
                    "shortcut": spec.shortcut,
                    "params": spec.params,
                    "journal": spec.journal,
                })
            })
            .collect(),
    )
}

/// Return every deduplicated content-addressed object path (`tiles/<hash>.zst`,
/// `blobs/<hash>.zst`) referenced by `manifest`.
pub fn collect_manifest_object_paths(manifest: &Value) -> Vec<String> {
    photocraft_format::collect_manifest_object_paths(manifest)
}

/// Flush any in-memory studio objects referenced by `manifest` to `studio_dir` on disk.
pub fn flush_studio_objects_to_dir(manifest: &Value, studio_dir: &Path) -> std::result::Result<usize, String> {
    photocraft_format::flush_studio_objects_to_dir(manifest, studio_dir).map_err(|err| err.to_string())
}

/// Release transient compositor, scratch-pool, and disk-backed studio object caches.
pub fn trim_studio_caches(studio_dir: Option<&Path>) {
    photocraft_compose::purge_effect_cache();
    photocraft_raster::scratch::release();
    photocraft_format::trim_studio_object_cache(studio_dir);
}
