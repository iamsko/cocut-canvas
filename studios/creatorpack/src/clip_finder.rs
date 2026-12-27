//! Smart Clip Finder — scores long transcripts + RMS energy peaks to extract
//! ranked 9:16 vertical short windows with auto-reframe trajectories and kinetic caption cues.

use serde::{Deserialize, Serialize};

/// Timed transcript segment from a long-form video or podcast.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TranscriptSegment {
    pub start_sec: f64,
    pub end_sec: f64,
    pub text: String,
    #[serde(default)]
    pub speaker: String,
    #[serde(default)]
    pub subject_x_norm: Option<f32>,
}

/// Sampled audio RMS / peak envelope point.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct EnergySample {
    pub time_sec: f64,
    pub rms: f32,
    pub peak: f32,
}

/// Configuration for ranking vertical short candidates.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClipFinderConfig {
    pub target_min_sec: f64,
    pub target_max_sec: f64,
    pub top_k: usize,
    pub source_width: u32,
    pub source_height: u32,
    pub default_subject_x: f32,
}

impl Default for ClipFinderConfig {
    fn default() -> Self {
        Self {
            target_min_sec: 12.0,
            target_max_sec: 45.0,
            top_k: 5,
            source_width: 1920,
            source_height: 1080,
            default_subject_x: 0.5,
        }
    }
}

/// Keyframed 9:16 crop center and normalized window size in source frame coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CropKeyframe {
    pub time_sec: f32,
    pub center_x_norm: f32,
    pub center_y_norm: f32,
    pub crop_w_norm: f32,
    pub crop_h_norm: f32,
}

/// Timed kinetic caption cue generated inside a ranked short clip.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CaptionCue {
    pub start_sec: f32,
    pub end_sec: f32,
    pub text: String,
    pub emphasis_word: String,
    pub is_hook: bool,
}

/// Ranked vertical short candidate emitted by the Smart Clip Finder.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClipCandidate {
    pub rank: usize,
    pub start_sec: f64,
    pub end_sec: f64,
    pub duration_sec: f64,
    pub total_score: f32,
    pub hook_score: f32,
    pub pacing_score: f32,
    pub energy_score: f32,
    pub title_suggestion: String,
    pub reason: String,
    pub reframe_trajectory: Vec<CropKeyframe>,
    pub caption_cues: Vec<CaptionCue>,
}

const HOOK_KEYWORDS: &[&str] = &[
    "secret", "mistake", "never", "stop", "truth", "actually", "nobody", "why", "how", "biggest",
    "reason", "changed", "hack", "warning", "proof", "future", "exact", "insane", "unbelievable",
    "watch", "here's", "heres", "wait", "listen",
];

/// Score candidate windows over `segments` + `energy` and return non-overlapping ranked 9:16 clips.
pub fn find_smart_clips(
    segments: &[TranscriptSegment],
    energy: &[EnergySample],
    cfg: &ClipFinderConfig,
) -> Vec<ClipCandidate> {
    if segments.is_empty() || cfg.top_k == 0 {
        return Vec::new();
    }
    let min_dur = cfg.target_min_sec.max(3.0);
    let max_dur = cfg.target_max_sec.max(min_dur + 1.0);
    let mut candidates = Vec::new();

    for start_idx in 0..segments.len() {
        let win_start = segments[start_idx].start_sec;
        let mut end_idx = start_idx;
        while end_idx < segments.len() {
            let dur = (segments[end_idx].end_sec - win_start).max(0.0);
            if dur >= min_dur && dur <= max_dur {
                let slice = &segments[start_idx..=end_idx];
                candidates.push(score_window(slice, energy, cfg));
            }
            if dur > max_dur {
                break;
            }
            end_idx += 1;
        }
    }

    if candidates.is_empty() {
        candidates.push(score_window(segments, energy, cfg));
    }

    candidates.sort_by(|a, b| b.total_score.total_cmp(&a.total_score));
    suppress_overlapping(candidates, cfg.top_k)
}

