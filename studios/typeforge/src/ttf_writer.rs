//! Spec-compliant binary TrueType (`.ttf`) writer and integrity verifier.
//!
//! Writes a valid big-endian `sfnt` header (`0x00010000`) and 4-byte-aligned,
//! checksummed tables in strict ASCII order:
//! `OS/2`, `cmap`, `glyf`, `head`, `hhea`, `hmtx`, `loca`, `maxp`, `name`, `post`.

use serde::{Deserialize, Serialize};

use crate::glyph::{Contour, FontError, FontMaster, FontMeta, FontProject, Glyph};
use crate::interpolate::materialize_instance;

const SFNT_TRUETYPE_MAGIC: u32 = 0x0001_0000;
const HEAD_MAGIC: u32 = 0x5F0F_3CF5;
const CHECKSUM_ADJUSTMENT_CONST: u32 = 0xB1B0_AFBA;

/// Summary of one table entry read back from a `.ttf` binary.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TtfTableSummary {
    pub tag: String,
    pub checksum: u32,
    pub computed_checksum: u32,
    pub offset: u32,
    pub length: u32,
}

/// Verification report produced by [`verify_ttf_integrity`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TtfReport {
    pub magic: u32,
    pub byte_len: usize,
    pub num_tables: u16,
    pub tags_sorted: bool,
    pub all_checksums_valid: bool,
    pub head_magic_valid: bool,
    pub checksum_adjustment_valid: bool,
    pub tables: Vec<TtfTableSummary>,
}

struct BuiltGlyph {
    codepoint: Option<u32>,
    bytes: Vec<u8>,
    advance_width: u16,
    lsb: i16,
    x_min: i16,
    y_min: i16,
    x_max: i16,
    y_max: i16,
    num_points: u16,
    num_contours: u16,
}

struct FontMetricsSummary {
    num_glyphs: u16,
    max_points: u16,
    max_contours: u16,
    x_min: i16,
    y_min: i16,
    x_max: i16,
    y_max: i16,
    max_advance: u16,
    min_lsb: i16,
    min_rsb: i16,
    x_max_extent: i16,
    avg_char_width: i16,
    first_char: u16,
    last_char: u16,
}

/// Encode the active interpolated instance of `project` as a valid `.ttf` byte buffer.
pub fn write_ttf_bytes(project: &FontProject) -> Result<Vec<u8>, FontError> {
    let instance = materialize_instance(project);
    if instance.glyphs.is_empty() {
        return Err(FontError::TtfEncode("cannot export font with zero glyphs".into()));
    }
    let glyphs = build_glyph_set(&instance, &project.meta);
    let summary = summarize_glyphs(&glyphs);
    let (glyf_buf, loca_buf) = assemble_glyf_and_loca(&glyphs);
    let hmtx_buf = build_hmtx(&glyphs);
    let cmap_buf = build_cmap_format4(&glyphs)?;
    let head_buf = build_head(&project.meta, &summary, project.weight, project.slant_deg);
    let hhea_buf = build_hhea(&project.meta, &summary);
    let maxp_buf = build_maxp(&summary);
    let os2_buf = build_os2(&project.meta, &summary, project.weight, project.slant_deg);
    let name_buf = build_name(&project.meta, project.weight, project.slant_deg);
    let post_buf = build_post(project.slant_deg);

    // Strictly sorted by ASCII tag bytes.
    let mut tables: Vec<([u8; 4], Vec<u8>)> = vec![
        (*b"OS/2", os2_buf),
        (*b"cmap", cmap_buf),
        (*b"glyf", glyf_buf),
        (*b"head", head_buf),
        (*b"hhea", hhea_buf),
        (*b"hmtx", hmtx_buf),
        (*b"loca", loca_buf),
        (*b"maxp", maxp_buf),
        (*b"name", name_buf),
        (*b"post", post_buf),
    ];
    tables.sort_by_key(|(tag, _)| *tag);
    Ok(pack_sfnt(tables))
}

