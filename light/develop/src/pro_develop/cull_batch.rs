//! 6. Rapid Culling & Batch Grade Sync.
//!
//! Catalog pick/reject/star (0–5)/color-label state manager plus selective recipe copy-paste
//! across batches of photos (choosing which modules to sync: exposure, color, film, masks, crop,
//! wheels, wavelet, sculptor, atmosphere, lens, frame).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::preset_recipes::ProDevelopRecipe;
use crate::DevelopSettings;

/// Rapid culling flag state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CullFlag {
    #[default]
    Unflagged,
    Pick,
    Reject,
}

impl CullFlag {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "pick" | "picked" | "flag" | "flagged" | "p" => Some(Self::Pick),
            "reject" | "rejected" | "x" => Some(Self::Reject),
            "unflagged" | "none" | "u" | "" => Some(Self::Unflagged),
            _ => None,
        }
    }
}

/// Catalog color label tag.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CullColorLabel {
    #[default]
    None,
    Red,
    Yellow,
    Green,
    Blue,
    Purple,
}

impl CullColorLabel {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "none" | "" => Some(Self::None),
            "red" => Some(Self::Red),
            "yellow" => Some(Self::Yellow),
            "green" => Some(Self::Green),
            "blue" => Some(Self::Blue),
            "purple" => Some(Self::Purple),
            _ => None,
        }
    }
}

/// Selective module checklist for batch recipe synchronization.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncModules {
    pub exposure: bool,
    pub color: bool,
    pub film: bool,
    pub masks: bool,
    pub crop: bool,
    pub wheels: bool,
    pub wavelet: bool,
    pub sculptor: bool,
    pub atmosphere: bool,
    pub lens: bool,
    pub frame: bool,
}

impl SyncModules {
    /// Sync every develop & pro module.
    pub fn all() -> Self {
        Self {
            exposure: true,
            color: true,
            film: true,
            masks: true,
            crop: true,
            wheels: true,
            wavelet: true,
            sculptor: true,
            atmosphere: true,
            lens: true,
            frame: true,
        }
    }

    /// Sync color/tone/look modules while keeping each photo's own crop & masks.
    pub fn grade_only() -> Self {
        Self { exposure: true, color: true, film: true, wheels: true, sculptor: true, atmosphere: true, ..Self::default() }
    }

    /// Build a [`SyncModules`] selection from module name tokens (e.g. `["exposure", "film", "masks"]`).
    pub fn from_names(names: &[String]) -> Self {
        let mut m = Self::default();
        for raw in names {
            match raw.trim().to_ascii_lowercase().as_str() {
                "all" => return Self::all(),
                "exposure" | "tone" | "light" => m.exposure = true,
                "color" | "wb" => m.color = true,
                "film" | "filmlab" => m.film = true,
                "masks" | "mask" | "localmasks" => m.masks = true,
                "crop" | "geometry" => m.crop = true,
                "wheels" | "colorwheels" | "grading" => m.wheels = true,
                "wavelet" | "denoise" | "detail" => m.wavelet = true,
                "sculptor" | "hsl" | "skin" => m.sculptor = true,
                "atmosphere" | "relight" => m.atmosphere = true,
                "lens" | "upright" | "dehaze" => m.lens = true,
                "frame" | "gallery" | "watermark" => m.frame = true,
                _ => {}
            }
        }
        m
    }

    /// Human-readable names of enabled modules.
    pub fn enabled_names(&self) -> Vec<String> {
        let pairs = [
            (self.exposure, "exposure"),
            (self.color, "color"),
            (self.film, "film"),
            (self.masks, "masks"),
            (self.crop, "crop"),
            (self.wheels, "wheels"),
            (self.wavelet, "wavelet"),
            (self.sculptor, "sculptor"),
            (self.atmosphere, "atmosphere"),
            (self.lens, "lens"),
            (self.frame, "frame"),
        ];
        pairs.into_iter().filter_map(|(on, name)| on.then(|| name.to_string())).collect()
    }
}

/// Per-photo culling state and optional non-destructive Pro Develop recipe.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CullRecord {
    pub photo_id: u64,
    pub flag: CullFlag,
    /// Star rating `0..=5`.
    pub rating: u8,
    pub label: CullColorLabel,
    pub recipe: ProDevelopRecipe,
}

impl Default for CullRecord {
    fn default() -> Self {
        Self { photo_id: 0, flag: CullFlag::Unflagged, rating: 0, label: CullColorLabel::None, recipe: ProDevelopRecipe::default() }
    }
}

/// Filter criteria for rapid catalog culling views.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CullFilter {
    pub flag: Option<CullFlag>,
    pub min_rating: Option<u8>,
    pub label: Option<CullColorLabel>,
    pub exclude_rejected: bool,
}

