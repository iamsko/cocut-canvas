//! Print preflight auditor, pure-Rust multi-page vector PDF 1.4 writer (with bleed & crop marks),
//! and standalone vector SVG exporter.

use std::collections::HashSet;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::document::{
    ChartFrameData, ChartKind, Frame, FrameKind, ImageFrameData, LayoutDocument, ParagraphStyle,
    RectF, ShapeFrameData, ShapeKind, TableFrameData, finite_or,
};
use crate::text_flow::layout_text_in_frame;

const MIN_PRINT_DPI: f32 = 300.0;
const CRITICAL_PRINT_DPI: f32 = 150.0;
const MAX_CMYK_TAC_PCT: f32 = 300.0;
const KAPPA: f32 = 0.552_284_8;

/// Severity level of a preflight inspection finding.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreflightSeverity {
    Error,
    Warning,
    Info,
}

/// Functional category of a preflight finding.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreflightCategory {
    MissingFont,
    TextOverflow,
    LowImageDpi,
    BleedAndSafety,
    InkCoverage,
    EmptyDocument,
}

/// Single actionable pre-press preflight finding.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PreflightIssue {
    pub severity: PreflightSeverity,
    pub category: PreflightCategory,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_index: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_id: Option<String>,
    pub message: String,
    pub suggestion: String,
}

/// Complete print preflight report for a [`LayoutDocument`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PreflightReport {
    pub passed: bool,
    pub error_count: usize,
    pub warning_count: usize,
    pub info_count: usize,
    pub max_ink_coverage_pct: f32,
    pub issues: Vec<PreflightIssue>,
}

/// Options governing pure-Rust vector PDF 1.4 export.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PdfExportOptions {
    pub include_bleed: bool,
    pub include_crop_marks: bool,
    pub crop_mark_length_pt: f32,
    pub crop_mark_offset_pt: f32,
    pub producer: String,
}

impl Default for PdfExportOptions {
    fn default() -> Self {
        Self {
            include_bleed: true,
            include_crop_marks: false,
            crop_mark_length_pt: 14.0,
            crop_mark_offset_pt: 4.0,
            producer: "CoCut Layout & Deck".into(),
        }
    }
}

/// Run a full pre-press print preflight audit across all pages, styles, frames, and ink coverage.
pub fn run_preflight(doc: &LayoutDocument) -> PreflightReport {
    let mut issues = Vec::new();
    let mut max_ink = 0.0_f32;

    if doc.pages.is_empty() {
        issues.push(PreflightIssue {
            severity: PreflightSeverity::Error,
            category: PreflightCategory::EmptyDocument,
            page_index: None,
            frame_id: None,
            message: "Document contains zero pages.".into(),
            suggestion: "Add at least one page or slide before exporting.".into(),
        });
    }

    let known_lower: HashSet<String> = doc
        .known_fonts
        .iter()
        .map(|f| f.trim().to_ascii_lowercase())
        .collect();

    audit_missing_fonts(doc, &known_lower, &mut issues);

    for (page_idx, page) in doc.pages.iter().enumerate() {
        let bg_ink = doc.effective_page_background(page_idx).ink_coverage_pct();
        max_ink = max_ink.max(bg_ink);
        if bg_ink > MAX_CMYK_TAC_PCT {
            issues.push(PreflightIssue {
                severity: PreflightSeverity::Warning,
                category: PreflightCategory::InkCoverage,
                page_index: Some(page_idx),
                frame_id: None,
                message: format!(
                    "Page {} background CMYK ink coverage is {:.0}% (exceeds {:.0}% TAC limit).",
                    page_idx + 1,
                    bg_ink,
                    MAX_CMYK_TAC_PCT
                ),
                suggestion: "Use a press-calibrated rich black (C40 M30 Y30 K100) or lighter tone.".into(),
            });
        }

        let resolved = doc.resolve_page_frames(page_idx);
        for frame in &resolved {
            audit_frame(doc, page_idx, page.width_pt, page.height_pt, frame, &mut max_ink, &mut issues);
        }
    }

    let error_count = issues.iter().filter(|i| i.severity == PreflightSeverity::Error).count();
    let warning_count = issues.iter().filter(|i| i.severity == PreflightSeverity::Warning).count();
    let info_count = issues.iter().filter(|i| i.severity == PreflightSeverity::Info).count();

    PreflightReport {
        passed: error_count == 0,
        error_count,
        warning_count,
        info_count,
        max_ink_coverage_pct: max_ink,
        issues,
    }
}

fn audit_missing_fonts(doc: &LayoutDocument, known_lower: &HashSet<String>, issues: &mut Vec<PreflightIssue>) {
    for style in &doc.paragraph_styles {
        let fam = style.character.font_family.trim();
        if fam.is_empty() || !known_lower.contains(&fam.to_ascii_lowercase()) {
            issues.push(PreflightIssue {
                severity: PreflightSeverity::Error,
                category: PreflightCategory::MissingFont,
                page_index: None,
                frame_id: None,
                message: format!(
                    "Paragraph style `{}` references missing font `{}`.",
                    style.name, style.character.font_family
                ),
                suggestion: "Embed the font or substitute an available family such as Inter or Helvetica.".into(),
            });
        }
    }
}

