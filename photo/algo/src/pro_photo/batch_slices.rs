//! Multi-Format Slice & Batch Export Planner.
//!
//! Generates multi-scale (`1x`/`2x`/`3x` + social crop aspect targets) batch export manifests
//! supporting `Png`, `WebP`, `Jxl`, `Avif`, and `Jpeg` with quality tuning and fast content-aware
//! entropy-based byte size estimation.

use serde::{Deserialize, Serialize};

use crate::pro_photo::{RgbaBuffer, luma};

/// Target still-image export formats supported by the batch planner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum ExportFormat {
    #[default]
    Png,
    WebP,
    Jxl,
    Avif,
    Jpeg,
}

impl ExportFormat {
    pub const ALL: [Self; 5] = [Self::Png, Self::WebP, Self::Jxl, Self::Avif, Self::Jpeg];

    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::WebP => "webp",
            Self::Jxl => "jxl",
            Self::Avif => "avif",
            Self::Jpeg => "jpg",
        }
    }

    pub fn supports_alpha(self) -> bool {
        !matches!(self, Self::Jpeg)
    }

    pub fn from_id(s: &str) -> Option<Self> {
        let norm: String = s.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect();
        match norm.as_str() {
            "png" => Some(Self::Png),
            "webp" => Some(Self::WebP),
            "jxl" | "jpegxl" => Some(Self::Jxl),
            "avif" => Some(Self::Avif),
            "jpg" | "jpeg" => Some(Self::Jpeg),
            _ => None,
        }
    }
}

/// Named pixel slice region inside the source document.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SliceRegion {
    pub name: String,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Standard social / store crop targets generated automatically from the canvas.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SocialCropPreset {
    YouTube16x9,
    Reels9x16,
    Instagram1x1,
    Portrait4x5,
    OpenGraph1200x630,
    AppIcon1024,
}

impl SocialCropPreset {
    pub fn id(self) -> &'static str {
        match self {
            Self::YouTube16x9 => "youtube_16x9",
            Self::Reels9x16 => "reels_9x16",
            Self::Instagram1x1 => "instagram_1x1",
            Self::Portrait4x5 => "portrait_4x5",
            Self::OpenGraph1200x630 => "opengraph_1200x630",
            Self::AppIcon1024 => "appicon_1024",
        }
    }

    pub fn target_size(self) -> (u32, u32) {
        match self {
            Self::YouTube16x9 => (1280, 720),
            Self::Reels9x16 => (1080, 1920),
            Self::Instagram1x1 => (1080, 1080),
            Self::Portrait4x5 => (1080, 1350),
            Self::OpenGraph1200x630 => (1200, 630),
            Self::AppIcon1024 => (1024, 1024),
        }
    }

    pub fn from_id(s: &str) -> Option<Self> {
        let norm: String = s.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect();
        match norm.as_str() {
            "youtube16x9" | "youtube" | "16x9" => Some(Self::YouTube16x9),
            "reels9x16" | "reels" | "shorts" | "9x16" => Some(Self::Reels9x16),
            "instagram1x1" | "square" | "1x1" => Some(Self::Instagram1x1),
            "portrait4x5" | "4x5" => Some(Self::Portrait4x5),
            "opengraph1200x630" | "og" | "opengraph" => Some(Self::OpenGraph1200x630),
            "appicon1024" | "icon" | "appicon" => Some(Self::AppIcon1024),
            _ => None,
        }
    }
}

/// Input specification for [`plan_batch_slices`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BatchSliceSpec {
    pub doc_width: u32,
    pub doc_height: u32,
    #[serde(default = "default_base_name")]
    pub base_name: String,
    #[serde(default)]
    pub slices: Vec<SliceRegion>,
    /// Multi-scale multipliers (default `[1.0, 2.0, 3.0]`).
    #[serde(default = "default_scales")]
    pub scales: Vec<f32>,
    #[serde(default)]
    pub social_crops: Vec<SocialCropPreset>,
    #[serde(default = "default_formats")]
    pub formats: Vec<ExportFormat>,
    /// Lossy quality tuning (`1..=100`, default `85`).
    #[serde(default = "default_quality")]
    pub quality: u8,
    #[serde(default)]
    pub has_alpha: bool,
    /// Optional content entropy (`0.0..=1.0`, from [`estimate_image_entropy`]).
    #[serde(default)]
    pub entropy: Option<f32>,
}

