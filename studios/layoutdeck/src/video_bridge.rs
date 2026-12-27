//! 1-Click "Turn Deck into Narrated Video" bridge emitting Edit-studio-ready timeline plans,
//! Magic Move transition segments, speaker-note voiceover cues, and timed caption tracks.

use serde::{Deserialize, Serialize};

use crate::document::{LayoutDocument, SlideTransition, TransitionEasing, finite_or};
use crate::magic_move::{MatchKind, match_slide_frames};

/// Configuration for converting a presentation deck into a narrated video timeline plan.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VideoExportConfig {
    pub fps: u32,
    pub width: u32,
    pub height: u32,
    pub words_per_minute: f32,
    pub min_slide_sec: f32,
    pub default_transition_sec: f32,
    pub voice_profile: String,
    pub caption_words_per_cue: usize,
}

impl Default for VideoExportConfig {
    fn default() -> Self {
        Self {
            fps: 30,
            width: 1920,
            height: 1080,
            words_per_minute: 145.0,
            min_slide_sec: 3.0,
            default_transition_sec: 0.75,
            voice_profile: "Studio Narrator — Neutral".into(),
            caption_words_per_cue: 10,
        }
    }
}

/// Static hold segment for one slide on the Edit studio video track.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VideoSlideSegment {
    pub page_index: usize,
    pub page_id: String,
    pub title: String,
    pub start_sec: f32,
    pub duration_sec: f32,
    pub end_sec: f32,
    pub frame_start: u64,
    pub frame_count: u64,
    pub render_command: String,
}

/// Magic Move or cross-transition segment bridging Slide N -> Slide N+1.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MagicMoveSegment {
    pub from_page_index: usize,
    pub to_page_index: usize,
    pub transition_kind: String,
    pub easing: TransitionEasing,
    pub start_sec: f32,
    pub duration_sec: f32,
    pub end_sec: f32,
    pub frame_start: u64,
    pub frame_count: u64,
    pub matched_element_count: usize,
    pub render_command: String,
}

/// Timed speaker-note voiceover narration cue ready for CoCut TTS / voiceover tracks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VoiceoverCue {
    pub cue_id: String,
    pub page_index: usize,
    pub start_sec: f32,
    pub duration_sec: f32,
    pub script_text: String,
    pub word_count: usize,
    pub voice_profile: String,
    pub estimated_wpm: f32,
}

/// Auto-chunked timed caption entry for CoCut's Edit captions track.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CaptionEntry {
    pub index: usize,
    pub page_index: usize,
    pub start_sec: f32,
    pub end_sec: f32,
    pub text: String,
}

/// Chapter/slide beat marker for the Edit studio timeline ruler.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TimelineMarker {
    pub label: String,
    pub time_sec: f32,
    pub page_index: usize,
}

/// Complete narrated video timeline plan consumable by CoCut's Edit studio.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EditTimelinePlan {
    pub schema_version: u32,
    pub source_studio: String,
    pub project_title: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub total_duration_sec: f32,
    pub total_frames: u64,
    pub slide_segments: Vec<VideoSlideSegment>,
    pub transition_segments: Vec<MagicMoveSegment>,
    pub voiceover_cues: Vec<VoiceoverCue>,
    pub captions: Vec<CaptionEntry>,
    pub markers: Vec<TimelineMarker>,
}