fn score_window(
    slice: &[TranscriptSegment],
    energy: &[EnergySample],
    cfg: &ClipFinderConfig,
) -> ClipCandidate {
    let start_sec = slice[0].start_sec;
    let end_sec = slice[slice.len() - 1].end_sec;
    let duration_sec = (end_sec - start_sec).max(0.5);
    let hook_score = compute_hook_score(&slice[0].text);
    let pacing_score = compute_pacing_score(slice, duration_sec);
    let energy_score = compute_energy_score(energy, start_sec, end_sec);
    let total_score = (hook_score * 0.42 + pacing_score * 0.28 + energy_score * 0.30).clamp(0.0, 1.0);
    let reframe_trajectory = build_reframe_trajectory(slice, cfg);
    let caption_cues = build_caption_cues(slice, start_sec);
    let title_suggestion = build_title_suggestion(&slice[0].text);
    let reason = format!(
        "hook {:.0}% | pacing {:.0}% | energy {:.0}%",
        hook_score * 100.0,
        pacing_score * 100.0,
        energy_score * 100.0
    );

    ClipCandidate {
        rank: 0,
        start_sec,
        end_sec,
        duration_sec,
        total_score,
        hook_score,
        pacing_score,
        energy_score,
        title_suggestion,
        reason,
        reframe_trajectory,
        caption_cues,
    }
}

fn compute_hook_score(text: &str) -> f32 {
    let lower = text.to_ascii_lowercase();
    let mut score: f32 = 0.22;
    if text.contains('?') {
        score += 0.22;
    }
    if text.contains('!') {
        score += 0.14;
    }
    if lower.bytes().any(|b| b.is_ascii_digit()) {
        score += 0.14;
    }
    let hits = HOOK_KEYWORDS
        .iter()
        .filter(|kw| lower.split(|c: char| !c.is_alphanumeric() && c != '\'').any(|tok| tok == **kw))
        .count();
    score += (hits as f32 * 0.16).min(0.42);
    score.clamp(0.0, 1.0)
}

fn compute_pacing_score(slice: &[TranscriptSegment], duration_sec: f64) -> f32 {
    let word_count: usize = slice.iter().map(|s| s.text.split_whitespace().count()).sum();
    let wps = word_count as f64 / duration_sec.max(0.5);
    // Ideal punchy short-form cadence is roughly 2.4..3.8 words/sec.
    let cadence = 1.0 - ((wps - 3.0).abs() / 2.6).clamp(0.0, 1.0);
    let speaker_changes = slice.windows(2).filter(|w| w[0].speaker != w[1].speaker).count();
    let bounce = (speaker_changes as f32 * 0.12).min(0.28);
    (cadence as f32 * 0.78 + bounce).clamp(0.0, 1.0)
}

fn compute_energy_score(energy: &[EnergySample], start_sec: f64, end_sec: f64) -> f32 {
    let mut sum_rms = 0.0f32;
    let mut max_peak = 0.0f32;
    let mut count = 0usize;
    for sample in energy {
        if sample.time_sec >= start_sec && sample.time_sec <= end_sec {
            sum_rms += sample.rms.clamp(0.0, 1.0);
            max_peak = max_peak.max(sample.peak.clamp(0.0, 1.0));
            count += 1;
        }
    }
    if count == 0 {
        return 0.45;
    }
    let avg_rms = sum_rms / count as f32;
    (avg_rms * 0.65 + max_peak * 0.35).clamp(0.0, 1.0)
}

fn build_reframe_trajectory(slice: &[TranscriptSegment], cfg: &ClipFinderConfig) -> Vec<CropKeyframe> {
    let src_aspect = (cfg.source_width.max(1) as f32) / (cfg.source_height.max(1) as f32);
    let target_aspect = 9.0 / 16.0;
    let crop_w_norm = (target_aspect / src_aspect).clamp(0.15, 1.0);
    let crop_h_norm = if src_aspect >= target_aspect { 1.0 } else { (src_aspect / target_aspect).clamp(0.2, 1.0) };
    let min_cx = crop_w_norm * 0.5;
    let max_cx = 1.0 - min_cx;
    let win_start = slice[0].start_sec;
    let mut keys = Vec::with_capacity(slice.len());

    for (idx, seg) in slice.iter().enumerate() {
        let speaker_bias = speaker_pan_bias(&seg.speaker, idx, cfg.default_subject_x);
        let raw_cx = seg.subject_x_norm.unwrap_or(speaker_bias);
        let cx = raw_cx.clamp(min_cx, max_cx.max(min_cx));
        keys.push(CropKeyframe {
            time_sec: (seg.start_sec - win_start).max(0.0) as f32,
            center_x_norm: cx,
            center_y_norm: 0.46,
            crop_w_norm,
            crop_h_norm,
        });
    }
    keys
}

