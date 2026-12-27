//! One-Click Subject Cutout & Hair Edge Refinement.
//!
//! Combines a fast border-color multi-cluster background model, local border-contrast & center
//! prior, optional interactive foreground/background trimap strokes, linear-time He guided-filter
//! alpha edge refinement (O(N) independent of radius!), hair-edge color-fringe decontamination,
//! and behind-subject rim-light & cast drop-shadow compositing.

use photocraft_geom::Rect;
use photocraft_raster::{AllocationError, Surface};
use serde::{Deserialize, Serialize};

use crate::pro_photo::{RgbaBuffer, box_blur_f32_with_scratch, gaussian_approx_f32, luma, smoothstep, source_over};

/// Circular user/agent scribble stroke for interactive trimap foreground/background matting.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrimapStroke {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
}

/// Optional interactive foreground/background trimap strokes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TrimapHint {
    #[serde(default)]
    pub fg_strokes: Vec<TrimapStroke>,
    #[serde(default)]
    pub bg_strokes: Vec<TrimapStroke>,
}

/// Behind-subject rim-light glow along the refined silhouette edge.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RimLightSpec {
    #[serde(default = "default_rim_color")]
    pub color: [f32; 4],
    #[serde(default = "default_rim_width")]
    pub width_px: f32,
    #[serde(default = "default_rim_intensity")]
    pub intensity: f32,
    #[serde(default = "default_rim_angle")]
    pub angle_deg: f32,
}

fn default_rim_color() -> [f32; 4] { [0.25, 0.82, 1.0, 1.0] }
fn default_rim_width() -> f32 { 6.0 }
fn default_rim_intensity() -> f32 { 0.85 }
fn default_rim_angle() -> f32 { -35.0 }

impl Default for RimLightSpec {
    fn default() -> Self {
        Self {
            color: default_rim_color(),
            width_px: default_rim_width(),
            intensity: default_rim_intensity(),
            angle_deg: default_rim_angle(),
        }
    }
}

/// Behind-subject soft cast drop shadow.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CutoutShadowSpec {
    #[serde(default = "default_sh_dx")]
    pub offset_x: i32,
    #[serde(default = "default_sh_dy")]
    pub offset_y: i32,
    #[serde(default = "default_sh_blur")]
    pub blur_px: u32,
    #[serde(default = "default_sh_opacity")]
    pub opacity: f32,
    #[serde(default = "default_sh_color")]
    pub color: [f32; 3],
}

fn default_sh_dx() -> i32 { 8 }
fn default_sh_dy() -> i32 { 16 }
fn default_sh_blur() -> u32 { 14 }
fn default_sh_opacity() -> f32 { 0.42 }
fn default_sh_color() -> [f32; 3] { [0.0, 0.0, 0.0] }

impl Default for CutoutShadowSpec {
    fn default() -> Self {
        Self {
            offset_x: default_sh_dx(),
            offset_y: default_sh_dy(),
            blur_px: default_sh_blur(),
            opacity: default_sh_opacity(),
            color: default_sh_color(),
        }
    }
}

/// Parameters for [`extract_subject_cutout`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SubjectCutoutParams {
    /// Foreground separation sensitivity (`0.05..=0.95`, default `0.50`; higher keeps more subject).
    #[serde(default = "default_sensitivity")]
    pub sensitivity: f32,
    /// Guided-filter alpha edge refinement radius in pixels (`1..=16`, default `4`).
    #[serde(default = "default_refine_radius")]
    pub edge_refine_radius: u32,
    /// Hair-edge color-fringe decontamination strength (`0.0..=1.0`, default `0.65`).
    #[serde(default = "default_decontam")]
    pub decontaminate_strength: f32,
    /// Optional final edge feathering in pixels (`0.0..=16.0`, default `0.5`).
    #[serde(default = "default_feather")]
    pub feather_px: f32,
    /// Interactive foreground/background trimap hints.
    #[serde(default)]
    pub trimap: TrimapHint,
    /// Optional behind-subject rim-light effect.
    #[serde(default)]
    pub rim_light: Option<RimLightSpec>,
    /// Optional behind-subject soft drop shadow.
    #[serde(default)]
    pub drop_shadow: Option<CutoutShadowSpec>,
    /// Weak-laptop preview stride (`1` = full res, `2`/`4` = fast preview).
    #[serde(default = "default_stride")]
    pub preview_stride: u32,
}

