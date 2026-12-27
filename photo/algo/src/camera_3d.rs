//! Interactive 3D Perspective Camera projection and projective warping for Photo layers.
//!
//! Models an image plane sitting at `z = 0` centered on the document canvas, viewed by a pinhole
//! camera with 35mm-equivalent focal length (`18..=120 mm`), normalized viewing distance
//! (`0.5..=3.0`), perspective lens shift (`shift_x`, `shift_y`), and 3D Euler orientation
//! (`R = R_z(roll) · R_x(pitch) · R_y(yaw)`).
//!
//! At default parameters (`pitch = 0, yaw = 0, roll = 0, distance = 1.0, shift = (0, 0)`), the
//! resulting 3×3 homography is the exact identity at every focal length.

use photocraft_geom::{Interpolation, Rect};
use photocraft_raster::{AllocationError, Surface};
use serde::{Deserialize, Serialize};

use crate::transform::{Homography, warp_surface_in_canvas_clipped};

/// Full-frame 35mm sensor width in millimetres used to derive horizontal FOV and pixel focal length.
pub const SENSOR_WIDTH_MM: f64 = 36.0;

/// Parameter ranges.
pub const PITCH_RANGE: (f64, f64) = (-75.0, 75.0);
pub const YAW_RANGE: (f64, f64) = (-75.0, 75.0);
pub const ROLL_RANGE: (f64, f64) = (-180.0, 180.0);
pub const FOCAL_RANGE_MM: (f64, f64) = (18.0, 120.0);
pub const DISTANCE_RANGE: (f64, f64) = (0.5, 3.0);
pub const SHIFT_RANGE: (f64, f64) = (-0.5, 0.5);

/// 3D Perspective Camera parameters for a canvas or layer transform.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Camera3DParams {
    /// Tilt around the horizontal X axis in degrees (`-75..=75`). Positive tilts the top edge away.
    #[serde(default)]
    pub pitch_deg: f64,
    /// Orbit around the vertical Y axis in degrees (`-75..=75`). Positive orbits the right edge away.
    #[serde(default)]
    pub yaw_deg: f64,
    /// Rotation around the optical Z axis in degrees (`-180..=180`).
    #[serde(default)]
    pub roll_deg: f64,
    /// 35mm-equivalent focal length in millimetres (`18..=120`, default `50`).
    #[serde(default = "default_focal_mm")]
    pub focal_length_mm: f64,
    /// Normalized camera distance multiplier (`0.5..=3.0`, default `1.0`).
    #[serde(default = "default_distance")]
    pub distance: f64,
    /// Horizontal perspective / lens shift as a fraction of canvas width (`-0.5..=0.5`).
    #[serde(default)]
    pub shift_x: f64,
    /// Vertical perspective / lens shift as a fraction of canvas height (`-0.5..=0.5`).
    #[serde(default)]
    pub shift_y: f64,
    /// Render a subtle soft perspective drop-shadow beneath the tilted plane.
    #[serde(default)]
    pub shadow_lift: bool,
}

fn default_focal_mm() -> f64 {
    50.0
}

fn default_distance() -> f64 {
    1.0
}

impl Default for Camera3DParams {
    fn default() -> Self {
        Self {
            pitch_deg: 0.0,
            yaw_deg: 0.0,
            roll_deg: 0.0,
            focal_length_mm: 50.0,
            distance: 1.0,
            shift_x: 0.0,
            shift_y: 0.0,
            shadow_lift: false,
        }
    }
}

/// Built-in camera angle presets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Camera3DPreset {
    Flat,
    DramaticLowAngle,
    TopDownIsometric,
    HeroTilt,
    DutchAngle,
}

