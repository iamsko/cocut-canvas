//! Unified JSON Command API & preview renderer for all 8 CreatorPack side-studios.
//!
//! Commands:
//! - `creator.listStudios`
//! - `creator.clips.find`
//! - `creator.mockup.renderChat`
//! - `creator.mockup.renderChyron`
//! - `creator.mockup.renderQuote`
//! - `creator.mockup.renderPhone`
//! - `creator.stage3d.render`
//! - `creator.voice.processChain`
//! - `creator.voice.calcTiming`
//! - `creator.comic.solveLayout`
//! - `creator.comic.renderPage`
//! - `creator.music.analyze`
//! - `creator.music.renderViz`
//! - `creator.roughcut.build`
//! - `creator.interactive.step`
//! - `creator.interactive.validate`
//! - `creator.interactive.exportJson`
//! - `creator.interactive.exportHtml`

use cocut_mods::{command_descriptor_json, encode_base64};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::canvas::RgbaImage;
use crate::clip_finder::{ClipFinderConfig, EnergySample, TranscriptSegment, find_smart_clips, sample_transcript};
use crate::interactive_scene::{
    InteractiveSceneGraph, InteractiveSceneRuntime, export_scene_html5, export_scene_json, validate_scene_graph,
};
use crate::motion_comic::{ComicPageSpec, PanelLayoutStyle, render_comic_page, sample_panel_camera, solve_comic_layout};
use crate::music_viz::{MusicVizSpec, analyze_audio_spectrum, render_music_viz};
use crate::product_stage::{StageSpec, render_product_stage};
use crate::screen_mockup::{
    ChatThreadSpec, ChyronSpec, PhoneMockupSpec, QuoteCardSpec, render_chat_thread, render_chyron,
    render_phone_mockup, render_quote_card,
};
use crate::script_roughcut::{RoughCutConfig, TranscriptTake, build_rough_cut};
use crate::voice_narrator::{VoicePreset, calculate_script_timing, process_voice_chain};

/// Identifier for each of the 8 modular CreatorPack side-studios.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CreatorStudioKind {
    #[default]
    ClipFinder,
    ScreenMockup,
    ProductStage,
    VoiceNarrator,
    MotionComic,
    MusicViz,
    ScriptRoughCut,
    InteractiveScene,
}

impl CreatorStudioKind {
    pub const fn all() -> [Self; 8] {
        [
            Self::ClipFinder,
            Self::ScreenMockup,
            Self::ProductStage,
            Self::VoiceNarrator,
            Self::MotionComic,
            Self::MusicViz,
            Self::ScriptRoughCut,
            Self::InteractiveScene,
        ]
    }

    pub const fn slug(self) -> &'static str {
        match self {
            Self::ClipFinder => "clip-finder",
            Self::ScreenMockup => "screen-mockup",
            Self::ProductStage => "product-stage",
            Self::VoiceNarrator => "voice-narrator",
            Self::MotionComic => "motion-comic",
            Self::MusicViz => "music-viz",
            Self::ScriptRoughCut => "script-roughcut",
            Self::InteractiveScene => "interactive-scene",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::ClipFinder => "Clip Finder",
            Self::ScreenMockup => "Mockups",
            Self::ProductStage => "3D Stage",
            Self::VoiceNarrator => "Voice",
            Self::MotionComic => "Comic",
            Self::MusicViz => "Music Viz",
            Self::ScriptRoughCut => "Rough-Cut",
            Self::InteractiveScene => "Interactive",
        }
    }

    pub const fn summary(self) -> &'static str {
        match self {
            Self::ClipFinder => "Score long transcripts & energy peaks into 9:16 shorts with auto-reframe.",
            Self::ScreenMockup => "Render anti-aliased chat threads, chyrons, quote cards, and phone mockups.",
            Self::ProductStage => "Ray-marched 3D commercial stage with glossy reflections & dual rim lights.",
            Self::VoiceNarrator => "Broadcast voice DSP chains, breath pacing, and script timing calculator.",
            Self::MotionComic => "Dynamic panel solver, halftone dots, speed-lines, balloons & 2.5D flight.",
            Self::MusicViz => "16-band audio reactive visualizers, kinetic lyrics & bass camera impulse.",
            Self::ScriptRoughCut => "Align script paragraphs across takes, strip fillers & emit EDL + B-roll.",
            Self::InteractiveScene => "Clickable hotspot state machine with standalone JSON & HTML5 export.",
        }
    }
}

