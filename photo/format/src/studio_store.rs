//! Content-addressed manifest & tile/blob bridge for embedded studio hosting.
//!
//! Serializes a [`Document`] into its JSON [`Manifest`] value while storing zstd-compressed
//! content-addressed `tiles/<blake3>.zst` and `blobs/<blake3>.zst` payloads in a process-wide
//! memory cache and, when a project studio directory is configured, on disk under that directory.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use craft_pcraft_format::{blob_path, tile_path};
use photocraft_doc::Document;

use crate::manifest::{ContentM, DocM, LayerCompM, LayerM, SmartSourceM, SurfaceM};
use crate::store::{ByteSource, ObjectEncoder, PcraftWriter, load_manifest, read_manifest_bytes};
use crate::{FormatError, LoadOptions, Result, SaveOptions};

/// Process-wide content-addressed store of zstd-compressed `tiles/<hash>.zst` and
/// `blobs/<hash>.zst` objects so an embedded Photo host and headless timeline/engine renderers
/// share tiles even before a project has been saved to disk.
static STUDIO_OBJECTS: LazyLock<Mutex<HashMap<String, Arc<Vec<u8>>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

struct StudioByteSource<'a> {
    studio_dir: Option<&'a Path>,
}

impl ByteSource for StudioByteSource<'_> {
    fn get(&self, path: &str, max: usize) -> Result<Vec<u8>> {
        if !craft_pcraft_bundle::valid_entry_path(path) {
            return Err(FormatError::corrupt(format!("invalid studio object path `{path}`")));
        }
        {
            let cache = STUDIO_OBJECTS.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(bytes) = cache.get(path) {
                if bytes.len() > max {
                    return Err(FormatError::LimitExceeded(format!("`{path}` exceeds {max} bytes")));
                }
                return Ok(bytes.as_ref().clone());
            }
        }
        if let Some(dir) = self.studio_dir {
            let file_path = dir.join(path);
            let bytes = crate::read::read_file_limited(&file_path, max as u64).map_err(|err| {
                if err.kind() == std::io::ErrorKind::NotFound {
                    FormatError::corrupt(format!("missing studio object `{path}`"))
                } else {
                    FormatError::Io(err)
                }
            })?;
            let mut cache = STUDIO_OBJECTS.lock().unwrap_or_else(PoisonError::into_inner);
            cache.entry(path.to_owned()).or_insert_with(|| Arc::new(bytes.clone()));
            return Ok(bytes);
        }
        Err(FormatError::corrupt(format!("missing studio object `{path}`")))
    }
}