impl Camera3DPreset {
    pub const ALL: [Self; 5] = [
        Self::Flat,
        Self::DramaticLowAngle,
        Self::TopDownIsometric,
        Self::HeroTilt,
        Self::DutchAngle,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Flat => "flat",
            Self::DramaticLowAngle => "dramaticLowAngle",
            Self::TopDownIsometric => "topDownIsometric",
            Self::HeroTilt => "heroTilt",
            Self::DutchAngle => "dutchAngle",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Flat => "Flat",
            Self::DramaticLowAngle => "Low Angle",
            Self::TopDownIsometric => "Isometric",
            Self::HeroTilt => "Hero Tilt",
            Self::DutchAngle => "Dutch Angle",
        }
    }

    pub fn from_id(name: &str) -> Option<Self> {
        let normalized: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect();
        match normalized.as_str() {
            "flat" | "reset" | "identity" => Some(Self::Flat),
            "dramaticlowangle" | "lowangle" | "low" => Some(Self::DramaticLowAngle),
            "topdownisometric" | "isometric" | "topdown" => Some(Self::TopDownIsometric),
            "herotilt" | "hero" => Some(Self::HeroTilt),
            "dutchangle" | "dutch" => Some(Self::DutchAngle),
            _ => None,
        }
    }

    pub fn params(self) -> Camera3DParams {
        match self {
            Self::Flat => Camera3DParams::default(),
            Self::DramaticLowAngle => Camera3DParams {
                pitch_deg: 28.0,
                yaw_deg: -14.0,
                roll_deg: 0.0,
                focal_length_mm: 24.0,
                distance: 1.08,
                shift_x: 0.0,
                shift_y: -0.04,
                shadow_lift: false,
            },
            Self::TopDownIsometric => Camera3DParams {
                pitch_deg: -38.0,
                yaw_deg: 32.0,
                roll_deg: -12.0,
                focal_length_mm: 85.0,
                distance: 1.22,
                shift_x: 0.0,
                shift_y: 0.0,
                shadow_lift: false,
            },
            Self::HeroTilt => Camera3DParams {
                pitch_deg: 14.0,
                yaw_deg: -24.0,
                roll_deg: -4.0,
                focal_length_mm: 35.0,
                distance: 1.12,
                shift_x: 0.0,
                shift_y: 0.0,
                shadow_lift: true,
            },
            Self::DutchAngle => Camera3DParams {
                pitch_deg: 8.0,
                yaw_deg: 14.0,
                roll_deg: -16.0,
                focal_length_mm: 28.0,
                distance: 1.08,
                shift_x: 0.0,
                shift_y: 0.0,
                shadow_lift: false,
            },
        }
    }
}

impl Camera3DParams {
    /// Clamp every field to its valid safe range (replacing NaN/Inf with defaults).
    pub fn clamped(self) -> Self {
        let clamp = |v: f64, lo: f64, hi: f64, fallback: f64| if v.is_finite() { v.clamp(lo, hi) } else { fallback };
        Self {
            pitch_deg: clamp(self.pitch_deg, PITCH_RANGE.0, PITCH_RANGE.1, 0.0),
            yaw_deg: clamp(self.yaw_deg, YAW_RANGE.0, YAW_RANGE.1, 0.0),
            roll_deg: clamp(self.roll_deg, ROLL_RANGE.0, ROLL_RANGE.1, 0.0),
            focal_length_mm: clamp(self.focal_length_mm, FOCAL_RANGE_MM.0, FOCAL_RANGE_MM.1, 50.0),
            distance: clamp(self.distance, DISTANCE_RANGE.0, DISTANCE_RANGE.1, 1.0),
            shift_x: clamp(self.shift_x, SHIFT_RANGE.0, SHIFT_RANGE.1, 0.0),
            shift_y: clamp(self.shift_y, SHIFT_RANGE.0, SHIFT_RANGE.1, 0.0),
            shadow_lift: self.shadow_lift,
        }
    }

    /// True when the camera produces an exact identity transform without shadow lift.
    pub fn is_identity(&self) -> bool {
        let p = self.clamped();
        !p.shadow_lift
            && p.pitch_deg.abs() < 1e-6
            && p.yaw_deg.abs() < 1e-6
            && p.roll_deg.abs() < 1e-6
            && (p.distance - 1.0).abs() < 1e-6
            && p.shift_x.abs() < 1e-6
            && p.shift_y.abs() < 1e-6
    }

