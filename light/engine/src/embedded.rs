//! Headless host integration helpers for embedding the Develop engine inside CoCut.
//!
//! Provides JSON catalog load/save (matching `LightCatalogEnvelope::catalog`), synchronous
//! developed RGBA rendering for live zero-render-step timeline & Photo smart-layer sources,
//! cache trimming with `lightcraft-sysmem`, and command listing for MCP.

use lightcraft_catalog::{Catalog, PhotoId};
use serde_json::Value;

use crate::{LIBRARY_GEN, Selection, Session};

impl Session {
    /// Create a session wired with native filesystem hooks (file decode, probe, embedded preview,
    /// reduced thumbnail decode, denoise pair decode) and the `lightcraft-sysmem` allocator relief
    /// hook, without opening any standalone disk library.
    pub fn with_native_fs() -> Session {
        crate::memory::install_sysmem_release_hook();
        let mut s = Session::new();
        #[cfg(not(target_arch = "wasm32"))]
        {
            let (loader, probe) = crate::files::fs_hooks();
            s.media.file_loader = Some(loader);
            s.media.file_probe = Some(probe);
            s.media.reduced_loader = Some(crate::files::fs_reduced_loader());
            s.media.preview_loader = Some(crate::files::fs_preview_loader());
            s.media.denoise.loader = Some(crate::files::fs_pair_loader());
        }
        s
    }

    /// Replace this session's in-memory catalog from a JSON snapshot (matching
    /// `LightCatalogEnvelope::catalog`). `Value::Null` or an empty JSON object `{}` loads an empty
    /// catalog. Repairs invariants, invalidates derived view/render caches, and preserves selection
    /// when the previously active photo still exists.
    pub fn load_catalog_json(&mut self, value: &Value) -> std::result::Result<(), String> {
        let mut catalog = if value.is_null() || value.as_object().is_some_and(|m| m.is_empty()) {
            Catalog::new()
        } else {
            let mut parsed: Catalog = serde_json::from_value(value.clone()).map_err(|e| format!("invalid develop catalog: {e}"))?;
            parsed.repair();
            parsed
        };
        // Ensure the revision strictly advances so caches keyed on `catalog.revision` invalidate.
        catalog.revision = self.catalog.revision.saturating_add(1).max(1);
        let prev_active = self.selection.active;
        self.catalog = catalog;
        self.library_generation = LIBRARY_GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.pending_log.clear();
        self.visible_key = None;
        self.visible_clock_minute = None;
        self.base = None;
        self.narrow_key = None;
        self.total = None;
        self.auto_wb_memo.clear();
        self.before.clear();
        self.interaction = None;
        self.media.set_on_screen(None);
        self.media.clear_sources();

        self.selection.ids.retain(|id| self.catalog.photo(*id).is_some());
        if self.selection.active.is_some_and(|id| self.catalog.photo(id).is_none()) {
            self.selection.active = self.selection.ids.first().copied();
        }
        if self.selection.active.is_none()
            && let Some(first) = self.visible().first().copied()
        {
            self.selection = Selection::single(first);
        }
        if self.selection.active != prev_active {
            self.active_mask = None;
            self.active_spot = None;
        }
        Ok(())
    }

    /// Serialize this session's catalog to a JSON snapshot (matching
    /// `LightCatalogEnvelope::catalog`).
    pub fn save_catalog_json(&self) -> Value {
        serde_json::to_value(&self.catalog).unwrap_or(Value::Null)
    }

    /// Synchronously render developed photo `photo_id` fitted to `max_side` px along its long edge
    /// as display-ready 8-bit RGBA (`(width, height, rgba_bytes)`).
    ///
    /// Returns `None` if the photo is not in the catalog, cannot be decoded, or renders empty.
    pub fn render_developed_rgba(&mut self, photo_id: u64, max_side: u32) -> Option<(u32, u32, Vec<u8>)> {
        let edge = usize::try_from(max_side.max(1)).unwrap_or(usize::MAX);
        let id = PhotoId(photo_id);
        let job = self.render_job(id, edge, edge, false, true)?;
        let res = job.run();
        if let Some(loaded) = res.loaded {
            self.media.insert_source(res.photo, res.level, loaded);
        }
        let rendered = res.rendered.ok()?;
        let img = rendered.image;
        if img.width == 0 || img.height == 0 {
            return None;
        }
        let w = u32::try_from(img.width).ok()?;
        let h = u32::try_from(img.height).ok()?;
        let mut bytes = Vec::with_capacity(img.data.len().saturating_mul(4));
        for px in img.data {
            bytes.extend_from_slice(&px);
        }
        Some((w, h, bytes))
    }