fn default_base_name() -> String { "asset".to_string() }
fn default_scales() -> Vec<f32> { vec![1.0, 2.0, 3.0] }
fn default_formats() -> Vec<ExportFormat> { vec![ExportFormat::Png, ExportFormat::WebP, ExportFormat::Avif] }
fn default_quality() -> u8 { 85 }

impl Default for BatchSliceSpec {
    fn default() -> Self {
        Self {
            doc_width: 1920,
            doc_height: 1080,
            base_name: default_base_name(),
            slices: Vec::new(),
            scales: default_scales(),
            social_crops: Vec::new(),
            formats: default_formats(),
            quality: default_quality(),
            has_alpha: false,
            entropy: None,
        }
    }
}

/// One planned export file entry in [`BatchExportPlan`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlannedExportItem {
    pub filename: String,
    pub slice_name: String,
    pub format: ExportFormat,
    pub scale: f32,
    pub target_width: u32,
    pub target_height: u32,
    /// Source crop rectangle `[x, y, width, height]` inside document bounds.
    pub source_rect: [u32; 4],
    pub quality: u8,
    pub estimated_bytes: u64,
    pub alpha_preserved: bool,
    pub note: String,
}

/// Complete multi-format, multi-scale batch export plan.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BatchExportPlan {
    pub items: Vec<PlannedExportItem>,
    pub total_files: usize,
    pub total_estimated_bytes: u64,
    pub entropy_used: f32,
}

/// Fast strided spatial-gradient entropy estimator (`0.0` = flat graphic, `1.0` = dense noise/photo).
pub fn estimate_image_entropy(buf: &RgbaBuffer) -> f32 {
    if buf.width < 2 || buf.height < 2 {
        return 0.25;
    }
    let step_x = (buf.width / 64).max(1);
    let step_y = (buf.height / 64).max(1);
    let mut grad_sum = 0.0f64;
    let mut samples = 0u64;
    for y in (0..buf.height - 1).step_by(step_y) {
        for x in (0..buf.width - 1).step_by(step_x) {
            let p0 = buf.get(x, y);
            let px = buf.get(x + 1, y);
            let py = buf.get(x, y + 1);
            let l0 = luma([p0[0], p0[1], p0[2]]);
            let lx = luma([px[0], px[1], px[2]]);
            let ly = luma([py[0], py[1], py[2]]);
            grad_sum += f64::from((l0 - lx).abs() + (l0 - ly).abs());
            samples += 1;
        }
    }
    if samples == 0 {
        return 0.35;
    }
    let mean_grad = (grad_sum / samples as f64) as f32;
    (mean_grad * 4.2).clamp(0.08, 1.0)
}

/// Fast, calibrated compressed file-size estimator in bytes for `(width, height, format, quality, alpha, entropy)`.
pub fn estimate_encoded_bytes(width: u32, height: u32, format: ExportFormat, quality: u8, has_alpha: bool, entropy: f32) -> u64 {
    let pixels = f64::from(width.max(1)) * f64::from(height.max(1));
    let q = (f64::from(quality.clamp(1, 100)) / 100.0).clamp(0.05, 1.0);
    let ent = f64::from(entropy.clamp(0.05, 1.0));
    let alpha_mul = if has_alpha && format.supports_alpha() { 1.24 } else { 1.0 };

    // Empirically calibrated bits-per-pixel curves across still codecs.
    let bpp = match format {
        ExportFormat::Png => (2.4 + 14.5 * ent) * alpha_mul,
        ExportFormat::Jpeg => (0.35 + 3.4 * q * q) * (0.45 + 0.75 * ent),
        ExportFormat::WebP => (0.24 + 2.35 * q * q) * (0.45 + 0.72 * ent) * alpha_mul,
        ExportFormat::Jxl => (0.18 + 1.85 * q * q) * (0.45 + 0.70 * ent) * alpha_mul,
        ExportFormat::Avif => (0.14 + 1.45 * q * q) * (0.42 + 0.70 * ent) * alpha_mul,
    };
    let header_overhead = match format {
        ExportFormat::Png => 512.0,
        ExportFormat::Jpeg => 640.0,
        ExportFormat::WebP => 256.0,
        ExportFormat::Jxl => 320.0,
        ExportFormat::Avif => 768.0,
    };
    ((pixels * bpp / 8.0) + header_overhead).round().max(128.0) as u64
}

