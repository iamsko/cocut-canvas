//! JSON Command API and IPC preview helper for CoCut AssetVault.
//!
//! Commands:
//! - `assetvault.search`
//! - `assetvault.listCategories`
//! - `assetvault.describeAsset`
//! - `assetvault.generateRgba`
//! - `assetvault.generateSvg`
//! - `assetvault.generateFoleyWav`

use cocut_mods::{command_descriptor_json, encode_base64};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::catalog::{AssetCategory, VaultCatalog};
use crate::foley_audio::{FoleyPreset, SAMPLE_RATE_48K, encode_wav_16bit_mono, generate_foley_stem};
use crate::procedural_rgba::{OverlayParams, render_asset_rgba};
use crate::vector_svg::generate_svg_asset;

/// Persistent studio document + transient selection state for AssetVault.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AssetVaultSession {
    pub catalog: VaultCatalog,
    pub selected_id: String,
    pub search_query: String,
    pub seed: u64,
    pub intensity: f32,
    pub progress: f32,
    #[serde(skip)]
    pub last_preview_rgba: Vec<u8>,
}

impl Default for AssetVaultSession {
    fn default() -> Self {
        Self {
            catalog: VaultCatalog::builtin(),
            selected_id: "burn.16mm_amber".into(),
            search_query: String::new(),
            seed: 42,
            intensity: 0.85,
            progress: 0.45,
            last_preview_rgba: Vec::new(),
        }
    }
}

impl AssetVaultSession {
    pub fn trim_caches(&mut self) {
        self.last_preview_rgba.clear();
        self.last_preview_rgba.shrink_to_fit();
    }
}

/// Return the JSON descriptor catalog for all AssetVault studio commands.
pub fn list_studio_commands() -> Value {
    json!({
        "commands": [
            command_descriptor_json("assetvault.search", "Search Built-In Creative Assets", "query?, category?", false),
            command_descriptor_json("assetvault.listCategories", "List Asset Vault Categories", "", false),
            command_descriptor_json("assetvault.describeAsset", "Inspect Asset Entry Metadata", "id", false),
            command_descriptor_json("assetvault.generateRgba", "Generate Procedural RGBA Overlay / 3D Primitive", "id?, width?, height?, seed?, intensity?, progress?", false),
            command_descriptor_json("assetvault.generateSvg", "Generate Vector SVG Path Asset", "id", false),
            command_descriptor_json("assetvault.generateFoleyWav", "Generate 48 kHz Procedural Foley WAV", "id, seed?, duration_secs?", false),
        ]
    })
}

/// Dispatch one `assetvault.*` command against `session`.
pub fn execute_studio_command(
    session: &mut AssetVaultSession,
    command: &str,
    params: Value,
) -> Result<Value, String> {
    match command {
        "assetvault.search" => cmd_search(session, &params),
        "assetvault.listCategories" => Ok(cmd_list_categories()),
        "assetvault.describeAsset" => cmd_describe(session, &params),
        "assetvault.generateRgba" => cmd_generate_rgba(session, &params),
        "assetvault.generateSvg" => cmd_generate_svg(&params),
        "assetvault.generateFoleyWav" => cmd_generate_wav(&params),
        other => Err(format!("unknown assetvault command: `{other}`")),
    }
}

/// Render an RGBA preview for the active asset (falls back to a neutral plate for SVG/WAV items).
pub fn render_preview_rgba(
    session: &AssetVaultSession,
    max_width: u32,
    max_height: u32,
) -> (u32, u32, Vec<u8>) {
    let w = if max_width == 0 { 320 } else { max_width.clamp(32, 1280) };
    let h = if max_height == 0 { 180 } else { max_height.clamp(32, 720) };
    let params = OverlayParams {
        width: w,
        height: h,
        seed: session.seed,
        intensity: session.intensity,
        progress: session.progress,
    };
    let pixels = render_asset_rgba(&session.selected_id, &params).unwrap_or_else(|_| {
        render_asset_rgba("prim3d.studio_backdrop", &params)
            .unwrap_or_else(|_| vec![0x13u8; (w as usize) * (h as usize) * 4])
    });
    (w, h, pixels)
}

