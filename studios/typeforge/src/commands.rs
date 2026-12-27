//! JSON Command API and IPC preview helper for CoCut TypeForge.
//!
//! Commands:
//! - `typeforge.newFont`
//! - `typeforge.setVariableAxis`
//! - `typeforge.setGlyphContour`
//! - `typeforge.computeOpticalKerning`
//! - `typeforge.exportTtf`
//! - `typeforge.verifyTtf`
//! - `typeforge.listGlyphs`
//! - `typeforge.renderSpecimen`

use cocut_mods::{command_descriptor_json, decode_base64, encode_base64};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::glyph::{Contour, FontProject, Glyph};
use crate::interpolate::{compute_optical_kerning, materialize_instance};
use crate::render::{SpecimenConfig, render_specimen_rgba};
use crate::ttf_writer::{verify_ttf_integrity, write_ttf_bytes};

/// Persistent studio document + transient cache for TypeForge.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TypeForgeSession {
    pub project: FontProject,
    pub specimen_text: String,
    pub selected_codepoint: u32,
    #[serde(skip)]
    pub last_ttf_bytes: Vec<u8>,
}

impl Default for TypeForgeSession {
    fn default() -> Self {
        Self {
            project: FontProject::default(),
            specimen_text: "TYPEFORGE 1.0".into(),
            selected_codepoint: 'A' as u32,
            last_ttf_bytes: Vec::new(),
        }
    }
}

impl TypeForgeSession {
    pub fn trim_caches(&mut self) {
        self.last_ttf_bytes.clear();
        self.last_ttf_bytes.shrink_to_fit();
    }
}

/// Return the JSON descriptor catalog for all TypeForge studio commands.
pub fn list_studio_commands() -> Value {
    json!({
        "commands": [
            command_descriptor_json("typeforge.newFont", "New Geometric Font Project", "family_name?, specimen_text?", true),
            command_descriptor_json("typeforge.setVariableAxis", "Set Variable Weight / Slant / Tracking", "weight?, slant_deg?, tracking?", true),
            command_descriptor_json("typeforge.setGlyphContour", "Replace Glyph Contours", "codepoint, name?, advance_width?, lsb?, contours, master?", true),
            command_descriptor_json("typeforge.computeOpticalKerning", "Compute Optical Kerning Pairs", "target_gap?", true),
            command_descriptor_json("typeforge.exportTtf", "Export Binary TrueType (.ttf)", "include_base64?", false),
            command_descriptor_json("typeforge.verifyTtf", "Verify TrueType Binary Checksums", "ttf_base64?", false),
            command_descriptor_json("typeforge.listGlyphs", "List Glyph Inventory & Metrics", "", false),
            command_descriptor_json("typeforge.renderSpecimen", "Render Anti-Aliased Specimen RGBA", "text?, width?, height?, font_px?", false),
        ]
    })
}

/// Dispatch one `typeforge.*` command against `session`.
pub fn execute_studio_command(
    session: &mut TypeForgeSession,
    command: &str,
    params: Value,
) -> Result<Value, String> {
    match command {
        "typeforge.newFont" => cmd_new_font(session, &params),
        "typeforge.setVariableAxis" => cmd_set_axis(session, &params),
        "typeforge.setGlyphContour" => cmd_set_contour(session, &params),
        "typeforge.computeOpticalKerning" => cmd_kerning(session, &params),
        "typeforge.exportTtf" => cmd_export_ttf(session, &params),
        "typeforge.verifyTtf" => cmd_verify_ttf(session, &params),
        "typeforge.listGlyphs" => Ok(cmd_list_glyphs(session)),
        "typeforge.renderSpecimen" => Ok(cmd_render_specimen(session, &params)),
        other => Err(format!("unknown typeforge command: `{other}`")),
    }
}

/// Render an RGBA specimen preview clamped to `(max_width, max_height)`.
pub fn render_preview_rgba(session: &TypeForgeSession, max_width: u32, max_height: u32) -> (u32, u32, Vec<u8>) {
    let w = if max_width == 0 { 640 } else { max_width.clamp(32, 2048) };
    let h = if max_height == 0 { 200 } else { max_height.clamp(32, 1024) };
    let cfg = SpecimenConfig {
        text: session.specimen_text.clone(),
        width: w,
        height: h,
        font_px: (h as f32 * 0.42).clamp(18.0, 120.0),
        ..SpecimenConfig::default()
    };
    let pixels = render_specimen_rgba(&session.project, &cfg);
    (w, h, pixels)
}

fn cmd_new_font(session: &mut TypeForgeSession, params: &Value) -> Result<Value, String> {
    let family = params.get("family_name").and_then(Value::as_str).unwrap_or("CoCut Grotesk");
    if family.trim().is_empty() {
        return Err("family_name must not be empty".into());
    }
    session.project = FontProject::new_grotesk(family);
    if let Some(txt) = params.get("specimen_text").and_then(Value::as_str) {
        session.specimen_text = txt.to_string();
    }
    session.last_ttf_bytes.clear();
    Ok(json!({
        "family_name": session.project.meta.family_name,
        "glyph_count": session.project.light_master.glyphs.len(),
    }))
}