/// Compute largest centered aspect-matched source crop inside `(doc_w, doc_h)` for `(target_w, target_h)`.
pub fn centered_aspect_crop(doc_w: u32, doc_h: u32, target_w: u32, target_h: u32) -> [u32; 4] {
    let dw = doc_w.max(1) as f64;
    let dh = doc_h.max(1) as f64;
    let target_aspect = target_w.max(1) as f64 / target_h.max(1) as f64;
    let doc_aspect = dw / dh;
    if doc_aspect > target_aspect {
        let crop_w = (dh * target_aspect).round().clamp(1.0, dw) as u32;
        let x = (doc_w.saturating_sub(crop_w)) / 2;
        [x, 0, crop_w, doc_h.max(1)]
    } else {
        let crop_h = (dw / target_aspect).round().clamp(1.0, dh) as u32;
        let y = (doc_h.saturating_sub(crop_h)) / 2;
        [0, y, doc_w.max(1), crop_h]
    }
}

fn sanitize_slug(s: &str) -> String {
    let clean: String = s
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
        .collect();
    if clean.is_empty() { "slice".to_string() } else { clean }
}

fn format_scale_tag(scale: f32) -> String {
    if (scale - scale.round()).abs() < 0.01 {
        format!("@{}x", scale.round() as u32)
    } else {
        format!("@{scale:.1}x")
    }
}

