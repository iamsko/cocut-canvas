//! Linked multi-column text flow engine with balanced Knuth-style word wrapping and threaded frame overflow.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::document::{
    FrameKind, LayoutDocument, ParagraphStyle, RectF, TextAlign, finite_or, subdivide_columns,
};

/// A single laid-out text line inside a specific column of a `TextFrame`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextFlowLine {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub column_index: u32,
    pub justify_extra_word_space: f32,
}

/// Flow metrics and laid-out lines produced for one frame in a threaded story.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FrameFlowResult {
    pub frame_id: String,
    pub page_index: usize,
    pub lines: Vec<TextFlowLine>,
    pub placed_chars: usize,
    pub overflow: bool,
}

/// Full report produced by [`flow_story_across_frames`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StoryFlowReport {
    pub story_id: String,
    pub frame_results: Vec<FrameFlowResult>,
    pub total_words: usize,
    pub placed_words: usize,
    pub overflow_words: usize,
    pub overflow_text: String,
    pub has_overflow: bool,
}

#[inline]
fn contains_ascii_ignore_case(haystack: &str, needle: &[u8]) -> bool {
    let hb = haystack.as_bytes();
    if needle.is_empty() || hb.len() < needle.len() {
        return false;
    }
    hb.windows(needle.len()).any(|w| w.eq_ignore_ascii_case(needle))
}

#[inline]
fn is_monospace_family(family: &str) -> bool {
    contains_ascii_ignore_case(family, b"mono") || contains_ascii_ignore_case(family, b"courier")
}

#[inline]
fn char_advance_with_metrics(ch: char, scale: f32, is_mono: bool, tracking: f32) -> f32 {
    let ratio = if is_mono {
        0.60
    } else {
        match ch {
            ' ' => 0.28,
            'i' | 'l' | 'I' | '!' | '|' | '.' | ',' | ':' | ';' | '\'' => 0.28,
            'f' | 'j' | 'r' | 't' | '-' | '(' | ')' | '[' | ']' => 0.36,
            'm' | 'w' | 'M' | 'W' | '@' | '%' => 0.82,
            'A'..='Z' => 0.66,
            '0'..='9' => 0.56,
            _ => 0.52,
        }
    };
    (scale * ratio + tracking).max(0.5)
}

/// Estimate the horizontal advance width (in PostScript points) of a single character (zero heap allocations).
pub fn estimate_char_width_pt(ch: char, style: &ParagraphStyle) -> f32 {
    let size = finite_or(style.character.font_size_pt, 12.0).clamp(4.0, 240.0);
    let bold_mul = if style.character.bold { 1.07 } else { 1.0 };
    let is_mono = is_monospace_family(&style.character.font_family);
    let tracking = finite_or(style.character.letter_spacing_pt, 0.0).clamp(-4.0, 24.0);
    char_advance_with_metrics(ch, size * bold_mul, is_mono, tracking)
}

/// Estimate the horizontal advance width (in points) of a text slice with hoisted style metrics.
pub fn estimate_text_width_pt(text: &str, style: &ParagraphStyle) -> f32 {
    let size = finite_or(style.character.font_size_pt, 12.0).clamp(4.0, 240.0);
    let bold_mul = if style.character.bold { 1.07 } else { 1.0 };
    let scale = size * bold_mul;
    let is_mono = is_monospace_family(&style.character.font_family);
    let tracking = finite_or(style.character.letter_spacing_pt, 0.0).clamp(-4.0, 24.0);

    let mut width = 0.0_f32;
    for ch in text.chars() {
        width += char_advance_with_metrics(ch, scale, is_mono, tracking);
    }
    width
}

#[derive(Clone, Debug)]
struct WrappedLine {
    text: String,
    width: f32,
    word_count: usize,
    is_paragraph_end: bool,
    paragraph_gap_after: bool,
}

