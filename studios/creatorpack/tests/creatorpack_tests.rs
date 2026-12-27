//! Thorough unit tests covering all 8 CreatorPack side-studios and unified JSON commands.

use cocut_creatorpack::clip_finder::{ClipFinderConfig, find_smart_clips, sample_transcript};
use cocut_creatorpack::commands::{
    CreatorPackSession, CreatorStudioKind, execute_studio_command, list_studio_commands,
    render_preview_rgba,
};
use cocut_creatorpack::interactive_scene::{
    InteractiveSceneGraph, InteractiveSceneRuntime, export_scene_html5, export_scene_json,
    validate_scene_graph,
};
use cocut_creatorpack::motion_comic::{
    ComicPageSpec, PanelLayoutStyle, render_comic_page, sample_panel_camera, solve_comic_layout,
};
use cocut_creatorpack::music_viz::{
    LyricCue, MusicVizSpec, VizStyle, analyze_audio_spectrum, choreograph_lyric,
    compute_camera_impulse, render_music_viz,
};
use cocut_creatorpack::product_stage::{CameraSweep, ProductModel, StageSpec, render_product_stage};
use cocut_creatorpack::screen_mockup::{
    ChatThreadSpec, ChyronSpec, MockupTheme, PhoneMockupSpec, QuoteCardSpec, render_chat_thread,
    render_chyron, render_phone_mockup, render_quote_card,
};
use cocut_creatorpack::script_roughcut::{
    RoughCutConfig, ScriptTakeWord, TranscriptTake, build_rough_cut,
};
use cocut_creatorpack::voice_narrator::{VoicePreset, calculate_script_timing, process_voice_chain};
use serde_json::json;

#[test]
fn clip_finder_ranks_non_overlapping_vertical_shorts() {
    let (segments, energy) = sample_transcript();
    let cfg = ClipFinderConfig { target_min_sec: 10.0, target_max_sec: 20.0, top_k: 3, ..ClipFinderConfig::default() };
    let clips = find_smart_clips(&segments, &energy, &cfg);
    assert!(!clips.is_empty());
    assert_eq!(clips[0].rank, 1);
    assert!(clips[0].total_score > 0.3 && clips[0].total_score <= 1.0);
    assert!(!clips[0].reframe_trajectory.is_empty());
    assert!(clips[0].reframe_trajectory[0].crop_w_norm < 0.5);
    assert!(!clips[0].caption_cues.is_empty());
    assert!(clips[0].caption_cues[0].is_hook);
}

#[test]
fn screen_mockups_render_all_four_formats_cleanly() {
    let chat_dark = render_chat_thread(&ChatThreadSpec { theme: MockupTheme::Dark, width: 320, height: 220, ..ChatThreadSpec::default() });
    let chat_light = render_chat_thread(&ChatThreadSpec { theme: MockupTheme::Light, width: 320, height: 220, ..ChatThreadSpec::default() });
    assert_eq!(chat_dark.pixels.len(), 320 * 220 * 4);
    assert_ne!(chat_dark.pixels, chat_light.pixels);

    let chyron = render_chyron(&ChyronSpec { width: 400, height: 140, ..ChyronSpec::default() });
    assert_eq!(chyron.pixels.len(), 400 * 140 * 4);

    let quote = render_quote_card(&QuoteCardSpec { width: 320, height: 180, ..QuoteCardSpec::default() });
    assert_eq!(quote.pixels.len(), 320 * 180 * 4);

    let phone = render_phone_mockup(&PhoneMockupSpec { width: 220, height: 340, ..PhoneMockupSpec::default() });
    assert_eq!(phone.pixels.len(), 220 * 340 * 4);
}

#[test]
fn product_stage_renders_all_models_and_sweeps() {
    let mut frames = Vec::new();
    for model in [ProductModel::Bottle, ProductModel::SmartphoneSlab, ProductModel::PackagingBox, ProductModel::Pedestal] {
        let img = render_product_stage(&StageSpec { model, sweep: CameraSweep::Orbit360, width: 96, height: 64, ..StageSpec::default() });
        assert_eq!(img.pixels.len(), 96 * 64 * 4);
        assert!(img.pixels.iter().skip(3).step_by(4).all(|&a| a == 255));
        frames.push(img.pixels);
    }
    assert_ne!(frames[0], frames[1]);
    assert_ne!(frames[1], frames[2]);
}

#[test]
fn voice_narrator_dsp_and_script_timing_work_across_presets() {
    let sr = 48_000u32;
    let input: Vec<f32> = (0..1024).map(|i| (i as f32 * 0.04).sin() * 0.65).collect();
    for preset in VoicePreset::all() {
        let (out, report) = process_voice_chain(&input, sr, preset);
        assert_eq!(out.len(), input.len());
        assert!(out.iter().all(|s| s.is_finite() && s.abs() <= 0.99));
        assert_eq!(report.preset, preset);
    }
    let plan = calculate_script_timing(
        "The city sleeps beneath neon glass.\nBut wait, why did the beacon wake up?\nEverything changes now!",
        VoicePreset::CinemaTrailer,
        0.0,
    );
    assert_eq!(plan.lines.len(), 3);
    assert!(plan.total_duration_sec > 5.0);
    assert!(!plan.room_tone_segments.is_empty());
}

#[test]
fn motion_comic_solves_layouts_camera_flight_and_renders() {
    let panels = solve_comic_layout(PanelLayoutStyle::DiagonalAction, 4, 320, 240, 8.0);
    assert_eq!(panels.len(), 4);
    assert_eq!(panels[0].polygon.len(), 4);
    let cam_a = sample_panel_camera(&panels, 0.0, 16.0);
    let cam_b = sample_panel_camera(&panels, 1.0, 16.0);
    assert_ne!(cam_a.active_panel_id, cam_b.active_panel_id);

    let img = render_comic_page(&ComicPageSpec { width: 320, height: 240, ..ComicPageSpec::default() }, &panels);
    assert_eq!(img.pixels.len(), 320 * 240 * 4);
}