/// Mockup sub-template selected inside the Screen & Social Mockup Studio UI.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MockupMode {
    #[default]
    ChatThread,
    Chyron,
    QuoteCard,
    Phone,
}

/// Persistent session document for CoCut CreatorPack.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CreatorPackSession {
    pub active_studio: CreatorStudioKind,
    pub mockup_mode: MockupMode,
    pub chat: ChatThreadSpec,
    pub chyron: ChyronSpec,
    pub quote: QuoteCardSpec,
    pub phone: PhoneMockupSpec,
    pub stage3d: StageSpec,
    pub voice_preset: VoicePreset,
    pub voice_wpm: f32,
    pub voice_script: String,
    pub comic: ComicPageSpec,
    pub music: MusicVizSpec,
    pub scene: InteractiveSceneGraph,
    #[serde(skip)]
    pub cached_preview: Option<RgbaImage>,
}

impl Default for CreatorPackSession {
    fn default() -> Self {
        Self {
            active_studio: CreatorStudioKind::ProductStage,
            mockup_mode: MockupMode::ChatThread,
            chat: ChatThreadSpec::default(),
            chyron: ChyronSpec::default(),
            quote: QuoteCardSpec::default(),
            phone: PhoneMockupSpec::default(),
            stage3d: StageSpec::default(),
            voice_preset: VoicePreset::CinemaTrailer,
            voice_wpm: 140.0,
            voice_script: "Every great film opens on a promise.\nCut the silence before the story starts.\nLet the frame breathe on the final reveal!".into(),
            comic: ComicPageSpec::default(),
            music: MusicVizSpec::default(),
            scene: InteractiveSceneGraph::default(),
            cached_preview: None,
        }
    }
}

impl CreatorPackSession {
    /// Drop cached RGBA previews when low-spec mode or `TrimCaches` runs.
    pub fn trim_caches(&mut self) {
        self.cached_preview = None;
    }
}

/// Return the JSON descriptor catalog covering all 8 CreatorPack sub-studios.
pub fn list_studio_commands() -> Value {
    json!({
        "commands": [
            command_descriptor_json("creator.listStudios", "List all 8 CreatorPack side-studios", "", false),
            command_descriptor_json("creator.clips.find", "Smart Clip Finder — rank 9:16 short windows", "segments?, energy?, config?", false),
            command_descriptor_json("creator.mockup.renderChat", "Render animated dark/light chat thread RGBA", "spec?, include_rgba_base64?", true),
            command_descriptor_json("creator.mockup.renderChyron", "Render broadcast breaking-news chyron RGBA", "spec?, include_rgba_base64?", true),
            command_descriptor_json("creator.mockup.renderQuote", "Render social quote card RGBA", "spec?, include_rgba_base64?", true),
            command_descriptor_json("creator.mockup.renderPhone", "Render bezel phone mockup RGBA", "spec?, include_rgba_base64?", true),
            command_descriptor_json("creator.stage3d.render", "Render 3D product commercial stage frame", "spec?, include_rgba_base64?", true),
            command_descriptor_json("creator.voice.processChain", "Process mono PCM through broadcast voice DSP chain", "samples, sample_rate?, preset?", false),
            command_descriptor_json("creator.voice.calcTiming", "Calculate narration script timing & breath pacing", "script?, preset?, wpm?", false),
            command_descriptor_json("creator.comic.solveLayout", "Solve multi-panel comic layout & 2.5D camera sample", "style?, panel_count?, width?, height?, gutter_px?, progress_01?", false),
            command_descriptor_json("creator.comic.renderPage", "Render comic page with halftones, speed-lines & balloons", "spec?, include_rgba_base64?", true),
            command_descriptor_json("creator.music.analyze", "Analyze 16-band spectrum & beat transient", "samples, sample_rate?, prev_bass_energy?", false),
            command_descriptor_json("creator.music.renderViz", "Render reactive music visualizer & lyric frame", "spec?, include_rgba_base64?", true),
            command_descriptor_json("creator.roughcut.build", "Align script paragraphs to takes, strip fillers & emit EDL", "script_paragraphs, takes, config?", false),
            command_descriptor_json("creator.interactive.step", "Advance interactive hotspot state machine", "graph?, hotspot_id?, click_x?, click_y?", false),
            command_descriptor_json("creator.interactive.validate", "Validate interactive scene graph integrity", "graph?", false),
            command_descriptor_json("creator.interactive.exportJson", "Export standalone interactive scene JSON", "graph?", false),
            command_descriptor_json("creator.interactive.exportHtml", "Export self-contained HTML5 interactive showcase", "graph?", false),
        ]
    })
}