    /// Horizontal field of view in degrees for the configured 35mm-equivalent focal length.
    pub fn fov_deg(&self) -> f64 {
        let f = self.clamped().focal_length_mm;
        2.0 * (SENSOR_WIDTH_MM * 0.5 / f).atan().to_degrees()
    }

    /// Compute the exact 3×3 forward homography `H` mapping source pixels `(u, v)` on a
    /// `width × height` canvas to projected destination pixels `(x', y')`.
    ///
    /// Returns `None` if dimensions are degenerate or the camera plane clips behind the lens.
    pub fn homography(&self, width: f64, height: f64) -> Option<Homography> {
        if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
            return None;
        }
        let p = self.clamped();
        let cx = width * 0.5;
        let cy = height * 0.5;
        let f_px = width.max(height) * (p.focal_length_mm / SENSOR_WIDTH_MM);
        let z0 = f_px * p.distance;

        let pitch = p.pitch_deg.to_radians();
        let yaw = p.yaw_deg.to_radians();
        let roll = p.roll_deg.to_radians();

        let (sp, cp) = pitch.sin_cos();
        let (sy, cy_a) = yaw.sin_cos();
        let (sr, cr) = roll.sin_cos();

        // Columns 0 and 1 of R = R_z(roll) * R_x(pitch) * R_y(yaw).
        // First apply R_y(yaw):
        //   e0 = (cos y, 0, sin y)
        //   e1 = (0,     1, 0)
        // Next apply R_x(pitch) where positive pitch tilts top (y < 0) away (+z):
        //   x' = x
        //   y' = y cos p + z sin p
        //   z' = -y sin p + z cos p
        //   => e0 = (cos y, sin y * sin p, sin y * cos p)
        //   => e1 = (0,     cos p,         -sin p)
        let a0x = cy_a;
        let a0y = sy * sp;
        let a0z = sy * cp;

        let a1x = 0.0;
        let a1y = cp;
        let a1z = -sp;

        // Next apply R_z(roll):
        //   x'' = x' cos r - y' sin r
        //   y'' = x' sin r + y' cos r
        //   z'' = z'
        let r00 = a0x * cr - a0y * sr;
        let r10 = a0x * sr + a0y * cr;
        let r20 = a0z;

        let r01 = a1x * cr - a1y * sr;
        let r11 = a1x * sr + a1y * cr;
        let r21 = a1z;

        let ox = cx + p.shift_x * width;
        let oy = cy + p.shift_y * height;

        // K_shift * M_plane:
        let k = Homography([f_px, 0.0, ox, 0.0, f_px, oy, 0.0, 0.0, 1.0]);
        let m = Homography([r00, r01, 0.0, r10, r11, 0.0, r20, r21, z0]);
        let t_neg = Homography([1.0, 0.0, -cx, 0.0, 1.0, -cy, 0.0, 0.0, 1.0]);
        let mut h = k.mul(&m).mul(&t_neg);