/// Aggregate culling tally across a catalog session.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CullStats {
    pub total: usize,
    pub picked: usize,
    pub rejected: usize,
    pub unflagged: usize,
    pub rated_counts: [usize; 6],
}

/// Report returned by a batch grade sync operation.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchSyncReport {
    pub source_photo_id: u64,
    pub synced_photo_ids: Vec<u64>,
    pub skipped_photo_ids: Vec<u64>,
    pub modules_synced: Vec<String>,
}

/// Copy only the modules enabled in `modules` from `source` onto `target`.
pub fn sync_recipe_modules(source: &ProDevelopRecipe, target: &mut ProDevelopRecipe, modules: &SyncModules) {
    if modules.exposure {
        target.core.exposure = source.core.exposure;
        target.core.contrast = source.core.contrast;
        target.core.highlights = source.core.highlights;
        target.core.shadows = source.core.shadows;
        target.core.whites = source.core.whites;
        target.core.blacks = source.core.blacks;
    }
    if modules.color {
        target.core.temp = source.core.temp;
        target.core.tint = source.core.tint;
        target.core.vibrance = source.core.vibrance;
        target.core.saturation = source.core.saturation;
    }
    if modules.film {
        target.film = source.film.clone();
    }
    if modules.masks {
        target.masks = source.masks.clone();
    }
    if modules.wheels {
        target.wheels = source.wheels.clone();
    }
    if modules.wavelet {
        target.core.clarity = source.core.clarity;
        target.wavelet = source.wavelet.clone();
    }
    if modules.sculptor {
        target.sculptor = source.sculptor.clone();
    }
    if modules.atmosphere {
        target.atmosphere = source.atmosphere.clone();
    }
    if modules.lens {
        target.core.dehaze = source.core.dehaze;
        target.lens = source.lens.clone();
    }
    if modules.frame {
        target.gallery_frame = source.gallery_frame.clone();
    }
}

/// Selectively copy modules between native LightCraft [`DevelopSettings`] structs.
pub fn sync_develop_settings_modules(source: &DevelopSettings, target: &mut DevelopSettings, modules: &SyncModules) {
    if modules.exposure {
        target.light = source.light;
        target.curve = source.curve.clone();
    }
    if modules.color {
        target.wb = source.wb;
        target.color = source.color;
        target.mixer = source.mixer;
    }
    if modules.film {
        target.grain = source.grain;
        target.profile = source.profile.clone();
        target.treatment = source.treatment;
    }
    if modules.masks {
        target.masks = source.masks.clone();
    }
    if modules.crop {
        target.crop = source.crop;
        target.geometry = source.geometry.clone();
    }
    if modules.wheels {
        target.grading = source.grading;
        target.calibration = source.calibration;
    }
    if modules.wavelet {
        target.detail = source.detail;
        target.effects.clarity = source.effects.clarity;
        target.effects.texture = source.effects.texture;
    }
    if modules.sculptor {
        target.mixer = source.mixer;
        target.point_colors = source.point_colors.clone();
    }
    if modules.lens {
        target.optics = source.optics;
        target.effects.dehaze = source.effects.dehaze;
    }
}

/// In-memory rapid culling & batch grade synchronization manager.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CullCatalog {
    pub records: BTreeMap<u64, CullRecord>,
}

impl CullCatalog {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn upsert(&mut self, mut rec: CullRecord) {
        rec.rating = rec.rating.min(5);
        self.records.insert(rec.photo_id, rec);
    }

    pub fn set_flag(&mut self, photo_id: u64, flag: CullFlag) {
        let entry = self.records.entry(photo_id).or_insert_with(|| CullRecord { photo_id, ..CullRecord::default() });
        entry.flag = flag;
    }

    pub fn set_rating(&mut self, photo_id: u64, rating: u8) {
        let entry = self.records.entry(photo_id).or_insert_with(|| CullRecord { photo_id, ..CullRecord::default() });
        entry.rating = rating.min(5);
    }

    pub fn set_label(&mut self, photo_id: u64, label: CullColorLabel) {
        let entry = self.records.entry(photo_id).or_insert_with(|| CullRecord { photo_id, ..CullRecord::default() });
        entry.label = label;
    }

    /// Return sorted photo IDs matching `filter`.
    pub fn query(&self, filter: &CullFilter) -> Vec<u64> {
        self.records
            .values()
            .filter(|r| {
                if filter.exclude_rejected && r.flag == CullFlag::Reject {
                    return false;
                }
                if let Some(f) = filter.flag
                    && r.flag != f
                {
                    return false;
                }
                if let Some(min_r) = filter.min_rating
                    && r.rating < min_r
                {
                    return false;
                }
                if let Some(lbl) = filter.label
                    && r.label != lbl
                {
                    return false;
                }
                true
            })
            .map(|r| r.photo_id)
            .collect()
    }

