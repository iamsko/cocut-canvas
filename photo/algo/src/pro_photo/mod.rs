//! Studio-level Photo Power Tools (`pro_photo`).
//!
//! Eleven weak-laptop-optimized pure-Rust image processing engines built on contiguous RGBA float
//! buffers, O(1)-per-pixel running-sum separable blurs, exact linear-time Euclidean distance
//! transforms, and optional `preview_stride` downsampling for interactive low-spec previews.
//!
//! Zero `unsafe`, zero `unwrap`/`expect`/`panic`.

#![allow(clippy::cognitive_complexity)]

pub mod batch_slices;
pub mod gradient_map;
pub mod layer_styles;
pub mod liquify;
pub mod mockup_3d;
pub mod palette_variations;
pub mod procedural_materials;
pub mod retouch;
pub mod subject_cutout;
pub mod thumbnail_builder;
pub mod vanishing_point;

use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_raster::{AllocationError, Surface};

/// Contiguous row-major straight-alpha RGBA (`[r, g, b, a]` in `0.0..=1.0`) working buffer.
#[derive(Clone, Debug, PartialEq)]
pub struct RgbaBuffer {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<[f32; 4]>,
}

impl RgbaBuffer {
    /// Allocate a transparent zeroed buffer of `width × height` pixels.
    pub fn new(width: usize, height: usize) -> Self {
        let len = width.saturating_mul(height);
        Self { width, height, pixels: vec![[0.0; 4]; len] }
    }

    /// Allocate a buffer filled with a uniform straight-alpha RGBA color.
    pub fn filled(width: usize, height: usize, color: [f32; 4]) -> Self {
        let len = width.saturating_mul(height);
        Self { width, height, pixels: vec![color; len] }
    }