fn audit_frame(
    doc: &LayoutDocument,
    page_idx: usize,
    page_w: f32,
    page_h: f32,
    frame: &Frame,
    max_ink: &mut f32,
    issues: &mut Vec<PreflightIssue>,
) {
    let bounds = frame.bounds.sanitized();
    let ink = frame.primary_color().ink_coverage_pct();
    *max_ink = max_ink.max(ink);
    if ink > MAX_CMYK_TAC_PCT {
        issues.push(PreflightIssue {
            severity: PreflightSeverity::Warning,
            category: PreflightCategory::InkCoverage,
            page_index: Some(page_idx),
            frame_id: Some(frame.id.clone()),
            message: format!(
                "Frame `{}` has estimated CMYK ink coverage {:.0}% (> {:.0}% limit).",
                frame.name, ink, MAX_CMYK_TAC_PCT
            ),
            suggestion: "Reduce CMYK total ink density to prevent drying smudges on offset presses.".into(),
        });
    }

    match &frame.kind {
        FrameKind::Text(td) => {
            let live_overflow = doc.find_paragraph_style(&td.paragraph_style_id).is_some_and(|st| {
                let (_, ov) =
                    layout_text_in_frame(&td.text, bounds, td.columns, td.column_gutter_pt, td.padding_pt, st);
                ov
            });
            if td.overflow || live_overflow {
                issues.push(PreflightIssue {
                    severity: PreflightSeverity::Error,
                    category: PreflightCategory::TextOverflow,
                    page_index: Some(page_idx),
                    frame_id: Some(frame.id.clone()),
                    message: format!("Text frame `{}` on page {} has overset/overflowing text.", frame.name, page_idx + 1),
                    suggestion: "Link this frame to a continuation frame, enlarge the frame, or tighten leading.".into(),
                });
            }
            check_trim_safety(doc, page_idx, page_w, page_h, frame, issues);
        }
        FrameKind::Image(img) => {
            check_image_dpi(page_idx, frame, img, issues);
            check_bleed_extension(doc, page_idx, page_w, page_h, frame, issues);
        }
        FrameKind::Shape(_) => {
            check_bleed_extension(doc, page_idx, page_w, page_h, frame, issues);
        }
        FrameKind::Table(_) | FrameKind::Chart(_) => {
            check_trim_safety(doc, page_idx, page_w, page_h, frame, issues);
        }
    }
}

fn check_image_dpi(page_idx: usize, frame: &Frame, img: &ImageFrameData, issues: &mut Vec<PreflightIssue>) {
    let bounds = frame.bounds.sanitized();
    let width_in = (bounds.width / 72.0).max(0.01);
    let height_in = (bounds.height / 72.0).max(0.01);
    let dpi_x = (img.source_width_px as f32) / width_in;
    let dpi_y = (img.source_height_px as f32) / height_in;
    let eff_dpi = dpi_x.min(dpi_y);

    if img.source_width_px == 0 || img.source_height_px == 0 || eff_dpi < CRITICAL_PRINT_DPI {
        issues.push(PreflightIssue {
            severity: PreflightSeverity::Error,
            category: PreflightCategory::LowImageDpi,
            page_index: Some(page_idx),
            frame_id: Some(frame.id.clone()),
            message: format!(
                "Image `{}` effective resolution is {:.0} DPI (critical < {:.0} DPI).",
                img.asset_ref, eff_dpi, CRITICAL_PRINT_DPI
            ),
            suggestion: "Replace with a higher-resolution source asset or reduce placed frame size.".into(),
        });
    } else if eff_dpi < MIN_PRINT_DPI {
        issues.push(PreflightIssue {
            severity: PreflightSeverity::Warning,
            category: PreflightCategory::LowImageDpi,
            page_index: Some(page_idx),
            frame_id: Some(frame.id.clone()),
            message: format!(
                "Image `{}` effective resolution is {:.0} DPI (below 300 DPI print standard).",
                img.asset_ref, eff_dpi
            ),
            suggestion: "Target >= 300 DPI for sharp commercial offset printing.".into(),
        });
    }
}

fn check_trim_safety(
    doc: &LayoutDocument,
    page_idx: usize,
    page_w: f32,
    page_h: f32,
    frame: &Frame,
    issues: &mut Vec<PreflightIssue>,
) {
    if frame.locked && frame.id.starts_with("master-") {
        return;
    }
    let safe = finite_or(doc.safety_margin_pt, 12.0).max(0.0);
    if safe <= 0.0 {
        return;
    }
    let b = frame.bounds.sanitized();
    let too_close = b.x < safe || b.y < safe || b.right() > page_w - safe || b.bottom() > page_h - safe;
    if too_close {
        issues.push(PreflightIssue {
            severity: PreflightSeverity::Warning,
            category: PreflightCategory::BleedAndSafety,
            page_index: Some(page_idx),
            frame_id: Some(frame.id.clone()),
            message: format!(
                "Frame `{}` on page {} intrudes into the {:.0}pt trim safety margin.",
                frame.name,
                page_idx + 1,
                safe
            ),
            suggestion: "Move essential text and data frames inside the trim safe zone.".into(),
        });
    }
}

