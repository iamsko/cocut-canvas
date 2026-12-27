//! Thumbnail & Poster Builder.
//!
//! Social/YouTube presets (`1280×720`, `1080×1920`, `1080×1080`, `1500×500`), safe-zone and
//! rule-of-thirds layout guides, 1-click subject rim-light & edge-pop micro-contrast/vibrance
//! enhancement, and a high-CTR title shadow/outline compositor.

use photocraft_geom::Rect;
use photocraft_raster::{AllocationError, Surface};
use serde::{Deserialize, Serialize};

use crate::pro_photo::{
    RgbaBuffer, euclidean_distance_field, gaussian_approx_f32, gaussian_approx_rgba, luma, smoothstep, source_over,
};

/// Standard high-CTR social / video thumbnail canvas presets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum ThumbnailPreset {
    #[default]
    YouTubeHd,
    ShortsReels,
    SquarePost,
    BannerWide,
    Custom { width: u32, height: u32 },
}

impl ThumbnailPreset {
    pub fn dimensions(self) -> (u32, u32) {
        match self {
            Self::YouTubeHd => (1280, 720),
            Self::ShortsReels => (1080, 1920),
            Self::SquarePost => (1080, 1080),
            Self::BannerWide => (1500, 500),
            Self::Custom { width, height } => (width.max(16), height.max(16)),
        }
    }

    pub fn from_id(name: &str) -> Option<Self> {
        let norm: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect();
        match norm.as_str() {
            "youtube" | "youtubehd" | "1280x720" | "16x9" => Some(Self::YouTubeHd),
            "shorts" | "reels" | "shortsreels" | "1080x1920" | "9x16" => Some(Self::ShortsReels),
            "square" | "squarepost" | "1080x1080" | "1x1" => Some(Self::SquarePost),
            "banner" | "bannerwide" | "1500x500" => Some(Self::BannerWide),
            _ => None,
        }
    }
}

/// Safe-zone & rule-of-thirds layout guide coordinates in document pixels.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LayoutGuides {
    pub width: u32,
    pub height: u32,
    /// `[x0, y0, x1, y1]` platform HUD-free safe zone.
    pub safe_zone: [f32; 4],
    /// Vertical rule-of-thirds X coordinates.
    pub thirds_x: [f32; 2],
    /// Horizontal rule-of-thirds Y coordinates.
    pub thirds_y: [f32; 2],
    /// Four rule-of-thirds focal intersections (`[x, y]`).
    pub power_points: [[f32; 2]; 4],
    /// Canvas center `[cx, cy]`.
    pub center: [f32; 2],
}

/// Compute platform-aware safe-zone and rule-of-thirds guides for `preset` (or explicit canvas size).
pub fn compute_layout_guides(preset: ThumbnailPreset, override_size: Option<(u32, u32)>) -> LayoutGuides {
    let (w, h) = override_size.unwrap_or_else(|| preset.dimensions());
    let wf = w as f32;
    let hf = h as f32;
    let safe_zone = match preset {
        // YouTube places duration badge in bottom-right; reserve generous bottom/side safe margins.
        ThumbnailPreset::YouTubeHd => [wf * 0.06, hf * 0.08, wf * 0.88, hf * 0.84],
        // Shorts / Reels HUD overlays cover bottom 24% and right 16%.
        ThumbnailPreset::ShortsReels => [wf * 0.07, hf * 0.14, wf * 0.84, hf * 0.76],
        ThumbnailPreset::SquarePost => [wf * 0.08, hf * 0.08, wf * 0.92, hf * 0.92],
        ThumbnailPreset::BannerWide => [wf * 0.12, hf * 0.12, wf * 0.88, hf * 0.88],
        ThumbnailPreset::Custom { .. } => [wf * 0.07, hf * 0.07, wf * 0.93, hf * 0.93],
    };
    let tx0 = wf / 3.0;
    let tx1 = wf * (2.0 / 3.0);
    let ty0 = hf / 3.0;
    let ty1 = hf * (2.0 / 3.0);
    LayoutGuides {
        width: w,
        height: h,
        safe_zone,
        thirds_x: [tx0, tx1],
        thirds_y: [ty0, ty1],
        power_points: [[tx0, ty0], [tx1, ty0], [tx0, ty1], [tx1, ty1]],
        center: [wf * 0.5, hf * 0.5],
    }
}