fn build_glyph_set(master: &FontMaster, meta: &FontMeta) -> Vec<BuiltGlyph> {
    let mut out = Vec::with_capacity(master.glyphs.len() + 1);
    // Glyph ID 0: required `.notdef` tofu rectangle.
    let notdef = Glyph {
        codepoint: 0,
        name: ".notdef".into(),
        contours: vec![
            Contour::rect_cw(50.0, 0.0, 450.0, meta.ascender.max(600) as f32),
            Contour::rect_ccw(110.0, 60.0, 390.0, (meta.ascender.max(600) - 60) as f32),
        ],
        advance_width: 500,
        left_side_bearing: 50,
    };
    out.push(encode_single_glyph(None, &notdef));
    for (&cp, g) in &master.glyphs {
        if cp <= 0xFFFF && cp != 0 {
            out.push(encode_single_glyph(Some(cp), g));
        }
    }
    out
}

fn encode_single_glyph(codepoint: Option<u32>, glyph: &Glyph) -> BuiltGlyph {
    if glyph.contours.is_empty() {
        return BuiltGlyph {
            codepoint,
            bytes: Vec::new(),
            advance_width: glyph.advance_width,
            lsb: glyph.left_side_bearing,
            x_min: 0,
            y_min: 0,
            x_max: 0,
            y_max: 0,
            num_points: 0,
            num_contours: 0,
        };
    }
    let bounds = glyph.bounds();
    let valid_contours: Vec<&Contour> = glyph.contours.iter().filter(|c| !c.points.is_empty()).collect();
    let mut buf = Vec::new();
    push_i16(&mut buf, valid_contours.len() as i16);
    push_i16(&mut buf, bounds.x_min);
    push_i16(&mut buf, bounds.y_min);
    push_i16(&mut buf, bounds.x_max);
    push_i16(&mut buf, bounds.y_max);

    let mut total_pts = 0usize;
    let mut flags = Vec::new();
    let mut x_coords = Vec::new();
    let mut y_coords = Vec::new();
    let mut prev_x = 0i16;
    let mut prev_y = 0i16;

    for c in &valid_contours {
        for p in &c.points {
            let ix = p.x.round().clamp(i16::MIN as f32, i16::MAX as f32) as i16;
            let iy = p.y.round().clamp(i16::MIN as f32, i16::MAX as f32) as i16;
            flags.push(if p.on_curve { 0x01u8 } else { 0x00u8 });
            push_i16(&mut x_coords, ix.wrapping_sub(prev_x));
            push_i16(&mut y_coords, iy.wrapping_sub(prev_y));
            prev_x = ix;
            prev_y = iy;
            total_pts += 1;
        }
        push_u16(&mut buf, (total_pts - 1) as u16);
    }
    push_u16(&mut buf, 0); // instructionLength
    buf.extend_from_slice(&flags);
    buf.extend_from_slice(&x_coords);
    buf.extend_from_slice(&y_coords);
    while buf.len() % 4 != 0 {
        buf.push(0);
    }
    BuiltGlyph {
        codepoint,
        bytes: buf,
        advance_width: glyph.advance_width,
        lsb: glyph.left_side_bearing,
        x_min: bounds.x_min,
        y_min: bounds.y_min,
        x_max: bounds.x_max,
        y_max: bounds.y_max,
        num_points: total_pts as u16,
        num_contours: valid_contours.len() as u16,
    }
}