fn cmd_set_axis(session: &mut TypeForgeSession, params: &Value) -> Result<Value, String> {
    if let Some(w) = params.get("weight").and_then(Value::as_f64) {
        session.project.weight = (w as f32).clamp(100.0, 900.0);
    }
    if let Some(s) = params.get("slant_deg").and_then(Value::as_f64) {
        session.project.slant_deg = (s as f32).clamp(-20.0, 20.0);
    }
    if let Some(t) = params.get("tracking").and_then(Value::as_i64) {
        session.project.tracking = t.clamp(-200, 400) as i16;
    }
    session.last_ttf_bytes.clear();
    Ok(json!({
        "weight": session.project.weight,
        "slant_deg": session.project.slant_deg,
        "tracking": session.project.tracking,
    }))
}

fn cmd_set_contour(session: &mut TypeForgeSession, params: &Value) -> Result<Value, String> {
    let cp = params
        .get("codepoint")
        .and_then(Value::as_u64)
        .ok_or_else(|| "missing integer `codepoint`".to_string())? as u32;
    let contours: Vec<Contour> = params
        .get("contours")
        .ok_or_else(|| "missing `contours` array".to_string())
        .and_then(|v| serde_json::from_value(v.clone()).map_err(|e| e.to_string()))?;
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .map_or_else(|| format!("uni{cp:04X}"), str::to_string);
    let adv = params.get("advance_width").and_then(Value::as_u64).unwrap_or(560) as u16;
    let lsb = params.get("lsb").and_then(Value::as_i64).unwrap_or(48) as i16;
    let master = params.get("master").and_then(Value::as_str).unwrap_or("both");
    session.project.set_glyph(Glyph { codepoint: cp, name, contours, advance_width: adv, left_side_bearing: lsb }, master);
    session.selected_codepoint = cp;
    session.last_ttf_bytes.clear();
    Ok(json!({ "codepoint": cp, "master": master }))
}

fn cmd_kerning(session: &mut TypeForgeSession, params: &Value) -> Result<Value, String> {
    let gap = params.get("target_gap").and_then(Value::as_f64).unwrap_or(84.0) as f32;
    let inst = materialize_instance(&session.project);
    let pairs = compute_optical_kerning(&inst, gap, 720.0);
    let count = pairs.len();
    session.project.kerning = pairs;
    Ok(json!({ "pair_count": count, "target_gap": gap }))
}

fn cmd_export_ttf(session: &mut TypeForgeSession, params: &Value) -> Result<Value, String> {
    let bytes = write_ttf_bytes(&session.project).map_err(|e| e.to_string())?;
    let report = verify_ttf_integrity(&bytes).map_err(|e| e.to_string())?;
    let include_b64 = params.get("include_base64").and_then(Value::as_bool).unwrap_or(true);
    let b64 = if include_b64 { Some(encode_base64(&bytes)) } else { None };
    let byte_len = bytes.len();
    session.last_ttf_bytes = bytes;
    Ok(json!({
        "byte_len": byte_len,
        "report": report,
        "ttf_base64": b64,
    }))
}

fn cmd_verify_ttf(session: &mut TypeForgeSession, params: &Value) -> Result<Value, String> {
    let owned: Vec<u8>;
    let bytes = if let Some(b64) = params.get("ttf_base64").and_then(Value::as_str) {
        owned = decode_base64(b64).map_err(|e| e.to_string())?;
        &owned
    } else if !session.last_ttf_bytes.is_empty() {
        &session.last_ttf_bytes
    } else {
        owned = write_ttf_bytes(&session.project).map_err(|e| e.to_string())?;
        &owned
    };
    let report = verify_ttf_integrity(bytes).map_err(|e| e.to_string())?;
    serde_json::to_value(report).map_err(|e| e.to_string())
}

fn cmd_list_glyphs(session: &TypeForgeSession) -> Value {
    let list: Vec<Value> = session
        .project
        .light_master
        .glyphs
        .values()
        .map(|g| {
            json!({
                "codepoint": g.codepoint,
                "name": g.name,
                "advance_width": g.advance_width,
                "contours": g.contours.len(),
            })
        })
        .collect();
    json!({ "count": list.len(), "glyphs": list })
}

fn cmd_render_specimen(session: &TypeForgeSession, params: &Value) -> Value {
    let text = params
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or(&session.specimen_text);
    let w = params.get("width").and_then(Value::as_u64).unwrap_or(640) as u32;
    let h = params.get("height").and_then(Value::as_u64).unwrap_or(200) as u32;
    let font_px = params.get("font_px").and_then(Value::as_f64).unwrap_or(72.0) as f32;
    let cfg = SpecimenConfig { text: text.to_string(), width: w, height: h, font_px, ..SpecimenConfig::default() };
    let pixels = render_specimen_rgba(&session.project, &cfg);
    json!({ "width": w, "height": h, "rgba_base64": encode_base64(&pixels) })
}