/// Compile a multi-slide [`LayoutDocument`] into a timed narrated video plan for CoCut Edit.
pub fn build_video_timeline_plan(doc: &LayoutDocument, config: &VideoExportConfig) -> EditTimelinePlan {
    let fps = config.fps.clamp(12, 120);
    let width = config.width.clamp(320, 7680);
    let height = config.height.clamp(240, 4320);
    let wpm = finite_or(config.words_per_minute, 145.0).clamp(60.0, 300.0);
    let min_slide = finite_or(config.min_slide_sec, 3.0).clamp(0.5, 60.0);
    let chunk_words = config.caption_words_per_cue.clamp(4, 24);

    let mut slide_segments = Vec::with_capacity(doc.pages.len());
    let mut transition_segments = Vec::with_capacity(doc.pages.len().saturating_sub(1));
    let mut voiceover_cues = Vec::new();
    let mut captions = Vec::new();
    let mut markers = Vec::with_capacity(doc.pages.len());

    let mut cursor_sec = 0.0_f32;

    for (idx, page) in doc.pages.iter().enumerate() {
        let notes = page.speaker_notes.trim();
        let words: Vec<&str> = notes.split_whitespace().collect();
        let word_count = words.len();
        let spoken_sec = if word_count > 0 {
            ((word_count as f32) / wpm) * 60.0 + 0.65
        } else {
            0.0
        };
        let explicit_sec = finite_or(page.duration_sec, 5.0).clamp(0.5, 600.0);
        let slide_dur = explicit_sec.max(spoken_sec).max(min_slide);

        let start_sec = cursor_sec;
        let end_sec = start_sec + slide_dur;
        let frame_start = sec_to_frames(start_sec, fps);
        let frame_count = sec_to_frames(slide_dur, fps).max(1);

        markers.push(TimelineMarker {
            label: page.name.clone(),
            time_sec: start_sec,
            page_index: idx,
        });

        slide_segments.push(VideoSlideSegment {
            page_index: idx,
            page_id: page.id.clone(),
            title: page.name.clone(),
            start_sec,
            duration_sec: slide_dur,
            end_sec,
            frame_start,
            frame_count,
            render_command: format!("layout.renderPage:{idx}"),
        });

        if word_count > 0 {
            let vo_start = start_sec + 0.25;
            let vo_dur = (spoken_sec - 0.35).max(0.5).min((slide_dur - 0.25).max(0.5));
            voiceover_cues.push(VoiceoverCue {
                cue_id: format!("vo-slide-{}", idx + 1),
                page_index: idx,
                start_sec: vo_start,
                duration_sec: vo_dur,
                script_text: notes.to_owned(),
                word_count,
                voice_profile: config.voice_profile.clone(),
                estimated_wpm: wpm,
            });
            append_caption_chunks(&words, idx, vo_start, vo_dur, chunk_words, &mut captions);
        }

        cursor_sec = end_sec;

        if idx + 1 < doc.pages.len() {
            if let Some(seg) = build_transition_segment(doc, idx, idx + 1, cursor_sec, fps, config) {
                cursor_sec = seg.end_sec;
                transition_segments.push(seg);
            }
        }
    }

    EditTimelinePlan {
        schema_version: 1,
        source_studio: "layoutdeck".into(),
        project_title: doc.title.clone(),
        width,
        height,
        fps,
        total_duration_sec: cursor_sec,
        total_frames: sec_to_frames(cursor_sec, fps),
        slide_segments,
        transition_segments,
        voiceover_cues,
        captions,
        markers,
    }
}

fn build_transition_segment(
    doc: &LayoutDocument,
    from_idx: usize,
    to_idx: usize,
    start_sec: f32,
    fps: u32,
    config: &VideoExportConfig,
) -> Option<MagicMoveSegment> {
    let transition = doc.pages.get(from_idx)?.transition;
    let (kind_str, dur, easing) = match transition {
        SlideTransition::None => return None,
        SlideTransition::Fade { duration_sec } => ("fade", duration_sec, TransitionEasing::SmoothStep),
        SlideTransition::SlidePush { duration_sec } => ("slide_push", duration_sec, TransitionEasing::EaseOutQuart),
        SlideTransition::MagicMove { duration_sec, easing } => ("magic_move", duration_sec, easing),
    };
    let clean_dur = finite_or(dur, config.default_transition_sec).clamp(0.1, 5.0);
    let from_frames = doc.resolve_page_frames(from_idx);
    let to_frames = doc.resolve_page_frames(to_idx);
    let pairs = match_slide_frames(&from_frames, &to_frames);
    let matched = pairs
        .iter()
        .filter(|p| matches!(p.match_kind, MatchKind::SemanticTag | MatchKind::ExactId))
        .count();

    Some(MagicMoveSegment {
        from_page_index: from_idx,
        to_page_index: to_idx,
        transition_kind: kind_str.to_owned(),
        easing,
        start_sec,
        duration_sec: clean_dur,
        end_sec: start_sec + clean_dur,
        frame_start: sec_to_frames(start_sec, fps),
        frame_count: sec_to_frames(clean_dur, fps).max(1),
        matched_element_count: matched,
        render_command: format!("layout.renderMagicMove:{from_idx}->{to_idx}"),
    })
}

fn append_caption_chunks(
    words: &[&str],
    page_index: usize,
    start_sec: f32,
    duration_sec: f32,
    chunk_size: usize,
    out: &mut Vec<CaptionEntry>,
) {
    if words.is_empty() {
        return;
    }
    let total_words = words.len() as f32;
    let mut word_offset = 0usize;
    for chunk in words.chunks(chunk_size) {
        let frac_start = (word_offset as f32) / total_words;
        let frac_end = ((word_offset + chunk.len()) as f32) / total_words;
        let c_start = start_sec + duration_sec * frac_start;
        let c_end = start_sec + duration_sec * frac_end;
        out.push(CaptionEntry {
            index: out.len() + 1,
            page_index,
            start_sec: c_start,
            end_sec: c_end,
            text: chunk.join(" "),
        });
        word_offset += chunk.len();
    }
}

fn sec_to_frames(sec: f32, fps: u32) -> u64 {
    let clean = finite_or(sec, 0.0).max(0.0);
    (clean * (fps as f32)).round() as u64
}