fn summarize_glyphs(glyphs: &[BuiltGlyph]) -> FontMetricsSummary {
    let mut max_points = 0u16;
    let mut max_contours = 0u16;
    let mut x_min = i16::MAX;
    let mut y_min = i16::MAX;
    let mut x_max = i16::MIN;
    let mut y_max = i16::MIN;
    let mut max_advance = 0u16;
    let mut min_lsb = i16::MAX;
    let mut min_rsb = i16::MAX;
    let mut x_max_extent = i16::MIN;
    let mut adv_sum = 0u64;
    let mut first_char = u16::MAX;
    let mut last_char = 0u16;

    for g in glyphs {
        max_points = max_points.max(g.num_points);
        max_contours = max_contours.max(g.num_contours);
        max_advance = max_advance.max(g.advance_width);
        adv_sum += g.advance_width as u64;
        if let Some(cp) = g.codepoint {
            let cu = cp as u16;
            first_char = first_char.min(cu);
            last_char = last_char.max(cu);
        }
        if !g.bytes.is_empty() {
            x_min = x_min.min(g.x_min);
            y_min = y_min.min(g.y_min);
            x_max = x_max.max(g.x_max);
            y_max = y_max.max(g.y_max);
            min_lsb = min_lsb.min(g.lsb);
            let width = g.x_max.saturating_sub(g.x_min);
            let rsb = g.advance_width as i16 - g.lsb - width;
            min_rsb = min_rsb.min(rsb);
            x_max_extent = x_max_extent.max(g.lsb.saturating_add(width));
        }
    }
    if x_min == i16::MAX {
        x_min = 0;
        y_min = 0;
        x_max = 0;
        y_max = 0;
        min_lsb = 0;
        min_rsb = 0;
        x_max_extent = 0;
    }
    if first_char == u16::MAX {
        first_char = 0x20;
        last_char = 0x20;
    }
    FontMetricsSummary {
        num_glyphs: glyphs.len() as u16,
        max_points,
        max_contours,
        x_min,
        y_min,
        x_max,
        y_max,
        max_advance,
        min_lsb,
        min_rsb,
        x_max_extent,
        avg_char_width: (adv_sum / glyphs.len().max(1) as u64) as i16,
        first_char,
        last_char,
    }
}

fn assemble_glyf_and_loca(glyphs: &[BuiltGlyph]) -> (Vec<u8>, Vec<u8>) {
    let mut glyf = Vec::new();
    let mut loca = Vec::with_capacity((glyphs.len() + 1) * 4);
    for g in glyphs {
        push_u32(&mut loca, glyf.len() as u32);
        glyf.extend_from_slice(&g.bytes);
    }
    push_u32(&mut loca, glyf.len() as u32);
    (glyf, loca)
}

fn build_hmtx(glyphs: &[BuiltGlyph]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(glyphs.len() * 4);
    for g in glyphs {
        push_u16(&mut buf, g.advance_width);
        push_i16(&mut buf, g.lsb);
    }
    buf
}

fn build_cmap_format4(glyphs: &[BuiltGlyph]) -> Result<Vec<u8>, FontError> {
    let mut mappings: Vec<(u16, u16)> = Vec::new();
    for (gid, g) in glyphs.iter().enumerate() {
        if let Some(cp) = g.codepoint
            && cp <= 0xFFFE
        {
            mappings.push((cp as u16, gid as u16));
        }
    }
    mappings.sort_by_key(|(cp, _)| *cp);
    // Group contiguous (codepoint, glyph_id) runs where glyph_id - cp is constant.
    let mut segs: Vec<(u16, u16, i16)> = Vec::new();
    for (cp, gid) in mappings {
        let delta = (gid as i32 - cp as i32) as i16;
        if let Some(last) = segs.last_mut()
            && last.1.saturating_add(1) == cp
            && last.2 == delta
        {
            last.1 = cp;
        } else {
            segs.push((cp, cp, delta));
        }
    }
    // Mandatory sentinel segment mapping 0xFFFF -> .notdef (gid 0).
    segs.push((0xFFFF, 0xFFFF, 1));
    let seg_count = segs.len();
    if seg_count > 4096 {
        return Err(FontError::TtfEncode("too many cmap format 4 segments".into()));
    }
    let seg_count_x2 = (seg_count * 2) as u16;
    let entry_selector = largest_pow2_exp(seg_count);
    let search_range = (1u16 << entry_selector) * 2;
    let range_shift = seg_count_x2.saturating_sub(search_range);

    let mut sub = Vec::new();
    push_u16(&mut sub, 4); // format
    push_u16(&mut sub, 0); // length placeholder
    push_u16(&mut sub, 0); // language
    push_u16(&mut sub, seg_count_x2);
    push_u16(&mut sub, search_range);
    push_u16(&mut sub, entry_selector as u16);
    push_u16(&mut sub, range_shift);
    for &(_, end, _) in &segs {
        push_u16(&mut sub, end);
    }
    push_u16(&mut sub, 0); // reservedPad
    for &(start, _, _) in &segs {
        push_u16(&mut sub, start);
    }
    for &(_, _, delta) in &segs {
        push_i16(&mut sub, delta);
    }
    for _ in &segs {
        push_u16(&mut sub, 0); // idRangeOffset
    }
    let sub_len = sub.len() as u16;
    write_u16_at(&mut sub, 2, sub_len);

    let mut cmap = Vec::with_capacity(20 + sub.len());
    push_u16(&mut cmap, 0); // version
    push_u16(&mut cmap, 2); // numTables
    // Unicode BMP
    push_u16(&mut cmap, 0);
    push_u16(&mut cmap, 3);
    push_u32(&mut cmap, 20);
    // Windows Unicode BMP
    push_u16(&mut cmap, 3);
    push_u16(&mut cmap, 1);
    push_u32(&mut cmap, 20);
    cmap.extend_from_slice(&sub);
    Ok(cmap)
}