/// High-CTR title block outline & drop-shadow styling applied to a title overlay buffer or safe-zone ribbon.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TitlePlateSpec {
    #[serde(default = "default_title_outline_px")]
    pub outline_px: f32,
    #[serde(default = "default_title_outline_col")]
    pub outline_color: [f32; 4],
    #[serde(default = "default_title_sh_off")]
    pub shadow_offset: [i32; 2],
    #[serde(default = "default_title_sh_blur")]
    pub shadow_blur_px: u32,
    #[serde(default = "default_title_sh_op")]
    pub shadow_opacity: f32,
    /// Optional high-contrast lower-third gradient scrim opacity (`0.0..=1.0`, default `0.35`).
    #[serde(default = "default_scrim")]
    pub backdrop_scrim: f32,
}

fn default_title_outline_px() -> f32 { 5.0 }
fn default_title_outline_col() -> [f32; 4] { [0.05, 0.05, 0.08, 1.0] }
fn default_title_sh_off() -> [i32; 2] { [4, 8] }
fn default_title_sh_blur() -> u32 { 10 }
fn default_title_sh_op() -> f32 { 0.72 }
fn default_scrim() -> f32 { 0.35 }

impl Default for TitlePlateSpec {
    fn default() -> Self {
        Self {
            outline_px: default_title_outline_px(),
            outline_color: default_title_outline_col(),
            shadow_offset: default_title_sh_off(),
            shadow_blur_px: default_title_sh_blur(),
            shadow_opacity: default_title_sh_op(),
            backdrop_scrim: default_scrim(),
        }
    }
}

/// Parameters for [`build_thumbnail_pop`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThumbnailPopParams {
    #[serde(default)]
    pub preset: ThumbnailPreset,
    /// Resize/fit canvas to preset dimensions when `true`; keep source dimensions when `false`.
    #[serde(default)]
    pub resize_to_preset: bool,
    /// Subject silhouette rim-light color (`[r, g, b, a]`).
    #[serde(default = "default_rim")]
    pub rim_light_color: [f32; 4],
    /// Rim-light edge width in pixels (`1.0..=24.0`, default `7.0`).
    #[serde(default = "default_rim_w")]
    pub rim_light_width: f32,
    /// Rim-light intensity (`0.0..=1.5`, default `0.75`).
    #[serde(default = "default_rim_int")]
    pub rim_light_intensity: f32,
    /// Edge-pop local micro-contrast / clarity + vibrance boost (`0.0..=1.5`, default `0.55`).
    #[serde(default = "default_edge_pop")]
    pub edge_pop_strength: f32,
    /// Studio radial vignette focusing eye attention on center/thirds (`0.0..=1.0`, default `0.28`).
    #[serde(default = "default_vignette")]
    pub vignette_strength: f32,
    /// Optional high-CTR title shadow/outline & scrim compositor settings.
    #[serde(default)]
    pub title_plate: Option<TitlePlateSpec>,
    /// Overlay subtle safe-zone & rule-of-thirds guides for layout review.
    #[serde(default)]
    pub draw_guides: bool,
    /// Weak-laptop interactive preview stride (`1` = full res).
    #[serde(default = "default_stride")]
    pub preview_stride: u32,
}

fn default_rim() -> [f32; 4] { [1.0, 0.78, 0.15, 1.0] }
fn default_rim_w() -> f32 { 7.0 }
fn default_rim_int() -> f32 { 0.75 }
fn default_edge_pop() -> f32 { 0.55 }
fn default_vignette() -> f32 { 0.28 }
fn default_stride() -> u32 { 1 }

impl Default for ThumbnailPopParams {
    fn default() -> Self {
        Self {
            preset: ThumbnailPreset::YouTubeHd,
            resize_to_preset: false,
            rim_light_color: default_rim(),
            rim_light_width: default_rim_w(),
            rim_light_intensity: default_rim_int(),
            edge_pop_strength: default_edge_pop(),
            vignette_strength: default_vignette(),
            title_plate: None,
            draw_guides: false,
            preview_stride: 1,
        }
    }
}

/// Output of [`build_thumbnail_pop`].
#[derive(Clone, Debug)]
pub struct ThumbnailResult {
    pub image: RgbaBuffer,
    pub guides: LayoutGuides,
}

