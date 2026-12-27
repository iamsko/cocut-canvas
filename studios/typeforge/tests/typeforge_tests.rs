use cocut_typeforge::commands::{TypeForgeSession, execute_studio_command, list_studio_commands};
use cocut_typeforge::glyph::{Contour, FontProject};
use cocut_typeforge::interpolate::{
    compute_optical_kerning, flatten_contour_to_quads, interpolate_glyph, materialize_instance,
};
use cocut_typeforge::render::{SpecimenConfig, render_glyph_rgba, render_specimen_rgba};
use cocut_typeforge::ttf_writer::{calc_table_checksum, verify_ttf_integrity, write_ttf_bytes};
use serde_json::json;

#[test]
fn ttf_writer_outputs_spec_compliant_header_order_and_checksums() {
    let mut project = FontProject::new_grotesk("Obsidian Sans");
    project.weight = 650.0;
    project.slant_deg = 6.0;
    let bytes = write_ttf_bytes(&project).expect("ttf export should succeed");
    assert!(bytes.len() > 2048);

    // Verify SFNT TrueType magic 0x00010000
    assert_eq!(&bytes[0..4], &[0x00, 0x01, 0x00, 0x00]);
    let report = verify_ttf_integrity(&bytes).expect("ttf verification should pass");
    assert_eq!(report.magic, 0x0001_0000);
    assert_eq!(report.num_tables, 10);
    assert!(report.tags_sorted, "table directory must be strictly sorted by ASCII tag");
    assert!(report.all_checksums_valid, "every table checksum must match");
    assert!(report.head_magic_valid, "head.magicNumber must equal 0x5F0F3CF5");
    assert!(report.checksum_adjustment_valid, "head.checkSumAdjustment must match 0xB1B0AFBA - whole");

    let expected_tags = ["OS/2", "cmap", "glyf", "head", "hhea", "hmtx", "loca", "maxp", "name", "post"];
    let actual_tags: Vec<&str> = report.tables.iter().map(|t| t.tag.as_str()).collect();
    assert_eq!(actual_tags, expected_tags);

    // Verify cmap format 4 subtable magic (offset 20 inside cmap table)
    let cmap_entry = report.tables.iter().find(|t| t.tag == "cmap").expect("cmap table present");
    let cmap_start = cmap_entry.offset as usize;
    let cmap_slice = &bytes[cmap_start..cmap_start + cmap_entry.length as usize];
    assert_eq!(u16::from_be_bytes([cmap_slice[0], cmap_slice[1]]), 0); // version 0
    assert_eq!(u16::from_be_bytes([cmap_slice[2], cmap_slice[3]]), 2); // 2 encodings
    assert_eq!(u16::from_be_bytes([cmap_slice[20], cmap_slice[21]]), 4); // format 4
}

#[test]
fn table_checksum_handles_unaligned_tail() {
    let data = [0x01u8, 0x02, 0x03, 0x04, 0x10];
    let expected = 0x0102_0304u32.wrapping_add(0x1000_0000);
    assert_eq!(calc_table_checksum(&data), expected);
}

#[test]
fn variable_weight_and_slant_interpolate_smoothly() {
    let project = FontProject::new_grotesk("CoCut Display");
    let light_a = project.light_master.glyphs.get(&('A' as u32)).expect("A in light");
    let bold_a = project.bold_master.glyphs.get(&('A' as u32)).expect("A in bold");

    let mid = interpolate_glyph(light_a, bold_a, 0.5, 0.0);
    assert_eq!(mid.contours.len(), light_a.contours.len());
    let slant = interpolate_glyph(light_a, bold_a, 0.5, 10.0);
    // Higher y points must shift right when slant > 0
    let max_mid_x = mid.contours[0].points.iter().map(|p| p.x).fold(f32::NEG_INFINITY, f32::max);
    let max_slant_x = slant.contours[0].points.iter().map(|p| p.x).fold(f32::NEG_INFINITY, f32::max);
    assert!(max_slant_x > max_mid_x + 20.0);
}

#[test]
fn optical_kerning_and_quad_flattening_produce_results() {
    let project = FontProject::new_grotesk("CoCut Kerning");
    let inst = materialize_instance(&project);
    let pairs = compute_optical_kerning(&inst, 84.0, 720.0);
    assert!(!pairs.is_empty(), "optical kerning should detect adjustments");

    let ellipse = Contour::ellipse(200.0, 200.0, 100.0, 120.0, true);
    let poly = flatten_contour_to_quads(&ellipse, 4);
    assert!(poly.len() >= 16);
}

#[test]
fn specimen_and_glyph_renderers_produce_anti_aliased_rgba() {
    let project = FontProject::new_grotesk("CoCut Render");
    let cfg = SpecimenConfig { width: 320, height: 100, font_px: 44.0, text: "AB0".into(), ..SpecimenConfig::default() };
    let px = render_specimen_rgba(&project, &cfg);
    assert_eq!(px.len(), 320 * 100 * 4);
    let bright = px.chunks_exact(4).filter(|p| p[0] > 180).count();
    assert!(bright > 80, "specimen should contain lit glyph pixels");

    let glyph_a = project.light_master.glyphs.get(&('A' as u32)).expect("A glyph");
    let g_px = render_glyph_rgba(glyph_a, 1000, 128, 128);
    assert_eq!(g_px.len(), 128 * 128 * 4);
}

#[test]
fn command_dispatcher_round_trips_export_and_verify() {
    let catalog = list_studio_commands();
    let cmds = catalog.get("commands").and_then(|v| v.as_array()).expect("commands array");
    assert_eq!(cmds.len(), 8);

    let mut session = TypeForgeSession::default();
    execute_studio_command(&mut session, "typeforge.newFont", json!({"family_name": "Studio Mono"})).expect("newFont");
    execute_studio_command(&mut session, "typeforge.setVariableAxis", json!({"weight": 700.0, "slant_deg": -5.0})).expect("axis");
    execute_studio_command(&mut session, "typeforge.computeOpticalKerning", json!({"target_gap": 80.0})).expect("kern");
    let exported = execute_studio_command(&mut session, "typeforge.exportTtf", json!({"include_base64": true})).expect("export");
    let b64 = exported.get("ttf_base64").and_then(|v| v.as_str()).expect("ttf_base64");
    let verified = execute_studio_command(&mut session, "typeforge.verifyTtf", json!({"ttf_base64": b64})).expect("verify");
    assert_eq!(verified.get("all_checksums_valid").and_then(|v| v.as_bool()), Some(true));
    assert_eq!(verified.get("checksum_adjustment_valid").and_then(|v| v.as_bool()), Some(true));
}
