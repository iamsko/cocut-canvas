//! JSON Command API and sidecar studio bridge for CoCut Layout & Deck.

use serde_json::{Value, json};

use crate::document::{LayoutDocument, PagePreset, Story, TransitionEasing, finite_or};
use crate::magic_move::{RenderOptions, interpolate_magic_move, render_deck_frame_rgba, render_page_rgba};
use crate::preflight_pdf::{PdfExportOptions, export_page_svg, export_pdf_bytes, run_preflight};
use crate::text_flow::flow_story_across_frames;
use crate::video_bridge::{VideoExportConfig, build_video_timeline_plan};

/// Return canonical command descriptors exposed to CoCut core, MCP, and `cocut-mod-layout`.
pub fn list_engine_commands() -> Value {
    json!({
        "commands": [
            {
                "id": "layout.newDocument",
                "label": "New Layout / Deck Document",
                "params": "{ title?: string, preset?: string, sampleDeck?: bool }",
                "journal": true
            },
            {
                "id": "layout.applyMaster",
                "label": "Apply Master Page",
                "params": "{ pageIndex: number, masterId: string | null }",
                "journal": true
            },
            {
                "id": "layout.flowTextStory",
                "label": "Flow Linked Text Story",
                "params": "{ storyId: string, text?: string, paragraphStyleId?: string, linkedFrameIds?: string[] }",
                "journal": true
            },
            {
                "id": "layout.addSlide",
                "label": "Add Page / Slide",
                "params": "{ name?: string, title?: string, speakerNotes?: string, masterId?: string }",
                "journal": true
            },
            {
                "id": "layout.renderMagicMove",
                "label": "Render Magic Move Morph Frame",
                "params": "{ fromPage: number, toPage: number, t: number, easing?: string, maxWidth?: number, maxHeight?: number, lowSpec?: bool }",
                "journal": false
            },
            {
                "id": "layout.runPreflight",
                "label": "Run Print Preflight Audit",
                "params": "{}",
                "journal": false
            },
            {
                "id": "layout.exportPdf",
                "label": "Export Vector PDF 1.4",
                "params": "{ includeBleed?: bool, includeCropMarks?: bool }",
                "journal": false
            },
            {
                "id": "layout.exportVideoTimelinePlan",
                "label": "Export Narrated Video Timeline Plan",
                "params": "{ fps?: number, width?: number, height?: number, wordsPerMinute?: number, voiceProfile?: string }",
                "journal": false
            },
            {
                "id": "layout.exportSvg",
                "label": "Export Page Vector SVG",
                "params": "{ pageIndex?: number }",
                "journal": false
            }
        ]
    })
}

/// Create a fresh serialized [`LayoutDocument`] JSON value.
pub fn new_doc_json(title: &str, preset: PagePreset) -> Value {
    let doc = LayoutDocument::new(title, preset);
    document_to_json(&doc)
}

/// Deserialize a [`LayoutDocument`] from JSON.
pub fn document_from_json(value: &Value) -> Result<LayoutDocument, String> {
    serde_json::from_value(value.clone()).map_err(|e| format!("invalid layout document JSON: {e}"))
}

/// Serialize a [`LayoutDocument`] into JSON.
pub fn document_to_json(doc: &LayoutDocument) -> Value {
    serde_json::to_value(doc).unwrap_or(Value::Null)
}

/// Render a page of a serialized [`LayoutDocument`] into straight-alpha RGBA8 pixels.
pub fn render_doc_page_rgba(
    doc_json: &Value,
    page_index: usize,
    max_width: u32,
    max_height: u32,
    low_spec: bool,
) -> Option<(u32, u32, Vec<u8>)> {
    let doc = document_from_json(doc_json).ok()?;
    let safe_idx = if doc.pages.is_empty() { return None } else { page_index.min(doc.pages.len() - 1) };
    let rendered = render_page_rgba(&doc, safe_idx, RenderOptions { max_width, max_height, low_spec }).ok()?;
    Some((rendered.width, rendered.height, rendered.pixels))
}

/// Export a serialized [`LayoutDocument`] as binary PDF 1.4 bytes.
pub fn export_doc_pdf_bytes(doc_json: &Value, options: &PdfExportOptions) -> Result<Vec<u8>, String> {
    let doc = document_from_json(doc_json)?;
    export_pdf_bytes(&doc, options)
}

/// Export a single page of a serialized [`LayoutDocument`] as SVG text.
pub fn export_doc_page_svg(doc_json: &Value, page_index: usize) -> Result<String, String> {
    let doc = document_from_json(doc_json)?;
    export_page_svg(&doc, page_index)
}