fn parse_category(raw: &str) -> Result<AssetCategory, String> {
    match raw.to_ascii_lowercase().as_str() {
        "filmburn" | "burn" | "film" => Ok(AssetCategory::FilmBurn),
        "halationgrain" | "grain" | "halation" => Ok(AssetCategory::HalationGrain),
        "archivalpaper" | "paper" => Ok(AssetCategory::ArchivalPaper),
        "motionarrow" | "arrow" | "callout" => Ok(AssetCategory::MotionArrow),
        "lowerthird" | "lower-third" => Ok(AssetCategory::LowerThird),
        "primitive3d" | "3d" => Ok(AssetCategory::Primitive3D),
        "foleystem" | "foley" | "audio" => Ok(AssetCategory::FoleyStem),
        other => Err(format!("unknown category: `{other}`")),
    }
}

fn cmd_search(session: &AssetVaultSession, params: &Value) -> Result<Value, String> {
    let query = params.get("query").and_then(Value::as_str).unwrap_or("");
    let cat = match params.get("category").and_then(Value::as_str) {
        Some(raw) if !raw.is_empty() => Some(parse_category(raw)?),
        _ => None,
    };
    let hits = session.catalog.search(query, cat);
    Ok(json!({ "count": hits.len(), "assets": hits }))
}

fn cmd_list_categories() -> Value {
    let cats: Vec<Value> = AssetCategory::all()
        .into_iter()
        .map(|c| json!({ "id": format!("{c:?}"), "label": c.label() }))
        .collect();
    json!({ "categories": cats })
}

fn cmd_describe(session: &AssetVaultSession, params: &Value) -> Result<Value, String> {
    let id = params.get("id").and_then(Value::as_str).ok_or("missing `id`")?;
    let entry = session
        .catalog
        .find(id)
        .ok_or_else(|| format!("asset `{id}` not found"))?;
    serde_json::to_value(entry).map_err(|e| e.to_string())
}

fn cmd_generate_rgba(session: &mut AssetVaultSession, params: &Value) -> Result<Value, String> {
    let id = params
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or(&session.selected_id)
        .to_string();
    let op = OverlayParams {
        width: params.get("width").and_then(Value::as_u64).unwrap_or(320) as u32,
        height: params.get("height").and_then(Value::as_u64).unwrap_or(180) as u32,
        seed: params.get("seed").and_then(Value::as_u64).unwrap_or(session.seed),
        intensity: params.get("intensity").and_then(Value::as_f64).unwrap_or(session.intensity as f64) as f32,
        progress: params.get("progress").and_then(Value::as_f64).unwrap_or(session.progress as f64) as f32,
    };
    let px = render_asset_rgba(&id, &op).map_err(|e| e.to_string())?;
    let b64 = encode_base64(&px);
    session.selected_id = id.clone();
    session.last_preview_rgba = px;
    Ok(json!({ "id": id, "width": op.width, "height": op.height, "rgba_base64": b64 }))
}

fn cmd_generate_svg(params: &Value) -> Result<Value, String> {
    let id = params.get("id").and_then(Value::as_str).ok_or("missing `id`")?;
    let svg = generate_svg_asset(id).map_err(|e| e.to_string())?;
    serde_json::to_value(svg).map_err(|e| e.to_string())
}

fn cmd_generate_wav(params: &Value) -> Result<Value, String> {
    let id = params.get("id").and_then(Value::as_str).ok_or("missing `id`")?;
    let preset = FoleyPreset::from_asset_id(id).map_err(|e| e.to_string())?;
    let seed = params.get("seed").and_then(Value::as_u64).unwrap_or(42);
    let dur = params.get("duration_secs").and_then(Value::as_f64).unwrap_or(0.9) as f32;
    let pcm = generate_foley_stem(preset, seed, dur);
    let wav = encode_wav_16bit_mono(&pcm, SAMPLE_RATE_48K);
    Ok(json!({
        "id": id,
        "sample_rate": SAMPLE_RATE_48K,
        "sample_count": pcm.len(),
        "byte_len": wav.len(),
        "wav_base64": encode_base64(&wav),
    }))
}