/// Dispatch any `creator.*` JSON command against `session`.
pub fn execute_studio_command(
    session: &mut CreatorPackSession,
    command: &str,
    params: Value,
) -> Result<Value, String> {
    match command {
        "creator.listStudios" => Ok(cmd_list_studios()),
        "creator.clips.find" => cmd_find_clips(params),
        "creator.mockup.renderChat" => cmd_render_chat(session, params),
        "creator.mockup.renderChyron" => cmd_render_chyron(session, params),
        "creator.mockup.renderQuote" => cmd_render_quote(session, params),
        "creator.mockup.renderPhone" => cmd_render_phone(session, params),
        "creator.stage3d.render" => cmd_render_stage3d(session, params),
        "creator.voice.processChain" => cmd_voice_process(session, params),
        "creator.voice.calcTiming" => cmd_voice_timing(session, params),
        "creator.comic.solveLayout" => cmd_comic_layout(session, params),
        "creator.comic.renderPage" => cmd_comic_render(session, params),
        "creator.music.analyze" => cmd_music_analyze(params),
        "creator.music.renderViz" => cmd_music_render(session, params),
        "creator.roughcut.build" => cmd_roughcut_build(params),
        "creator.interactive.step" => cmd_interactive_step(session, params),
        "creator.interactive.validate" => cmd_interactive_validate(session, params),
        "creator.interactive.exportJson" => cmd_interactive_export_json(session, params),
        "creator.interactive.exportHtml" => cmd_interactive_export_html(session, params),
        _ => Err(format!("unknown CreatorPack command `{command}`")),
    }
}

/// Render an RGBA preview of whichever sub-studio is currently active inside `session`.
pub fn render_preview_rgba(session: &mut CreatorPackSession, max_width: u32, max_height: u32) -> (u32, u32, Vec<u8>) {
    let raw = match session.active_studio {
        CreatorStudioKind::ScreenMockup => match session.mockup_mode {
            MockupMode::ChatThread => render_chat_thread(&session.chat),
            MockupMode::Chyron => render_chyron(&session.chyron),
            MockupMode::QuoteCard => render_quote_card(&session.quote),
            MockupMode::Phone => render_phone_mockup(&session.phone),
        },
        CreatorStudioKind::ProductStage => render_product_stage(&session.stage3d),
        CreatorStudioKind::MotionComic => {
            let panels = solve_comic_layout(
                session.comic.style,
                session.comic.panel_count,
                session.comic.width,
                session.comic.height,
                session.comic.gutter_px,
            );
            render_comic_page(&session.comic, &panels)
        }
        CreatorStudioKind::MusicViz => render_music_viz(&session.music),
        CreatorStudioKind::ClipFinder => render_quote_card(&QuoteCardSpec {
            author: "Smart Clip Finder".into(),
            handle: "9:16 AUTO-REFRAME".into(),
            quote: "Top hook detected at 00:00 — energy peak + speaker pan locked.".into(),
            metric_label: "SCORE 89%".into(),
            ..QuoteCardSpec::default()
        }),
        CreatorStudioKind::VoiceNarrator => render_quote_card(&QuoteCardSpec {
            author: session.voice_preset.label().into(),
            handle: format!("{:.0} WPM", session.voice_wpm),
            quote: session.voice_script.lines().next().unwrap_or("Broadcast chain ready.").to_string(),
            metric_label: "DSP READY".into(),
            accent_rgb: [0xD4, 0x9B, 0x4B],
            ..QuoteCardSpec::default()
        }),
        CreatorStudioKind::ScriptRoughCut => render_quote_card(&QuoteCardSpec {
            author: "Script Rough-Cut".into(),
            handle: "CMX-3600 EDL".into(),
            quote: "Aligned cleanest takes, stripped fillers, and placed B-roll markers.".into(),
            metric_label: "EDL READY".into(),
            accent_rgb: [0x58, 0x94, 0x7B],
            ..QuoteCardSpec::default()
        }),
        CreatorStudioKind::InteractiveScene => render_quote_card(&QuoteCardSpec {
            author: session.scene.title.clone(),
            handle: format!("{} NODES", session.scene.nodes.len()),
            quote: session.scene.nodes.first().map_or("Interactive scene ready.", |n| n.description.as_str()).to_string(),
            metric_label: "HTML5 EXPORT".into(),
            accent_rgb: [0x7C, 0x6F, 0xD6],
            ..QuoteCardSpec::default()
        }),
    };
    let fit = raw.fit_within(max_width, max_height);
    let out = (fit.width, fit.height, fit.pixels.clone());
    session.cached_preview = Some(fit);
    out
}

