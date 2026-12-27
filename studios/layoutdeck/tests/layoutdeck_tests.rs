//! Unit and weak-laptop stress tests for `cocut-layoutdeck`.

#![forbid(unsafe_code)]

use std::time::{Duration, Instant};

use cocut_layoutdeck::{
    ColorRgba, Frame, FrameKind, ImageFit, ImageFrameData, LayoutDocument, MatchKind, Page,
    PagePreset, PdfExportOptions, PreflightCategory, PreflightSeverity, RectF, RenderOptions,
    ShapeKind, SlideTransition, Story, TextFrameData, TransitionEasing, VideoExportConfig,
    build_video_timeline_plan, document_from_json, document_to_json, evaluate_easing,
    execute_doc_command, expand_master_tokens, export_page_svg, export_pdf_bytes,
    flow_story_across_frames, interpolate_magic_move, list_engine_commands, match_slide_frames,
    new_doc_json, render_deck_frame_rgba, render_page_rgba, run_preflight,
};
use serde_json::{Value, json};

#[test]
fn master_page_inheritance_and_dynamic_page_tokens() {
    let mut doc = LayoutDocument::new("Annual Brand Book", PagePreset::A4Portrait);
    doc.add_slide("Page 2", Some("Typography"), None, Some("master-default"));
    doc.add_slide("Page 3", Some("Color System"), None, Some("master-default"));

    assert_eq!(doc.pages.len(), 3);
    assert_eq!(expand_master_tokens("Page {page} / {total} — {title}", 2, 3, "Annual Brand Book"), "Page 2 / 3 — Annual Brand Book");

    let resolved_p2 = doc.resolve_page_frames(1);
    let has_footer = resolved_p2.iter().any(|f| match &f.kind {
        FrameKind::Text(td) => td.text.contains("Page 2 / 3"),
        _ => false,
    });
    let has_header = resolved_p2.iter().any(|f| match &f.kind {
        FrameKind::Text(td) => td.text.contains("Annual Brand Book"),
        _ => false,
    });
    assert!(has_footer, "expected dynamic master footer `Page 2 / 3`");
    assert!(has_header, "expected dynamic master header with document title");

    assert!(doc.apply_master(1, Some("master-cover")).is_ok());
    assert_eq!(doc.pages[1].master_id.as_deref(), Some("master-cover"));
    assert!(doc.apply_master(99, Some("master-cover")).is_err());
    assert!(doc.apply_master(1, Some("missing-master")).is_err());
}