fn speaker_pan_bias(speaker: &str, idx: usize, fallback: f32) -> f32 {
    if speaker.is_empty() {
        return fallback.clamp(0.2, 0.8);
    }
    let hash = speaker.bytes().fold(0u32, |acc, b| acc.wrapping_mul(31).wrapping_add(u32::from(b)));
    let slot = (hash as usize + usize::from(speaker.contains('B'))) % 3;
    match slot {
        0 => 0.34,
        1 => fallback.clamp(0.35, 0.65),
        _ => if idx % 2 == 0 { 0.66 } else { 0.58 },
    }
}

fn build_caption_cues(slice: &[TranscriptSegment], win_start: f64) -> Vec<CaptionCue> {
    let mut cues = Vec::with_capacity(slice.len());
    for (idx, seg) in slice.iter().enumerate() {
        let emphasis_word = pick_emphasis_word(&seg.text);
        cues.push(CaptionCue {
            start_sec: (seg.start_sec - win_start).max(0.0) as f32,
            end_sec: (seg.end_sec - win_start).max(0.1) as f32,
            text: seg.text.trim().to_string(),
            emphasis_word,
            is_hook: idx == 0,
        });
    }
    cues
}

fn pick_emphasis_word(text: &str) -> String {
    text.split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|w| !w.is_empty())
        .max_by_key(|w| {
            let lower = w.to_ascii_lowercase();
            let kw_bonus = usize::from(HOOK_KEYWORDS.iter().any(|k| *k == lower)) * 10;
            kw_bonus + w.len()
        })
        .unwrap_or("")
        .to_ascii_uppercase()
}

fn build_title_suggestion(hook_text: &str) -> String {
    let words: Vec<&str> = hook_text.split_whitespace().take(7).collect();
    if words.is_empty() {
        return "Featured Vertical Clip".into();
    }
    let joined = words.join(" ");
    joined.trim_end_matches([',', '.', ';']).to_string()
}

fn suppress_overlapping(sorted: Vec<ClipCandidate>, top_k: usize) -> Vec<ClipCandidate> {
    let mut chosen: Vec<ClipCandidate> = Vec::with_capacity(top_k);
    for mut cand in sorted {
        let overlaps = chosen.iter().any(|existing| temporal_iou(existing, &cand) > 0.32);
        if overlaps {
            continue;
        }
        cand.rank = chosen.len() + 1;
        chosen.push(cand);
        if chosen.len() >= top_k {
            break;
        }
    }
    chosen
}

fn temporal_iou(a: &ClipCandidate, b: &ClipCandidate) -> f64 {
    let inter = (a.end_sec.min(b.end_sec) - a.start_sec.max(b.start_sec)).max(0.0);
    let union = (a.end_sec.max(b.end_sec) - a.start_sec.min(b.start_sec)).max(1e-6);
    inter / union
}

/// Starter demo transcript used by the UI preview and smoke tests.
pub fn sample_transcript() -> (Vec<TranscriptSegment>, Vec<EnergySample>) {
    let segments = vec![
        TranscriptSegment { start_sec: 0.0, end_sec: 5.5, text: "Nobody talks about the biggest mistake editors make on hooks.".into(), speaker: "Speaker A".into(), subject_x_norm: Some(0.35) },
        TranscriptSegment { start_sec: 5.5, end_sec: 12.0, text: "They spend thirty seconds building context while viewers already scrolled away.".into(), speaker: "Speaker A".into(), subject_x_norm: Some(0.38) },
        TranscriptSegment { start_sec: 12.0, end_sec: 18.0, text: "Wait, so what is the exact fix in 2026?".into(), speaker: "Speaker B".into(), subject_x_norm: Some(0.68) },
        TranscriptSegment { start_sec: 18.0, end_sec: 25.0, text: "Start on the payoff frame, drop the greeting, and cut every breath!".into(), speaker: "Speaker A".into(), subject_x_norm: Some(0.36) },
        TranscriptSegment { start_sec: 25.0, end_sec: 32.0, text: "That single change tripled retention across twenty client launches.".into(), speaker: "Speaker B".into(), subject_x_norm: Some(0.64) },
    ];
    let energy: Vec<EnergySample> = (0..64)
        .map(|i| {
            let t = i as f64 * 0.5;
            let wave = ((t * 1.4).sin() * 0.5 + 0.5) as f32;
            let boost = if (17.0..=26.0).contains(&t) { 0.28 } else { 0.0 };
            EnergySample { time_sec: t, rms: (0.28 + wave * 0.45 + boost).min(0.98), peak: (0.45 + wave * 0.4 + boost).min(1.0) }
        })
        .collect();
    (segments, energy)
}