        // Normalize so H[8] == 1.0 when non-zero.
        let scale = h.0[8];
        if scale.abs() < 1e-12 || !scale.is_finite() {
            return None;
        }
        for v in &mut h.0 {
            *v /= scale;
        }
        // Verify invertible.
        let _ = h.inverse()?;
        Some(h)
    }

    /// Exact 3×3 inverse homography `H⁻¹` mapping destination pixels back to source pixels.
    pub fn inverse_homography(&self, width: f64, height: f64) -> Option<Homography> {
        self.homography(width, height)?.inverse()
    }

    /// Projected `[TL, TR, BR, BL]` corners of the `width × height` canvas in document pixels.
    /// Returns `None` if any corner falls behind the camera's near plane.
    pub fn projected_corners(&self, width: f64, height: f64) -> Option<[[f64; 2]; 4]> {
        let h = self.homography(width, height)?;
        let src = [[0.0, 0.0], [width, 0.0], [width, height], [0.0, height]];
        let mut out = [[0.0; 2]; 4];
        for (i, [x, y]) in src.into_iter().enumerate() {
            let w = h.w(x, y);
            if !w.is_finite() || w <= 0.05 {
                return None;
            }
            let (px, py) = h.apply(x, y);
            if !px.is_finite() || !py.is_finite() {
                return None;
            }
            out[i] = [px, py];
        }
        Some(out)
    }

    /// Compute the vanishing (horizon) line of the tilted image plane in document pixels,
    /// clipped to an expanded viewport box `clip = [x0, y0, x1, y1]`.
    ///
    /// Returns `None` when the camera is nearly parallel to the plane (horizon at infinity)
    /// or the line does not intersect `clip`.
    pub fn horizon_segment(&self, width: f64, height: f64, clip: [f64; 4]) -> Option<([f64; 2], [f64; 2])> {
        let inv = self.inverse_homography(width, height)?;
        // Points mapped from the line at infinity satisfy inv.w(x, y) == 0:
        // a * x + b * y + c == 0
        let (a, b, c) = (inv.0[6], inv.0[7], inv.0[8]);
        let norm = (a * a + b * b).sqrt();
        if !norm.is_finite() || norm < 1e-9 {
            return None;
        }
        clip_line_to_rect(a, b, c, clip)
    }
}

/// Clip implicit line `a*x + b*y + c = 0` against `[x0, y0, x1, y1]`.
fn clip_line_to_rect(a: f64, b: f64, c: f64, clip: [f64; 4]) -> Option<([f64; 2], [f64; 2])> {
    let [x0, y0, x1, y1] = clip;
    let mut pts: Vec<[f64; 2]> = Vec::with_capacity(4);
    let eps = 1e-9;
    if b.abs() > eps {
        for x in [x0, x1] {
            let y = -(a * x + c) / b;
            if y >= y0 - 1e-6 && y <= y1 + 1e-6 {
                pts.push([x, y.clamp(y0, y1)]);
            }
        }
    }
    if a.abs() > eps {
        for y in [y0, y1] {
            let x = -(b * y + c) / a;
            if x >= x0 - 1e-6 && x <= x1 + 1e-6 {
                pts.push([x.clamp(x0, x1), y]);
            }
        }
    }
    // Deduplicate near-identical corner intersections.
    let mut unique: Vec<[f64; 2]> = Vec::with_capacity(2);
    for p in pts {
        if !unique.iter().any(|q| (q[0] - p[0]).hypot(q[1] - p[1]) < 1e-3) {
            unique.push(p);
        }
    }
    if unique.len() < 2 {
        return None;
    }
    Some((unique[0], unique[1]))
}

/// Warp `src` (covering `src_rect` inside `canvas`) using the 3D perspective camera `params`.
///
/// Uses `interp` (`Interpolation::Bilinear` for fast interactive preview, `Interpolation::Bicubic`
/// for crisp final commit). When `params.shadow_lift` is enabled, composites a soft perspective
/// drop shadow behind the tilted plane.
pub fn warp_surface_3d(
    src: &Surface,
    src_rect: Rect,
    canvas: Rect,
    params: &Camera3DParams,
    interp: Interpolation,
) -> Result<Surface, AllocationError> {
    let w = f64::from(canvas.width().max(1));
    let h = f64::from(canvas.height().max(1));
    let clamped = params.clamped();
    if clamped.is_identity() {
        return Ok(src.clone());
    }
    let Some(homog) = clamped.homography(w, h) else {
        return Ok(src.clone());
    };
    let warped = warp_surface_in_canvas_clipped(src, src_rect, &homog, interp, canvas, canvas)?;
    if !clamped.shadow_lift {
        return Ok(warped);
    }
    apply_shadow_lift(&warped, canvas, &clamped)
}