/// Composite a title graphic layer with high-CTR bold outline + deep drop shadow onto `base`.
pub fn composite_high_ctr_title(base: &RgbaBuffer, title: &RgbaBuffer, spec: &TitlePlateSpec) -> RgbaBuffer {
    let w = base.width;
    let h = base.height;
    if w == 0 || h == 0 {
        return base.clone();
    }
    let title_fit = if title.width == w && title.height == h { title.clone() } else { title.resize_bilinear(w, h) };
    let n = w * h;
    let t_alpha: Vec<f32> = title_fit.pixels.iter().map(|p| p[3].clamp(0.0, 1.0)).collect();
    let mask: Vec<bool> = t_alpha.iter().map(|&a| a >= 0.45).collect();
    let dist_out = euclidean_distance_field(&mask, w, h);

    // Shifted blurred drop shadow of the title silhouette.
    let [dx, dy] = spec.shadow_offset;
    let mut sh_alpha = vec![0.0f32; n];
    for y in 0..h {
        let sy = y as isize - dy as isize;
        if sy < 0 || sy >= h as isize {
            continue;
        }
        for x in 0..w {
            let sx = x as isize - dx as isize;
            if sx < 0 || sx >= w as isize {
                continue;
            }
            sh_alpha[y * w + x] = t_alpha[sy as usize * w + sx as usize];
        }
    }
    let sh_blur = gaussian_approx_f32(&sh_alpha, w, h, spec.shadow_blur_px.clamp(1, 36) as f32 * 0.5);
    let outline_w = spec.outline_px.clamp(0.0, 24.0);
    let sh_op = spec.shadow_opacity.clamp(0.0, 1.0);
    let scrim = spec.backdrop_scrim.clamp(0.0, 1.0);

    let mut out = base.clone();
    for y in 0..h {
        let ny = y as f32 / h.max(1) as f32;
        let scrim_a = smoothstep(0.58, 1.0, ny) * scrim;
        let row = y * w;
        for x in 0..w {
            let i = row + x;
            let mut px = out.pixels[i];
            if scrim_a > 1e-4 {
                px = source_over([0.02, 0.03, 0.06, scrim_a], px);
            }
            let sa = (sh_blur[i] * sh_op).clamp(0.0, 1.0);
            if sa > 1e-4 {
                px = source_over([0.0, 0.0, 0.0, sa], px);
            }
            if outline_w > 0.0 && dist_out[i] <= outline_w + 0.75 {
                let oa = smoothstep(outline_w + 0.75, outline_w - 0.5, dist_out[i]) * spec.outline_color[3];
                if oa > 1e-4 {
                    px = source_over([spec.outline_color[0], spec.outline_color[1], spec.outline_color[2], oa], px);
                }
            }
            let fg = title_fit.pixels[i];
            if fg[3] > 1e-4 {
                px = source_over(fg, px);
            }
            out.pixels[i] = px;
        }
    }
    out
}