    /// True when either dimension is zero or backing storage is empty.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0 || self.pixels.is_empty()
    }

    /// Read a region from a tiled [`Surface`] in bulk into a contiguous [`RgbaBuffer`].
    pub fn from_surface(surface: &Surface, rect: Rect) -> Self {
        let w = rect.width() as usize;
        let h = rect.height() as usize;
        if w == 0 || h == 0 {
            return Self::new(0, 0);
        }
        let mut pixels = vec![[0.0f32; 4]; w.saturating_mul(h)];
        surface.read_rgba_into(rect, &mut pixels);
        Self { width: w, height: h, pixels }
    }

    /// Write this buffer into a new [`Surface`] with format `fmt` covering `rect`.
    pub fn to_surface(&self, fmt: PixelFormat, rect: Rect) -> Result<Surface, AllocationError> {
        let w = rect.width() as usize;
        let h = rect.height() as usize;
        let ch = fmt.channels();
        let total = w.checked_mul(h).and_then(|n| n.checked_mul(ch)).ok_or(AllocationError::SizeOverflow)?;
        let mut data = vec![0.0f32; total];
        let mut px_buf = [0.0f32; 8];
        let mut heap_buf = Vec::new();
        let dst_px: &mut [f32] = if ch <= px_buf.len() {
            &mut px_buf[..ch]
        } else {
            heap_buf.resize(ch, 0.0);
            &mut heap_buf[..ch]
        };
        let copy_w = w.min(self.width);
        let copy_h = h.min(self.height);
        for y in 0..copy_h {
            let src_row = y * self.width;
            let dst_row = y * w;
            for x in 0..copy_w {
                let rgba = self.pixels.get(src_row + x).copied().unwrap_or([0.0; 4]);
                photocraft_raster::from_rgba_into(&fmt, rgba, dst_px);
                let base = (dst_row + x) * ch;
                if let Some(slice) = data.get_mut(base..base + ch) {
                    slice.copy_from_slice(dst_px);
                }
            }
        }
        let mut out = Surface::new(fmt);
        if w > 0 && h > 0 {
            out.try_write_region(rect, &data)?;
        }
        Ok(out)
    }

    /// Bounds-checked pixel read returning transparent black outside bounds.
    #[inline]
    pub fn get(&self, x: usize, y: usize) -> [f32; 4] {
        if x >= self.width || y >= self.height {
            return [0.0; 4];
        }
        self.pixels.get(y * self.width + x).copied().unwrap_or([0.0; 4])
    }

    /// Clamped pixel read (repeats edge pixels outside bounds).
    #[inline]
    pub fn get_clamped(&self, x: isize, y: isize) -> [f32; 4] {
        if self.is_empty() {
            return [0.0; 4];
        }
        let cx = x.clamp(0, (self.width - 1) as isize) as usize;
        let cy = y.clamp(0, (self.height - 1) as isize) as usize;
        self.pixels.get(cy * self.width + cx).copied().unwrap_or([0.0; 4])
    }

    /// Bounds-checked pixel write (no-op outside bounds).
    #[inline]
    pub fn set(&mut self, x: usize, y: usize, px: [f32; 4]) {
        if x < self.width && y < self.height {
            let idx = y * self.width + x;
            if let Some(slot) = self.pixels.get_mut(idx) {
                *slot = px;
            }
        }
    }

    /// Premultiplied-alpha bilinear sample; pixels outside `[0, width) × [0, height)` sample as transparent.
    #[inline]
    pub fn sample_bilinear(&self, x: f32, y: f32) -> [f32; 4] {
        if self.is_empty() || !x.is_finite() || !y.is_finite() {
            return [0.0; 4];
        }
        let w = self.width as isize;
        let h = self.height as isize;
        if x < -1.0 || y < -1.0 || x > w as f32 || y > h as f32 {
            return [0.0; 4];
        }
        let x0 = x.floor() as isize;
        let y0 = y.floor() as isize;
        let fx = x - x0 as f32;
        let fy = y - y0 as f32;
        let read_premul = |ix: isize, iy: isize| -> [f32; 4] {
            if ix < 0 || iy < 0 || ix >= w || iy >= h {
                return [0.0; 4];
            }
            let p = self.pixels.get(iy as usize * self.width + ix as usize).copied().unwrap_or([0.0; 4]);
            let a = p[3].clamp(0.0, 1.0);
            [p[0] * a, p[1] * a, p[2] * a, a]
        };
        let p00 = read_premul(x0, y0);
        let p10 = read_premul(x0 + 1, y0);
        let p01 = read_premul(x0, y0 + 1);
        let p11 = read_premul(x0 + 1, y0 + 1);
        let w00 = (1.0 - fx) * (1.0 - fy);
        let w10 = fx * (1.0 - fy);
        let w01 = (1.0 - fx) * fy;
        let w11 = fx * fy;
        let pr = p00[0] * w00 + p10[0] * w10 + p01[0] * w01 + p11[0] * w11;
        let pg = p00[1] * w00 + p10[1] * w10 + p01[1] * w01 + p11[1] * w11;
        let pb = p00[2] * w00 + p10[2] * w10 + p01[2] * w01 + p11[2] * w11;
        let pa = p00[3] * w00 + p10[3] * w10 + p01[3] * w01 + p11[3] * w11;
        if pa <= 1e-6 {
            [0.0; 4]
        } else {
            let inv = 1.0 / pa;
            [(pr * inv).clamp(0.0, 1.0), (pg * inv).clamp(0.0, 1.0), (pb * inv).clamp(0.0, 1.0), pa.clamp(0.0, 1.0)]
        }
    }

    /// Clamp-to-edge bilinear sample (never fades to transparent at borders; ideal for warps/displacements).
    #[inline]
    pub fn sample_bilinear_clamped(&self, x: f32, y: f32) -> [f32; 4] {
        if self.is_empty() || !x.is_finite() || !y.is_finite() {
            return [0.0; 4];
        }
        let max_x = (self.width.saturating_sub(1)) as f32;
        let max_y = (self.height.saturating_sub(1)) as f32;
        let cx = x.clamp(0.0, max_x);
        let cy = y.clamp(0.0, max_y);
        let x0 = cx.floor() as isize;
        let y0 = cy.floor() as isize;
        let fx = cx - x0 as f32;
        let fy = cy - y0 as f32;
        let p00 = self.get_clamped(x0, y0);
        let p10 = self.get_clamped(x0 + 1, y0);
        let p01 = self.get_clamped(x0, y0 + 1);
        let p11 = self.get_clamped(x0 + 1, y0 + 1);
        let w00 = (1.0 - fx) * (1.0 - fy);
        let w10 = fx * (1.0 - fy);
        let w01 = (1.0 - fx) * fy;
        let w11 = fx * fy;
        let mut out = [0.0f32; 4];
        for c in 0..4 {
            out[c] = (p00[c] * w00 + p10[c] * w10 + p01[c] * w01 + p11[c] * w11).clamp(0.0, 1.0);
        }
        out
    }

    /// Fast area-averaged downscale by integer `stride` (`>= 1`) for weak-laptop interactive preview.
    pub fn downsample_strided(&self, stride: u32) -> Self {
        let s = stride.max(1) as usize;
        if s == 1 || self.is_empty() {
            return self.clone();
        }
        let nw = self.width.div_ceil(s).max(1);
        let nh = self.height.div_ceil(s).max(1);
        let mut out = Self::new(nw, nh);
        for ny in 0..nh {
            let y0 = ny * s;
            let y1 = (y0 + s).min(self.height);
            for nx in 0..nw {
                let x0 = nx * s;
                let x1 = (x0 + s).min(self.width);
                let mut acc = [0.0f32; 4];
                let mut count = 0.0f32;
                for y in y0..y1 {
                    let row = y * self.width;
                    for x in x0..x1 {
                        let p = self.pixels.get(row + x).copied().unwrap_or([0.0; 4]);
                        acc[0] += p[0] * p[3];
                        acc[1] += p[1] * p[3];
                        acc[2] += p[2] * p[3];
                        acc[3] += p[3];
                        count += 1.0;
                    }
                }
                if count > 0.0 {
                    let a = acc[3] / count;
                    let px = if a > 1e-6 {
                        [
                            (acc[0] / acc[3]).clamp(0.0, 1.0),
                            (acc[1] / acc[3]).clamp(0.0, 1.0),
                            (acc[2] / acc[3]).clamp(0.0, 1.0),
                            a.clamp(0.0, 1.0),
                        ]
                    } else {
                        [0.0; 4]
                    };
                    out.set(nx, ny, px);
                }
            }
        }
        out
    }

    /// Resize to `(target_w, target_h)` using bilinear interpolation (clamp-to-edge).
    pub fn resize_bilinear(&self, target_w: usize, target_h: usize) -> Self {
        if target_w == 0 || target_h == 0 || self.is_empty() {
            return Self::new(target_w, target_h);
        }
        if target_w == self.width && target_h == self.height {
            return self.clone();
        }
        let mut out = Self::new(target_w, target_h);
        let sx = self.width as f32 / target_w as f32;
        let sy = self.height as f32 / target_h as f32;
        for y in 0..target_h {
            let src_y = (y as f32 + 0.5) * sy - 0.5;
            let row = y * target_w;
            for x in 0..target_w {
                let src_x = (x as f32 + 0.5) * sx - 0.5;
                if let Some(slot) = out.pixels.get_mut(row + x) {
                    *slot = self.sample_bilinear_clamped(src_x, src_y);
                }
            }
        }
        out
    }
}