/// Composite a clean, subtle soft ground shadow beneath `warped` when `shadow_lift` is enabled.
fn apply_shadow_lift(warped: &Surface, canvas: Rect, params: &Camera3DParams) -> Result<Surface, AllocationError> {
    let w = canvas.width() as usize;
    let h = canvas.height() as usize;
    if w == 0 || h == 0 {
        return Ok(warped.clone());
    }
    let tilt = (params.pitch_deg.hypot(params.yaw_deg) / 45.0).clamp(0.35, 1.5);
    let side = f64::from(canvas.width().max(canvas.height()));
    let dx = (side * 0.014 * tilt).round() as i32;
    let dy = (side * 0.032 * tilt).round().max(2.0) as i32;
    let radius = (side * 0.018 * tilt).round().clamp(2.0, 24.0) as usize;
    let shadow_opacity = 0.28f32;

    // Extract warped alpha channel into a flat mask, shift by (dx, dy), and apply two fast
    // separable box-blur passes to get a smooth, soft shadow without allocating huge buffers.
    let mut alpha = vec![0.0f32; w * h];
    for y in 0..h {
        let sy = canvas.y0 + y as i32 - dy;
        if sy < canvas.y0 || sy >= canvas.y1 {
            continue;
        }
        let row = y * w;
        for x in 0..w {
            let sx = canvas.x0 + x as i32 - dx;
            if sx < canvas.x0 || sx >= canvas.x1 {
                continue;
            }
            alpha[row + x] = warped.rgba(sx, sy)[3];
        }
    }
    let mut tmp = vec![0.0f32; w * h];
    box_blur_alpha(&alpha, &mut tmp, w, h, radius);
    box_blur_alpha(&tmp, &mut alpha, w, h, radius);

    let fmt = warped.format();
    let ch = fmt.channels();
    let mut out_data = vec![0.0f32; w * h * ch];
    let mut px_buf = vec![0.0f32; ch];
    for y in 0..h {
        let py = canvas.y0 + y as i32;
        for x in 0..w {
            let px = canvas.x0 + x as i32;
            let fg = warped.rgba(px, py);
            let sa = (alpha[y * w + x] * shadow_opacity).clamp(0.0, 1.0);
            let out_rgba = if sa <= 1e-5 {
                fg
            } else {
                // Porter-Duff source-over: fg over black shadow (0, 0, 0, sa).
                let inv_a = 1.0 - fg[3];
                let out_a = fg[3] + sa * inv_a;
                if out_a <= 1e-6 {
                    [0.0, 0.0, 0.0, 0.0]
                } else {
                    let s = fg[3] / out_a;
                    [fg[0] * s, fg[1] * s, fg[2] * s, out_a]
                }
            };
            photocraft_raster::from_rgba_into(&fmt, out_rgba, &mut px_buf);
            let base = (y * w + x) * ch;
            out_data[base..base + ch].copy_from_slice(&px_buf);
        }
    }
    let mut out = Surface::new(fmt);
    out.write_region(canvas, &out_data);
    Ok(out)
}