fn check_bleed_extension(
    doc: &LayoutDocument,
    page_idx: usize,
    page_w: f32,
    page_h: f32,
    frame: &Frame,
    issues: &mut Vec<PreflightIssue>,
) {
    let bleed = finite_or(doc.bleed_pt, 0.0).max(0.0);
    if bleed <= 0.0 {
        return;
    }
    let b = frame.bounds.sanitized();
    let near_left = b.x > -bleed * 0.5 && b.x < 4.0;
    let near_top = b.y > -bleed * 0.5 && b.y < 4.0;
    let near_right = b.right() > page_w - 4.0 && b.right() < page_w + bleed * 0.5;
    let near_bottom = b.bottom() > page_h - 4.0 && b.bottom() < page_h + bleed * 0.5;
    if near_left || near_top || near_right || near_bottom {
        issues.push(PreflightIssue {
            severity: PreflightSeverity::Warning,
            category: PreflightCategory::BleedAndSafety,
            page_index: Some(page_idx),
            frame_id: Some(frame.id.clone()),
            message: format!(
                "Edge element `{}` on page {} stops at trim without extending full {:.1}pt bleed.",
                frame.name,
                page_idx + 1,
                bleed
            ),
            suggestion: "Extend full-bleed backgrounds and images past trim by the full bleed allowance.".into(),
        });
    }
}