fn build_head(meta: &FontMeta, s: &FontMetricsSummary, weight: f32, slant_deg: f32) -> Vec<u8> {
    let mut mac_style = 0u16;
    if weight >= 600.0 {
        mac_style |= 0x0001;
    }
    if slant_deg.abs() >= 3.0 {
        mac_style |= 0x0002;
    }
    let mut b = Vec::with_capacity(54);
    push_u16(&mut b, 1);
    push_u16(&mut b, 0);
    push_u32(&mut b, 0x0001_0000); // fontRevision 1.0
    push_u32(&mut b, 0); // checkSumAdjustment placeholder (offset 8)
    push_u32(&mut b, HEAD_MAGIC);
    push_u16(&mut b, 0x000B); // flags
    push_u16(&mut b, meta.units_per_em);
    push_i64(&mut b, 3_786_912_000); // created (Mac epoch ~2024)
    push_i64(&mut b, 3_786_912_000); // modified
    push_i16(&mut b, s.x_min);
    push_i16(&mut b, s.y_min);
    push_i16(&mut b, s.x_max);
    push_i16(&mut b, s.y_max);
    push_u16(&mut b, mac_style);
    push_u16(&mut b, 8); // lowestRecPPEM
    push_i16(&mut b, 2); // fontDirectionHint
    push_i16(&mut b, 1); // indexToLocFormat = long (u32)
    push_i16(&mut b, 0); // glyphDataFormat
    b
}

fn build_hhea(meta: &FontMeta, s: &FontMetricsSummary) -> Vec<u8> {
    let mut b = Vec::with_capacity(36);
    push_u16(&mut b, 1);
    push_u16(&mut b, 0);
    push_i16(&mut b, meta.ascender);
    push_i16(&mut b, meta.descender);
    push_i16(&mut b, meta.line_gap);
    push_u16(&mut b, s.max_advance);
    push_i16(&mut b, s.min_lsb);
    push_i16(&mut b, s.min_rsb);
    push_i16(&mut b, s.x_max_extent);
    push_i16(&mut b, 1); // caretSlopeRise
    push_i16(&mut b, 0); // caretSlopeRun
    push_i16(&mut b, 0); // caretOffset
    for _ in 0..4 {
        push_i16(&mut b, 0);
    }
    push_i16(&mut b, 0); // metricDataFormat
    push_u16(&mut b, s.num_glyphs);
    b
}

fn build_maxp(s: &FontMetricsSummary) -> Vec<u8> {
    let mut b = Vec::with_capacity(32);
    push_u32(&mut b, SFNT_TRUETYPE_MAGIC);
    push_u16(&mut b, s.num_glyphs);
    push_u16(&mut b, s.max_points);
    push_u16(&mut b, s.max_contours);
    push_u16(&mut b, 0); // maxCompositePoints
    push_u16(&mut b, 0); // maxCompositeContours
    push_u16(&mut b, 2); // maxZones
    push_u16(&mut b, 0); // maxTwilightPoints
    push_u16(&mut b, 0); // maxStorage
    push_u16(&mut b, 0); // maxFunctionDefs
    push_u16(&mut b, 0); // maxInstructionDefs
    push_u16(&mut b, 0); // maxStackElements
    push_u16(&mut b, 0); // maxSizeOfInstructions
    push_u16(&mut b, 0); // maxComponentElements
    push_u16(&mut b, 0); // maxComponentDepth
    b
}