/// Generate a complete multi-format, multi-scale batch export plan with byte-size estimates.
pub fn plan_batch_slices(spec: &BatchSliceSpec) -> BatchExportPlan {
    let dw = spec.doc_width.max(1);
    let dh = spec.doc_height.max(1);
    let quality = spec.quality.clamp(1, 100);
    let entropy = spec.entropy.unwrap_or(0.55).clamp(0.05, 1.0);
    let formats = if spec.formats.is_empty() { vec![ExportFormat::Png] } else { spec.formats.clone() };
    let scales: Vec<f32> = if spec.scales.is_empty() {
        vec![1.0]
    } else {
        spec.scales.iter().copied().filter(|s| s.is_finite() && *s > 0.05 && *s <= 8.0).collect()
    };
    let scales = if scales.is_empty() { vec![1.0] } else { scales };

    let base_slices: Vec<SliceRegion> = if spec.slices.is_empty() {
        vec![SliceRegion { name: sanitize_slug(&spec.base_name), x: 0, y: 0, width: dw, height: dh }]
    } else {
        spec.slices
            .iter()
            .map(|s| {
                let x = s.x.min(dw.saturating_sub(1));
                let y = s.y.min(dh.saturating_sub(1));
                let w = s.width.max(1).min(dw - x);
                let h = s.height.max(1).min(dh - y);
                SliceRegion { name: sanitize_slug(&s.name), x, y, width: w, height: h }
            })
            .collect()
    };

    let mut items = Vec::new();

    // 1. Multi-scale slice items (1x / 2x / 3x ...).
    for sl in &base_slices {
        for &scale in &scales {
            let tw = ((sl.width as f32 * scale).round() as u32).clamp(1, 16_384);
            let th = ((sl.height as f32 * scale).round() as u32).clamp(1, 16_384);
            let scale_tag = format_scale_tag(scale);
            for &fmt in &formats {
                let est = estimate_encoded_bytes(tw, th, fmt, quality, spec.has_alpha, entropy);
                let alpha_ok = !spec.has_alpha || fmt.supports_alpha();
                let note = if !alpha_ok {
                    "JPEG flattens transparency onto white backdrop".to_string()
                } else if matches!(fmt, ExportFormat::Avif | ExportFormat::Jxl) {
                    "Next-gen HDR/high-efficiency delivery".to_string()
                } else {
                    "Ready for batch export".to_string()
                };
                items.push(PlannedExportItem {
                    filename: format!("{}{}.{}", sl.name, scale_tag, fmt.extension()),
                    slice_name: sl.name.clone(),
                    format: fmt,
                    scale,
                    target_width: tw,
                    target_height: th,
                    source_rect: [sl.x, sl.y, sl.width, sl.height],
                    quality,
                    estimated_bytes: est,
                    alpha_preserved: alpha_ok,
                    note,
                });
            }
        }
    }

    // 2. Social crop presets (exact target dimensions with centered aspect crop).
    let base_slug = sanitize_slug(&spec.base_name);
    for &crop in &spec.social_crops {
        let (tw, th) = crop.target_size();
        let src_rect = centered_aspect_crop(dw, dh, tw, th);
        for &fmt in &formats {
            let est = estimate_encoded_bytes(tw, th, fmt, quality, spec.has_alpha, entropy);
            let alpha_ok = !spec.has_alpha || fmt.supports_alpha();
            items.push(PlannedExportItem {
                filename: format!("{}_{}.{}", base_slug, crop.id(), fmt.extension()),
                slice_name: crop.id().to_string(),
                format: fmt,
                scale: 1.0,
                target_width: tw,
                target_height: th,
                source_rect: src_rect,
                quality,
                estimated_bytes: est,
                alpha_preserved: alpha_ok,
                note: format!("Social crop {}x{}", tw, th),
            });
        }
    }

    let total_estimated_bytes = items.iter().map(|i| i.estimated_bytes).sum();
    let total_files = items.len();
    BatchExportPlan { items, total_files, total_estimated_bytes, entropy_used: entropy }
}

#[cfg(test)]
mod tests {
    use super::{BatchSliceSpec, ExportFormat, SliceRegion, SocialCropPreset, estimate_encoded_bytes, plan_batch_slices};

    #[test]
    fn multi_scale_and_social_crop_plan_orders_codec_efficiency_sensibly() {
        let spec = BatchSliceSpec {
            doc_width: 1920,
            doc_height: 1080,
            base_name: "hero".into(),
            slices: vec![SliceRegion { name: "badge".into(), x: 100, y: 100, width: 200, height: 200 }],
            scales: vec![1.0, 2.0, 3.0],
            social_crops: vec![SocialCropPreset::YouTube16x9, SocialCropPreset::Reels9x16, SocialCropPreset::Instagram1x1],
            formats: ExportFormat::ALL.to_vec(),
            quality: 82,
            has_alpha: true,
            entropy: Some(0.6),
        };
        let plan = plan_batch_slices(&spec);
        // 1 slice * 3 scales * 5 formats + 3 social crops * 5 formats = 30 files.
        assert_eq!(plan.total_files, 30);
        assert!(plan.total_estimated_bytes > 0);

        let png_1x = estimate_encoded_bytes(1000, 1000, ExportFormat::Png, 82, true, 0.6);
        let webp_1x = estimate_encoded_bytes(1000, 1000, ExportFormat::WebP, 82, true, 0.6);
        let jxl_1x = estimate_encoded_bytes(1000, 1000, ExportFormat::Jxl, 82, true, 0.6);
        let avif_1x = estimate_encoded_bytes(1000, 1000, ExportFormat::Avif, 82, true, 0.6);
        assert!(avif_1x < jxl_1x && jxl_1x < webp_1x && webp_1x < png_1x);
    }
}