/// Export the entire multi-page [`LayoutDocument`] as a valid binary **PDF 1.4** document.
pub fn export_pdf_bytes(doc: &LayoutDocument, options: &PdfExportOptions) -> Result<Vec<u8>, String> {
    if doc.pages.is_empty() {
        return Err("cannot export PDF: document has zero pages".into());
    }

    let mut pdf = PdfBuilder::new();
    // Object 1: Catalog, Object 2: Pages tree, Objects 3..=6: Standard Type1 fonts.
    let catalog_id = pdf.reserve_id();
    let pages_id = pdf.reserve_id();
    let font_regular_id = pdf.add_object(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");
    let font_bold_id = pdf.add_object(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>");
    let font_italic_id = pdf.add_object(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Oblique >>");
    let font_mono_id = pdf.add_object(b"<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>");

    let bleed = if options.include_bleed { finite_or(doc.bleed_pt, 0.0).max(0.0) } else { 0.0 };
    let mark_pad = if options.include_crop_marks {
        finite_or(options.crop_mark_length_pt, 14.0).clamp(4.0, 36.0)
            + finite_or(options.crop_mark_offset_pt, 4.0).clamp(1.0, 18.0)
    } else {
        0.0
    };
    let margin_pad = bleed + mark_pad;

    let mut page_obj_ids = Vec::with_capacity(doc.pages.len());

    for (page_idx, page) in doc.pages.iter().enumerate() {
        let trim_w = finite_or(page.width_pt, 595.28).max(36.0);
        let trim_h = finite_or(page.height_pt, 841.89).max(36.0);
        let media_w = trim_w + margin_pad * 2.0;
        let media_h = trim_h + margin_pad * 2.0;

        let stream = build_pdf_page_stream(doc, page_idx, trim_w, trim_h, margin_pad, bleed, options);
        let mut stream_obj = Vec::with_capacity(stream.len() + 64);
        write_bytes_fmt(&mut stream_obj, format_args!("<< /Length {} >>\nstream\n", stream.len()));
        stream_obj.extend_from_slice(stream.as_bytes());
        stream_obj.extend_from_slice(b"\nendstream");
        let content_id = pdf.add_object(&stream_obj);

        let mut page_dict = String::with_capacity(384);
        let _ = write!(
            &mut page_dict,
            "<< /Type /Page /Parent {pages_id} 0 R /MediaBox [0 0 {media_w:.2} {media_h:.2}] \
             /TrimBox [{margin_pad:.2} {margin_pad:.2} {:.2} {:.2}] \
             /BleedBox [{:.2} {:.2} {:.2} {:.2}] \
             /Resources << /Font << /F1 {font_regular_id} 0 R /F2 {font_bold_id} 0 R /F3 {font_italic_id} 0 R /F4 {font_mono_id} 0 R >> >> \
             /Contents {content_id} 0 R >>",
            margin_pad + trim_w,
            margin_pad + trim_h,
            (margin_pad - bleed).max(0.0),
            (margin_pad - bleed).max(0.0),
            margin_pad + trim_w + bleed,
            margin_pad + trim_h + bleed,
        );
        let page_id = pdf.add_object(page_dict.as_bytes());
        page_obj_ids.push(page_id);
    }

    let mut kids = String::with_capacity(page_obj_ids.len() * 10);
    for pid in &page_obj_ids {
        let _ = write!(&mut kids, "{pid} 0 R ");
    }
    let pages_dict = format!("<< /Type /Pages /Kids [ {kids}] /Count {} >>", page_obj_ids.len());
    pdf.set_reserved_object(pages_id, pages_dict.as_bytes());

    let info_dict = format!(
        "<< /Title ({}) /Producer ({}) >>",
        escape_pdf_string(&doc.title),
        escape_pdf_string(&options.producer)
    );
    let info_id = pdf.add_object(info_dict.as_bytes());

    let catalog_dict = format!("<< /Type /Catalog /Pages {pages_id} 0 R >>");
    pdf.set_reserved_object(catalog_id, catalog_dict.as_bytes());

    Ok(pdf.finish(catalog_id, info_id))
}

struct PdfBuilder {
    objects: Vec<Vec<u8>>,
}

impl PdfBuilder {
    fn new() -> Self {
        Self { objects: Vec::new() }
    }

    fn reserve_id(&mut self) -> usize {
        self.objects.push(Vec::new());
        self.objects.len()
    }

    fn add_object(&mut self, body: &[u8]) -> usize {
        self.objects.push(body.to_vec());
        self.objects.len()
    }

    fn set_reserved_object(&mut self, id: usize, body: &[u8]) {
        if let Some(slot) = id.checked_sub(1).and_then(|idx| self.objects.get_mut(idx)) {
            *slot = body.to_vec();
        }
    }

    fn finish(&self, root_id: usize, info_id: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.objects.len() * 256 + 512);
        out.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

        let mut offsets = Vec::with_capacity(self.objects.len() + 1);
        offsets.push(0usize);

        for (idx, body) in self.objects.iter().enumerate() {
            let obj_num = idx + 1;
            offsets.push(out.len());
            write_bytes_fmt(&mut out, format_args!("{obj_num} 0 obj\n"));
            out.extend_from_slice(body);
            out.extend_from_slice(b"\nendobj\n");
        }

        let xref_offset = out.len();
        let total_entries = self.objects.len() + 1;
        write_bytes_fmt(&mut out, format_args!("xref\n0 {total_entries}\n"));
        out.extend_from_slice(b"0000000000 65535 f \n");
        for &off in offsets.iter().skip(1) {
            write_bytes_fmt(&mut out, format_args!("{off:010} 00000 n \n"));
        }

        write_bytes_fmt(
            &mut out,
            format_args!(
                "trailer\n<< /Size {total_entries} /Root {root_id} 0 R /Info {info_id} 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n"
            ),
        );
        out
    }
}

fn write_bytes_fmt(buf: &mut Vec<u8>, args: std::fmt::Arguments<'_>) {
    let _ = std::io::Write::write_fmt(buf, args);
}

fn build_pdf_page_stream(
    doc: &LayoutDocument,
    page_idx: usize,
    trim_w: f32,
    trim_h: f32,
    pad: f32,
    bleed: f32,
    options: &PdfExportOptions,
) -> String {
    let mut s = String::with_capacity(2048);
    let bg = doc.effective_page_background(page_idx);
    let [br, bg_g, bb] = bg.to_rgb_f32();
    let bx = (pad - bleed).max(0.0);
    let by = (pad - bleed).max(0.0);
    let bw = trim_w + bleed * 2.0;
    let bh = trim_h + bleed * 2.0;
    let _ = writeln!(&mut s, "{br:.3} {bg_g:.3} {bb:.3} rg {bx:.2} {by:.2} {bw:.2} {bh:.2} re f");

    let frames = doc.resolve_page_frames(page_idx);
    for frame in &frames {
        if !frame.visible || frame.opacity <= 0.01 {
            continue;
        }
        write_pdf_frame(doc, frame, trim_h, pad, &mut s);
    }

    if options.include_crop_marks {
        write_pdf_crop_marks(trim_w, trim_h, pad, options, &mut s);
    }

    s
}

fn pdf_y(doc_y: f32, trim_h: f32, pad: f32) -> f32 {
    pad + (trim_h - doc_y)
}

fn write_pdf_frame(doc: &LayoutDocument, frame: &Frame, trim_h: f32, pad: f32, out: &mut String) {
    let b = frame.bounds.sanitized();
    match &frame.kind {
        FrameKind::Shape(sh) => write_pdf_shape(b, sh, trim_h, pad, out),
        FrameKind::Image(img) => {
            let [r, g, bl] = img.placeholder_color.to_rgb_f32();
            let px = pad + b.x;
            let py = pdf_y(b.bottom(), trim_h, pad);
            let _ = writeln!(out, "{r:.3} {g:.3} {bl:.3} rg {px:.2} {py:.2} {:.2} {:.2} re f", b.width, b.height);
            let _ = writeln!(out, "0.6 0.6 0.6 RG 0.5 w {px:.2} {py:.2} {:.2} {:.2} re S", b.width, b.height);
        }
        FrameKind::Text(td) => {
            if let Some(fill) = td.fill {
                let [r, g, bl] = fill.to_rgb_f32();
                let px = pad + b.x;
                let py = pdf_y(b.bottom(), trim_h, pad);
                let _ = writeln!(out, "{r:.3} {g:.3} {bl:.3} rg {px:.2} {py:.2} {:.2} {:.2} re f", b.width, b.height);
            }
            if let Some(style) = doc.find_paragraph_style(&td.paragraph_style_id) {
                write_pdf_text(td, b, style, trim_h, pad, out);
            }
        }
        FrameKind::Table(tb) => write_pdf_table(b, tb, trim_h, pad, out),
        FrameKind::Chart(ch) => write_pdf_chart(b, ch, trim_h, pad, out),
    }
}

fn write_pdf_shape(b: RectF, sh: &ShapeFrameData, trim_h: f32, pad: f32, out: &mut String) {
    let [r, g, bl] = sh.fill.to_rgb_f32();
    let px = pad + b.x;
    let py = pdf_y(b.bottom(), trim_h, pad);

    match sh.shape_kind {
        ShapeKind::Rectangle | ShapeKind::Badge => {
            let _ = writeln!(out, "{r:.3} {g:.3} {bl:.3} rg {px:.2} {py:.2} {:.2} {:.2} re f", b.width, b.height);
        }
        ShapeKind::RoundedRect { radius_pt } => {
            let max_rad = finite_or(b.width * 0.5, 0.0).min(finite_or(b.height * 0.5, 0.0)).max(0.0);
            let rad = finite_or(radius_pt, 4.0).clamp(0.0, max_rad);
            let k = rad * KAPPA;
            let x0 = px;
            let y0 = py;
            let x1 = px + b.width;
            let y1 = py + b.height;
            let _ = writeln!(out, "{r:.3} {g:.3} {bl:.3} rg");
            let _ = writeln!(out, "{:.2} {:.2} m", x0 + rad, y0);
            let _ = writeln!(out, "{:.2} {:.2} l", x1 - rad, y0);
            let _ = writeln!(out, "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c", x1 - rad + k, y0, x1, y0 + rad - k, x1, y0 + rad);
            let _ = writeln!(out, "{:.2} {:.2} l", x1, y1 - rad);
            let _ = writeln!(out, "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c", x1, y1 - rad + k, x1 - rad + k, y1, x1 - rad, y1);
            let _ = writeln!(out, "{:.2} {:.2} l", x0 + rad, y1);
            let _ = writeln!(out, "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c", x0 + rad - k, y1, x0, y1 - rad + k, x0, y1 - rad);
            let _ = writeln!(out, "{:.2} {:.2} l", x0, y0 + rad);
            let _ = writeln!(out, "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c f", x0, y0 + rad - k, x0 + rad - k, y0, x0 + rad, y0);
        }
        ShapeKind::Ellipse => {
            let cx = px + b.width * 0.5;
            let cy = py + b.height * 0.5;
            let rx = b.width * 0.5;
            let ry = b.height * 0.5;
            let ox = rx * KAPPA;
            let oy = ry * KAPPA;
            let _ = writeln!(out, "{r:.3} {g:.3} {bl:.3} rg");
            let _ = writeln!(out, "{:.2} {:.2} m", cx + rx, cy);
            let _ = writeln!(out, "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c", cx + rx, cy + oy, cx + ox, cy + ry, cx, cy + ry);
            let _ = writeln!(out, "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c", cx - ox, cy + ry, cx - rx, cy + oy, cx - rx, cy);
            let _ = writeln!(out, "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c", cx - rx, cy - oy, cx - ox, cy - ry, cx, cy - ry);
            let _ = writeln!(out, "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c f", cx + ox, cy - ry, cx + rx, cy - oy, cx + rx, cy);
        }
        ShapeKind::Line => {
            let cy = py + b.height * 0.5;
            let w = finite_or(sh.stroke_width_pt, 1.0).max(0.5);
            let _ = writeln!(out, "{r:.3} {g:.3} {bl:.3} RG {w:.2} w {px:.2} {cy:.2} m {:.2} {cy:.2} l S", px + b.width);
        }
    }

    if let Some(stroke_col) = sh.stroke {
        let [sr, sg, sb] = stroke_col.to_rgb_f32();
        let w = finite_or(sh.stroke_width_pt, 1.0).max(0.5);
        let _ = writeln!(out, "{sr:.3} {sg:.3} {sb:.3} RG {w:.2} w {px:.2} {py:.2} {:.2} {:.2} re S", b.width, b.height);
    }
}

fn write_pdf_text(
    td: &crate::document::TextFrameData,
    bounds: RectF,
    style: &ParagraphStyle,
    trim_h: f32,
    pad: f32,
    out: &mut String,
) {
    let (lines, _) = layout_text_in_frame(&td.text, bounds, td.columns, td.column_gutter_pt, td.padding_pt, style);
    let font_key = pdf_font_key(style);
    let size = finite_or(style.character.font_size_pt, 11.0).clamp(4.0, 240.0);
    let [r, g, b] = style.character.color.to_rgb_f32();

    let _ = writeln!(out, "BT {r:.3} {g:.3} {b:.3} rg {font_key} {size:.2} Tf");
    for line in &lines {
        if line.text.is_empty() {
            continue;
        }
        let lx = pad + line.x;
        let ly = pdf_y(line.y + size * 0.85, trim_h, pad);
        let escaped = escape_pdf_string(&line.text);
        let _ = writeln!(out, "1 0 0 1 {lx:.2} {ly:.2} Tm ({escaped}) Tj");
    }
    let _ = writeln!(out, "ET");
}

fn write_pdf_table(b: RectF, tb: &TableFrameData, trim_h: f32, pad: f32, out: &mut String) {
    let total_rows = 1 + tb.rows.len();
    let cols = tb.headers.len().max(1);
    let row_h = (b.height / total_rows as f32).max(10.0);
    let col_w = (b.width / cols as f32).max(10.0);
    let font_sz = finite_or(tb.font_size_pt, 10.0).clamp(6.0, 36.0);

    let [hr, hg, hb] = tb.header_fill.to_rgb_f32();
    let hx = pad + b.x;
    let hy = pdf_y(b.y + row_h, trim_h, pad);
    let _ = writeln!(out, "{hr:.3} {hg:.3} {hb:.3} rg {hx:.2} {hy:.2} {:.2} {row_h:.2} re f", b.width);

    let [tr, tg, tb_c] = tb.text_color.to_rgb_f32();
    let _ = writeln!(out, "BT {tr:.3} {tg:.3} {tb_c:.3} rg /F2 {font_sz:.2} Tf");
    for (c, head) in tb.headers.iter().enumerate() {
        let tx = pad + b.x + (c as f32) * col_w + 4.0;
        let ty = pdf_y(b.y + row_h * 0.72, trim_h, pad);
        let _ = writeln!(out, "1 0 0 1 {tx:.2} {ty:.2} Tm ({}) Tj", escape_pdf_string(head));
    }
    let _ = writeln!(out, "ET");

    let [sr, sg, sb] = tb.stripe_fill.to_rgb_f32();
    for (r_idx, row) in tb.rows.iter().enumerate() {
        let row_top = b.y + ((r_idx + 1) as f32) * row_h;
        if r_idx % 2 == 1 {
            let ry = pdf_y(row_top + row_h, trim_h, pad);
            let _ = writeln!(out, "{sr:.3} {sg:.3} {sb:.3} rg {hx:.2} {ry:.2} {:.2} {row_h:.2} re f", b.width);
        }
        let _ = writeln!(out, "BT {tr:.3} {tg:.3} {tb_c:.3} rg /F1 {font_sz:.2} Tf");
        for (c, cell) in row.iter().take(cols).enumerate() {
            let tx = pad + b.x + (c as f32) * col_w + 4.0;
            let ty = pdf_y(row_top + row_h * 0.72, trim_h, pad);
            let _ = writeln!(out, "1 0 0 1 {tx:.2} {ty:.2} Tm ({}) Tj", escape_pdf_string(cell));
        }
        let _ = writeln!(out, "ET");
    }

    let [br, bg, bb] = tb.border_color.to_rgb_f32();
    let py = pdf_y(b.bottom(), trim_h, pad);
    let _ = writeln!(out, "{br:.3} {bg:.3} {bb:.3} RG 0.6 w {hx:.2} {py:.2} {:.2} {:.2} re S", b.width, b.height);
}

fn write_pdf_chart(b: RectF, ch: &ChartFrameData, trim_h: f32, pad: f32, out: &mut String) {
    let px = pad + b.x;
    let py = pdf_y(b.bottom(), trim_h, pad);
    let _ = writeln!(out, "0.14 0.16 0.20 rg {px:.2} {py:.2} {:.2} {:.2} re f", b.width, b.height);

    let [tr, tg, tb] = ch.text_color.to_rgb_f32();
    let title_y = pdf_y(b.y + 18.0, trim_h, pad);
    let _ = writeln!(
        out,
        "BT {tr:.3} {tg:.3} {tb:.3} rg /F2 11 Tf 1 0 0 1 {:.2} {title_y:.2} Tm ({}) Tj ET",
        px + 10.0,
        escape_pdf_string(&ch.title)
    );

    if ch.values.is_empty() {
        return;
    }
    let max_val = ch.values.iter().copied().filter(|v| v.is_finite() && *v > 0.0).fold(1.0_f32, f32::max);
    let plot_x = px + 14.0;
    let plot_y = py + 16.0;
    let plot_w = (b.width - 28.0).max(8.0);
    let plot_h = (b.height - 44.0).max(8.0);

    match ch.chart_kind {
        ChartKind::Bar | ChartKind::Pie => {
            let slot = plot_w / ch.values.len() as f32;
            let bar_w = (slot * 0.6).max(3.0);
            for (i, &val) in ch.values.iter().enumerate() {
                let norm = (finite_or(val, 0.0).max(0.0) / max_val).clamp(0.0, 1.0);
                let bh = (plot_h * norm).max(2.0);
                let bx = plot_x + (i as f32) * slot + (slot - bar_w) * 0.5;
                let col = if i % 2 == 0 { ch.accent } else { ch.secondary };
                let [r, g, bl] = col.to_rgb_f32();
                let _ = writeln!(out, "{r:.3} {g:.3} {bl:.3} rg {bx:.2} {plot_y:.2} {bar_w:.2} {bh:.2} re f");
            }
        }
        ChartKind::HorizontalBar => {
            let slot = plot_h / ch.values.len() as f32;
            let bar_h = (slot * 0.6).max(3.0);
            for (i, &val) in ch.values.iter().enumerate() {
                let norm = (finite_or(val, 0.0).max(0.0) / max_val).clamp(0.0, 1.0);
                let bw = (plot_w * norm).max(2.0);
                let by = plot_y + (i as f32) * slot + (slot - bar_h) * 0.5;
                let col = if i % 2 == 0 { ch.accent } else { ch.secondary };
                let [r, g, bl] = col.to_rgb_f32();
                let _ = writeln!(out, "{r:.3} {g:.3} {bl:.3} rg {plot_x:.2} {by:.2} {bw:.2} {bar_h:.2} re f");
            }
        }
        ChartKind::Line => {
            let [r, g, bl] = ch.accent.to_rgb_f32();
            let count = ch.values.len();
            let step = if count > 1 { plot_w / (count - 1) as f32 } else { 0.0 };
            let _ = writeln!(out, "{r:.3} {g:.3} {bl:.3} RG 1.8 w");
            for (i, &val) in ch.values.iter().enumerate() {
                let norm = (finite_or(val, 0.0).max(0.0) / max_val).clamp(0.0, 1.0);
                let lx = plot_x + (i as f32) * step;
                let ly = plot_y + plot_h * norm;
                let op = if i == 0 { 'm' } else { 'l' };
                let _ = writeln!(out, "{lx:.2} {ly:.2} {op}");
            }
            let _ = writeln!(out, "S");
        }
    }
}

fn write_pdf_crop_marks(trim_w: f32, trim_h: f32, pad: f32, options: &PdfExportOptions, out: &mut String) {
    let len = finite_or(options.crop_mark_length_pt, 14.0).clamp(4.0, 36.0);
    let off = finite_or(options.crop_mark_offset_pt, 4.0).clamp(1.0, 18.0);
    let x0 = pad;
    let y0 = pad;
    let x1 = pad + trim_w;
    let y1 = pad + trim_h;

    let _ = writeln!(out, "0 0 0 RG 0.35 w");
    // Bottom-left
    let _ = writeln!(out, "{:.2} {y0:.2} m {:.2} {y0:.2} l S", (x0 - off - len).max(0.0), (x0 - off).max(0.0));
    let _ = writeln!(out, "{x0:.2} {:.2} m {x0:.2} {:.2} l S", (y0 - off - len).max(0.0), (y0 - off).max(0.0));
    // Bottom-right
    let _ = writeln!(out, "{:.2} {y0:.2} m {:.2} {y0:.2} l S", x1 + off, x1 + off + len);
    let _ = writeln!(out, "{x1:.2} {:.2} m {x1:.2} {:.2} l S", (y0 - off - len).max(0.0), (y0 - off).max(0.0));
    // Top-left
    let _ = writeln!(out, "{:.2} {y1:.2} m {:.2} {y1:.2} l S", (x0 - off - len).max(0.0), (x0 - off).max(0.0));
    let _ = writeln!(out, "{x0:.2} {:.2} m {x0:.2} {:.2} l S", y1 + off, y1 + off + len);
    // Top-right
    let _ = writeln!(out, "{:.2} {y1:.2} m {:.2} {y1:.2} l S", x1 + off, x1 + off + len);
    let _ = writeln!(out, "{x1:.2} {:.2} m {x1:.2} {:.2} l S", y1 + off, y1 + off + len);
}

fn pdf_font_key(style: &ParagraphStyle) -> &'static str {
    let fam = style.character.font_family.to_ascii_lowercase();
    if fam.contains("mono") || fam.contains("courier") {
        "/F4"
    } else if style.character.bold {
        "/F2"
    } else if style.character.italic {
        "/F3"
    } else {
        "/F1"
    }
}

/// Escape parentheses, backslashes, and non-printable bytes for PDF literal strings.
pub fn escape_pdf_string(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 8);
    for ch in input.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            c if c.is_ascii() && !c.is_ascii_control() => out.push(c),
            '—' | '–' => out.push('-'),
            '’' | '‘' => out.push('\''),
            '“' | '”' => out.push('"'),
            _ => out.push(' '),
        }
    }
    out
}