#[test]
fn stress_100_page_linked_text_flow_zero_lost_text() {
    let mut doc = LayoutDocument::new("100-Page Editorial Book", PagePreset::A4Portrait);
    doc.pages.clear();

    let mut linked_ids = Vec::with_capacity(100);
    for idx in 0..100usize {
        let fid = format!("book-col-p{}", idx + 1);
        linked_ids.push(fid.clone());
        let mut frame = Frame::text_frame(
            fid,
            format!("Article Body P{}", idx + 1),
            RectF::new(44.0, 56.0, 507.0, 728.0),
            "",
            "style-body",
        );
        if let FrameKind::Text(ref mut td) = frame.kind {
            td.columns = 2;
            td.column_gutter_pt = 16.0;
        }
        doc.pages.push(Page {
            id: format!("page-{}", idx + 1),
            name: format!("Page {}", idx + 1),
            master_id: Some("master-default".into()),
            width_pt: 595.28,
            height_pt: 841.89,
            background: None,
            frames: vec![frame],
            speaker_notes: String::new(),
            duration_sec: 4.0,
            transition: SlideTransition::None,
        });
    }

    // Generate a 22,000-word multi-paragraph editorial manuscript.
    let mut manuscript = String::with_capacity(180_000);
    for p in 0..440usize {
        manuscript.push_str("Paragraph ");
        manuscript.push_str(&p.to_string());
        manuscript.push_str(" explores clean typographic rhythm, balanced column cadence, print preflight precision, and rapid multi-page reflow across modern creative publishing studios without clipping or losing any single word across spreads. ");
        manuscript.push_str("Designers combine editorial hierarchy with automated master numbering, crisp vector curves, and instant cross-studio delivery for print press and digital screens.\n");
    }

    doc.stories.push(Story {
        id: "story-book".into(),
        name: "Main Manuscript".into(),
        text: manuscript,
        paragraph_style_id: "style-body".into(),
        linked_frame_ids: linked_ids,
    });

    let start = Instant::now();
    let report = match flow_story_across_frames(&mut doc, "story-book") {
        Ok(r) => r,
        Err(err) => {
            assert!(false, "100-page story flow failed: {err}");
            return;
        }
    };
    let elapsed = start.elapsed();

    assert_eq!(report.frame_results.len(), 100);
    assert!(report.total_words > 20_000);
    assert_eq!(report.placed_words + report.overflow_words, report.total_words, "zero words may ever be lost");
    assert!(report.placed_words > 15_000, "expected thousands of words laid out across 100 pages");
    assert!(elapsed < Duration::from_secs(3), "100-page text flow took too long on weak hardware: {elapsed:?}");

    // Verify overflow indicator accuracy when story exceeds capacity of a single small frame.
    let mut tiny_doc = LayoutDocument::new("Overflow Test", PagePreset::A4Portrait);
    tiny_doc.pages[0].frames = vec![Frame::text_frame(
        "tiny-frame",
        "Tiny Box",
        RectF::new(44.0, 56.0, 120.0, 42.0),
        "",
        "style-body",
    )];
    tiny_doc.stories.push(Story {
        id: "story-tiny".into(),
        name: "Overflow Story".into(),
        text: "One two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen twenty twenty-one twenty-two twenty-three twenty-four.".into(),
        paragraph_style_id: "style-body".into(),
        linked_frame_ids: vec!["tiny-frame".into()],
    });
    let tiny_report = match flow_story_across_frames(&mut tiny_doc, "story-tiny") {
        Ok(r) => r,
        Err(err) => {
            assert!(false, "tiny story flow failed: {err}");
            return;
        }
    };
    assert!(tiny_report.has_overflow);
    assert!(tiny_report.overflow_words > 0);
    assert!(!tiny_report.overflow_text.is_empty());
    assert_eq!(tiny_report.placed_words + tiny_report.overflow_words, tiny_report.total_words);
    let flagged = match &tiny_doc.pages[0].frames[0].kind {
        FrameKind::Text(td) => td.overflow,
        _ => false,
    };
    assert!(flagged, "overflow flag must be raised on last frame");
}