/// Split an overly long word into chunks that fit within `max_width_pt`.
fn split_long_word(word: &str, max_width_pt: f32, style: &ParagraphStyle, hyphenate: bool) -> Vec<String> {
    let budget = max_width_pt.max(8.0);
    if estimate_text_width_pt(word, style) <= budget {
        return vec![word.to_owned()];
    }
    let hyphen_w = if hyphenate { estimate_char_width_pt('-', style) } else { 0.0 };
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut current_w = 0.0_f32;

    for ch in word.chars() {
        let cw = estimate_char_width_pt(ch, style);
        if !current.is_empty() && current_w + cw + hyphen_w > budget {
            if hyphenate && current.chars().count() >= 2 {
                current.push('-');
            }
            parts.push(current);
            current = String::new();
            current_w = 0.0;
        }
        current.push(ch);
        current_w += cw;
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts
}

/// Wrap a single paragraph using Knuth-Plass-style DP line breaking for short/medium paragraphs
/// (<= 160 words) to minimize raggedness, falling back to linear O(N) greedy wrapping for huge
/// paragraphs so weak laptops stay blazing fast.
pub fn wrap_paragraph_lines(paragraph: &str, max_width_pt: f32, style: &ParagraphStyle) -> Vec<String> {
    wrap_paragraph_detailed(paragraph, max_width_pt, style)
        .into_iter()
        .map(|line| line.text)
        .collect()
}

fn wrap_paragraph_detailed(paragraph: &str, max_width_pt: f32, style: &ParagraphStyle) -> Vec<WrappedLine> {
    let budget = finite_or(max_width_pt, 120.0).max(16.0);
    let mut words: Vec<String> = Vec::new();
    for raw in paragraph.split_whitespace() {
        for chunk in split_long_word(raw, budget, style, style.hyphenate) {
            words.push(chunk);
        }
    }
    if words.is_empty() {
        return vec![WrappedLine {
            text: String::new(),
            width: 0.0,
            word_count: 0,
            is_paragraph_end: true,
            paragraph_gap_after: true,
        }];
    }

    let space_w = estimate_char_width_pt(' ', style);
    let widths: Vec<f32> = words.iter().map(|w| estimate_text_width_pt(w, style)).collect();

    if words.len() <= 160 {
        wrap_knuth_balanced(&words, &widths, space_w, budget)
    } else {
        wrap_greedy(&words, &widths, space_w, budget)
    }
}

fn wrap_knuth_balanced(words: &[String], widths: &[f32], space_w: f32, budget: f32) -> Vec<WrappedLine> {
    let n = words.len();
    let mut prefix = vec![0.0_f32; n + 1];
    for i in 0..n {
        prefix[i + 1] = prefix[i] + widths[i];
    }

    let mut dp = vec![f32::INFINITY; n + 1];
    let mut next_break = vec![n; n + 1];
    dp[n] = 0.0;

    for i in (0..n).rev() {
        for j in (i + 1)..=n {
            let word_sum = prefix[j] - prefix[i];
            let gaps = (j - i).saturating_sub(1) as f32;
            let line_w = word_sum + gaps * space_w;
            if j > i + 1 && line_w > budget {
                break;
            }
            let slack = (budget - line_w).max(0.0);
            let badness = if j == n { 0.0 } else { slack * slack * slack / (budget.max(1.0)) };
            let candidate = badness + dp[j];
            if candidate < dp[i] {
                dp[i] = candidate;
                next_break[i] = j;
            }
        }
    }

    let mut lines = Vec::new();
    let mut idx = 0usize;
    while idx < n {
        let end = next_break[idx].max(idx + 1).min(n);
        let text = words[idx..end].join(" ");
        let word_sum = prefix[end] - prefix[idx];
        let gaps = (end - idx).saturating_sub(1) as f32;
        let line_w = word_sum + gaps * space_w;
        lines.push(WrappedLine {
            text,
            width: line_w,
            word_count: end - idx,
            is_paragraph_end: end == n,
            paragraph_gap_after: end == n,
        });
        idx = end;
    }
    lines
}

fn wrap_greedy(words: &[String], widths: &[f32], space_w: f32, budget: f32) -> Vec<WrappedLine> {
    let mut lines = Vec::new();
    let mut start = 0usize;
    let mut cur_w = 0.0_f32;

    for i in 0..words.len() {
        let w = widths[i];
        let needed = if i == start { w } else { cur_w + space_w + w };
        if i > start && needed > budget {
            let text = words[start..i].join(" ");
            lines.push(WrappedLine {
                text,
                width: cur_w,
                word_count: i - start,
                is_paragraph_end: false,
                paragraph_gap_after: false,
            });
            start = i;
            cur_w = w;
        } else {
            cur_w = needed;
        }
    }

    if start < words.len() {
        let text = words[start..].join(" ");
        lines.push(WrappedLine {
            text,
            width: cur_w,
            word_count: words.len() - start,
            is_paragraph_end: true,
            paragraph_gap_after: true,
        });
    }
    lines
}

/// Lay out a single `TextFrame`'s text inside its columns and return `(lines, has_overflow)`.
pub fn layout_text_in_frame(
    text: &str,
    bounds: RectF,
    columns: u32,
    column_gutter_pt: f32,
    padding_pt: f32,
    style: &ParagraphStyle,
) -> (Vec<TextFlowLine>, bool) {
    let rect = bounds.sanitized();
    let pad = finite_or(padding_pt, 4.0).max(0.0);
    let inner = RectF::new(
        rect.x + pad,
        rect.y + pad,
        (rect.width - pad * 2.0).max(1.0),
        (rect.height - pad * 2.0).max(1.0),
    );
    let col_rects = subdivide_columns(inner, columns, column_gutter_pt);
    let leading = style.effective_leading_pt();
    let para_gap = finite_or(style.space_after_pt, 4.0).clamp(0.0, 48.0);
    let col_width = col_rects.first().map_or(inner.width, |r| r.width);

    let mut all_lines = Vec::new();
    for para in text.split('\n') {
        let wrapped = wrap_paragraph_detailed(para, col_width, style);
        all_lines.extend(wrapped);
    }

    let mut placed = Vec::new();
    let mut line_idx = 0usize;

    for (col_idx, col_rect) in col_rects.iter().enumerate() {
        let mut cursor_y = col_rect.y;
        while line_idx < all_lines.len() {
            if cursor_y + leading > col_rect.bottom() + 0.5 {
                break;
            }
            let wl = &all_lines[line_idx];
            let (line_x, extra_space) = align_line(col_rect, wl, style.align);
            placed.push(TextFlowLine {
                text: wl.text.clone(),
                x: line_x,
                y: cursor_y,
                width: wl.width,
                column_index: col_idx as u32,
                justify_extra_word_space: extra_space,
            });
            cursor_y += leading;
            if wl.paragraph_gap_after {
                cursor_y += para_gap;
            }
            line_idx += 1;
        }
    }

    let overflow = line_idx < all_lines.len();
    (placed, overflow)
}

fn align_line(col: &RectF, line: &WrappedLine, align: TextAlign) -> (f32, f32) {
    let slack = (col.width - line.width).max(0.0);
    match align {
        TextAlign::Left => (col.x, 0.0),
        TextAlign::Center => (col.x + slack * 0.5, 0.0),
        TextAlign::Right => (col.x + slack, 0.0),
        TextAlign::Justify => {
            if !line.is_paragraph_end && line.word_count > 1 {
                (col.x, slack / (line.word_count - 1) as f32)
            } else {
                (col.x, 0.0)
            }
        }
    }
}

/// Flow a threaded `Story` sequentially across all its `linked_frame_ids` in O(N) time.
///
/// Updates every linked `TextFrameData`'s fitted `text` and `overflow` flag so zero text is
/// silently clipped or lost, and returns a detailed [`StoryFlowReport`].
pub fn flow_story_across_frames(doc: &mut LayoutDocument, story_id: &str) -> Result<StoryFlowReport, String> {
    let story = doc
        .stories
        .iter()
        .find(|s| s.id == story_id)
        .cloned()
        .ok_or_else(|| format!("story `{story_id}` not found"))?;

    let style = doc
        .find_paragraph_style(&story.paragraph_style_id)
        .cloned()
        .ok_or_else(|| "document has no paragraph styles".to_owned())?;

    // Build O(1) lookup table from frame_id -> (page_index, frame_index) across all pages.
    let mut frame_index_map: HashMap<String, (usize, usize)> = HashMap::new();
    for (p_idx, page) in doc.pages.iter().enumerate() {
        for (f_idx, frame) in page.frames.iter().enumerate() {
            frame_index_map.insert(frame.id.clone(), (p_idx, f_idx));
        }
    }

    // Tokenize story into words while preserving explicit paragraph breaks (`\n`).
    let tokens = tokenize_story(&story.text);
    let total_words = tokens.iter().filter(|t| !matches!(t, StoryToken::Newline)).count();
    let mut token_cursor = 0usize;
    let mut placed_words = 0usize;
    let mut frame_results = Vec::with_capacity(story.linked_frame_ids.len());

    let leading = style.effective_leading_pt();
    let para_gap = finite_or(style.space_after_pt, 4.0).clamp(0.0, 48.0);
    let space_w = estimate_char_width_pt(' ', &style);
    let linked_count = story.linked_frame_ids.len();

    for (link_pos, fid) in story.linked_frame_ids.iter().enumerate() {
        let Some(&(page_idx, frame_idx)) = frame_index_map.get(fid) else {
            continue;
        };

        let Some((bounds, columns, gutter, pad)) = extract_text_frame_geometry(&doc.pages[page_idx].frames[frame_idx]) else {
            continue;
        };

        let (frame_lines, frame_text, added_words) = flow_single_frame(
            &tokens,
            &mut token_cursor,
            FrameFlowMetrics { bounds, columns, gutter, pad, leading, para_gap, space_w },
            &style,
        );
        placed_words += added_words;

        let is_last_link = link_pos + 1 == linked_count;
        let frame_overflow = is_last_link && token_cursor < tokens.len();
        let placed_chars = frame_text.chars().count();

        if let FrameKind::Text(ref mut td) = doc.pages[page_idx].frames[frame_idx].kind {
            td.story_id = Some(story.id.clone());
            td.paragraph_style_id = story.paragraph_style_id.clone();
            td.text = frame_text;
            td.overflow = frame_overflow;
            td.prev_frame_id = if link_pos > 0 { Some(story.linked_frame_ids[link_pos - 1].clone()) } else { None };
            td.next_frame_id = if !is_last_link { Some(story.linked_frame_ids[link_pos + 1].clone()) } else { None };
        }

        frame_results.push(FrameFlowResult {
            frame_id: fid.clone(),
            page_index: page_idx,
            lines: frame_lines,
            placed_chars,
            overflow: frame_overflow,
        });
    }

    let overflow_text = reconstruct_remaining_tokens(&tokens[token_cursor..]);
    let overflow_words = total_words.saturating_sub(placed_words);
    let has_overflow = token_cursor < tokens.len();

    Ok(StoryFlowReport {
        story_id: story.id,
        frame_results,
        total_words,
        placed_words,
        overflow_words,
        overflow_text,
        has_overflow,
    })
}

struct FrameFlowMetrics {
    bounds: RectF,
    columns: u32,
    gutter: f32,
    pad: f32,
    leading: f32,
    para_gap: f32,
    space_w: f32,
}

fn extract_text_frame_geometry(frame: &crate::document::Frame) -> Option<(RectF, u32, f32, f32)> {
    match &frame.kind {
        FrameKind::Text(td) => Some((frame.bounds.sanitized(), td.columns.clamp(1, 16), td.column_gutter_pt, td.padding_pt)),
        _ => None,
    }
}

fn flow_single_frame(
    tokens: &[StoryToken],
    token_cursor: &mut usize,
    m: FrameFlowMetrics,
    style: &ParagraphStyle,
) -> (Vec<TextFlowLine>, String, usize) {
    let pad = m.pad.max(0.0);
    let inner = RectF::new(
        m.bounds.x + pad,
        m.bounds.y + pad,
        (m.bounds.width - pad * 2.0).max(1.0),
        (m.bounds.height - pad * 2.0).max(1.0),
    );
    let col_rects = subdivide_columns(inner, m.columns, m.gutter);
    let mut frame_lines = Vec::new();
    let mut frame_text = String::new();
    let mut added_words = 0usize;

    for (col_idx, col_rect) in col_rects.iter().enumerate() {
        let mut cursor_y = col_rect.y;
        while *token_cursor < tokens.len() && cursor_y + m.leading <= col_rect.bottom() + 0.5 {
            let (line_text, line_w, line_words, consumed_newline) =
                take_next_line(tokens, token_cursor, col_rect.width, m.space_w, style);
            added_words += line_words;

            if !frame_text.is_empty() {
                frame_text.push(if consumed_newline { '\n' } else { ' ' });
            }
            frame_text.push_str(&line_text);

            let wl = WrappedLine {
                text: line_text.clone(),
                width: line_w,
                word_count: line_words,
                is_paragraph_end: consumed_newline || *token_cursor >= tokens.len(),
                paragraph_gap_after: consumed_newline,
            };
            let (lx, extra_sp) = align_line(col_rect, &wl, style.align);
            frame_lines.push(TextFlowLine {
                text: line_text,
                x: lx,
                y: cursor_y,
                width: line_w,
                column_index: col_idx as u32,
                justify_extra_word_space: extra_sp,
            });

            cursor_y += m.leading;
            if consumed_newline {
                cursor_y += m.para_gap;
            }
        }
    }

    (frame_lines, frame_text, added_words)
}

#[derive(Clone, Debug)]
enum StoryToken {
    Word(String),
    Newline,
}

fn tokenize_story(text: &str) -> Vec<StoryToken> {
    let mut tokens = Vec::new();
    let paragraphs: Vec<&str> = text.split('\n').collect();
    for (idx, para) in paragraphs.iter().enumerate() {
        for word in para.split_whitespace() {
            tokens.push(StoryToken::Word(word.to_owned()));
        }
        if idx + 1 < paragraphs.len() {
            tokens.push(StoryToken::Newline);
        }
    }
    tokens
}

fn take_next_line(
    tokens: &[StoryToken],
    cursor: &mut usize,
    col_width: f32,
    space_w: f32,
    style: &ParagraphStyle,
) -> (String, f32, usize, bool) {
    let budget = col_width.max(12.0);
    let mut line = String::new();
    let mut line_w = 0.0_f32;
    let mut word_count = 0usize;
    let mut consumed_newline = false;

    while *cursor < tokens.len() {
        match &tokens[*cursor] {
            StoryToken::Newline => {
                *cursor += 1;
                consumed_newline = true;
                break;
            }
            StoryToken::Word(word) => {
                let w = estimate_text_width_pt(word, style);
                let next_w = if word_count == 0 { w } else { line_w + space_w + w };
                if word_count > 0 && next_w > budget {
                    break;
                }
                if word_count > 0 {
                    line.push(' ');
                }
                line.push_str(word);
                line_w = next_w;
                word_count += 1;
                *cursor += 1;
            }
        }
    }
    (line, line_w, word_count, consumed_newline)
}

fn reconstruct_remaining_tokens(tokens: &[StoryToken]) -> String {
    let mut out = String::new();
    for tok in tokens {
        match tok {
            StoryToken::Newline => out.push('\n'),
            StoryToken::Word(w) => {
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push(' ');
                }
                out.push_str(w);
            }
        }
    }
    out
}