fn default_sensitivity() -> f32 { 0.50 }
fn default_refine_radius() -> u32 { 4 }
fn default_decontam() -> f32 { 0.65 }
fn default_feather() -> f32 { 0.5 }
fn default_stride() -> u32 { 1 }

impl Default for SubjectCutoutParams {
    fn default() -> Self {
        Self {
            sensitivity: default_sensitivity(),
            edge_refine_radius: default_refine_radius(),
            decontaminate_strength: default_decontam(),
            feather_px: default_feather(),
            trimap: TrimapHint::default(),
            rim_light: None,
            drop_shadow: None,
            preview_stride: 1,
        }
    }
}

/// Output of [`extract_subject_cutout`].
#[derive(Clone, Debug)]
pub struct CutoutResult {
    pub image: RgbaBuffer,
    pub alpha_mask: Vec<f32>,
    pub subject_coverage: f32,
    /// `[x0, y0, x1, y1]` tight bounding box of the extracted subject.
    pub bounding_box: [u32; 4],
}

#[inline]
fn color_dist_sq(a: [f32; 3], b: [f32; 3]) -> f32 {
    // Perceptually weighted sRGB distance (emphasizes green/luma channel like redmean).
    let dr = a[0] - b[0];
    let dg = a[1] - b[1];
    let db = a[2] - b[2];
    let r_mean = 0.5 * (a[0] + b[0]);
    (2.0 + r_mean) * dr * dr + 4.0 * dg * dg + (3.0 - r_mean) * db * db
}

/// Fast 4-cluster background palette sampled from image border + explicit BG strokes.
fn build_border_clusters(src: &RgbaBuffer, bg_strokes: &[TrimapStroke]) -> Vec<[f32; 3]> {
    let w = src.width;
    let h = src.height;
    let mut samples: Vec<[f32; 3]> = Vec::new();
    let step_x = (w / 32).max(1);
    let step_y = (h / 32).max(1);
    for x in (0..w).step_by(step_x) {
        let p_top = src.get(x, 0);
        if p_top[3] > 0.1 {
            samples.push([p_top[0], p_top[1], p_top[2]]);
        }
        let p_bot = src.get(x, h - 1);
        if p_bot[3] > 0.1 {
            samples.push([p_bot[0], p_bot[1], p_bot[2]]);
        }
    }
    for y in (0..h).step_by(step_y) {
        let p_l = src.get(0, y);
        if p_l[3] > 0.1 {
            samples.push([p_l[0], p_l[1], p_l[2]]);
        }
        let p_r = src.get(w - 1, y);
        if p_r[3] > 0.1 {
            samples.push([p_r[0], p_r[1], p_r[2]]);
        }
    }
    for st in bg_strokes {
        let cx = (st.x.round() as isize).clamp(0, (w - 1) as isize) as usize;
        let cy = (st.y.round() as isize).clamp(0, (h - 1) as isize) as usize;
        let p = src.get(cx, cy);
        if p[3] > 0.1 {
            samples.push([p[0], p[1], p[2]]);
        }
    }
    if samples.is_empty() {
        return vec![[0.0, 0.0, 0.0]];
    }
    let k = 4usize.min(samples.len());
    let mut centers = Vec::with_capacity(k);
    for i in 0..k {
        let idx = i * samples.len() / k;
        centers.push(samples[idx]);
    }
    for _ in 0..4 {
        let mut sums = vec![[0.0f32; 3]; k];
        let mut counts = vec![0u32; k];
        for &s in &samples {
            let mut best_i = 0;
            let mut best_d = f32::MAX;
            for (ci, &c) in centers.iter().enumerate() {
                let d = color_dist_sq(s, c);
                if d < best_d {
                    best_d = d;
                    best_i = ci;
                }
            }
            sums[best_i][0] += s[0];
            sums[best_i][1] += s[1];
            sums[best_i][2] += s[2];
            counts[best_i] += 1;
        }
        for ci in 0..k {
            if counts[ci] > 0 {
                let inv = 1.0 / counts[ci] as f32;
                centers[ci] = [sums[ci][0] * inv, sums[ci][1] * inv, sums[ci][2] * inv];
            }
        }
    }
    centers
}