/// Export a single page of `doc` as a standalone vector SVG 1.1 document.
pub fn export_page_svg(doc: &LayoutDocument, page_index: usize) -> Result<String, String> {
    let page = doc
        .pages
        .get(page_index)
        .ok_or_else(|| format!("page index {page_index} out of bounds"))?;
    let w = finite_or(page.width_pt, 595.28).max(1.0);
    let h = finite_or(page.height_pt, 841.89).max(1.0);
    let bg = doc.effective_page_background(page_index);

    let mut svg = String::with_capacity(2048);
    let _ = writeln!(
        &mut svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {w:.2} {h:.2}\" width=\"{w:.2}\" height=\"{h:.2}\">"
    );
    let _ = writeln!(
        &mut svg,
        "  <rect x=\"0\" y=\"0\" width=\"{w:.2}\" height=\"{h:.2}\" fill=\"{}\" />",
        bg.to_hex()
    );

    for frame in doc.resolve_page_frames(page_index) {
        if !frame.visible || frame.opacity <= 0.01 {
            continue;
        }
        write_svg_frame(doc, &frame, &mut svg);
    }

    svg.push_str("</svg>\n");
    Ok(svg)
}

fn write_svg_frame(doc: &LayoutDocument, frame: &Frame, out: &mut String) {
    let b = frame.bounds.sanitized();
    let op = finite_or(frame.opacity, 1.0).clamp(0.0, 1.0);
    match &frame.kind {
        FrameKind::Shape(sh) => write_svg_shape(b, sh, op, out),
        FrameKind::Image(img) => {
            let _ = writeln!(
                out,
                "  <rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" fill=\"{}\" opacity=\"{op:.3}\" />",
                b.x,
                b.y,
                b.width,
                b.height,
                img.placeholder_color.to_hex()
            );
        }
        FrameKind::Text(td) => {
            if let Some(fill) = td.fill {
                let _ = writeln!(
                    out,
                    "  <rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" fill=\"{}\" opacity=\"{op:.3}\" />",
                    b.x,
                    b.y,
                    b.width,
                    b.height,
                    fill.to_hex()
                );
            }
            if let Some(style) = doc.find_paragraph_style(&td.paragraph_style_id) {
                let (lines, _) =
                    layout_text_in_frame(&td.text, b, td.columns, td.column_gutter_pt, td.padding_pt, style);
                let sz = finite_or(style.character.font_size_pt, 11.0).clamp(4.0, 240.0);
                let weight = if style.character.bold { "700" } else { "400" };
                for line in &lines {
                    let _ = writeln!(
                        out,
                        "  <text x=\"{:.2}\" y=\"{:.2}\" font-family=\"{}\" font-size=\"{sz:.1}\" font-weight=\"{weight}\" fill=\"{}\" opacity=\"{op:.3}\">{}</text>",
                        line.x,
                        line.y + sz * 0.85,
                        escape_xml(&style.character.font_family),
                        style.character.color.to_hex(),
                        escape_xml(&line.text)
                    );
                }
            }
        }
        FrameKind::Table(tb) => {
            let _ = writeln!(
                out,
                "  <rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" fill=\"{}\" stroke=\"{}\" stroke-width=\"1\" opacity=\"{op:.3}\" />",
                b.x,
                b.y,
                b.width,
                b.height,
                tb.header_fill.to_hex(),
                tb.border_color.to_hex()
            );
        }
        FrameKind::Chart(ch) => {
            let _ = writeln!(
                out,
                "  <rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" fill=\"#20242C\" stroke=\"{}\" stroke-width=\"1\" opacity=\"{op:.3}\" />",
                b.x,
                b.y,
                b.width,
                b.height,
                ch.accent.to_hex()
            );
        }
    }
}