#[test]
fn magic_move_midpoint_interpolation_and_rgba_render() {
    let mut doc = LayoutDocument::new("Morph Deck", PagePreset::Deck16x9);
    doc.pages.clear();

    let mut box_a = Frame::shape_frame(
        "a-box",
        "Hero Card",
        RectF::new(100.0, 100.0, 200.0, 100.0),
        ShapeKind::RoundedRect { radius_pt: 8.0 },
        ColorRgba::rgb(0, 100, 200),
    );
    box_a.semantic_tag = Some("card.primary".into());
    box_a.rotation_deg = 0.0;
    box_a.opacity = 1.0;

    let exiting = Frame::shape_frame(
        "only-on-1",
        "Intro Pill",
        RectF::new(50.0, 400.0, 120.0, 30.0),
        ShapeKind::Badge,
        ColorRgba::WARM_OCHRE,
    );

    let mut box_b = Frame::shape_frame(
        "b-box",
        "Hero Card Expanded",
        RectF::new(300.0, 200.0, 400.0, 200.0),
        ShapeKind::RoundedRect { radius_pt: 8.0 },
        ColorRgba::rgb(200, 100, 0),
    );
    box_b.semantic_tag = Some("card.primary".into());
    box_b.rotation_deg = 90.0;
    box_b.opacity = 0.6;

    let entering = Frame::shape_frame(
        "only-on-2",
        "CTA Pill",
        RectF::new(720.0, 420.0, 160.0, 40.0),
        ShapeKind::Badge,
        ColorRgba::SAGE_FILM,
    );

    doc.pages.push(Page {
        id: "slide-1".into(),
        name: "Slide 1".into(),
        master_id: None,
        width_pt: 960.0,
        height_pt: 540.0,
        background: Some(ColorRgba::DARK_BG),
        frames: vec![box_a, exiting],
        speaker_notes: "Opening slide.".into(),
        duration_sec: 4.0,
        transition: SlideTransition::MagicMove { duration_sec: 0.8, easing: TransitionEasing::EaseInOutCubic },
    });
    doc.pages.push(Page {
        id: "slide-2".into(),
        name: "Slide 2".into(),
        master_id: None,
        width_pt: 960.0,
        height_pt: 540.0,
        background: Some(ColorRgba::DARK_BG),
        frames: vec![box_b, entering],
        speaker_notes: "Second slide.".into(),
        duration_sec: 4.0,
        transition: SlideTransition::None,
    });

    let pairs = match_slide_frames(&doc.pages[0].frames, &doc.pages[1].frames);
    assert!(pairs.iter().any(|p| p.match_kind == MatchKind::SemanticTag));
    assert!(pairs.iter().any(|p| p.match_kind == MatchKind::Entering));
    assert!(pairs.iter().any(|p| p.match_kind == MatchKind::Exiting));

    // Cubic ease-in-out at t=0.5 is exactly 0.5!
    assert!((evaluate_easing(TransitionEasing::EaseInOutCubic, 0.5) - 0.5).abs() < 1e-5);

    let mid = match interpolate_magic_move(&doc, 0, 1, 0.5, TransitionEasing::EaseInOutCubic) {
        Ok(m) => m,
        Err(err) => {
            assert!(false, "magic move failed: {err}");
            return;
        }
    };
    assert_eq!(mid.matched_count, 1);
    assert_eq!(mid.entering_count, 1);
    assert_eq!(mid.exiting_count, 1);

    let morphed = mid.frames.iter().find(|f| f.semantic_tag.as_deref() == Some("card.primary"));
    assert!(morphed.is_some());
    if let Some(mf) = morphed {
        assert!((mf.bounds.x - 200.0).abs() < 0.05);
        assert!((mf.bounds.y - 150.0).abs() < 0.05);
        assert!((mf.bounds.width - 300.0).abs() < 0.05);
        assert!((mf.bounds.height - 150.0).abs() < 0.05);
        assert!((mf.rotation_deg - 45.0).abs() < 0.05);
        assert!((mf.opacity - 0.8).abs() < 0.05);
        if let FrameKind::Shape(ref sh) = mf.kind {
            assert_eq!(sh.fill, ColorRgba::rgb(100, 100, 100));
        } else {
            assert!(false, "expected shape frame");
        }
    }

    let rendered = render_deck_frame_rgba(&doc, &mid, RenderOptions { max_width: 480, max_height: 270, low_spec: true });
    assert_eq!(rendered.width, 480);
    assert_eq!(rendered.height, 270);
    assert_eq!(rendered.pixels.len(), (480 * 270 * 4) as usize);

    // Confirm non-background pixels were rasterized.
    let bg = ColorRgba::DARK_BG;
    let non_bg = rendered
        .pixels
        .chunks_exact(4)
        .filter(|px| px[0] != bg.r || px[1] != bg.g || px[2] != bg.b)
        .count();
    assert!(non_bg > 500, "expected rendered shapes on canvas, got {non_bg} non-bg pixels");
}