/// Fast O(N) grayscale Guided Image Filter (He et al. 2013) refining `p` against guidance `guide`,
/// reusing shared scratch buffers for low weak-laptop RAM overhead.
fn guided_filter_alpha(guide: &[f32], p: &[f32], w: usize, h: usize, radius: usize, eps: f32) -> Vec<f32> {
    let n = w * h;
    if n == 0 || guide.len() < n || p.len() < n {
        return Vec::new();
    }
    let mut horiz = vec![0.0f32; n];
    let mut col_sum = vec![0.0f32; w];
    let mut mean_i = vec![0.0f32; n];
    let mut mean_p = vec![0.0f32; n];
    box_blur_f32_with_scratch(guide, &mut mean_i, &mut horiz, &mut col_sum, w, h, radius);
    box_blur_f32_with_scratch(p, &mut mean_p, &mut horiz, &mut col_sum, w, h, radius);

    // Reuse `scratch_a` / `scratch_b` for ii/ip -> corr_i/corr_ip -> a/b -> mean_a/mean_b.
    let mut buf1 = vec![0.0f32; n];
    let mut buf2 = vec![0.0f32; n];
    let mut corr_i = vec![0.0f32; n];
    let mut corr_ip = vec![0.0f32; n];
    for i in 0..n {
        buf1[i] = guide[i] * guide[i];
        buf2[i] = guide[i] * p[i];
    }
    box_blur_f32_with_scratch(&buf1, &mut corr_i, &mut horiz, &mut col_sum, w, h, radius);
    box_blur_f32_with_scratch(&buf2, &mut corr_ip, &mut horiz, &mut col_sum, w, h, radius);

    // Compute a -> buf1, b -> buf2, then blur into corr_i (mean_a) and corr_ip (mean_b).
    for i in 0..n {
        let var_i = (corr_i[i] - mean_i[i] * mean_i[i]).max(0.0);
        let cov_ip = corr_ip[i] - mean_i[i] * mean_p[i];
        let a = cov_ip / (var_i + eps);
        buf1[i] = a;
        buf2[i] = mean_p[i] - a * mean_i[i];
    }
    box_blur_f32_with_scratch(&buf1, &mut corr_i, &mut horiz, &mut col_sum, w, h, radius);
    box_blur_f32_with_scratch(&buf2, &mut corr_ip, &mut horiz, &mut col_sum, w, h, radius);

    for i in 0..n {
        buf1[i] = (corr_i[i] * guide[i] + corr_ip[i]).clamp(0.0, 1.0);
    }
    buf1
}

/// Run one-click subject cutout with hair edge refinement, decontamination, rim-light, and shadow.
pub fn extract_subject_cutout(src: &RgbaBuffer, params: &SubjectCutoutParams) -> CutoutResult {
    if src.is_empty() {
        return CutoutResult {
            image: src.clone(),
            alpha_mask: Vec::new(),
            subject_coverage: 0.0,
            bounding_box: [0, 0, 0, 0],
        };
    }
    let stride = params.preview_stride.clamp(1, 8);
    if stride > 1 {
        let small = src.downsample_strided(stride);
        let s = stride as f32;
        let mut sp = params.clone();
        sp.preview_stride = 1;
        sp.edge_refine_radius = (params.edge_refine_radius / stride).max(1);
        sp.trimap.fg_strokes = params.trimap.fg_strokes.iter().map(|t| TrimapStroke { x: t.x / s, y: t.y / s, radius: (t.radius / s).max(1.0) }).collect();
        sp.trimap.bg_strokes = params.trimap.bg_strokes.iter().map(|t| TrimapStroke { x: t.x / s, y: t.y / s, radius: (t.radius / s).max(1.0) }).collect();
        let small_res = extract_subject_cutout_full(&small, &sp);
        let full_img = small_res.image.resize_bilinear(src.width, src.height);
        let full_mask: Vec<f32> = full_img.pixels.iter().map(|p| p[3]).collect();
        let bbox = [
            (small_res.bounding_box[0] * stride).min(src.width as u32),
            (small_res.bounding_box[1] * stride).min(src.height as u32),
            (small_res.bounding_box[2] * stride).min(src.width as u32),
            (small_res.bounding_box[3] * stride).min(src.height as u32),
        ];
        return CutoutResult {
            image: full_img,
            alpha_mask: full_mask,
            subject_coverage: small_res.subject_coverage,
            bounding_box: bbox,
        };
    }
    extract_subject_cutout_full(src, params)
}