/// Execute a `layout.*` command against a mutable JSON document and return structured JSON output.
pub fn execute_doc_command(doc_json: &mut Value, command: &str, params: Value) -> Result<Value, String> {
    if command == "layout.newDocument" {
        return cmd_new_document(doc_json, &params);
    }

    let mut doc = document_from_json(doc_json)?;
    let result = match command {
        "layout.applyMaster" => cmd_apply_master(&mut doc, &params)?,
        "layout.flowTextStory" => cmd_flow_text_story(&mut doc, &params)?,
        "layout.addSlide" => cmd_add_slide(&mut doc, &params),
        "layout.renderMagicMove" => cmd_render_magic_move(&doc, &params)?,
        "layout.runPreflight" => cmd_run_preflight(&doc),
        "layout.exportPdf" => cmd_export_pdf(&doc, &params)?,
        "layout.exportVideoTimelinePlan" => cmd_export_video_plan(&doc, &params),
        "layout.exportSvg" => cmd_export_svg(&doc, &params)?,
        other => return Err(format!("unknown layout command `{other}`")),
    };
    *doc_json = document_to_json(&doc);
    Ok(result)
}

fn cmd_new_document(doc_json: &mut Value, params: &Value) -> Result<Value, String> {
    let title = params.get("title").and_then(Value::as_str).unwrap_or("Untitled Layout");
    let sample_deck = params.get("sampleDeck").and_then(Value::as_bool).unwrap_or(false);
    let doc = if sample_deck {
        LayoutDocument::sample_pitch_deck(title)
    } else {
        let preset = params
            .get("preset")
            .and_then(Value::as_str)
            .and_then(PagePreset::from_name)
            .unwrap_or(PagePreset::A4Portrait);
        LayoutDocument::new(title, preset)
    };
    let page_count = doc.pages.len();
    let master_count = doc.masters.len();
    *doc_json = document_to_json(&doc);
    Ok(json!({
        "title": doc.title,
        "preset": doc.preset,
        "pageCount": page_count,
        "masterCount": master_count
    }))
}

fn cmd_apply_master(doc: &mut LayoutDocument, params: &Value) -> Result<Value, String> {
    let page_index = params.get("pageIndex").and_then(Value::as_u64).unwrap_or(0) as usize;
    let master_id = params.get("masterId").and_then(Value::as_str);
    doc.apply_master(page_index, master_id)?;
    Ok(json!({
        "pageIndex": page_index,
        "masterId": master_id
    }))
}

fn cmd_flow_text_story(doc: &mut LayoutDocument, params: &Value) -> Result<Value, String> {
    let story_id = params.get("storyId").and_then(Value::as_str).unwrap_or("story-main");
    let new_text = params.get("text").and_then(Value::as_str);
    let style_id = params.get("paragraphStyleId").and_then(Value::as_str);
    let linked_ids: Option<Vec<String>> = params.get("linkedFrameIds").and_then(Value::as_array).map(|arr| {
        arr.iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    });

    if let Some(existing) = doc.stories.iter_mut().find(|s| s.id == story_id) {
        if let Some(txt) = new_text {
            existing.text = txt.to_owned();
        }
        if let Some(st) = style_id {
            existing.paragraph_style_id = st.to_owned();
        }
        if let Some(links) = linked_ids {
            existing.linked_frame_ids = links;
        }
    } else {
        doc.stories.push(Story {
            id: story_id.to_owned(),
            name: story_id.to_owned(),
            text: new_text.unwrap_or_default().to_owned(),
            paragraph_style_id: style_id.unwrap_or("style-body").to_owned(),
            linked_frame_ids: linked_ids.unwrap_or_default(),
        });
    }

    let report = flow_story_across_frames(doc, story_id)?;
    serde_json::to_value(&report).map_err(|e| format!("failed to serialize story flow report: {e}"))
}

fn cmd_add_slide(doc: &mut LayoutDocument, params: &Value) -> Value {
    let next_num = doc.pages.len() + 1;
    let default_name = format!("Slide {next_num}");
    let name = params.get("name").and_then(Value::as_str).unwrap_or(&default_name);
    let title = params.get("title").and_then(Value::as_str);
    let notes = params.get("speakerNotes").and_then(Value::as_str);
    let master_id = params.get("masterId").and_then(Value::as_str);

    let index = doc.add_slide(name, title, notes, master_id);
    json!({
        "pageIndex": index,
        "pageId": doc.pages.get(index).map(|p| p.id.as_str()).unwrap_or(""),
        "totalPages": doc.pages.len()
    })
}