#[test]
fn print_preflight_catches_overflow_missing_font_low_dpi_safety_and_ink() {
    let mut doc = LayoutDocument::new("Preflight Audit Print", PagePreset::A4Portrait);
    doc.bleed_pt = 9.0;
    doc.safety_margin_pt = 18.0;

    // 1. Missing font
    if let Some(st) = doc.paragraph_styles.first_mut() {
        st.character.font_family = "MissingDisplayFontPro".into();
    }

    // 2. Overflowing text frame + safety margin intrusion (x=4 < 18pt)
    doc.pages[0].frames.push(Frame {
        id: "bad-text".into(),
        semantic_tag: None,
        name: "Overset Caption".into(),
        bounds: RectF::new(4.0, 50.0, 100.0, 18.0),
        rotation_deg: 0.0,
        opacity: 1.0,
        z_index: 20,
        locked: false,
        visible: true,
        kind: FrameKind::Text(TextFrameData {
            story_id: None,
            text: "This long editorial caption definitely overflows a tiny 18pt tall frame.".into(),
            paragraph_style_id: "style-body".into(),
            columns: 1,
            column_gutter_pt: 8.0,
            padding_pt: 2.0,
            prev_frame_id: None,
            next_frame_id: None,
            overflow: true,
            fill: None,
        }),
    });

    // 3. Low DPI image (placed 3x3 inches = 216x216pt, source only 600x600px -> 200 DPI < 300 DPI)
    doc.pages[0].frames.push(Frame {
        id: "low-dpi-img".into(),
        semantic_tag: None,
        name: "Hero Photo".into(),
        bounds: RectF::new(60.0, 300.0, 216.0, 216.0),
        rotation_deg: 0.0,
        opacity: 1.0,
        z_index: 15,
        locked: false,
        visible: true,
        kind: FrameKind::Image(ImageFrameData {
            asset_ref: "cover_shot.jpg".into(),
            source_width_px: 600,
            source_height_px: 600,
            fit_mode: ImageFit::Cover,
            placeholder_color: ColorRgba::rgb(80, 90, 110),
            caption: String::new(),
        }),
    });

    // 4. Heavy pure-RGB black box -> rich CMYK ink coverage > 300% + edge stops at trim without bleed
    doc.pages[0].frames.push(Frame::shape_frame(
        "heavy-black-bg",
        "Full Edge Banner",
        RectF::new(0.0, 620.0, 595.28, 120.0),
        ShapeKind::Rectangle,
        ColorRgba::rgb(0, 0, 0),
    ));

    let report = run_preflight(&doc);
    assert!(!report.passed);
    assert!(report.error_count >= 2);
    assert!(report.warning_count >= 2);
    assert!(report.max_ink_coverage_pct >= 300.0);
    assert!(report.issues.iter().any(|i| i.category == PreflightCategory::MissingFont && i.severity == PreflightSeverity::Error));
    assert!(report.issues.iter().any(|i| i.category == PreflightCategory::TextOverflow && i.severity == PreflightSeverity::Error));
    assert!(report.issues.iter().any(|i| i.category == PreflightCategory::LowImageDpi));
    assert!(report.issues.iter().any(|i| i.category == PreflightCategory::BleedAndSafety));
    assert!(report.issues.iter().any(|i| i.category == PreflightCategory::InkCoverage));
}