fn extract_subject_cutout_full(src: &RgbaBuffer, params: &SubjectCutoutParams) -> CutoutResult {
    let w = src.width;
    let h = src.height;
    let n = w * h;
    let bg_clusters = build_border_clusters(src, &params.trimap.bg_strokes);

    // Build optional foreground color cluster if explicit fg_strokes exist.
    let mut fg_samples: Vec<[f32; 3]> = Vec::new();
    for st in &params.trimap.fg_strokes {
        let cx = (st.x.round() as isize).clamp(0, (w - 1) as isize) as usize;
        let cy = (st.y.round() as isize).clamp(0, (h - 1) as isize) as usize;
        let p = src.get(cx, cy);
        if p[3] > 0.1 {
            fg_samples.push([p[0], p[1], p[2]]);
        }
    }

    let sensitivity = params.sensitivity.clamp(0.05, 0.95);
    // Distance threshold in weighted-RGB space (lower sensitivity = stricter cutout).
    let low_thresh = 0.04 + (1.0 - sensitivity) * 0.22;
    let high_thresh = low_thresh + 0.18;

    let mut guide = vec![0.0f32; n];
    let mut coarse = vec![0.0f32; n];
    // Store 1-byte cluster index instead of [f32; 3] per pixel (12x less RAM at 1080p!).
    let mut nearest_bg_idx = vec![0u8; n];
    let wf = w.max(1) as f32;
    let hf = h.max(1) as f32;

    for y in 0..h {
        let ny = (y as f32 + 0.5) / hf - 0.5;
        let row = y * w;
        for x in 0..w {
            let nx = (x as f32 + 0.5) / wf - 0.5;
            let p = src.pixels[row + x];
            let rgb = [p[0], p[1], p[2]];
            guide[row + x] = luma(rgb);

            if p[3] <= 0.02 {
                coarse[row + x] = 0.0;
                continue;
            }

            let mut min_bg_d = f32::MAX;
            let mut closest_idx = 0u8;
            for (ci, &c) in bg_clusters.iter().enumerate() {
                let d = color_dist_sq(rgb, c);
                if d < min_bg_d {
                    min_bg_d = d;
                    closest_idx = ci as u8;
                }
            }
            nearest_bg_idx[row + x] = closest_idx;

            let bg_dist = min_bg_d.sqrt();
            // Gentle radial center prior so isolated border noise stays background.
            let radial = (nx * nx + ny * ny).sqrt();
            let center_boost = (1.0 - smoothstep(0.32, 0.65, radial)) * 0.06;
            let mut fg_score = smoothstep(low_thresh, high_thresh, bg_dist + center_boost);

            if !fg_samples.is_empty() {
                let mut min_fg_d = f32::MAX;
                for &fc in &fg_samples {
                    min_fg_d = min_fg_d.min(color_dist_sq(rgb, fc));
                }
                let fg_d = min_fg_d.sqrt();
                let ratio = bg_dist / (bg_dist + fg_d + 1e-4);
                fg_score = (fg_score * 0.45 + smoothstep(0.38, 0.62, ratio) * 0.55).clamp(0.0, 1.0);
            }
            coarse[row + x] = fg_score * p[3];
        }
    }

    // Apply explicit interactive trimap brush overrides (sure FG = 1.0, sure BG = 0.0).
    for st in &params.trimap.fg_strokes {
        stamp_trimap_circle(&mut coarse, w, h, st.x, st.y, st.radius, 1.0);
    }
    for st in &params.trimap.bg_strokes {
        stamp_trimap_circle(&mut coarse, w, h, st.x, st.y, st.radius, 0.0);
    }

    // Guided-filter alpha edge refinement aligns the matte cleanly to fine hair & silhouette edges.
    let refine_r = params.edge_refine_radius.clamp(1, 16) as usize;
    let mut alpha = guided_filter_alpha(&guide, &coarse, w, h, refine_r, 0.0025);

    // Re-assert hard trimap stroke cores so user hints are always honored.
    for st in &params.trimap.fg_strokes {
        stamp_trimap_circle(&mut alpha, w, h, st.x, st.y, st.radius * 0.75, 1.0);
    }
    for st in &params.trimap.bg_strokes {
        stamp_trimap_circle(&mut alpha, w, h, st.x, st.y, st.radius * 0.75, 0.0);
    }

    if params.feather_px > 0.1 {
        alpha = gaussian_approx_f32(&alpha, w, h, params.feather_px.clamp(0.0, 16.0));
    }

    // Hair-edge color-fringe decontamination: allocate only when active and reuse blur scratch.
    let decontam = params.decontaminate_strength.clamp(0.0, 1.0);
    let fg_blurred: Option<(Vec<f32>, Vec<f32>, Vec<f32>, Vec<f32>)> = if decontam > 1e-3 {
        let mut src_plane = vec![0.0f32; n];
        let mut horiz = vec![0.0f32; n];
        let mut col_sum = vec![0.0f32; w];
        let mut fg_r = vec![0.0f32; n];
        let mut fg_g = vec![0.0f32; n];
        let mut fg_b = vec![0.0f32; n];
        let mut fg_w = vec![0.0f32; n];
        let dr = (refine_r + 2).min(12);

        for i in 0..n {
            src_plane[i] = src.pixels[i][0] * smoothstep(0.65, 0.95, alpha[i]);
        }
        box_blur_f32_with_scratch(&src_plane, &mut fg_r, &mut horiz, &mut col_sum, w, h, dr);
        for i in 0..n {
            src_plane[i] = src.pixels[i][1] * smoothstep(0.65, 0.95, alpha[i]);
        }
        box_blur_f32_with_scratch(&src_plane, &mut fg_g, &mut horiz, &mut col_sum, w, h, dr);
        for i in 0..n {
            src_plane[i] = src.pixels[i][2] * smoothstep(0.65, 0.95, alpha[i]);
        }
        box_blur_f32_with_scratch(&src_plane, &mut fg_b, &mut horiz, &mut col_sum, w, h, dr);
        for i in 0..n {
            src_plane[i] = smoothstep(0.65, 0.95, alpha[i]);
        }
        box_blur_f32_with_scratch(&src_plane, &mut fg_w, &mut horiz, &mut col_sum, w, h, dr);
        Some((fg_r, fg_g, fg_b, fg_w))
    } else {
        None
    };

    let mut out = RgbaBuffer::new(w, h);
    let mut min_x = w as u32;
    let mut min_y = h as u32;
    let mut max_x = 0u32;
    let mut max_y = 0u32;
    let mut sum_alpha = 0.0f64;

    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let i = row + x;
            let a = (alpha[i] * src.pixels[i][3]).clamp(0.0, 1.0);
            alpha[i] = a;
            sum_alpha += f64::from(a);
            if a > 0.05 {
                min_x = min_x.min(x as u32);
                min_y = min_y.min(y as u32);
                max_x = max_x.max(x as u32 + 1);
                max_y = max_y.max(y as u32 + 1);
            }
            let mut rgb = [src.pixels[i][0], src.pixels[i][1], src.pixels[i][2]];
            if let Some((ref fg_r, ref fg_g, ref fg_b, ref fg_w)) = fg_blurred
                && a > 0.02
                && a < 0.96
            {
                let bg_c = bg_clusters.get(nearest_bg_idx[i] as usize).copied().unwrap_or([0.0; 3]);
                let edge_weight = (1.0 - a) * decontam;
                // Blend between unmixed color and local sure-foreground mean.
                let inv_a = 1.0 / a.max(0.12);
                let unmixed = [
                    ((rgb[0] - (1.0 - a) * bg_c[0]) * inv_a).clamp(0.0, 1.0),
                    ((rgb[1] - (1.0 - a) * bg_c[1]) * inv_a).clamp(0.0, 1.0),
                    ((rgb[2] - (1.0 - a) * bg_c[2]) * inv_a).clamp(0.0, 1.0),
                ];
                let local_fg = if fg_w[i] > 1e-4 {
                    [
                        (fg_r[i] / fg_w[i]).clamp(0.0, 1.0),
                        (fg_g[i] / fg_w[i]).clamp(0.0, 1.0),
                        (fg_b[i] / fg_w[i]).clamp(0.0, 1.0),
                    ]
                } else {
                    unmixed
                };
                for c in 0..3 {
                    let clean = 0.55 * local_fg[c] + 0.45 * unmixed[c];
                    rgb[c] = (rgb[c] * (1.0 - edge_weight) + clean * edge_weight).clamp(0.0, 1.0);
                }
            }
            out.pixels[i] = [rgb[0], rgb[1], rgb[2], a];
        }
    }

    // Optional behind-subject rim-light (directional inner/edge silhouette highlight).
    if let Some(rim) = params.rim_light {
        let blurred_a = gaussian_approx_f32(&alpha, w, h, rim.width_px.clamp(1.0, 24.0) * 0.5);
        let rad = rim.angle_deg.to_radians();
        let lx = rad.cos();
        let ly = rad.sin();
        let inten = rim.intensity.clamp(0.0, 2.0) * rim.color[3].clamp(0.0, 1.0);
        for y in 0..h {
            let ym = y.saturating_sub(1);
            let yp = (y + 1).min(h - 1);
            for x in 0..w {
                let xm = x.saturating_sub(1);
                let xp = (x + 1).min(w - 1);
                let i = y * w + x;
                let a = alpha[i];
                if a <= 0.02 {
                    continue;
                }
                let gx = blurred_a[y * w + xp] - blurred_a[y * w + xm];
                let gy = blurred_a[yp * w + x] - blurred_a[ym * w + x];
                let g_len = gx.hypot(gy);
                let dir_bias = if g_len > 1e-4 { (-(gx * lx + gy * ly) / g_len).max(0.0) * 0.65 + 0.35 } else { 0.35 };
                let rim_band = ((1.0 - blurred_a[i]).max(0.0) * a * 2.4 * dir_bias * inten).clamp(0.0, 1.0);
                if rim_band > 1e-4 {
                    // Screen-blend rim-light on the subject perimeter.
                    for c in 0..3 {
                        let base = out.pixels[i][c];
                        let add = rim.color[c] * rim_band;
                        out.pixels[i][c] = (1.0 - (1.0 - base) * (1.0 - add)).clamp(0.0, 1.0);
                    }
                }
            }
        }
    }

    // Optional behind-subject soft drop shadow.
    if let Some(sh) = params.drop_shadow {
        let blur = sh.blur_px.clamp(1, 48) as usize;
        let op = sh.opacity.clamp(0.0, 1.0);
        let mut shifted = vec![0.0f32; n];
        for y in 0..h {
            let sy = y as isize - sh.offset_y as isize;
            if sy < 0 || sy >= h as isize {
                continue;
            }
            for x in 0..w {
                let sx = x as isize - sh.offset_x as isize;
                if sx < 0 || sx >= w as isize {
                    continue;
                }
                shifted[y * w + x] = alpha[sy as usize * w + sx as usize];
            }
        }
        let mut tmp = vec![0.0f32; n];
        let mut horiz = vec![0.0f32; n];
        let mut col_sum = vec![0.0f32; w];
        box_blur_f32_with_scratch(&shifted, &mut tmp, &mut horiz, &mut col_sum, w, h, blur);
        box_blur_f32_with_scratch(&tmp, &mut shifted, &mut horiz, &mut col_sum, w, h, blur);
        for i in 0..n {
            let sa = (shifted[i] * op).clamp(0.0, 1.0);
            if sa > 1e-5 {
                out.pixels[i] = source_over(out.pixels[i], [sh.color[0], sh.color[1], sh.color[2], sa]);
            }
        }
    }

    let bbox = if max_x > min_x && max_y > min_y { [min_x, min_y, max_x, max_y] } else { [0, 0, 0, 0] };
    CutoutResult {
        image: out,
        alpha_mask: alpha,
        subject_coverage: (sum_alpha / n.max(1) as f64) as f32,
        bounding_box: bbox,
    }
}