fn cmd_list_studios() -> Value {
    let studios: Vec<Value> = CreatorStudioKind::all()
        .iter()
        .map(|s| json!({ "slug": s.slug(), "label": s.label(), "summary": s.summary() }))
        .collect();
    json!({ "count": studios.len(), "studios": studios })
}

fn cmd_find_clips(params: Value) -> Result<Value, String> {
    let (default_segs, default_energy) = sample_transcript();
    let segments: Vec<TranscriptSegment> = params
        .get("segments")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| format!("invalid segments: {e}"))?
        .unwrap_or(default_segs);
    let energy: Vec<EnergySample> = params
        .get("energy")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| format!("invalid energy: {e}"))?
        .unwrap_or(default_energy);
    let cfg: ClipFinderConfig = params
        .get("config")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| format!("invalid config: {e}"))?
        .unwrap_or_default();
    let clips = find_smart_clips(&segments, &energy, &cfg);
    Ok(json!({ "count": clips.len(), "clips": clips }))
}

fn image_response(img: RgbaImage, include_b64: bool) -> Value {
    let mut obj = json!({ "width": img.width, "height": img.height, "byte_len": img.pixels.len() });
    if include_b64 && let Some(map) = obj.as_object_mut() {
        map.insert("rgba_base64".into(), Value::String(encode_base64(&img.pixels)));
    }
    obj
}

fn include_b64_flag(params: &Value) -> bool {
    params.get("include_rgba_base64").and_then(Value::as_bool).unwrap_or(false)
}

fn cmd_render_chat(session: &mut CreatorPackSession, params: Value) -> Result<Value, String> {
    if let Some(raw) = params.get("spec") {
        session.chat = serde_json::from_value(raw.clone()).map_err(|e| format!("invalid chat spec: {e}"))?;
    }
    session.active_studio = CreatorStudioKind::ScreenMockup;
    session.mockup_mode = MockupMode::ChatThread;
    let img = render_chat_thread(&session.chat);
    Ok(image_response(img, include_b64_flag(&params)))
}

fn cmd_render_chyron(session: &mut CreatorPackSession, params: Value) -> Result<Value, String> {
    if let Some(raw) = params.get("spec") {
        session.chyron = serde_json::from_value(raw.clone()).map_err(|e| format!("invalid chyron spec: {e}"))?;
    }
    session.active_studio = CreatorStudioKind::ScreenMockup;
    session.mockup_mode = MockupMode::Chyron;
    let img = render_chyron(&session.chyron);
    Ok(image_response(img, include_b64_flag(&params)))
}

