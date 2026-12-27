//! Script-to-Rough-Cut Builder — aligns target script paragraphs to multiple
//! transcript takes via token similarity, selects cleanest takes, strips fillers
//! and retakes, and emits EDL cut lists + `[B-ROLL]` markers.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

/// Word-level timestamp inside a transcript take.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScriptTakeWord {
    pub word: String,
    pub start_sec: f64,
    pub end_sec: f64,
}

/// One recorded take transcribed from source media.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TranscriptTake {
    pub take_id: String,
    pub media_id: String,
    pub text: String,
    #[serde(default)]
    pub words: Vec<ScriptTakeWord>,
    #[serde(default)]
    pub noise_floor_db: f32,
}

/// Settings governing alignment, filler stripping, and B-roll marker parsing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoughCutConfig {
    pub filler_words: Vec<String>,
    pub min_similarity: f32,
    pub broll_marker_tag: String,
}

impl Default for RoughCutConfig {
    fn default() -> Self {
        Self {
            filler_words: vec!["um".into(), "uh".into(), "like".into(), "literally".into(), "actually".into(), "basically".into()],
            min_similarity: 0.25,
            broll_marker_tag: "B-ROLL".into(),
        }
    }
}

/// Single edit decision list cut referencing the winning take.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EdlCut {
    pub index: usize,
    pub paragraph_index: usize,
    pub media_id: String,
    pub take_id: String,
    pub source_in_sec: f64,
    pub source_out_sec: f64,
    pub timeline_in_sec: f64,
    pub timeline_out_sec: f64,
    pub similarity: f32,
    pub removed_fillers: usize,
    pub text: String,
}

/// Extracted `[B-ROLL]` marker positioned on the rough-cut timeline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BrollMarker {
    pub index: usize,
    pub timeline_sec: f64,
    pub label: String,
    pub context_text: String,
}

/// Complete output emitted by the Script-to-Rough-Cut Builder.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoughCutPlan {
    pub cuts: Vec<EdlCut>,
    pub broll_markers: Vec<BrollMarker>,
    pub skipped_paragraphs: Vec<usize>,
    pub total_duration_sec: f64,
    pub removed_filler_count: usize,
    pub retake_count: usize,
    pub edl_text: String,
}

/// Align `script_paragraphs` against `takes` and emit the cleanest rough-cut EDL + B-roll markers.
pub fn build_rough_cut(
    script_paragraphs: &[String],
    takes: &[TranscriptTake],
    cfg: &RoughCutConfig,
) -> RoughCutPlan {
    let filler_set: HashSet<String> = cfg.filler_words.iter().map(|w| normalize_token(w)).filter(|w| !w.is_empty()).collect();
    let mut cuts = Vec::new();
    let mut broll_markers = Vec::new();
    let mut skipped_paragraphs = Vec::new();
    let mut timeline_cursor = 0.0f64;
    let mut removed_filler_count = 0usize;
    let mut retake_count = 0usize;

    for (p_idx, raw_para) in script_paragraphs.iter().enumerate() {
        let (clean_para, marker_labels) = extract_broll_tags(raw_para, &cfg.broll_marker_tag);
        for label in marker_labels {
            broll_markers.push(BrollMarker {
                index: broll_markers.len() + 1,
                timeline_sec: timeline_cursor,
                label,
                context_text: clean_para.clone(),
            });
        }
        let target_tokens = tokenize(&clean_para, &filler_set);
        if target_tokens.is_empty() {
            continue;
        }
        let matching = rank_takes(&target_tokens, takes, &filler_set);
        let Some((best_take, score, sim, fillers_removed, is_retake)) = matching.into_iter().next() else {
            skipped_paragraphs.push(p_idx);
            continue;
        };
        if sim < cfg.min_similarity || score < 0.05 {
            skipped_paragraphs.push(p_idx);
            continue;
        }
        if is_retake {
            retake_count += 1;
        }
        let (src_in, src_out) = take_span(best_take, &filler_set);
        let dur = (src_out - src_in).max(0.5);
        let cleaned_text = strip_fillers_text(&best_take.text, &filler_set);
        removed_filler_count += fillers_removed;
        cuts.push(EdlCut {
            index: cuts.len() + 1,
            paragraph_index: p_idx,
            media_id: best_take.media_id.clone(),
            take_id: best_take.take_id.clone(),
            source_in_sec: src_in,
            source_out_sec: src_out,
            timeline_in_sec: timeline_cursor,
            timeline_out_sec: timeline_cursor + dur,
            similarity: sim,
            removed_fillers: fillers_removed,
            text: cleaned_text,
        });
        timeline_cursor += dur;
    }

    let edl_text = format_cmx_edl("COCUT_ROUGHCUT", &cuts);
    RoughCutPlan {
        cuts,
        broll_markers,
        skipped_paragraphs,
        total_duration_sec: timeline_cursor,
        removed_filler_count,
        retake_count,
        edl_text,
    }
}