/// Enhance an image with 1-click thumbnail rim-light, edge-pop clarity/vibrance, vignette, and optional guides.
pub fn build_thumbnail_pop(src: &RgbaBuffer, title_overlay: Option<&RgbaBuffer>, params: &ThumbnailPopParams) -> ThumbnailResult {
    let target_dims = if params.resize_to_preset {
        params.preset.dimensions()
    } else {
        (src.width as u32, src.height as u32)
    };
    let guides = compute_layout_guides(params.preset, Some(target_dims));
    if src.is_empty() {
        return ThumbnailResult { image: src.clone(), guides };
    }

    let working_full = if params.resize_to_preset && (src.width != target_dims.0 as usize || src.height != target_dims.1 as usize) {
        src.resize_bilinear(target_dims.0 as usize, target_dims.1 as usize)
    } else {
        src.clone()
    };

    let stride = params.preview_stride.clamp(1, 8);
    let working = if stride > 1 { working_full.downsample_strided(stride) } else { working_full };
    let w = working.width;
    let h = working.height;
    let n = w * h;

    // 1. Edge-pop clarity (local unsharp contrast) + smart vibrance boost.
    let pop = params.edge_pop_strength.clamp(0.0, 1.5);
    let blurred = if pop > 1e-3 { gaussian_approx_rgba(&working, (3.2 / stride as f32).max(0.8)) } else { working.clone() };
    let vig = params.vignette_strength.clamp(0.0, 1.0);

    let mut out = RgbaBuffer::new(w, h);
    let wf = w.max(1) as f32;
    let hf = h.max(1) as f32;
    for y in 0..h {
        let ny = (y as f32 + 0.5) / hf - 0.5;
        let row = y * w;
        for x in 0..w {
            let nx = (x as f32 + 0.5) / wf - 0.5;
            let i = row + x;
            let p = working.pixels[i];
            let b = blurred.pixels[i];
            let mut r = (p[0] + (p[0] - b[0]) * pop * 0.85).clamp(0.0, 1.0);
            let mut g = (p[1] + (p[1] - b[1]) * pop * 0.85).clamp(0.0, 1.0);
            let mut bl = (p[2] + (p[2] - b[2]) * pop * 0.85).clamp(0.0, 1.0);

            // Smart vibrance (boosts less-saturated midtones without clipping already saturated colors).
            let max_c = r.max(g).max(bl);
            let min_c = r.min(g).min(bl);
            let sat = max_c - min_c;
            let avg = luma([r, g, bl]);
            let vib = pop * 0.35 * (1.0 - sat);
            r = (avg + (r - avg) * (1.0 + vib)).clamp(0.0, 1.0);
            g = (avg + (g - avg) * (1.0 + vib)).clamp(0.0, 1.0);
            bl = (avg + (bl - avg) * (1.0 + vib)).clamp(0.0, 1.0);

            // Gentle focus vignette.
            if vig > 1e-4 {
                let d2 = nx * nx * 2.4 + ny * ny * 2.4;
                let v_mul = 1.0 - smoothstep(0.28, 1.25, d2) * vig * 0.62;
                r *= v_mul;
                g *= v_mul;
                bl *= v_mul;
            }
            out.pixels[i] = [r, g, bl, p[3]];
        }
    }

    // 2. Subject rim-light (works on alpha silhouette if transparent pixels exist, or luminance Sobel edges if opaque).
    let rim_int = params.rim_light_intensity.clamp(0.0, 1.5) * params.rim_light_color[3].clamp(0.0, 1.0);
    if rim_int > 1e-3 {
        let has_transparency = working.pixels.iter().any(|p| p[3] < 0.95);
        let rim_w = (params.rim_light_width / stride as f32).clamp(1.0, 24.0);
        if has_transparency {
            let alpha: Vec<f32> = working.pixels.iter().map(|p| p[3]).collect();
            let soft_a = gaussian_approx_f32(&alpha, w, h, rim_w * 0.5);
            for i in 0..n {
                let a = alpha[i];
                let rim = ((1.0 - soft_a[i]).max(0.0) * a * 2.2 * rim_int).clamp(0.0, 1.0);
                if rim > 1e-4 {
                    for c in 0..3 {
                        let base = out.pixels[i][c];
                        out.pixels[i][c] = (1.0 - (1.0 - base) * (1.0 - params.rim_light_color[c] * rim)).clamp(0.0, 1.0);
                    }
                }
            }
        } else {
            // Opaque scene: highlight crisp high-gradient subject edges near the inner focal region.
            let lum: Vec<f32> = working.pixels.iter().map(|p| luma([p[0], p[1], p[2]])).collect();
            let mut edges = vec![0.0f32; n];
            for y in 1..h.saturating_sub(1) {
                for x in 1..w.saturating_sub(1) {
                    let gx = lum[y * w + x + 1] - lum[y * w + x - 1];
                    let gy = lum[(y + 1) * w + x] - lum[(y - 1) * w + x];
                    edges[y * w + x] = smoothstep(0.08, 0.35, gx.hypot(gy));
                }
            }
            let glow_e = gaussian_approx_f32(&edges, w, h, (rim_w * 0.35).max(0.8));
            for i in 0..n {
                let rim = (glow_e[i] * rim_int * 0.65).clamp(0.0, 1.0);
                if rim > 1e-4 {
                    for c in 0..3 {
                        let base = out.pixels[i][c];
                        out.pixels[i][c] = (1.0 - (1.0 - base) * (1.0 - params.rim_light_color[c] * rim)).clamp(0.0, 1.0);
                    }
                }
            }
        }
    }

    let mut final_img = if stride > 1 { out.resize_bilinear(target_dims.0 as usize, target_dims.1 as usize) } else { out };

    // 3. Optional high-CTR title plate / backdrop scrim compositor.
    if let Some(plate) = params.title_plate {
        if let Some(title_buf) = title_overlay {
            final_img = composite_high_ctr_title(&final_img, title_buf, &plate);
        } else if plate.backdrop_scrim > 1e-4 {
            let scrim = plate.backdrop_scrim.clamp(0.0, 1.0);
            for y in 0..final_img.height {
                let ny = y as f32 / final_img.height.max(1) as f32;
                let sa = smoothstep(0.60, 1.0, ny) * scrim;
                if sa <= 1e-4 {
                    continue;
                }
                let row = y * final_img.width;
                for x in 0..final_img.width {
                    final_img.pixels[row + x] = source_over([0.02, 0.03, 0.06, sa], final_img.pixels[row + x]);
                }
            }
        }
    }

    // 4. Optional rule-of-thirds & safe-zone guide overlay.
    if params.draw_guides {
        draw_layout_guides(&mut final_img, &guides);
    }

    ThumbnailResult { image: final_img, guides }
}