#[test]
fn vector_pdf_1_4_binary_header_xref_offsets_bleed_crop_marks_and_eof() {
    let doc = LayoutDocument::sample_pitch_deck("CoCut Press & Deck Test");
    let opts = PdfExportOptions {
        include_bleed: true,
        include_crop_marks: true,
        ..PdfExportOptions::default()
    };
    let bytes = match export_pdf_bytes(&doc, &opts) {
        Ok(b) => b,
        Err(err) => {
            assert!(false, "PDF export failed: {err}");
            return;
        }
    };

    assert!(bytes.starts_with(b"%PDF-1.4\n"), "PDF must start with %PDF-1.4 header");
    assert!(bytes.ends_with(b"%%EOF\n"), "PDF must end with %%EOF trailer");

    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("/Count 3"), "PDF must report 3 pages in /Pages tree");
    assert!(text.contains("/TrimBox"), "PDF must include /TrimBox");
    assert!(text.contains("/BleedBox"), "PDF must include /BleedBox");
    assert!(text.contains("startxref\n"), "PDF must include startxref");

    // Verify every xref byte offset points directly to `{obj_num} 0 obj\n` in the raw binary stream.
    let xref_pos = match text.rfind("\nxref\n").map(|p| p + 1) {
        Some(p) => p,
        None => {
            assert!(false, "missing xref table");
            return;
        }
    };
    let xref_slice = &text[xref_pos..];
    let mut lines = xref_slice.lines();
    assert_eq!(lines.next(), Some("xref"));
    let header_line = lines.next().unwrap_or("");
    let parts: Vec<&str> = header_line.split_whitespace().collect();
    assert_eq!(parts.len(), 2);
    let total_entries: usize = parts[1].parse().unwrap_or(0);
    assert!(total_entries >= 10, "expected >= 10 PDF objects for 3-page document");
    assert_eq!(lines.next(), Some("0000000000 65535 f "));

    for obj_num in 1..total_entries {
        let entry = lines.next().unwrap_or("");
        let off_str = entry.split_whitespace().next().unwrap_or("");
        let offset: usize = off_str.parse().unwrap_or(usize::MAX);
        let expected_prefix = format!("{obj_num} 0 obj\n");
        assert!(
            offset + expected_prefix.len() <= bytes.len(),
            "xref offset {offset} out of bounds for object {obj_num}"
        );
        assert_eq!(
            &bytes[offset..offset + expected_prefix.len()],
            expected_prefix.as_bytes(),
            "xref offset mismatch for object {obj_num}"
        );
    }
}

#[test]
fn svg_export_escapes_xml_and_renders_shapes_and_text() {
    let doc = LayoutDocument::sample_pitch_deck("Brand & Launch <2026>");
    let svg = match export_page_svg(&doc, 0) {
        Ok(s) => s,
        Err(err) => {
            assert!(false, "SVG export failed: {err}");
            return;
        }
    };
    assert!(svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\""));
    assert!(svg.trim_end().ends_with("</svg>"));
    assert!(svg.contains("Brand &amp; Launch &lt;2026&gt;"), "XML special chars must be escaped");
    assert!(export_page_svg(&doc, 99).is_err());
}

#[test]
fn video_bridge_generates_timed_slides_magic_move_voiceover_and_captions() {
    let doc = LayoutDocument::sample_pitch_deck("Launch Presentation");
    let plan = build_video_timeline_plan(&doc, &VideoExportConfig::default());

    assert_eq!(plan.source_studio, "layoutdeck");
    assert_eq!(plan.fps, 30);
    assert_eq!(plan.slide_segments.len(), 3);
    assert_eq!(plan.transition_segments.len(), 2);
    assert_eq!(plan.voiceover_cues.len(), 3);
    assert!(!plan.captions.is_empty());
    assert!(plan.total_duration_sec >= 15.0);
    assert!(plan.total_frames >= 450);

    // Verify monotonic timeline ordering.
    for w in plan.slide_segments.windows(2) {
        assert!(w[1].start_sec >= w[0].end_sec);
    }
    // Slide 1 -> Slide 2 shares semantic tags (`hero.title`, `hero.accent`, `hero.body`).
    assert!(plan.transition_segments[0].matched_element_count >= 2);
}