fn rank_takes<'a>(
    target: &[String],
    takes: &'a [TranscriptTake],
    fillers: &HashSet<String>,
) -> Vec<(&'a TranscriptTake, f32, f32, usize, bool)> {
    let mut ranked = Vec::with_capacity(takes.len());
    for take in takes {
        let (tokens, removed_fillers) = tokenize_counting_fillers(&take.text, fillers);
        let sim = token_similarity(target, &tokens);
        let stammers = count_adjacent_repeats(&tokens);
        let filler_pen = (removed_fillers as f32 * 0.04).min(0.24);
        let stammer_pen = (stammers as f32 * 0.06).min(0.24);
        let noise_pen = if take.noise_floor_db > -40.0 { ((take.noise_floor_db + 40.0) * 0.008).min(0.16) } else { 0.0 };
        let quality = (sim - filler_pen - stammer_pen - noise_pen).max(0.0);
        let is_retake = stammers > 0 || removed_fillers >= 2;
        ranked.push((take, quality, sim, removed_fillers, is_retake));
    }
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    ranked
}

fn take_span(take: &TranscriptTake, fillers: &HashSet<String>) -> (f64, f64) {
    let kept: Vec<&ScriptTakeWord> = take
        .words
        .iter()
        .filter(|w| !fillers.contains(&normalize_token(&w.word)))
        .collect();
    if let (Some(first), Some(last)) = (kept.first(), kept.last()) {
        return (first.start_sec.max(0.0), last.end_sec.max(first.start_sec + 0.4));
    }
    let est = (take.text.split_whitespace().count() as f64 * 0.36).max(1.2);
    (0.0, est)
}

fn extract_broll_tags(raw: &str, tag: &str) -> (String, Vec<String>) {
    let marker_prefix = format!("[{}", tag.to_ascii_uppercase());
    let mut clean = String::new();
    let mut markers = Vec::new();
    let mut rest = raw;
    while let Some(open) = rest.find('[') {
        clean.push_str(&rest[..open]);
        let after_open = &rest[open..];
        let Some(close) = after_open.find(']') else {
            clean.push_str(after_open);
            rest = "";
            break;
        };
        let inside = &after_open[1..close];
        if format!("[{}", inside.to_ascii_uppercase()).starts_with(&marker_prefix) {
            let label = inside.split_once(':').map_or_else(|| inside.trim().to_string(), |(_, r)| r.trim().to_string());
            markers.push(if label.is_empty() { tag.to_string() } else { label });
        } else {
            clean.push_str(&after_open[..=close]);
        }
        rest = &after_open[close + 1..];
    }
    clean.push_str(rest);
    (clean.split_whitespace().collect::<Vec<_>>().join(" "), markers)
}

fn token_similarity(a: &[String], b: &[String]) -> f32 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let set_a: HashSet<&str> = a.iter().map(String::as_str).collect();
    let set_b: HashSet<&str> = b.iter().map(String::as_str).collect();
    let inter = set_a.intersection(&set_b).count() as f32;
    let union = set_a.union(&set_b).count().max(1) as f32;
    let jaccard = inter / union;

    let bigrams_a: HashSet<(&str, &str)> = a.windows(2).map(|w| (w[0].as_str(), w[1].as_str())).collect();
    let bigrams_b: HashSet<(&str, &str)> = b.windows(2).map(|w| (w[0].as_str(), w[1].as_str())).collect();
    let bi_score = if bigrams_a.is_empty() || bigrams_b.is_empty() {
        jaccard
    } else {
        let bi_inter = bigrams_a.intersection(&bigrams_b).count() as f32;
        let bi_union = bigrams_a.union(&bigrams_b).count().max(1) as f32;
        bi_inter / bi_union
    };
    (jaccard * 0.65 + bi_score * 0.35).clamp(0.0, 1.0)
}

fn tokenize(text: &str, fillers: &HashSet<String>) -> Vec<String> {
    tokenize_counting_fillers(text, fillers).0
}

fn tokenize_counting_fillers(text: &str, fillers: &HashSet<String>) -> (Vec<String>, usize) {
    let mut tokens = Vec::new();
    let mut removed = 0usize;
    for raw in text.split_whitespace() {
        let norm = normalize_token(raw);
        if norm.is_empty() {
            continue;
        }
        if fillers.contains(&norm) {
            removed += 1;
        } else {
            tokens.push(norm);
        }
    }
    (tokens, removed)
}

fn strip_fillers_text(text: &str, fillers: &HashSet<String>) -> String {
    text.split_whitespace()
        .filter(|w| !fillers.contains(&normalize_token(w)))
        .collect::<Vec<_>>()
        .join(" ")
}

fn count_adjacent_repeats(tokens: &[String]) -> usize {
    tokens.windows(2).filter(|w| w[0] == w[1]).count()
}

fn normalize_token(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn format_cmx_edl(title: &str, cuts: &[EdlCut]) -> String {
    let mut out = format!("TITLE: {title}\nFCM: NON-DROP FRAME\n");
    for cut in cuts {
        out.push_str(&format!(
            "{:03}  {:<8} V     C        {} {} {} {}\n* FROM CLIP NAME: {}\n",
            cut.index,
            truncate_id(&cut.media_id),
            format_tc(cut.source_in_sec),
            format_tc(cut.source_out_sec),
            format_tc(cut.timeline_in_sec),
            format_tc(cut.timeline_out_sec),
            cut.take_id
        ));
    }
    out
}

fn truncate_id(id: &str) -> String {
    id.chars().take(8).collect()
}

fn format_tc(sec: f64) -> String {
    let total_frames = (sec.max(0.0) * 30.0).round() as u64;
    let f = total_frames % 30;
    let s = (total_frames / 30) % 60;
    let m = (total_frames / 1800) % 60;
    let h = total_frames / 108_000;
    format!("{h:02}:{m:02}:{s:02}:{f:02}")
}
