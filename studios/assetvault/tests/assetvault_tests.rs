use cocut_assetvault::catalog::{AssetCategory, AssetOutputKind, VaultCatalog};
use cocut_assetvault::commands::{AssetVaultSession, execute_studio_command, list_studio_commands};
use cocut_assetvault::foley_audio::{
    FoleyPreset, SAMPLE_RATE_48K, encode_wav_16bit_mono, generate_foley_stem,
};
use cocut_assetvault::procedural_rgba::{OverlayParams, render_asset_rgba};
use cocut_assetvault::vector_svg::generate_svg_asset;
use serde_json::json;

#[test]
fn catalog_search_and_category_filtering_work() {
    let cat = VaultCatalog::builtin();
    assert!(cat.entries.len() >= 20);
    let burns = cat.search("", Some(AssetCategory::FilmBurn));
    assert_eq!(burns.len(), 3);
    let kodak = cat.search("kodak", None);
    assert_eq!(kodak.len(), 1);
    assert_eq!(kodak[0].id, "grain.kodak_halation");
}

#[test]
fn all_rgba_assets_generate_deterministic_non_empty_buffers() {
    let cat = VaultCatalog::builtin();
    let params = OverlayParams { width: 128, height: 72, seed: 7, intensity: 0.9, progress: 0.5 };
    for item in cat.entries.iter().filter(|e| e.output_kind == AssetOutputKind::RgbaOverlay) {
        let a = render_asset_rgba(&item.id, &params).expect("rgba generation");
        let b = render_asset_rgba(&item.id, &params).expect("deterministic repeat");
        assert_eq!(a.len(), 128 * 72 * 4);
        assert_eq!(a, b, "asset {} must be deterministic", item.id);
        let lit = a.chunks_exact(4).filter(|p| p[3] > 20).count();
        assert!(lit > 100, "asset {} should produce visible pixels", item.id);
    }
}

#[test]
fn all_svg_assets_produce_valid_markup() {
    let cat = VaultCatalog::builtin();
    for item in cat.entries.iter().filter(|e| e.output_kind == AssetOutputKind::SvgVector) {
        let svg = generate_svg_asset(&item.id).expect("svg generation");
        assert!(svg.path_data.starts_with("M "));
        assert!(svg.svg_markup.starts_with("<svg"));
        assert!(svg.svg_markup.ends_with("</svg>"));
    }
}

#[test]
fn all_foley_presets_render_valid_48k_wav_stems() {
    for preset in [
        FoleyPreset::WhooshCrisp,
        FoleyPreset::RiserTension,
        FoleyPreset::SubDrop,
        FoleyPreset::ShutterTick,
    ] {
        let pcm = generate_foley_stem(preset, 99, 0.5);
        assert_eq!(pcm.len(), (SAMPLE_RATE_48K / 2) as usize);
        let peak = pcm.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
        assert!(peak > 0.5 && peak <= 0.95, "{preset:?} peak={peak}");

        let wav = encode_wav_16bit_mono(&pcm, SAMPLE_RATE_48K);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        let sr = u32::from_le_bytes([wav[24], wav[25], wav[26], wav[27]]);
        assert_eq!(sr, SAMPLE_RATE_48K);
        assert_eq!(wav.len(), 44 + pcm.len() * 2);
    }
}

#[test]
fn command_dispatcher_handles_search_rgba_svg_and_wav() {
    let catalog = list_studio_commands();
    let cmds = catalog.get("commands").and_then(|v| v.as_array()).expect("commands array");
    assert_eq!(cmds.len(), 6);

    let mut session = AssetVaultSession::default();
    let hits = execute_studio_command(&mut session, "assetvault.search", json!({"query": "arrow"})).expect("search");
    assert!(hits.get("count").and_then(|v| v.as_u64()).unwrap_or(0) >= 3);
    let rgba = execute_studio_command(&mut session, "assetvault.generateRgba", json!({"id": "prim3d.torus_ring", "width": 64, "height": 64})).expect("rgba");
    assert!(rgba.get("rgba_base64").and_then(|v| v.as_str()).is_some());
    let svg = execute_studio_command(&mut session, "assetvault.generateSvg", json!({"id": "arrow.doc_curved"})).expect("svg");
    assert!(svg.get("svg_markup").and_then(|v| v.as_str()).is_some());
    let wav = execute_studio_command(&mut session, "assetvault.generateFoleyWav", json!({"id": "foley.sub_drop", "duration_secs": 0.4})).expect("wav");
    assert_eq!(wav.get("sample_rate").and_then(|v| v.as_u64()), Some(48_000));
}