fn draw_layout_guides(img: &mut RgbaBuffer, guides: &LayoutGuides) {
    let w = img.width;
    let h = img.height;
    let third_col = [1.0, 1.0, 1.0, 0.35];
    let safe_col = [0.15, 0.92, 0.55, 0.45];

    for gx in guides.thirds_x {
        let x = (gx.round() as usize).min(w.saturating_sub(1));
        for y in 0..h {
            let p = img.get(x, y);
            img.set(x, y, source_over(third_col, p));
        }
    }
    for gy in guides.thirds_y {
        let y = (gy.round() as usize).min(h.saturating_sub(1));
        for x in 0..w {
            let p = img.get(x, y);
            img.set(x, y, source_over(third_col, p));
        }
    }
    let x0 = (guides.safe_zone[0].round() as usize).min(w.saturating_sub(1));
    let y0 = (guides.safe_zone[1].round() as usize).min(h.saturating_sub(1));
    let x1 = (guides.safe_zone[2].round() as usize).min(w.saturating_sub(1));
    let y1 = (guides.safe_zone[3].round() as usize).min(h.saturating_sub(1));
    for x in x0..=x1 {
        let p0 = img.get(x, y0);
        img.set(x, y0, source_over(safe_col, p0));
        let p1 = img.get(x, y1);
        img.set(x, y1, source_over(safe_col, p1));
    }
    for y in y0..=y1 {
        let p0 = img.get(x0, y);
        img.set(x0, y, source_over(safe_col, p0));
        let p1 = img.get(x1, y);
        img.set(x1, y, source_over(safe_col, p1));
    }
}

/// Surface wrapper for [`build_thumbnail_pop`].
pub fn build_thumbnail_pop_surface(src: &Surface, rect: Rect, params: &ThumbnailPopParams) -> Result<(Surface, LayoutGuides), AllocationError> {
    let buf = RgbaBuffer::from_surface(src, rect);
    let res = build_thumbnail_pop(&buf, None, params);
    let out_rect = Rect::from_xywh(rect.x0, rect.y0, res.image.width as u32, res.image.height as u32);
    let surface = res.image.to_surface(src.format(), out_rect)?;
    Ok((surface, res.guides))
}

#[cfg(test)]
mod tests {
    use super::{ThumbnailPopParams, ThumbnailPreset, TitlePlateSpec, build_thumbnail_pop, compute_layout_guides};
    use crate::pro_photo::RgbaBuffer;

    #[test]
    fn social_presets_and_safe_zone_guides_match_expected_dimensions() {
        assert_eq!(ThumbnailPreset::YouTubeHd.dimensions(), (1280, 720));
        assert_eq!(ThumbnailPreset::ShortsReels.dimensions(), (1080, 1920));
        assert_eq!(ThumbnailPreset::SquarePost.dimensions(), (1080, 1080));
        let g = compute_layout_guides(ThumbnailPreset::YouTubeHd, None);
        assert!((g.thirds_x[0] - 1280.0 / 3.0).abs() < 0.1);
        assert!(g.safe_zone[2] < 1280.0 && g.safe_zone[3] < 720.0);
    }

    #[test]
    fn thumbnail_pop_adds_rim_light_and_high_ctr_title_outline() {
        let mut src = RgbaBuffer::new(128, 72);
        for y in 16..56 {
            for x in 44..84 {
                src.set(x, y, [0.25, 0.45, 0.72, 1.0]);
            }
        }
        let mut title = RgbaBuffer::new(128, 72);
        for y in 46..60 {
            for x in 18..110 {
                title.set(x, y, [1.0, 0.95, 0.2, 1.0]);
            }
        }
        let res = build_thumbnail_pop(
            &src,
            Some(&title),
            &ThumbnailPopParams {
                preset: ThumbnailPreset::YouTubeHd,
                resize_to_preset: false,
                rim_light_color: [1.0, 0.85, 0.1, 1.0],
                rim_light_intensity: 0.9,
                edge_pop_strength: 0.6,
                title_plate: Some(TitlePlateSpec::default()),
                draw_guides: true,
                ..Default::default()
            },
        );
        // Title pixels stay bright yellow.
        let tp = res.image.get(50, 52);
        assert!(tp[0] > 0.9 && tp[1] > 0.85, "title fill should stay crisp: {tp:?}");
        // Outline just above title is dark & opaque.
        let out_p = res.image.get(50, 43);
        assert!(out_p[3] > 0.8 && out_p[0] < 0.25, "title outline expected: {out_p:?}");
    }
}