#[test]
fn command_api_executes_all_registered_commands_end_to_end() {
    let cmds = list_engine_commands();
    let list = cmds.get("commands").and_then(Value::as_array);
    assert!(list.is_some_and(|a| a.len() >= 8));

    let mut doc_json = new_doc_json("Starter", PagePreset::A4Portrait);

    let r_new = execute_doc_command(&mut doc_json, "layout.newDocument", json!({ "title": "Deck Command Test", "sampleDeck": true }));
    assert!(r_new.is_ok());

    let r_add = execute_doc_command(
        &mut doc_json,
        "layout.addSlide",
        json!({ "name": "Slide 4 — Q&A", "title": "Questions & Next Steps", "speakerNotes": "Thank you for joining us today." }),
    );
    assert!(r_add.is_ok());
    if let Ok(val) = r_add {
        assert_eq!(val.get("totalPages").and_then(Value::as_u64), Some(4));
    }

    let r_master = execute_doc_command(&mut doc_json, "layout.applyMaster", json!({ "pageIndex": 3, "masterId": "master-cover" }));
    assert!(r_master.is_ok());

    let r_flow = execute_doc_command(
        &mut doc_json,
        "layout.flowTextStory",
        json!({
            "storyId": "story-cmd",
            "text": "Threaded story text flowing cleanly into frame p1 body.",
            "linkedFrameIds": ["frame-p1-body"]
        }),
    );
    assert!(r_flow.is_ok());

    let r_mm = execute_doc_command(
        &mut doc_json,
        "layout.renderMagicMove",
        json!({ "fromPage": 0, "toPage": 1, "t": 0.5, "maxWidth": 320, "maxHeight": 180 }),
    );
    assert!(r_mm.is_ok());
    if let Ok(val) = r_mm {
        assert_eq!(val.get("width").and_then(Value::as_u64), Some(320));
        assert_eq!(val.get("height").and_then(Value::as_u64), Some(180));
    }

    let r_pre = execute_doc_command(&mut doc_json, "layout.runPreflight", json!({}));
    assert!(r_pre.is_ok());

    let r_pdf = execute_doc_command(&mut doc_json, "layout.exportPdf", json!({ "includeBleed": true, "includeCropMarks": true }));
    assert!(r_pdf.is_ok());
    if let Ok(val) = r_pdf {
        assert_eq!(val.get("headerValid").and_then(Value::as_bool), Some(true));
        assert_eq!(val.get("eofValid").and_then(Value::as_bool), Some(true));
        assert_eq!(val.get("pageCount").and_then(Value::as_u64), Some(4));
    }

    let r_vid = execute_doc_command(&mut doc_json, "layout.exportVideoTimelinePlan", json!({ "fps": 30 }));
    assert!(r_vid.is_ok());

    let r_svg = execute_doc_command(&mut doc_json, "layout.exportSvg", json!({ "pageIndex": 0 }));
    assert!(r_svg.is_ok());

    let roundtrip = document_from_json(&doc_json);
    assert!(roundtrip.is_ok());
    if let Ok(parsed) = roundtrip {
        assert_eq!(document_to_json(&parsed).get("title").and_then(Value::as_str), Some("Deck Command Test"));
    }
}

#[test]
fn edge_cases_zero_canvas_nan_coords_empty_doc_never_panic() {
    let mut doc = LayoutDocument::new("Edge Cases", PagePreset::Custom { width_pt: f32::NAN, height_pt: f32::INFINITY });
    doc.pages[0].frames.push(Frame::shape_frame(
        "nan-shape",
        "NaN Rect",
        RectF::new(f32::NAN, f32::INFINITY, -50.0, f32::NAN),
        ShapeKind::Ellipse,
        ColorRgba::SLATE_COBALT,
    ));

    let rendered = render_page_rgba(&doc, 0, RenderOptions { max_width: 0, max_height: 0, low_spec: true });
    assert!(rendered.is_ok());
    if let Ok(img) = rendered {
        assert!(img.width >= 1 && img.height >= 1);
        assert_eq!(img.pixels.len(), (img.width as usize) * (img.height as usize) * 4);
    }

    doc.pages.clear();
    assert!(export_pdf_bytes(&doc, &PdfExportOptions::default()).is_err());
    let pre = run_preflight(&doc);
    assert!(!pre.passed);
    assert!(pre.issues.iter().any(|i| i.category == PreflightCategory::EmptyDocument));
}