/// Porter-Duff straight-alpha source-over composite (`fg` over `bg`).
#[inline]
pub fn source_over(fg: [f32; 4], bg: [f32; 4]) -> [f32; 4] {
    let fa = fg[3].clamp(0.0, 1.0);
    let ba = bg[3].clamp(0.0, 1.0);
    let inv_fa = 1.0 - fa;
    let out_a = fa + ba * inv_fa;
    if out_a <= 1e-6 {
        return [0.0; 4];
    }
    let inv_oa = 1.0 / out_a;
    [
        ((fg[0] * fa + bg[0] * ba * inv_fa) * inv_oa).clamp(0.0, 1.0),
        ((fg[1] * fa + bg[1] * ba * inv_fa) * inv_oa).clamp(0.0, 1.0),
        ((fg[2] * fa + bg[2] * ba * inv_fa) * inv_oa).clamp(0.0, 1.0),
        out_a.clamp(0.0, 1.0),
    ]
}

/// Rec. 709 sRGB luminance estimate in `0.0..=1.0`.
#[inline]
pub fn luma(rgb: [f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

/// Linear interpolation between `a` and `b`.
#[inline]
pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Smoothstep in `0.0..=1.0`.
#[inline]
pub fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let denom = edge1 - edge0;
    if denom.abs() < 1e-7 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / denom).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Convert HSV (`h` in degrees `0..360`, `s` and `v` in `0..=1`) to sRGB `[r, g, b]`.
pub fn hsv_to_rgb(h_deg: f32, s: f32, v: f32) -> [f32; 3] {
    let h = h_deg.rem_euclid(360.0) / 60.0;
    let c = v.clamp(0.0, 1.0) * s.clamp(0.0, 1.0);
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let m = v.clamp(0.0, 1.0) - c;
    let (r, g, b) = if h < 1.0 {
        (c, x, 0.0)
    } else if h < 2.0 {
        (x, c, 0.0)
    } else if h < 3.0 {
        (0.0, c, x)
    } else if h < 4.0 {
        (0.0, x, c)
    } else if h < 5.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    [(r + m).clamp(0.0, 1.0), (g + m).clamp(0.0, 1.0), (b + m).clamp(0.0, 1.0)]
}

/// Parse `#RRGGBB` or `#RRGGBBAA` hex string into straight RGBA floats.
pub fn parse_hex_rgba(hex: &str) -> Option<[f32; 4]> {
    let s = hex.trim().strip_prefix('#').unwrap_or(hex.trim());
    if s.len() != 6 && s.len() != 8 {
        return None;
    }
    let parse_byte = |i: usize| -> Option<f32> {
        let slice = s.get(i..i + 2)?;
        u8::from_str_radix(slice, 16).ok().map(|b| f32::from(b) / 255.0)
    };
    let r = parse_byte(0)?;
    let g = parse_byte(2)?;
    let b = parse_byte(4)?;
    let a = if s.len() == 8 { parse_byte(6)? } else { 1.0 };
    Some([r, g, b, a])
}

/// Format an sRGB `[r, g, b]` triple as `#RRGGBB`.
pub fn format_hex_rgb(rgb: [f32; 3]) -> String {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    format!("#{:02X}{:02X}{:02X}", q(rgb[0]), q(rgb[1]), q(rgb[2]))
}

/// Row-major O(1)-per-pixel running-sum separable box blur on a single-channel `f32` plane,
/// reusing caller-provided `horiz` (`len >= w * h`) and `col_sum` (`len >= w`) scratch buffers.
pub fn box_blur_f32_with_scratch(
    src: &[f32],
    dst: &mut [f32],
    horiz: &mut [f32],
    col_sum: &mut [f32],
    w: usize,
    h: usize,
    radius: usize,
) {
    let n = w.saturating_mul(h);
    if n == 0 || src.len() < n || dst.len() < n || horiz.len() < n || col_sum.len() < w {
        return;
    }
    if radius == 0 {
        dst[..n].copy_from_slice(&src[..n]);
        return;
    }
    let r = radius as isize;
    let inv_win = 1.0 / (2 * radius + 1) as f32;

    // Horizontal pass (clamp-to-edge running window, sequential row access).
    for y in 0..h {
        let row = y * w;
        let first = src[row];
        let last = src[row + w - 1];
        let mut sum = first * (radius + 1) as f32;
        for dx in 1..=radius {
            sum += src[row + dx.min(w - 1)];
        }
        for x in 0..w {
            horiz[row + x] = sum * inv_win;
            let rem_i = x as isize - r;
            let rem_val = if rem_i <= 0 { first } else { src[row + rem_i as usize] };
            let add_i = x as isize + r + 1;
            let add_val = if (add_i as usize) >= w { last } else { src[row + add_i as usize] };
            sum += add_val - rem_val;
        }
    }

    // Vertical pass (row-major running column accumulator — L1-cache sequential reads/writes).
    let init_mult = (radius + 1) as f32;
    for x in 0..w {
        col_sum[x] = horiz[x] * init_mult;
    }
    for dy in 1..=radius {
        let srow = dy.min(h - 1) * w;
        for x in 0..w {
            col_sum[x] += horiz[srow + x];
        }
    }
    for y in 0..h {
        let drow = y * w;
        for x in 0..w {
            dst[drow + x] = col_sum[x] * inv_win;
        }
        let rem_row = (y as isize - r).max(0) as usize * w;
        let add_row = (y + radius + 1).min(h - 1) * w;
        for x in 0..w {
            col_sum[x] += horiz[add_row + x] - horiz[rem_row + x];
        }
    }
}

/// O(1)-per-pixel running-sum separable box blur on a single-channel `f32` plane.
pub fn box_blur_f32(src: &[f32], dst: &mut [f32], w: usize, h: usize, radius: usize) {
    let n = w.saturating_mul(h);
    if n == 0 || src.len() < n || dst.len() < n {
        return;
    }
    if radius == 0 {
        dst[..n].copy_from_slice(&src[..n]);
        return;
    }
    let mut horiz = vec![0.0f32; n];
    let mut col_sum = vec![0.0f32; w];
    box_blur_f32_with_scratch(src, dst, &mut horiz, &mut col_sum, w, h, radius);
}

/// 3-pass separable box blur approximating a Gaussian blur with standard deviation `sigma`.
pub fn gaussian_approx_f32(src: &[f32], w: usize, h: usize, sigma: f32) -> Vec<f32> {
    let n = w.saturating_mul(h);
    if n == 0 || src.len() < n {
        return Vec::new();
    }
    if !sigma.is_finite() || sigma <= 0.15 {
        return src[..n].to_vec();
    }
    // Box radius approximating Gaussian sigma over 3 passes: r ≈ sqrt((12*sigma^2/3) + 1) / 2
    let r = (((4.0 * sigma * sigma + 1.0).sqrt() - 1.0) * 0.5).round().clamp(1.0, 256.0) as usize;
    let mut a = vec![0.0f32; n];
    let mut b = vec![0.0f32; n];
    let mut horiz = vec![0.0f32; n];
    let mut col_sum = vec![0.0f32; w];
    box_blur_f32_with_scratch(src, &mut a, &mut horiz, &mut col_sum, w, h, r);
    box_blur_f32_with_scratch(&a, &mut b, &mut horiz, &mut col_sum, w, h, r);
    box_blur_f32_with_scratch(&b, &mut a, &mut horiz, &mut col_sum, w, h, r);
    a
}

/// Row-major O(1)-per-pixel separable RGBA box blur reusing `horiz` (`w*h`) and `col_sum` (`w`) scratch.
fn box_blur_rgba_with_scratch(
    src: &[[f32; 4]],
    dst: &mut [[f32; 4]],
    horiz: &mut [[f32; 4]],
    col_sum: &mut [[f32; 4]],
    w: usize,
    h: usize,
    radius: usize,
) {
    let n = w.saturating_mul(h);
    if n == 0 || src.len() < n || dst.len() < n || horiz.len() < n || col_sum.len() < w {
        return;
    }
    if radius == 0 {
        dst[..n].copy_from_slice(&src[..n]);
        return;
    }
    let r = radius as isize;
    let inv_win = 1.0 / (2 * radius + 1) as f32;
    let init_mult = (radius + 1) as f32;

    // Horizontal pass.
    for y in 0..h {
        let row = y * w;
        let first = src[row];
        let last = src[row + w - 1];
        let mut sum = [first[0] * init_mult, first[1] * init_mult, first[2] * init_mult, first[3] * init_mult];
        for dx in 1..=radius {
            let p = src[row + dx.min(w - 1)];
            sum[0] += p[0];
            sum[1] += p[1];
            sum[2] += p[2];
            sum[3] += p[3];
        }
        for x in 0..w {
            horiz[row + x] = [sum[0] * inv_win, sum[1] * inv_win, sum[2] * inv_win, sum[3] * inv_win];
            let rem_i = x as isize - r;
            let rem = if rem_i <= 0 { first } else { src[row + rem_i as usize] };
            let add_i = x as isize + r + 1;
            let add = if (add_i as usize) >= w { last } else { src[row + add_i as usize] };
            sum[0] += add[0] - rem[0];
            sum[1] += add[1] - rem[1];
            sum[2] += add[2] - rem[2];
            sum[3] += add[3] - rem[3];
        }
    }

    // Row-major vertical pass (sequential L1-cache friendly).
    for x in 0..w {
        let f = horiz[x];
        col_sum[x] = [f[0] * init_mult, f[1] * init_mult, f[2] * init_mult, f[3] * init_mult];
    }
    for dy in 1..=radius {
        let srow = dy.min(h - 1) * w;
        for x in 0..w {
            let p = horiz[srow + x];
            col_sum[x][0] += p[0];
            col_sum[x][1] += p[1];
            col_sum[x][2] += p[2];
            col_sum[x][3] += p[3];
        }
    }
    for y in 0..h {
        let drow = y * w;
        for x in 0..w {
            let s = col_sum[x];
            dst[drow + x] = [
                (s[0] * inv_win).clamp(0.0, 1.0),
                (s[1] * inv_win).clamp(0.0, 1.0),
                (s[2] * inv_win).clamp(0.0, 1.0),
                (s[3] * inv_win).clamp(0.0, 1.0),
            ];
        }
        let rem_row = (y as isize - r).max(0) as usize * w;
        let add_row = (y + radius + 1).min(h - 1) * w;
        for x in 0..w {
            let add = horiz[add_row + x];
            let rem = horiz[rem_row + x];
            col_sum[x][0] += add[0] - rem[0];
            col_sum[x][1] += add[1] - rem[1];
            col_sum[x][2] += add[2] - rem[2];
            col_sum[x][3] += add[3] - rem[3];
        }
    }
}

/// O(1)-per-pixel running-sum separable box blur on an [`RgbaBuffer`] (channel-independent).
pub fn box_blur_rgba(src: &RgbaBuffer, radius: usize) -> RgbaBuffer {
    if src.is_empty() || radius == 0 {
        return src.clone();
    }
    let w = src.width;
    let h = src.height;
    let n = w * h;
    let mut horiz = vec![[0.0f32; 4]; n];
    let mut col_sum = vec![[0.0f32; 4]; w];
    let mut out = RgbaBuffer::new(w, h);
    box_blur_rgba_with_scratch(&src.pixels, &mut out.pixels, &mut horiz, &mut col_sum, w, h, radius);
    out
}

/// 3-pass separable box blur approximating a Gaussian blur on an [`RgbaBuffer`] (ping-pong 2 buffers).
pub fn gaussian_approx_rgba(src: &RgbaBuffer, sigma: f32) -> RgbaBuffer {
    if src.is_empty() || !sigma.is_finite() || sigma <= 0.15 {
        return src.clone();
    }
    let r = (((4.0 * sigma * sigma + 1.0).sqrt() - 1.0) * 0.5).round().clamp(1.0, 256.0) as usize;
    let w = src.width;
    let h = src.height;
    let n = w * h;
    let mut a = vec![[0.0f32; 4]; n];
    let mut b = vec![[0.0f32; 4]; n];
    let mut horiz = vec![[0.0f32; 4]; n];
    let mut col_sum = vec![[0.0f32; 4]; w];
    box_blur_rgba_with_scratch(&src.pixels, &mut a, &mut horiz, &mut col_sum, w, h, r);
    box_blur_rgba_with_scratch(&a, &mut b, &mut horiz, &mut col_sum, w, h, r);
    box_blur_rgba_with_scratch(&b, &mut a, &mut horiz, &mut col_sum, w, h, r);
    RgbaBuffer { width: w, height: h, pixels: a }
}

/// Linear-time 1D squared Euclidean distance transform (Felzenszwalb & Huttenlocher, 2012).
fn edt_1d(f: &[f32], out: &mut [f32], v: &mut [usize], z: &mut [f32]) {
    let n = f.len();
    if n == 0 || out.len() < n {
        return;
    }
    let mut k: usize = 0;
    v[0] = 0;
    z[0] = f32::NEG_INFINITY;
    z[1] = f32::INFINITY;
    for q in 1..n {
        let fq = f[q];
        loop {
            let vk = v[k];
            let qf = q as f32;
            let vkf = vk as f32;
            let s = ((fq + qf * qf) - (f[vk] + vkf * vkf)) / (2.0 * (qf - vkf));
            if s <= z[k] {
                if k == 0 {
                    v[0] = q;
                    z[0] = f32::NEG_INFINITY;
                    z[1] = f32::INFINITY;
                    break;
                }
                k -= 1;
            } else {
                k += 1;
                v[k] = q;
                z[k] = s;
                z[k + 1] = f32::INFINITY;
                break;
            }
        }
    }
    let mut k_idx: usize = 0;
    for (q, slot) in out.iter_mut().enumerate().take(n) {
        while z[k_idx + 1] < q as f32 {
            k_idx += 1;
        }
        let d = q as f32 - v[k_idx] as f32;
        *slot = d * d + f[v[k_idx]];
    }
}

/// Exact O(W·H) 2D Euclidean distance transform: returns Euclidean pixel distance from every pixel
/// to the nearest pixel where `mask[i] == true`.
pub fn euclidean_distance_field(mask: &[bool], w: usize, h: usize) -> Vec<f32> {
    let n = w.saturating_mul(h);
    if n == 0 || mask.len() < n {
        return Vec::new();
    }
    const INF: f32 = 1e12;
    let mut grid = vec![INF; n];
    let mut any_true = false;
    for i in 0..n {
        if mask[i] {
            grid[i] = 0.0;
            any_true = true;
        }
    }
    if !any_true {
        return vec![(w.max(h) as f32) * 2.0; n];
    }
    let max_dim = w.max(h);
    let mut f_buf = vec![0.0f32; max_dim];
    let mut d_buf = vec![0.0f32; max_dim];
    let mut v_buf = vec![0usize; max_dim + 1];
    let mut z_buf = vec![0.0f32; max_dim + 2];

    // Transform columns.
    for x in 0..w {
        for y in 0..h {
            f_buf[y] = grid[y * w + x];
        }
        edt_1d(&f_buf[..h], &mut d_buf[..h], &mut v_buf, &mut z_buf);
        for y in 0..h {
            grid[y * w + x] = d_buf[y];
        }
    }
    // Transform rows.
    for y in 0..h {
        let row = y * w;
        f_buf[..w].copy_from_slice(&grid[row..row + w]);
        edt_1d(&f_buf[..w], &mut d_buf[..w], &mut v_buf, &mut z_buf);
        for x in 0..w {
            grid[row + x] = d_buf[x].max(0.0).sqrt();
        }
    }
    grid
}

/// Deterministic fast integer hash returning a uniform float in `0.0..1.0`.
#[inline]
pub fn hash2d_f32(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77) ^ seed.wrapping_mul(0xC2B2_AE35);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    (h & 0x00FF_FFFF) as f32 / 16_777_216.0
}