/// Write one compressed studio object into `studio_dir/<rel_path>` if it is not already present.
fn write_studio_object(studio_dir: &Path, rel_path: &str, compressed: &[u8]) -> Result<()> {
    if !craft_pcraft_bundle::valid_entry_path(rel_path) {
        return Err(FormatError::corrupt(format!("invalid studio object path `{rel_path}`")));
    }
    let dest = studio_dir.join(rel_path);
    if dest.exists() {
        return Ok(());
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    crate::atomic::atomic_write(&dest, compressed)?;
    Ok(())
}

/// Serialize `doc` into its JSON manifest value and persist every referenced tile/blob into the
/// shared content-addressed store (and `studio_dir` when provided).
pub fn save_manifest_json(doc: &Document, studio_dir: Option<&Path>) -> Result<serde_json::Value> {
    let mut writer = PcraftWriter::new();
    let prepared = writer.prepare(doc, &SaveOptions::default())?;
    let mut encoder = ObjectEncoder::new();
    for (rel_path, object) in &prepared.objects {
        let existing = {
            let cache = STUDIO_OBJECTS.lock().unwrap_or_else(PoisonError::into_inner);
            cache.get(rel_path).cloned()
        };
        let compressed = match existing {
            Some(bytes) => bytes,
            None => {
                let bytes = Arc::new(object.compressed(&mut encoder));
                let mut cache = STUDIO_OBJECTS.lock().unwrap_or_else(PoisonError::into_inner);
                cache.entry(rel_path.clone()).or_insert_with(|| Arc::clone(&bytes));
                bytes
            }
        };
        if let Some(dir) = studio_dir {
            write_studio_object(dir, rel_path, &compressed)?;
        }
    }
    let value: serde_json::Value = serde_json::from_slice(&prepared.manifest)?;
    Ok(value)
}

/// Reconstruct a [`Document`] from a manifest JSON value produced by [`save_manifest_json`],
/// reading tile/blob payloads from the shared store or `studio_dir`.
pub fn load_manifest_json(manifest: &serde_json::Value, studio_dir: Option<&Path>) -> Result<Document> {
    let raw = serde_json::to_vec(manifest)?;
    let opts = LoadOptions::default();
    let parsed = read_manifest_bytes(&raw, &opts)?;
    let src = StudioByteSource { studio_dir };
    let (doc, _) = load_manifest(&src, &opts, &parsed)?;
    Ok(doc)
}

/// Return every deduplicated content-addressed object path (`tiles/<hash>.zst`,
/// `blobs/<hash>.zst`) referenced by `manifest`.
pub fn collect_manifest_object_paths(manifest: &serde_json::Value) -> Vec<String> {
    let Ok(raw) = serde_json::to_vec(manifest) else {
        return Vec::new();
    };
    let Ok(parsed) = read_manifest_bytes(&raw, &LoadOptions::default()) else {
        return Vec::new();
    };
    let mut paths = BTreeSet::new();
    collect_doc_paths(&parsed.document, &mut paths);
    paths.into_iter().collect()
}

/// Flush any in-memory studio objects referenced by `manifest` to `studio_dir` on disk.
/// Returns the number of objects written or verified present on disk.
pub fn flush_studio_objects_to_dir(manifest: &serde_json::Value, studio_dir: &Path) -> Result<usize> {
    let paths = collect_manifest_object_paths(manifest);
    let mut written = 0usize;
    for rel_path in paths {
        let cached = {
            let cache = STUDIO_OBJECTS.lock().unwrap_or_else(PoisonError::into_inner);
            cache.get(&rel_path).cloned()
        };
        if let Some(bytes) = cached {
            write_studio_object(studio_dir, &rel_path, &bytes)?;
            written += 1;
        }
    }
    Ok(written)
}

/// Evict in-memory studio tile/blob payloads that are already safely backed on disk under
/// `studio_dir`. When `studio_dir` is `None` (unsaved project), objects stay in memory so
/// timeline sources and reopen calls never lose pixel data.
pub fn trim_studio_object_cache(studio_dir: Option<&Path>) {
    let Some(dir) = studio_dir else {
        return;
    };
    let mut cache = STUDIO_OBJECTS.lock().unwrap_or_else(PoisonError::into_inner);
    cache.retain(|rel_path, _| !dir.join(rel_path).exists());
}

fn push_blob(hash: &Option<String>, out: &mut BTreeSet<String>) {
    if let Some(h) = hash.as_deref()
        && let Some(p) = blob_path(h)
    {
        out.insert(p);
    }
}

fn push_surface(surface: &SurfaceM, out: &mut BTreeSet<String>) {
    for tile in &surface.tiles {
        if let Some(p) = tile_path(&tile.hash) {
            out.insert(p);
        }
    }
}

fn collect_comp_paths(comp: &LayerCompM, out: &mut BTreeSet<String>) {
    for state in &comp.states {
        if let Some(app) = &state.appearance {
            push_blob(&app.effects.psd_raw, out);
        }
    }
}

fn collect_layer_paths(layer: &LayerM, out: &mut BTreeSet<String>) {
    if let Some(mask) = &layer.mask {
        push_surface(&mask.surface, out);
    }
    push_blob(&layer.effects.psd_raw, out);
    for (_, hash) in &layer.psd_blocks {
        if let Some(p) = blob_path(hash) {
            out.insert(p);
        }
    }
    if let Some(fc) = &layer.fill_cache {
        push_surface(&fc.surface, out);
    }
    if let Some(video) = &layer.video {
        for f in &video.frames {
            push_surface(f, out);
        }
        if let Some(orig) = &video.original_frames {
            for f in orig {
                push_surface(f, out);
            }
        }
    }
    if let Some(gen_layer) = &layer.generative {
        for v in &gen_layer.variations {
            push_surface(v, out);
        }
    }
    match &layer.content {
        ContentM::Raster { surface } => push_surface(surface, out),
        ContentM::Group { children, .. } => {
            for child in children {
                collect_layer_paths(child, out);
            }
        }
        ContentM::Adjustment { .. } | ContentM::Fill { .. } | ContentM::Filter { .. } => {}
        ContentM::Text { cache, psd_raw, .. } | ContentM::Shape { cache, psd_raw, .. } => {
            if let Some(c) = cache {
                push_surface(c, out);
            }
            push_blob(psd_raw, out);
        }
        ContentM::Smart { source, vector_preview, cache, psd_raw, filter_mask, .. } => {
            if let SmartSourceM::Embedded { blob, .. } = source
                && let Some(p) = blob_path(blob)
            {
                out.insert(p);
            }
            if let Some(vp) = vector_preview
                && let Some(p) = blob_path(&vp.svg)
            {
                out.insert(p);
            }
            if let Some(c) = cache {
                push_surface(c, out);
            }
            push_blob(psd_raw, out);
            if let Some(fm) = filter_mask {
                push_surface(&fm.surface, out);
            }
        }
    }
}

fn collect_doc_paths(doc: &DocM, out: &mut BTreeSet<String>) {
    push_blob(&doc.icc_profile, out);
    for layer in &doc.layers {
        collect_layer_paths(layer, out);
    }
    for ch in &doc.channels {
        push_surface(&ch.surface, out);
    }
    if let Some(sel) = &doc.selection {
        push_surface(sel, out);
    }
    push_blob(&doc.metadata.exif, out);
    for (_, _, hash) in &doc.metadata.psd_resources {
        if let Some(p) = blob_path(hash) {
            out.insert(p);
        }
    }
    for (_, _, hash) in &doc.metadata.psd_global_blocks {
        if let Some(p) = blob_path(hash) {
            out.insert(p);
        }
    }
    if let Some(ic) = &doc.metadata.import_conversion {
        if let Some(p) = blob_path(&ic.record) {
            out.insert(p);
        }
        for att in &ic.attachments {
            if let Some(p) = blob_path(att) {
                out.insert(p);
            }
        }
    }
    for path in &doc.paths {
        push_blob(&path.psd_raw, out);
    }
    if let Some(qm) = &doc.quick_mask {
        push_surface(&qm.surface, out);
    }
    for pat in &doc.patterns {
        push_surface(&pat.surface, out);
    }
    if let Some(ci) = &doc.color_indices {
        push_surface(&ci.indices, out);
    }
    for comp in &doc.layer_comps {
        collect_comp_paths(comp, out);
    }
    if let Some(comp) = &doc.last_document_state {
        collect_comp_paths(comp, out);
    }
}