fn build_os2(meta: &FontMeta, s: &FontMetricsSummary, weight: f32, slant_deg: f32) -> Vec<u8> {
    let is_bold = weight >= 600.0;
    let is_italic = slant_deg.abs() >= 3.0;
    let mut fs_sel = 0u16;
    if is_italic {
        fs_sel |= 0x0001;
    }
    if is_bold {
        fs_sel |= 0x0020;
    }
    if !is_bold && !is_italic {
        fs_sel |= 0x0040; // REGULAR
    }
    let upm = meta.units_per_em as i16;
    let mut b = Vec::with_capacity(96);
    push_u16(&mut b, 3); // version 3
    push_i16(&mut b, s.avg_char_width);
    push_u16(&mut b, weight.round().clamp(100.0, 900.0) as u16);
    push_u16(&mut b, 5); // usWidthClass = Medium
    push_u16(&mut b, 0); // fsType = Installable
    push_i16(&mut b, upm / 2); // ySubscriptXSize
    push_i16(&mut b, upm / 2); // ySubscriptYSize
    push_i16(&mut b, 0);
    push_i16(&mut b, upm / 10); // ySubscriptYOffset
    push_i16(&mut b, upm / 2); // ySuperscriptXSize
    push_i16(&mut b, upm / 2); // ySuperscriptYSize
    push_i16(&mut b, 0);
    push_i16(&mut b, upm / 3); // ySuperscriptYOffset
    push_i16(&mut b, (upm / 20).max(20)); // yStrikeoutSize
    push_i16(&mut b, upm / 4); // yStrikeoutPosition
    push_i16(&mut b, 0); // sFamilyClass
    b.extend_from_slice(&[2, 0, 5, 3, 0, 0, 0, 0, 0, 0]); // panose
    push_u32(&mut b, 1); // ulUnicodeRange1: Basic Latin
    push_u32(&mut b, 0);
    push_u32(&mut b, 0);
    push_u32(&mut b, 0);
    b.extend_from_slice(b"CCUT"); // achVendID
    push_u16(&mut b, fs_sel);
    push_u16(&mut b, s.first_char);
    push_u16(&mut b, s.last_char);
    push_i16(&mut b, meta.ascender);
    push_i16(&mut b, meta.descender);
    push_i16(&mut b, meta.line_gap);
    push_u16(&mut b, meta.ascender.max(0) as u16);
    push_u16(&mut b, meta.descender.unsigned_abs());
    push_u32(&mut b, 1); // Latin 1 code page
    push_u32(&mut b, 0);
    push_i16(&mut b, (meta.ascender as f32 * 0.65).round() as i16); // sxHeight
    push_i16(&mut b, (meta.ascender as f32 * 0.875).round() as i16); // sCapHeight
    push_u16(&mut b, 0); // usDefaultChar
    push_u16(&mut b, 32); // usBreakChar
    push_u16(&mut b, 0); // usMaxContext
    b
}

fn build_name(meta: &FontMeta, weight: f32, slant_deg: f32) -> Vec<u8> {
    let sub = if weight >= 600.0 && slant_deg.abs() >= 3.0 {
        "Bold Italic".to_string()
    } else if weight >= 600.0 {
        "Bold".to_string()
    } else if slant_deg.abs() >= 3.0 {
        "Italic".to_string()
    } else {
        meta.subfamily_name.clone()
    };
    let full = format!("{} {}", meta.family_name, sub);
    let ps = format!("{}-{}", meta.family_name.replace(' ', ""), sub.replace(' ', ""));
    let records: [(u16, &str); 7] = [
        (0, "Created with CoCut TypeForge"),
        (1, &meta.family_name),
        (2, &sub),
        (3, &ps),
        (4, &full),
        (5, &meta.version_string),
        (6, &ps),
    ];
    let mut storage = Vec::new();
    let mut header = Vec::with_capacity(6 + records.len() * 12);
    push_u16(&mut header, 0); // format
    push_u16(&mut header, records.len() as u16);
    push_u16(&mut header, (6 + records.len() * 12) as u16);
    for (name_id, text) in records {
        let off = storage.len() as u16;
        for unit in text.encode_utf16() {
            push_u16(&mut storage, unit);
        }
        let len = storage.len() as u16 - off;
        push_u16(&mut header, 3); // Windows
        push_u16(&mut header, 1); // Unicode BMP
        push_u16(&mut header, 0x0409); // en-US
        push_u16(&mut header, name_id);
        push_u16(&mut header, len);
        push_u16(&mut header, off);
    }
    header.extend_from_slice(&storage);
    header
}

