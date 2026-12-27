//! CoCut CreatorPack — 8 optional modular creator side-studios in one fast Rust crate:
//! 1. `clip_finder` — Smart Clip Finder (9:16 vertical short ranking + auto-reframe)
//! 2. `screen_mockup` — Screen & Social Mockup Studio (chat, chyron, quote card, phone)
//! 3. `product_stage` — 3D Product Commercial Studio (analytic SDF ray-marcher)
//! 4. `voice_narrator` — Voice & Narrator Studio (broadcast DSP chains + timing)
//! 5. `motion_comic` — Comic & Motion-Comic Studio (panel solver + balloons + halftones)
//! 6. `music_viz` — Music Video & Lyric Visualizer (16-band DFT + impulse + lyrics)
//! 7. `script_roughcut` — Script-to-Rough-Cut Builder (take alignment + EDL + B-roll)
//! 8. `interactive_scene` — Interactive Scene Studio (hotspot FSM + JSON / HTML5 export)

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unimplemented,
        clippy::todo,
        clippy::unreachable
    )
)]

pub mod canvas;
pub mod clip_finder;
pub mod commands;
pub mod interactive_scene;
pub mod motion_comic;
pub mod music_viz;
pub mod product_stage;
pub mod screen_mockup;
pub mod script_roughcut;
pub mod ui;
pub mod voice_narrator;

pub use canvas::{RectF, RgbaImage, TextBlockSpec, parse_hex_rgb};
pub use clip_finder::{
    CaptionCue, ClipCandidate, ClipFinderConfig, CropKeyframe, EnergySample, TranscriptSegment,
    find_smart_clips, sample_transcript,
};
pub use commands::{
    CreatorPackSession, CreatorStudioKind, MockupMode, execute_studio_command,
    list_studio_commands, render_preview_rgba,
};
pub use interactive_scene::{
    HotspotAction, HotspotRect, InteractiveSceneGraph, InteractiveSceneRuntime, SceneNode,
    StateTransition, export_scene_html5, export_scene_json, validate_scene_graph,
};
pub use motion_comic::{
    BalloonKind, CameraFlightSample, ComicBalloon, ComicPageSpec, ComicPanel, PanelLayoutStyle,
    render_comic_page, sample_panel_camera, solve_comic_layout,
};
pub use music_viz::{
    CameraImpulse, ChoreographedLyric, LyricCue, MusicVizSpec, SpectrumFrame, VizStyle,
    analyze_audio_spectrum, choreograph_lyric, compute_camera_impulse, render_music_viz,
};
pub use product_stage::{CameraSweep, ProductModel, StageSpec, render_product_stage};
pub use screen_mockup::{
    ChatMessage, ChatThreadSpec, ChyronSpec, MockupTheme, PhoneMockupSpec, QuoteCardSpec,
    render_chat_thread, render_chyron, render_phone_mockup, render_quote_card,
};
pub use script_roughcut::{
    BrollMarker, EdlCut, RoughCutConfig, RoughCutPlan, ScriptTakeWord, TranscriptTake,
    build_rough_cut,
};
pub use ui::{CreatorPackAction, CreatorPackUiState, show_creatorpack_studio};
pub use voice_narrator::{
    RoomToneSpan, ScriptLineTiming, VoiceChainParams, VoicePlan, VoicePreset, VoiceProcessReport,
    calculate_script_timing, preset_params, process_voice_chain, process_voice_chain_custom,
};