    /// Return `(file_name, width, height)` for `photo_id` (oriented dimensions), if present.
    pub fn photo_info(&self, photo_id: u64) -> Option<(String, u32, u32)> {
        let p = self.catalog.photo(PhotoId(photo_id))?;
        let (w, h) = if p.develop.orientation.swaps_axes() {
            (p.height.max(1), p.width.max(1))
        } else {
            (p.width.max(1), p.height.max(1))
        };
        Some((p.file_name.clone(), w, h))
    }

    /// Aggressively release decoded source caches, rendered preview RAM cache, GPU buffer pool,
    /// and allocator pages via `lightcraft-sysmem`.
    pub fn trim_caches(&mut self) {
        self.media.set_on_screen(None);
        self.media.clear_sources();
        self.media.rendered.clear();
        self.auto_wb_memo.clear();
        lightcraft_gpu::trim_pool(0);
        let _ = crate::memory::release_sysmem();
    }

    /// Dispatch any of the 12 studio Pro Develop commands (`light.filmEmulate`, `light.localMask`,
    /// `light.colorWheels`, `light.lensUprightDehaze`, `light.exportCubeLut`, `light.importCubeLut`,
    /// `light.cullBatchSync`, `light.waveletDenoise`, `light.skinProtectSculpt`,
    /// `light.atmosphereRelight`, `light.galleryFrameExport`, `light.presetRecipeXmp`).
    pub fn execute_pro_develop(&mut self, id: &str, params: &Value) -> crate::Result<Value> {
        crate::pro_develop_cmds::dispatch_pro_develop(self, id, params)
    }
}

/// Synchronously render `photo_id` from a serialized catalog snapshot (`LightCatalogEnvelope::catalog`)
/// fitted to `max_side` px as RGBA8, without requiring a UI host.
pub fn render_developed_rgba_from_json(catalog_json: &Value, photo_id: u64, max_side: u32) -> Option<(u32, u32, Vec<u8>)> {
    let mut session = Session::with_native_fs();
    session.load_catalog_json(catalog_json).ok()?;
    let out = session.render_developed_rgba(photo_id, max_side);
    session.trim_caches();
    out
}

/// Read `(file_name, width, height)` for `photo_id` from a serialized catalog snapshot.
pub fn catalog_photo_info(catalog_json: &Value, photo_id: u64) -> Option<(String, u32, u32)> {
    if catalog_json.is_null() || catalog_json.as_object().is_some_and(|m| m.is_empty()) {
        return None;
    }
    let mut catalog: Catalog = serde_json::from_value(catalog_json.clone()).ok()?;
    catalog.repair();
    let p = catalog.photo(PhotoId(photo_id))?;
    let (w, h) = if p.develop.orientation.swaps_axes() {
        (p.height.max(1), p.width.max(1))
    } else {
        (p.width.max(1), p.height.max(1))
    };
    Some((p.file_name.clone(), w, h))
}

/// List all engine commands for MCP discovery as a JSON array.
pub fn list_engine_commands(session: &Session) -> Value {
    let cmds: Vec<Value> = session.commands().into_iter().map(|c| serde_json::to_value(&c).unwrap_or_default()).collect();
    Value::Array(cmds)
}

/// Static list of all 12 Pro Develop studio command IDs.
pub fn pro_develop_command_ids() -> &'static [&'static str] {
    &crate::pro_develop_cmds::PRO_DEVELOP_COMMAND_IDS
}

/// True when `id` names one of the 12 Pro Develop studio commands.
pub fn is_pro_develop_command(id: &str) -> bool {
    crate::pro_develop_cmds::is_pro_develop_command(id)
}

/// List only the 12 Pro Develop studio commands for MCP / UI studio discovery.
pub fn list_pro_develop_commands(session: &Session) -> Value {
    let cmds: Vec<Value> = session
        .commands()
        .into_iter()
        .filter(|c| crate::pro_develop_cmds::is_pro_develop_command(c.id))
        .map(|c| serde_json::to_value(&c).unwrap_or_default())
        .collect();
    Value::Array(cmds)
}