fn stamp_trimap_circle(mask: &mut [f32], w: usize, h: usize, cx: f32, cy: f32, radius: f32, value: f32) {
    let r = radius.max(1.0);
    let r2 = r * r;
    let x0 = (cx - r).floor().max(0.0) as usize;
    let x1 = ((cx + r).ceil() as usize).min(w);
    let y0 = (cy - r).floor().max(0.0) as usize;
    let y1 = ((cy + r).ceil() as usize).min(h);
    for y in y0..y1 {
        let dy = y as f32 + 0.5 - cy;
        let row = y * w;
        for x in x0..x1 {
            let dx = x as f32 + 0.5 - cx;
            if dx * dx + dy * dy <= r2 {
                mask[row + x] = value;
            }
        }
    }
}

/// Surface wrapper for [`extract_subject_cutout`].
pub fn extract_subject_cutout_surface(src: &Surface, rect: Rect, params: &SubjectCutoutParams) -> Result<(Surface, CutoutResult), AllocationError> {
    let buf = RgbaBuffer::from_surface(src, rect);
    let res = extract_subject_cutout(&buf, params);
    let surface = res.image.to_surface(src.format(), rect)?;
    Ok((surface, res))
}

#[cfg(test)]
mod tests {
    use super::{CutoutShadowSpec, RimLightSpec, SubjectCutoutParams, extract_subject_cutout};
    use crate::pro_photo::RgbaBuffer;