fn build_post(slant_deg: f32) -> Vec<u8> {
    let fixed_italic = ((-slant_deg as f64) * 65536.0).round() as i32;
    let mut b = Vec::with_capacity(32);
    push_u32(&mut b, 0x0003_0000); // post v3.0
    push_u32(&mut b, fixed_italic as u32);
    push_i16(&mut b, -100); // underlinePosition
    push_i16(&mut b, 50); // underlineThickness
    push_u32(&mut b, 0); // isFixedPitch
    for _ in 0..4 {
        push_u32(&mut b, 0);
    }
    b
}

fn pack_sfnt(tables: Vec<([u8; 4], Vec<u8>)>) -> Vec<u8> {
    let num_tables = tables.len() as u16;
    let entry_selector = largest_pow2_exp(tables.len());
    let search_range = (1u16 << entry_selector) * 16;
    let range_shift = (num_tables * 16).saturating_sub(search_range);

    let dir_end = 12usize + tables.len() * 16;
    let mut cursor = dir_end;
    let mut directory = Vec::with_capacity(tables.len() * 16);
    let mut head_file_offset = None;
    let mut body = Vec::new();

    for (tag, mut data) in tables {
        let raw_len = data.len() as u32;
        while data.len() % 4 != 0 {
            data.push(0);
        }
        let checksum = calc_table_checksum(&data);
        if &tag == b"head" {
            head_file_offset = Some(cursor);
        }
        directory.extend_from_slice(&tag);
        push_u32(&mut directory, checksum);
        push_u32(&mut directory, cursor as u32);
        push_u32(&mut directory, raw_len);
        cursor += data.len();
        body.extend_from_slice(&data);
    }

    let mut out = Vec::with_capacity(cursor);
    push_u32(&mut out, SFNT_TRUETYPE_MAGIC);
    push_u16(&mut out, num_tables);
    push_u16(&mut out, search_range);
    push_u16(&mut out, entry_selector as u16);
    push_u16(&mut out, range_shift);
    out.extend_from_slice(&directory);
    out.extend_from_slice(&body);

    if let Some(head_off) = head_file_offset
        && head_off + 12 <= out.len()
    {
        let whole_sum = calc_table_checksum(&out);
        let adj = CHECKSUM_ADJUSTMENT_CONST.wrapping_sub(whole_sum);
        write_u32_at(&mut out, head_off + 8, adj);
    }
    out
}

/// Parse and verify the SFNT header, sorted table directory, table checksums,
/// `head.magicNumber`, and `head.checkSumAdjustment` of a `.ttf` buffer.
pub fn verify_ttf_integrity(bytes: &[u8]) -> Result<TtfReport, FontError> {
    if bytes.len() < 12 {
        return Err(FontError::TtfVerify("buffer shorter than SFNT header".into()));
    }
    let magic = read_u32_be(bytes, 0)?;
    let num_tables = read_u16_be(bytes, 4)?;
    let dir_end = 12usize + (num_tables as usize) * 16;
    if bytes.len() < dir_end {
        return Err(FontError::TtfVerify("buffer truncated inside table directory".into()));
    }
    let mut tables = Vec::with_capacity(num_tables as usize);
    let mut prev_tag = [0u8; 4];
    let mut tags_sorted = true;
    let mut all_checksums_valid = true;
    let mut head_magic_valid = false;
    let mut head_offset = None;

    for i in 0..(num_tables as usize) {
        let base = 12 + i * 16;
        let tag_bytes = [bytes[base], bytes[base + 1], bytes[base + 2], bytes[base + 3]];
        if i > 0 && tag_bytes <= prev_tag {
            tags_sorted = false;
        }
        prev_tag = tag_bytes;
        let stored_sum = read_u32_be(bytes, base + 4)?;
        let offset = read_u32_be(bytes, base + 8)?;
        let length = read_u32_be(bytes, base + 12)?;
        let padded_len = (length as usize).div_ceil(4) * 4;
        let end = (offset as usize)
            .checked_add(padded_len)
            .ok_or_else(|| FontError::TtfVerify("table offset overflow".into()))?;
        if end > bytes.len() {
            return Err(FontError::TtfVerify("table extends past end of file".into()));
        }
        let slice = &bytes[offset as usize..end];
        let computed_sum = if &tag_bytes == b"head" {
            head_offset = Some(offset as usize);
            head_magic_valid = read_u32_be(bytes, offset as usize + 12)? == HEAD_MAGIC;
            calc_head_checksum_zeroed(slice)
        } else {
            calc_table_checksum(slice)
        };
        if computed_sum != stored_sum {
            all_checksums_valid = false;
        }
        tables.push(TtfTableSummary {
            tag: String::from_utf8_lossy(&tag_bytes).into_owned(),
            checksum: stored_sum,
            computed_checksum: computed_sum,
            offset,
            length,
        });
    }

    let checksum_adjustment_valid = match head_offset {
        Some(off) if off + 12 <= bytes.len() => {
            let stored_adj = read_u32_be(bytes, off + 8)?;
            let whole = calc_whole_file_checksum_without_adj(bytes, off + 8);
            CHECKSUM_ADJUSTMENT_CONST.wrapping_sub(whole) == stored_adj
        }
        _ => false,
    };

    Ok(TtfReport {
        magic,
        byte_len: bytes.len(),
        num_tables,
        tags_sorted,
        all_checksums_valid,
        head_magic_valid,
        checksum_adjustment_valid,
        tables,
    })
}

