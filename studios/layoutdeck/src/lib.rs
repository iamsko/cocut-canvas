//! CoCut Layout & Deck — Multi-Page Print Publishing, Brand Guidelines & Presentation Deck Studio.
//!
//! Pure-Rust, zero-`unsafe` layout engine providing:
//! - Multi-page documents with inherited Master Pages and dynamic `{page}/{total}` tokens
//! - Linked multi-column text flow with Knuth-inspired balanced wrapping & overflow detection
//! - Semantic-tag & ID object matching Magic Move transitions + fast RGBA software renderer
//! - Print preflight auditing + valid pure-Rust vector PDF 1.4 & SVG export
//! - 1-Click narrated video timeline bridge for CoCut Edit
//! - Pro minimalist Dark Studio `egui` workspace UI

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

pub mod commands;
pub mod document;
pub mod magic_move;
pub mod preflight_pdf;
pub mod text_flow;
pub mod ui;
pub mod video_bridge;

pub use commands::{
    document_from_json, document_to_json, execute_doc_command, export_doc_page_svg,
    export_doc_pdf_bytes, list_engine_commands, new_doc_json, render_doc_page_rgba,
};
pub use document::{
    CharacterStyle, ChartFrameData, ChartKind, ColorRgba, ColumnGuides, Frame, FrameKind,
    ImageFit, ImageFrameData, LayoutDocument, Margins, MasterPage, Page, PagePreset,
    ParagraphStyle, RectF, ShapeFrameData, ShapeKind, SlideTransition, Story, TableFrameData,
    TextAlign, TextFrameData, TransitionEasing, expand_master_tokens, subdivide_columns,
};
pub use magic_move::{
    MagicMoveFrame, MatchKind, MatchedElement, RenderOptions, RenderedRgba, evaluate_easing,
    interpolate_magic_move, lerp_angle_deg, match_slide_frames, render_deck_frame_rgba,
    render_page_rgba,
};
pub use preflight_pdf::{
    PdfExportOptions, PreflightCategory, PreflightIssue, PreflightReport, PreflightSeverity,
    escape_pdf_string, export_page_svg, export_pdf_bytes, run_preflight,
};
pub use text_flow::{
    FrameFlowResult, StoryFlowReport, TextFlowLine, estimate_char_width_pt, estimate_text_width_pt,
    flow_story_across_frames, layout_text_in_frame, wrap_paragraph_lines,
};
pub use ui::{InspectorTab, LayoutDeckUi};
pub use video_bridge::{
    CaptionEntry, EditTimelinePlan, MagicMoveSegment, TimelineMarker, VideoExportConfig,
    VideoSlideSegment, VoiceoverCue, build_video_timeline_plan,
};