fn box_blur_alpha(src: &[f32], dst: &mut [f32], w: usize, h: usize, radius: usize) {
    if radius == 0 || w == 0 || h == 0 {
        dst.copy_from_slice(src);
        return;
    }
    let r = radius as isize;
    let mut horiz = vec![0.0f32; w * h];
    // Horizontal pass with running sum.
    for y in 0..h {
        let row = y * w;
        let mut sum = 0.0f32;
        let mut count = 0u32;
        for x in 0..=radius.min(w - 1) {
            sum += src[row + x];
            count += 1;
        }
        for x in 0..w {
            horiz[row + x] = sum / count.max(1) as f32;
            let remove = x as isize - r;
            if remove >= 0 {
                sum -= src[row + remove as usize];
                count -= 1;
            }
            let add = x as isize + r + 1;
            if (add as usize) < w {
                sum += src[row + add as usize];
                count += 1;
            }
        }
    }
    // Vertical pass with running sum.
    for x in 0..w {
        let mut sum = 0.0f32;
        let mut count = 0u32;
        for y in 0..=radius.min(h - 1) {
            sum += horiz[y * w + x];
            count += 1;
        }
        for y in 0..h {
            dst[y * w + x] = sum / count.max(1) as f32;
            let remove = y as isize - r;
            if remove >= 0 {
                sum -= horiz[remove as usize * w + x];
                count -= 1;
            }
            let add = y as isize + r + 1;
            if (add as usize) < h {
                sum += horiz[add as usize * w + x];
                count += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_color::PixelFormat;

    #[test]
    fn identity_camera_produces_identity_homography_and_unchanged_pixels() {
        let params = Camera3DParams::default();
        assert!(params.is_identity());
        for focal in [18.0, 35.0, 50.0, 85.0, 120.0] {
            let p = Camera3DParams { focal_length_mm: focal, ..Default::default() };
            assert!(p.is_identity());
            let h = p.homography(400.0, 300.0);
            assert!(h.is_some());
            if let Some(h) = h {
                assert!(h.is_identity(), "focal {focal}mm should be exact identity");
                let corners = p.projected_corners(400.0, 300.0);
                assert!(corners.is_some());
                if let Some(c) = corners {
                    assert!((c[0][0] - 0.0).abs() < 1e-6 && (c[0][1] - 0.0).abs() < 1e-6);
                    assert!((c[1][0] - 400.0).abs() < 1e-6 && (c[1][1] - 0.0).abs() < 1e-6);
                    assert!((c[2][0] - 400.0).abs() < 1e-6 && (c[2][1] - 300.0).abs() < 1e-6);
                    assert!((c[3][0] - 0.0).abs() < 1e-6 && (c[3][1] - 300.0).abs() < 1e-6);
                }
            }
        }

        let rect = Rect::from_xywh(0, 0, 32, 24);
        let mut src = Surface::new(PixelFormat::RGBA8);
        src.fill_rect(Rect::from_xywh(4, 4, 24, 16), &[0.8, 0.2, 0.4, 1.0]);
        let warped = warp_surface_3d(&src, rect, rect, &params, Interpolation::Bicubic);
        assert!(warped.is_ok());
        if let Ok(out) = warped {
            assert_eq!(out.rgba(10, 10), src.rgba(10, 10));
            assert_eq!(out.rgba(1, 1), src.rgba(1, 1));
        }
    }

    #[test]
    fn pitch_yaw_and_fov_produce_expected_perspective_foreshortening_and_warp_pixels() {
        // Positive pitch tilts the top edge away (top width < bottom width).
        let pitched = Camera3DParams { pitch_deg: 30.0, focal_length_mm: 24.0, distance: 1.2, ..Default::default() };
        assert!(!pitched.is_identity());
        let corners = pitched.projected_corners(200.0, 200.0);
        assert!(corners.is_some());
        if let Some([tl, tr, br, bl]) = corners {
            let top_w = (tr[0] - tl[0]).hypot(tr[1] - tl[1]);
            let bot_w = (br[0] - bl[0]).hypot(br[1] - bl[1]);
            assert!(top_w < bot_w, "expected top edge ({top_w}) narrower than bottom edge ({bot_w}) on positive pitch");
        }

        // Wider focal length (20mm) produces stronger foreshortening than telephoto (100mm).
        let wide = Camera3DParams { pitch_deg: 25.0, focal_length_mm: 20.0, distance: 1.3, ..Default::default() };
        let tele = Camera3DParams { pitch_deg: 25.0, focal_length_mm: 100.0, distance: 1.3, ..Default::default() };
        assert!(wide.fov_deg() > tele.fov_deg());
        if let (Some([wtl, wtr, wbr, wbl]), Some([ttl, ttr, tbr, tbl])) =
            (wide.projected_corners(200.0, 200.0), tele.projected_corners(200.0, 200.0))
        {
            let wide_ratio = (wtr[0] - wtl[0]) / (wbr[0] - wbl[0]);
            let tele_ratio = (ttr[0] - ttl[0]) / (tbr[0] - tbl[0]);
            assert!(wide_ratio < tele_ratio, "wide lens ratio {wide_ratio} should foreshorten more than tele {tele_ratio}");
        }

        // Positive yaw orbits right edge away (right height < left height).
        let yawed = Camera3DParams { yaw_deg: 30.0, focal_length_mm: 35.0, distance: 1.2, ..Default::default() };
        if let Some([tl, tr, br, bl]) = yawed.projected_corners(200.0, 200.0) {
            let left_h = (bl[0] - tl[0]).hypot(bl[1] - tl[1]);
            let right_h = (br[0] - tr[0]).hypot(br[1] - tr[1]);
            assert!(right_h < left_h, "expected right edge ({right_h}) shorter than left edge ({left_h}) on positive yaw");
        }

        // Pixel warp test: filled square leaves transparent margins at top corners after positive pitch + distance.
        let canvas = Rect::from_xywh(0, 0, 64, 64);
        let mut src = Surface::new(PixelFormat::RGBA8);
        src.fill_rect(canvas, &[1.0, 0.5, 0.0, 1.0]);
        let warped = warp_surface_3d(&src, canvas, canvas, &pitched, Interpolation::Bilinear);
        assert!(warped.is_ok());
        if let Ok(out) = warped {
            // Center pixel remains opaque orange.
            let center = out.rgba(32, 32);
            assert!(center[3] > 0.9 && center[0] > 0.9, "center should remain opaque orange: {center:?}");
            // Extreme top-left corner is pulled inward by pitch + distance > 1.0, so (0, 0) is transparent.
            let corner = out.rgba(0, 0);
            assert!(corner[3] < 0.05, "top-left corner should become transparent under perspective foreshortening: {corner:?}");
        }
    }

    #[test]
    fn shadow_lift_adds_soft_shadow_below_tilted_plane() {
        let canvas = Rect::from_xywh(0, 0, 64, 64);
        let mut src = Surface::new(PixelFormat::RGBA8);
        src.fill_rect(Rect::from_xywh(16, 16, 32, 32), &[0.2, 0.6, 1.0, 1.0]);
        let params = Camera3DParams { pitch_deg: 20.0, yaw_deg: -15.0, distance: 1.25, shadow_lift: true, ..Default::default() };
        let warped = warp_surface_3d(&src, canvas, canvas, &params, Interpolation::Bilinear);
        assert!(warped.is_ok());
        if let Ok(out) = warped {
            // Center has blue layer pixels.
            let center = out.rgba(32, 32);
            assert!(center[2] > 0.8 && center[3] > 0.9);
            // Total opaque/semi-opaque coverage is strictly greater with shadow lift than without.
            let plain = warp_surface_3d(&src, canvas, canvas, &Camera3DParams { shadow_lift: false, ..params }, Interpolation::Bilinear);
            assert!(plain.is_ok());
            if let Ok(plain) = plain {
                let sum_a = |s: &Surface| -> f32 { (0..64).flat_map(|y| (0..64).map(move |x| s.rgba(x, y)[3])).sum() };
                assert!(sum_a(&out) > sum_a(&plain), "shadow_lift should add soft shadow alpha beneath the plane");
            }
        }
    }

    #[test]
    fn presets_round_trip_by_id_and_have_valid_homographies() {
        for preset in Camera3DPreset::ALL {
            assert_eq!(Camera3DPreset::from_id(preset.id()), Some(preset));
            let p = preset.params();
            assert!(p.homography(1920.0, 1080.0).is_some(), "preset {} homography", preset.id());
            assert!(p.projected_corners(1920.0, 1080.0).is_some(), "preset {} corners", preset.id());
        }
    }
}