    /// Compute aggregate culling counts.
    pub fn stats(&self) -> CullStats {
        let mut s = CullStats { total: self.records.len(), ..CullStats::default() };
        for r in self.records.values() {
            match r.flag {
                CullFlag::Pick => s.picked += 1,
                CullFlag::Reject => s.rejected += 1,
                CullFlag::Unflagged => s.unflagged += 1,
            }
            let idx = (r.rating as usize).min(5);
            s.rated_counts[idx] += 1;
        }
        s
    }

    /// Selective batch grade sync from `source_id` onto `target_ids`.
    pub fn batch_sync_recipes(&mut self, source_id: u64, target_ids: &[u64], modules: &SyncModules) -> BatchSyncReport {
        let mut report = BatchSyncReport {
            source_photo_id: source_id,
            synced_photo_ids: Vec::new(),
            skipped_photo_ids: Vec::new(),
            modules_synced: modules.enabled_names(),
        };
        let Some(src_recipe) = self.records.get(&source_id).map(|r| r.recipe.clone()) else {
            report.skipped_photo_ids.extend_from_slice(target_ids);
            return report;
        };
        for &tid in target_ids {
            if tid == source_id {
                continue;
            }
            if let Some(dst) = self.records.get_mut(&tid) {
                sync_recipe_modules(&src_recipe, &mut dst.recipe, modules);
                report.synced_photo_ids.push(tid);
            } else {
                report.skipped_photo_ids.push(tid);
            }
        }
        report
    }
}

#[cfg(test)]
mod tests {
    use super::{CullCatalog, CullColorLabel, CullFilter, CullFlag, CullRecord, SyncModules, sync_develop_settings_modules};
    use crate::DevelopSettings;
    use crate::pro_develop::film_lab::{FilmLabConfig, FilmStock};
    use crate::pro_develop::preset_recipes::{CoreToneParams, ProDevelopRecipe};

    #[test]
    fn rapid_cull_filtering_and_selective_batch_sync() {
        let mut cat = CullCatalog::new();
        let src_recipe = ProDevelopRecipe {
            core: CoreToneParams { exposure: 1.2, temp: 5800.0, ..CoreToneParams::default() },
            film: Some(FilmLabConfig::for_stock(FilmStock::Kodachrome64)),
            ..ProDevelopRecipe::default()
        };
        cat.upsert(CullRecord { photo_id: 1, flag: CullFlag::Pick, rating: 5, label: CullColorLabel::Green, recipe: src_recipe });
        cat.upsert(CullRecord { photo_id: 2, flag: CullFlag::Pick, rating: 4, label: CullColorLabel::None, ..CullRecord::default() });
        cat.upsert(CullRecord { photo_id: 3, flag: CullFlag::Reject, rating: 1, label: CullColorLabel::Red, ..CullRecord::default() });

        let picks = cat.query(&CullFilter { flag: Some(CullFlag::Pick), min_rating: Some(4), ..CullFilter::default() });
        assert_eq!(picks, vec![1, 2]);
        let stats = cat.stats();
        assert_eq!((stats.total, stats.picked, stats.rejected), (3, 2, 1));

        // Sync ONLY film and exposure (leave color temperature alone on photo 2)
        let mods = SyncModules { exposure: true, film: true, ..SyncModules::default() };
        let report = cat.batch_sync_recipes(1, &[2, 99], &mods);
        assert_eq!(report.synced_photo_ids, vec![2]);
        assert_eq!(report.skipped_photo_ids, vec![99]);
        if let Some(p2) = cat.records.get(&2) {
            assert!((p2.recipe.core.exposure - 1.2).abs() < 1e-5);
            assert_eq!(p2.recipe.film.as_ref().map(|f| f.stock), Some(FilmStock::Kodachrome64));
            assert!((p2.recipe.core.temp - CoreToneParams::default().temp).abs() < 1e-5);
        }
    }

    #[test]
    fn selective_develop_settings_sync_respects_modules() {
        let mut src = DevelopSettings::default();
        src.light.exposure = 1.5;
        src.color.saturation = 30.0;
        let mut dst = DevelopSettings::default();
        dst.color.saturation = -10.0;
        sync_develop_settings_modules(&src, &mut dst, &SyncModules { exposure: true, ..SyncModules::default() });
        assert_eq!(dst.light.exposure, 1.5);
        assert_eq!(dst.color.saturation, -10.0);
    }
}