    #[test]
    fn isolates_centered_subject_from_studio_backdrop_with_rim_and_shadow() {
        let (w, h) = (96, 96);
        // Uniform blue studio backdrop with bright orange circular subject in center.
        let mut src = RgbaBuffer::filled(w, h, [0.10, 0.25, 0.80, 1.0]);
        for y in 0..h {
            for x in 0..w {
                let d = ((x as f32 - 48.0).powi(2) + (y as f32 - 48.0).powi(2)).sqrt();
                if d < 24.0 {
                    src.set(x, y, [0.95, 0.45, 0.12, 1.0]);
                } else if d < 26.0 {
                    // Simulated hair fringe blend with blue backdrop.
                    let t = (26.0 - d) / 2.0;
                    src.set(x, y, [0.10 + 0.85 * t, 0.25 + 0.20 * t, 0.80 - 0.68 * t, 1.0]);
                }
            }
        }
        let params = SubjectCutoutParams {
            sensitivity: 0.55,
            edge_refine_radius: 3,
            decontaminate_strength: 0.75,
            rim_light: Some(RimLightSpec::default()),
            drop_shadow: Some(CutoutShadowSpec::default()),
            ..Default::default()
        };
        let res = extract_subject_cutout(&src, &params);
        assert!(res.alpha_mask[48 * w + 48] > 0.9, "center subject should be opaque");
        assert!(res.alpha_mask[2 * w + 2] < 0.08, "corner backdrop should be removed");
        assert!(res.subject_coverage > 0.12 && res.subject_coverage < 0.45);
        assert!(res.bounding_box[2] > res.bounding_box[0]);
    }
}