#[test]
fn music_viz_detects_bass_beat_choreographs_lyrics_and_renders() {
    let sr = 48_000u32;
    let bass_wave: Vec<f32> = (0..1024).map(|i| (std::f32::consts::TAU * 70.0 * i as f32 / sr as f32).sin() * 0.9).collect();
    let frame = analyze_audio_spectrum(&bass_wave, sr, 0.05);
    assert!(frame.bass_energy > frame.high_energy);
    assert!(frame.is_beat);
    let impulse = compute_camera_impulse(&frame, 1.0);
    assert!(impulse.zoom_scale > 1.0);
    let lyric = choreograph_lyric(&[LyricCue { start_sec: 0.0, end_sec: 3.0, text: "DROP".into(), energy_accent: true }], 1.0, &frame);
    assert!(lyric.is_some());
    for style in [VizStyle::RadialRing, VizStyle::SpectrumBars, VizStyle::MirroredWaveform, VizStyle::DualPulse] {
        let img = render_music_viz(&MusicVizSpec { width: 220, height: 140, style, frame, ..MusicVizSpec::default() });
        assert_eq!(img.pixels.len(), 220 * 140 * 4);
    }
}

#[test]
fn script_roughcut_picks_cleanest_take_strips_fillers_and_emits_edl() {
    let script = vec!["[B-ROLL: studio desk] Welcome back to our modular editing workflow.".to_string()];
    let takes = vec![
        TranscriptTake {
            take_id: "t1_sloppy".into(),
            media_id: "cam_a".into(),
            text: "um uh welcome welcome back like to our modular editing workflow".into(),
            words: vec![
                ScriptTakeWord { word: "um".into(), start_sec: 0.0, end_sec: 0.3 },
                ScriptTakeWord { word: "welcome".into(), start_sec: 0.4, end_sec: 0.8 },
                ScriptTakeWord { word: "workflow".into(), start_sec: 3.2, end_sec: 3.7 },
            ],
            noise_floor_db: -32.0,
        },
        TranscriptTake {
            take_id: "t2_clean".into(),
            media_id: "cam_a".into(),
            text: "Welcome back to our modular editing workflow.".into(),
            words: vec![
                ScriptTakeWord { word: "Welcome".into(), start_sec: 10.0, end_sec: 10.4 },
                ScriptTakeWord { word: "workflow.".into(), start_sec: 12.6, end_sec: 13.1 },
            ],
            noise_floor_db: -58.0,
        },
    ];
    let plan = build_rough_cut(&script, &takes, &RoughCutConfig::default());
    assert_eq!(plan.cuts.len(), 1);
    assert_eq!(plan.cuts[0].take_id, "t2_clean");
    assert_eq!(plan.broll_markers.len(), 1);
    assert_eq!(plan.broll_markers[0].label, "studio desk");
    assert!(plan.edl_text.contains("TITLE: COCUT_ROUGHCUT"));
}

#[test]
fn interactive_scene_state_machine_and_html5_export() {
    let graph = InteractiveSceneGraph::default();
    assert!(validate_scene_graph(&graph).is_empty());
    let mut rt = InteractiveSceneRuntime::new(graph.clone());
    assert_eq!(rt.current_node, "intro");
    let tr = rt.click_at(0.22, 0.68).expect("should hit go_stage");
    assert_eq!(tr.to_node, "stage");
    assert!(rt.go_back());
    assert_eq!(rt.current_node, "intro");
    let flag_tr = rt.trigger_hotspot("toggle_notes").expect("toggle flag");
    assert_eq!(flag_tr.event_emitted.as_deref(), Some("flag:notes_visible=true"));

    let json = export_scene_json(&graph).expect("json export");
    assert!(json.contains("go_stage"));
    let html = export_scene_html5(&graph);
    assert!(html.contains("<!doctype html>"));
    assert!(html.contains("#0D0F14"));
    assert!(html.contains("CoCut Interactive Product Tour"));
}

#[test]
fn commands_cover_all_eight_sub_studios_and_preview() {
    let list = list_studio_commands();
    let cmds = list.get("commands").and_then(|v| v.as_array()).expect("commands array");
    assert!(cmds.len() >= 18);

    let mut session = CreatorPackSession::default();
    assert_eq!(execute_studio_command(&mut session, "creator.listStudios", json!({})).expect("list")["count"], 8);
    assert!(execute_studio_command(&mut session, "creator.clips.find", json!({})).is_ok());
    assert!(execute_studio_command(&mut session, "creator.mockup.renderChat", json!({})).is_ok());
    assert!(execute_studio_command(&mut session, "creator.stage3d.render", json!({"spec": {"width": 96, "height": 64}})).is_ok());
    assert!(execute_studio_command(&mut session, "creator.voice.calcTiming", json!({"wpm": 150})).is_ok());
    assert!(execute_studio_command(&mut session, "creator.comic.solveLayout", json!({"panel_count": 4})).is_ok());
    assert!(execute_studio_command(&mut session, "creator.music.renderViz", json!({})).is_ok());
    assert!(execute_studio_command(&mut session, "creator.interactive.exportHtml", json!({})).is_ok());

    for studio in CreatorStudioKind::all() {
        session.active_studio = studio;
        let (w, h, px) = render_preview_rgba(&mut session, 160, 120);
        assert!(w > 0 && h > 0 && px.len() == (w * h * 4) as usize);
    }
    session.trim_caches();
    assert!(session.cached_preview.is_none());
}