/// Big-endian wrapping `u32` sum over 4-byte padded chunks.
pub fn calc_table_checksum(data: &[u8]) -> u32 {
    let mut sum = 0u32;
    for chunk in data.chunks(4) {
        let mut word = [0u8; 4];
        for (i, &b) in chunk.iter().enumerate() {
            word[i] = b;
        }
        sum = sum.wrapping_add(u32::from_be_bytes(word));
    }
    sum
}

fn calc_head_checksum_zeroed(head: &[u8]) -> u32 {
    let mut copy = head.to_vec();
    if copy.len() >= 12 {
        copy[8..12].fill(0);
    }
    calc_table_checksum(&copy)
}

fn calc_whole_file_checksum_without_adj(bytes: &[u8], adj_offset: usize) -> u32 {
    let mut sum = 0u32;
    for (idx, chunk) in bytes.chunks(4).enumerate() {
        let pos = idx * 4;
        if pos == adj_offset {
            continue;
        }
        let mut word = [0u8; 4];
        for (i, &b) in chunk.iter().enumerate() {
            word[i] = b;
        }
        sum = sum.wrapping_add(u32::from_be_bytes(word));
    }
    sum
}

fn largest_pow2_exp(n: usize) -> usize {
    let mut exp = 0usize;
    let mut p = 1usize;
    while p * 2 <= n {
        p *= 2;
        exp += 1;
    }
    exp
}

#[inline]
fn push_u16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_be_bytes());
}

#[inline]
fn push_i16(out: &mut Vec<u8>, v: i16) {
    out.extend_from_slice(&v.to_be_bytes());
}

#[inline]
fn push_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_be_bytes());
}

#[inline]
fn push_i64(out: &mut Vec<u8>, v: i64) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn write_u16_at(out: &mut [u8], pos: usize, v: u16) {
    let b = v.to_be_bytes();
    out[pos] = b[0];
    out[pos + 1] = b[1];
}

fn write_u32_at(out: &mut [u8], pos: usize, v: u32) {
    let b = v.to_be_bytes();
    out[pos] = b[0];
    out[pos + 1] = b[1];
    out[pos + 2] = b[2];
    out[pos + 3] = b[3];
}

fn read_u16_be(bytes: &[u8], off: usize) -> Result<u16, FontError> {
    let slice = bytes
        .get(off..off + 2)
        .ok_or_else(|| FontError::TtfVerify("unexpected EOF reading u16".into()))?;
    Ok(u16::from_be_bytes([slice[0], slice[1]]))
}

fn read_u32_be(bytes: &[u8], off: usize) -> Result<u32, FontError> {
    let slice = bytes
        .get(off..off + 4)
        .ok_or_else(|| FontError::TtfVerify("unexpected EOF reading u32".into()))?;
    Ok(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}