fn cmd_render_quote(session: &mut CreatorPackSession, params: Value) -> Result<Value, String> {
    if let Some(raw) = params.get("spec") {
        session.quote = serde_json::from_value(raw.clone()).map_err(|e| format!("invalid quote spec: {e}"))?;
    }
    session.active_studio = CreatorStudioKind::ScreenMockup;
    session.mockup_mode = MockupMode::QuoteCard;
    let img = render_quote_card(&session.quote);
    Ok(image_response(img, include_b64_flag(&params)))
}

fn cmd_render_phone(session: &mut CreatorPackSession, params: Value) -> Result<Value, String> {
    if let Some(raw) = params.get("spec") {
        session.phone = serde_json::from_value(raw.clone()).map_err(|e| format!("invalid phone spec: {e}"))?;
    }
    session.active_studio = CreatorStudioKind::ScreenMockup;
    session.mockup_mode = MockupMode::Phone;
    let img = render_phone_mockup(&session.phone);
    Ok(image_response(img, include_b64_flag(&params)))
}

fn cmd_render_stage3d(session: &mut CreatorPackSession, params: Value) -> Result<Value, String> {
    if let Some(raw) = params.get("spec") {
        session.stage3d = serde_json::from_value(raw.clone()).map_err(|e| format!("invalid stage3d spec: {e}"))?;
    }
    session.active_studio = CreatorStudioKind::ProductStage;
    let img = render_product_stage(&session.stage3d);
    Ok(image_response(img, include_b64_flag(&params)))
}

fn cmd_voice_process(session: &mut CreatorPackSession, params: Value) -> Result<Value, String> {
    let samples: Vec<f32> = params
        .get("samples")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| format!("invalid samples: {e}"))?
        .unwrap_or_else(|| vec![0.0; 256]);
    let sample_rate = params.get("sample_rate").and_then(Value::as_u64).unwrap_or(48_000) as u32;
    if let Some(raw_preset) = params.get("preset") {
        session.voice_preset = serde_json::from_value(raw_preset.clone()).map_err(|e| format!("invalid preset: {e}"))?;
    }
    let (processed, report) = process_voice_chain(&samples, sample_rate, session.voice_preset);
    Ok(json!({ "report": report, "samples": processed }))
}

fn cmd_voice_timing(session: &mut CreatorPackSession, params: Value) -> Result<Value, String> {
    if let Some(script) = params.get("script").and_then(Value::as_str) {
        session.voice_script = script.to_string();
    }
    if let Some(raw_preset) = params.get("preset") {
        session.voice_preset = serde_json::from_value(raw_preset.clone()).map_err(|e| format!("invalid preset: {e}"))?;
    }
    if let Some(wpm) = params.get("wpm").and_then(Value::as_f64) {
        session.voice_wpm = wpm as f32;
    }
    let plan = calculate_script_timing(&session.voice_script, session.voice_preset, session.voice_wpm);
    serde_json::to_value(plan).map_err(|e| e.to_string())
}

fn cmd_comic_layout(session: &mut CreatorPackSession, params: Value) -> Result<Value, String> {
    let style: PanelLayoutStyle = params
        .get("style")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| format!("invalid style: {e}"))?
        .unwrap_or(session.comic.style);
    let panel_count = params.get("panel_count").and_then(Value::as_u64).unwrap_or(session.comic.panel_count as u64) as usize;
    let width = params.get("width").and_then(Value::as_u64).unwrap_or(u64::from(session.comic.width)) as u32;
    let height = params.get("height").and_then(Value::as_u64).unwrap_or(u64::from(session.comic.height)) as u32;
    let gutter = params.get("gutter_px").and_then(Value::as_f64).unwrap_or(f64::from(session.comic.gutter_px)) as f32;
    let progress = params.get("progress_01").and_then(Value::as_f64).unwrap_or(f64::from(session.comic.camera_progress_01)) as f32;
    let panels = solve_comic_layout(style, panel_count, width, height, gutter);
    let camera = sample_panel_camera(&panels, progress, session.comic.parallax_strength);
    Ok(json!({ "panels": panels, "camera": camera }))
}