/// Smooth 2D value noise in `0.0..=1.0`.
#[inline]
pub fn value_noise_2d(x: f32, y: f32, seed: u32) -> f32 {
    let x0 = x.floor() as i32;
    let y0 = y.floor() as i32;
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uy = fy * fy * (3.0 - 2.0 * fy);
    let n00 = hash2d_f32(x0, y0, seed);
    let n10 = hash2d_f32(x0.wrapping_add(1), y0, seed);
    let n01 = hash2d_f32(x0, y0.wrapping_add(1), seed);
    let n11 = hash2d_f32(x0.wrapping_add(1), y0.wrapping_add(1), seed);
    let nx0 = lerp(n00, n10, ux);
    let nx1 = lerp(n01, n11, ux);
    lerp(nx0, nx1, uy)
}

/// Fractal Brownian motion (octaves 1..=6) in `0.0..=1.0`.
pub fn fbm_2d(x: f32, y: f32, seed: u32, octaves: u32) -> f32 {
    let oct = octaves.clamp(1, 6);
    let mut sum = 0.0f32;
    let mut amp = 0.5f32;
    let mut freq = 1.0f32;
    let mut norm = 0.0f32;
    for i in 0..oct {
        sum += amp * value_noise_2d(x * freq, y * freq, seed.wrapping_add(i.wrapping_mul(1013)));
        norm += amp;
        amp *= 0.5;
        freq *= 2.03;
    }
    if norm > 0.0 { sum / norm } else { 0.5 }
}