fn write_svg_shape(b: RectF, sh: &ShapeFrameData, op: f32, out: &mut String) {
    let fill = sh.fill.to_hex();
    let stroke_attr = match sh.stroke {
        Some(sc) => format!(" stroke=\"{}\" stroke-width=\"{:.2}\"", sc.to_hex(), finite_or(sh.stroke_width_pt, 1.0).max(0.5)),
        None => String::new(),
    };
    match sh.shape_kind {
        ShapeKind::Rectangle | ShapeKind::Badge => {
            let _ = writeln!(
                out,
                "  <rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" fill=\"{fill}\"{stroke_attr} opacity=\"{op:.3}\" />",
                b.x, b.y, b.width, b.height
            );
        }
        ShapeKind::RoundedRect { radius_pt } => {
            let max_rx = finite_or(b.width * 0.5, 0.0).min(finite_or(b.height * 0.5, 0.0)).max(0.0);
            let rx = finite_or(radius_pt, 4.0).clamp(0.0, max_rx);
            let _ = writeln!(
                out,
                "  <rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" rx=\"{rx:.2}\" fill=\"{fill}\"{stroke_attr} opacity=\"{op:.3}\" />",
                b.x, b.y, b.width, b.height
            );
        }
        ShapeKind::Ellipse => {
            let _ = writeln!(
                out,
                "  <ellipse cx=\"{:.2}\" cy=\"{:.2}\" rx=\"{:.2}\" ry=\"{:.2}\" fill=\"{fill}\"{stroke_attr} opacity=\"{op:.3}\" />",
                b.x + b.width * 0.5,
                b.y + b.height * 0.5,
                b.width * 0.5,
                b.height * 0.5
            );
        }
        ShapeKind::Line => {
            let cy = b.y + b.height * 0.5;
            let sw = finite_or(sh.stroke_width_pt, 1.0).max(0.5);
            let _ = writeln!(
                out,
                "  <line x1=\"{:.2}\" y1=\"{cy:.2}\" x2=\"{:.2}\" y2=\"{cy:.2}\" stroke=\"{fill}\" stroke-width=\"{sw:.2}\" opacity=\"{op:.3}\" />",
                b.x,
                b.right()
            );
        }
    }
}

fn escape_xml(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 8);
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}