fn cmd_comic_render(session: &mut CreatorPackSession, params: Value) -> Result<Value, String> {
    if let Some(raw) = params.get("spec") {
        session.comic = serde_json::from_value(raw.clone()).map_err(|e| format!("invalid comic spec: {e}"))?;
    }
    session.active_studio = CreatorStudioKind::MotionComic;
    let panels = solve_comic_layout(
        session.comic.style,
        session.comic.panel_count,
        session.comic.width,
        session.comic.height,
        session.comic.gutter_px,
    );
    let img = render_comic_page(&session.comic, &panels);
    Ok(image_response(img, include_b64_flag(&params)))
}

fn cmd_music_analyze(params: Value) -> Result<Value, String> {
    let samples: Vec<f32> = params
        .get("samples")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| format!("invalid samples: {e}"))?
        .unwrap_or_default();
    let sample_rate = params.get("sample_rate").and_then(Value::as_u64).unwrap_or(48_000) as u32;
    let prev = params.get("prev_bass_energy").and_then(Value::as_f64).unwrap_or(0.0) as f32;
    let frame = analyze_audio_spectrum(&samples, sample_rate, prev);
    serde_json::to_value(frame).map_err(|e| e.to_string())
}

fn cmd_music_render(session: &mut CreatorPackSession, params: Value) -> Result<Value, String> {
    if let Some(raw) = params.get("spec") {
        session.music = serde_json::from_value(raw.clone()).map_err(|e| format!("invalid music spec: {e}"))?;
    }
    session.active_studio = CreatorStudioKind::MusicViz;
    let img = render_music_viz(&session.music);
    Ok(image_response(img, include_b64_flag(&params)))
}

fn cmd_roughcut_build(params: Value) -> Result<Value, String> {
    let paragraphs: Vec<String> = params
        .get("script_paragraphs")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| format!("invalid script_paragraphs: {e}"))?
        .unwrap_or_default();
    let takes: Vec<TranscriptTake> = params
        .get("takes")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| format!("invalid takes: {e}"))?
        .unwrap_or_default();
    let cfg: RoughCutConfig = params
        .get("config")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| format!("invalid config: {e}"))?
        .unwrap_or_default();
    let plan = build_rough_cut(&paragraphs, &takes, &cfg);
    serde_json::to_value(plan).map_err(|e| e.to_string())
}

fn resolve_graph(session: &mut CreatorPackSession, params: &Value) -> Result<InteractiveSceneGraph, String> {
    if let Some(raw) = params.get("graph") {
        let g: InteractiveSceneGraph = serde_json::from_value(raw.clone()).map_err(|e| format!("invalid graph: {e}"))?;
        session.scene = g.clone();
        return Ok(g);
    }
    Ok(session.scene.clone())
}

fn cmd_interactive_step(session: &mut CreatorPackSession, params: Value) -> Result<Value, String> {
    let graph = resolve_graph(session, &params)?;
    let mut runtime = InteractiveSceneRuntime::new(graph);
    let transition = if let Some(hid) = params.get("hotspot_id").and_then(Value::as_str) {
        runtime.trigger_hotspot(hid)
    } else if let (Some(x), Some(y)) = (params.get("click_x").and_then(Value::as_f64), params.get("click_y").and_then(Value::as_f64)) {
        runtime.click_at(x as f32, y as f32)
    } else {
        None
    };
    Ok(json!({ "current_node": runtime.current_node, "transition": transition, "flags": runtime.flags }))
}

fn cmd_interactive_validate(session: &mut CreatorPackSession, params: Value) -> Result<Value, String> {
    let graph = resolve_graph(session, &params)?;
    let issues = validate_scene_graph(&graph);
    Ok(json!({ "valid": issues.is_empty(), "issues": issues }))
}

fn cmd_interactive_export_json(session: &mut CreatorPackSession, params: Value) -> Result<Value, String> {
    let graph = resolve_graph(session, &params)?;
    let text = export_scene_json(&graph)?;
    Ok(json!({ "format": "json", "bytes": text.len(), "content": text }))
}

fn cmd_interactive_export_html(session: &mut CreatorPackSession, params: Value) -> Result<Value, String> {
    let graph = resolve_graph(session, &params)?;
    let html = export_scene_html5(&graph);
    Ok(json!({ "format": "html5", "bytes": html.len(), "content": html }))
}