fn cmd_render_magic_move(doc: &LayoutDocument, params: &Value) -> Result<Value, String> {
    let from_page = params.get("fromPage").and_then(Value::as_u64).unwrap_or(0) as usize;
    let to_page = params.get("toPage").and_then(Value::as_u64).unwrap_or(1) as usize;
    let t = params.get("t").and_then(Value::as_f64).map_or(0.5_f32, |v| finite_or(v as f32, 0.5));
    let easing = parse_easing(params.get("easing").and_then(Value::as_str));
    let max_width = params.get("maxWidth").and_then(Value::as_u64).unwrap_or(640) as u32;
    let max_height = params.get("maxHeight").and_then(Value::as_u64).unwrap_or(360) as u32;
    let low_spec = params.get("lowSpec").and_then(Value::as_bool).unwrap_or(true);

    let frame = interpolate_magic_move(doc, from_page, to_page, t, easing)?;
    let rendered = render_deck_frame_rgba(doc, &frame, RenderOptions { max_width, max_height, low_spec });

    Ok(json!({
        "width": rendered.width,
        "height": rendered.height,
        "byteLen": rendered.pixels.len(),
        "tRaw": frame.t_raw,
        "tEased": frame.t_eased,
        "matchedCount": frame.matched_count,
        "enteringCount": frame.entering_count,
        "exitingCount": frame.exiting_count,
        "frameCount": frame.frames.len()
    }))
}

fn cmd_run_preflight(doc: &LayoutDocument) -> Value {
    let report = run_preflight(doc);
    serde_json::to_value(&report).unwrap_or(Value::Null)
}

fn cmd_export_pdf(doc: &LayoutDocument, params: &Value) -> Result<Value, String> {
    let mut opts = PdfExportOptions::default();
    if let Some(bleed) = params.get("includeBleed").and_then(Value::as_bool) {
        opts.include_bleed = bleed;
    }
    if let Some(marks) = params.get("includeCropMarks").and_then(Value::as_bool) {
        opts.include_crop_marks = marks;
    }
    let bytes = export_pdf_bytes(doc, &opts)?;
    let header_valid = bytes.starts_with(b"%PDF-1.4");
    let eof_valid = bytes.ends_with(b"%%EOF\n");
    Ok(json!({
        "pageCount": doc.pages.len(),
        "byteLen": bytes.len(),
        "headerValid": header_valid,
        "eofValid": eof_valid,
        "includeBleed": opts.include_bleed,
        "includeCropMarks": opts.include_crop_marks
    }))
}

fn cmd_export_video_plan(doc: &LayoutDocument, params: &Value) -> Value {
    let mut cfg = VideoExportConfig::default();
    if let Some(fps) = params.get("fps").and_then(Value::as_u64) {
        cfg.fps = fps as u32;
    }
    if let Some(w) = params.get("width").and_then(Value::as_u64) {
        cfg.width = w as u32;
    }
    if let Some(h) = params.get("height").and_then(Value::as_u64) {
        cfg.height = h as u32;
    }
    if let Some(wpm) = params.get("wordsPerMinute").and_then(Value::as_f64) {
        cfg.words_per_minute = finite_or(wpm as f32, 145.0);
    }
    if let Some(vp) = params.get("voiceProfile").and_then(Value::as_str) {
        cfg.voice_profile = vp.to_owned();
    }
    let plan = build_video_timeline_plan(doc, &cfg);
    serde_json::to_value(&plan).unwrap_or(Value::Null)
}

fn cmd_export_svg(doc: &LayoutDocument, params: &Value) -> Result<Value, String> {
    let page_index = params.get("pageIndex").and_then(Value::as_u64).unwrap_or(0) as usize;
    let svg = export_page_svg(doc, page_index)?;
    Ok(json!({
        "pageIndex": page_index,
        "byteLen": svg.len(),
        "svg": svg
    }))
}

fn parse_easing(raw: Option<&str>) -> TransitionEasing {
    match raw.unwrap_or("ease_in_out_cubic").to_ascii_lowercase().as_str() {
        "linear" => TransitionEasing::Linear,
        "smooth_step" | "smoothstep" => TransitionEasing::SmoothStep,
        "ease_out_quart" | "quart" => TransitionEasing::EaseOutQuart,
        _ => TransitionEasing::EaseInOutCubic,
    }
}
