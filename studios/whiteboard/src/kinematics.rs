//! Authentic hand-drawn kinematics: minimum-jerk trajectories, human two-thirds
//! power-law curvature slowdown (`v ∝ κ^(-1/3)`), and natural pen-lift pauses.

use serde::{Deserialize, Serialize};

/// 2D point in board world coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Point2D {
    pub x: f32,
    pub y: f32,
}

impl Point2D {
    #[inline]
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    #[inline]
    pub fn distance_to(self, other: Self) -> f32 {
        let dx = other.x - self.x;
        let dy = other.y - self.y;
        (dx * dx + dy * dy).sqrt()
    }

    #[inline]
    pub fn lerp(self, other: Self, t: f32) -> Self {
        let u = clamp_unit(t);
        Self { x: self.x + (other.x - self.x) * u, y: self.y + (other.y - self.y) * u }
    }
}

/// Axis-aligned bounding box in board world coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bounds2D {
    pub min_x: f32,
    pub min_y: f32,
    pub max_x: f32,
    pub max_y: f32,
}

impl Bounds2D {
    pub const fn from_point(p: Point2D) -> Self {
        Self { min_x: p.x, min_y: p.y, max_x: p.x, max_y: p.y }
    }

    pub fn expand_point(&mut self, p: Point2D) {
        if p.x < self.min_x {
            self.min_x = p.x;
        }
        if p.y < self.min_y {
            self.min_y = p.y;
        }
        if p.x > self.max_x {
            self.max_x = p.x;
        }
        if p.y > self.max_y {
            self.max_y = p.y;
        }
    }

    pub fn expand_bounds(&mut self, other: Self) {
        self.expand_point(Point2D::new(other.min_x, other.min_y));
        self.expand_point(Point2D::new(other.max_x, other.max_y));
    }

    pub fn width(self) -> f32 {
        (self.max_x - self.min_x).max(1.0)
    }

    pub fn height(self) -> f32 {
        (self.max_y - self.min_y).max(1.0)
    }

    pub fn center(self) -> Point2D {
        Point2D::new((self.min_x + self.max_x) * 0.5, (self.min_y + self.max_y) * 0.5)
    }
}

/// Parameters controlling human-like stroke resampling and timing.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct KinematicsConfig {
    /// Target world-space spacing between resampled vertices.
    pub sample_step: f32,
    /// Minimum baseline curvature added to avoid singularities on straight segments.
    pub curvature_bias: f32,
    /// Exponent for the power law `v ∝ (κ + κ0)^(-alpha)` (human standard ≈ 1/3).
    pub power_law_exponent: f32,
    /// Minimum allowable normalized velocity multiplier at razor-sharp corners.
    pub min_corner_speed: f32,
    /// Subtle deterministic hand-tremor amplitude in world units.
    pub micro_jitter: f32,
    /// Base pen-lift pause between consecutive strokes in seconds.
    pub base_lift_pause_s: f32,
    /// Additional seconds of pen-lift pause per 100 world units of travel distance.
    pub lift_pause_per_100px_s: f32,
    /// Upper clamp for natural pen-lift micro-pauses.
    pub max_lift_pause_s: f32,
}

impl Default for KinematicsConfig {
    fn default() -> Self {
        Self {
            sample_step: 3.5,
            curvature_bias: 0.008,
            power_law_exponent: 1.0 / 3.0,
            min_corner_speed: 0.22,
            micro_jitter: 0.42,
            base_lift_pause_s: 0.065,
            lift_pause_per_100px_s: 0.045,
            max_lift_pause_s: 0.38,
        }
    }
}

/// One resampled kinematic sample along a stroke trajectory.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TimedSample {
    pub point: Point2D,
    /// Cumulative arc length from stroke start.
    pub arc_len: f32,
    /// Normalized arc progress in `0.0..=1.0`.
    pub arc_t: f32,
    /// Normalized stroke time in `0.0..=1.0`.
    pub time_t: f32,
    /// Instantaneous curvature `κ` (1 / world radius).
    pub curvature: f32,
    /// Normalized instantaneous speed in `0.0..=1.0` relative to stroke peak.
    pub speed_norm: f32,
    /// Tangent direction angle in radians.
    pub tangent_rad: f32,
    /// Estimated pen pressure `0.0..=1.0` (derived from speed and endpoint taper).
    pub pressure: f32,
}

/// Resampled stroke with timing, velocity profile, and bounds.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StrokePlan {
    pub samples: Vec<TimedSample>,
    pub total_length: f32,
    pub duration_s: f32,
    pub bounds: Option<Bounds2D>,
}

impl StrokePlan {
    /// Sample position, tangent, speed, and pressure at normalized time `u` in `0.0..=1.0`.
    pub fn sample_at_time(&self, u: f32) -> Option<TimedSample> {
        let first = *self.samples.first()?;
        if self.samples.len() == 1 {
            return Some(first);
        }
        let target_t = clamp_unit(u);
        if target_t <= 0.0 {
            return Some(first);
        }
        let last = *self.samples.last()?;
        if target_t >= 1.0 {
            return Some(last);
        }
        let idx = self.find_segment_index(target_t);
        let a = self.samples.get(idx).copied().unwrap_or(first);
        let b = self.samples.get(idx + 1).copied().unwrap_or(last);
        let span = (b.time_t - a.time_t).max(1e-6);
        let local = clamp_unit((target_t - a.time_t) / span);
        Some(lerp_sample(a, b, local))
    }

    /// Return the slice index `i` where `samples[i].time_t <= t <= samples[i + 1].time_t`.
    fn find_segment_index(&self, target_t: f32) -> usize {
        let mut lo = 0usize;
        let mut hi = self.samples.len().saturating_sub(1);
        while lo + 1 < hi {
            let mid = lo + (hi - lo) / 2;
            let mid_t = self.samples.get(mid).map_or(1.0, |s| s.time_t);
            if mid_t <= target_t {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        lo
    }
}

/// Minimum-jerk normalized displacement polynomial `10t^3 - 15t^4 + 6t^5`.
#[inline]
pub fn minimum_jerk(t: f32) -> f32 {
    let u = clamp_unit(t);
    let u2 = u * u;
    let u3 = u2 * u;
    u3 * (10.0 + u * (-15.0 + 6.0 * u))
}

/// Minimum-jerk normalized velocity derivative `30t^2 - 60t^3 + 30t^4` (peak = 1.875 at t=0.5).
#[inline]
pub fn minimum_jerk_velocity(t: f32) -> f32 {
    let u = clamp_unit(t);
    let inv = 1.0 - u;
    30.0 * u * u * inv * inv
}

/// Compute a natural pen-lift micro-pause (in seconds) between two strokes.
pub fn natural_pen_lift_pause(from: Point2D, to: Point2D, cfg: &KinematicsConfig) -> f32 {
    let dist = from.distance_to(to);
    let raw = cfg.base_lift_pause_s + (dist / 100.0) * cfg.lift_pause_per_100px_s;
    sanitize_f32(raw, cfg.base_lift_pause_s).clamp(cfg.base_lift_pause_s, cfg.max_lift_pause_s)
}

/// Resample a raw polyline into a minimum-jerk, two-thirds power-law `StrokePlan`.
pub fn plan_stroke(raw_points: &[Point2D], duration_s: f32, seed: u64, cfg: &KinematicsConfig) -> StrokePlan {
    let safe_dur = sanitize_f32(duration_s, 0.25).max(0.02);
    let cleaned = deduplicate_points(raw_points);
    if cleaned.is_empty() {
        return StrokePlan { samples: Vec::new(), total_length: 0.0, duration_s: safe_dur, bounds: None };
    }
    if cleaned.len() == 1 {
        let p = cleaned[0];
        let s = TimedSample { point: p, pressure: 0.7, speed_norm: 0.0, ..TimedSample::default() };
        return StrokePlan {
            samples: vec![s],
            total_length: 0.0,
            duration_s: safe_dur,
            bounds: Some(Bounds2D::from_point(p)),
        };
    }

    let resampled = resample_by_arc_length(&cleaned, cfg.sample_step.max(1.0));
    let jittered = apply_micro_jitter(&resampled, cfg.micro_jitter, seed);
    let (arc_lens, total_len) = compute_arc_lengths(&jittered);
    let curvatures = compute_curvatures(&jittered);
    let raw_speeds = compute_power_law_speeds(&curvatures, &arc_lens, total_len, cfg);
    let time_t = integrate_time_profile(&arc_lens, &raw_speeds);
    let peak_speed = raw_speeds.iter().copied().fold(1e-5_f32, f32::max);

    let mut samples = Vec::with_capacity(jittered.len());
    let mut bounds = Bounds2D::from_point(jittered[0]);
    for i in 0..jittered.len() {
        let pt = jittered[i];
        bounds.expand_point(pt);
        let arc_t = if total_len > 1e-5 { arc_lens[i] / total_len } else { 0.0 };
        let speed_norm = (raw_speeds[i] / peak_speed).clamp(0.0, 1.0);
        let tangent_rad = compute_tangent(&jittered, i);
        let pressure = compute_sample_pressure(arc_t, speed_norm);
        samples.push(TimedSample {
            point: pt,
            arc_len: arc_lens[i],
            arc_t,
            time_t: time_t[i],
            curvature: curvatures[i],
            speed_norm,
            tangent_rad,
            pressure,
        });
    }

    StrokePlan { samples, total_length: total_len, duration_s: safe_dur, bounds: Some(bounds) }
}

/// Sanitize non-finite floats with a fallback value.
#[inline]
pub fn sanitize_f32(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v } else { fallback }
}

/// Clamp float cleanly to `0.0..=1.0`, mapping NaN to `0.0`.
#[inline]
pub fn clamp_unit(v: f32) -> f32 {
    sanitize_f32(v, 0.0).clamp(0.0, 1.0)
}

/// Deterministic fast 64-bit hash converted to `-1.0..=1.0`.
#[inline]
pub fn hash_signed_unit(seed: u64, index: u64) -> f32 {
    let mut x = seed.wrapping_add(index.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    let norm = (x >> 40) as f32 / ((1u32 << 24) as f32);
    norm * 2.0 - 1.0
}

fn lerp_sample(a: TimedSample, b: TimedSample, t: f32) -> TimedSample {
    let angle = lerp_angle(a.tangent_rad, b.tangent_rad, t);
    TimedSample {
        point: a.point.lerp(b.point, t),
        arc_len: a.arc_len + (b.arc_len - a.arc_len) * t,
        arc_t: a.arc_t + (b.arc_t - a.arc_t) * t,
        time_t: a.time_t + (b.time_t - a.time_t) * t,
        curvature: a.curvature + (b.curvature - a.curvature) * t,
        speed_norm: a.speed_norm + (b.speed_norm - a.speed_norm) * t,
        tangent_rad: angle,
        pressure: a.pressure + (b.pressure - a.pressure) * t,
    }
}

fn lerp_angle(a: f32, b: f32, t: f32) -> f32 {
    let mut diff = b - a;
    let pi = std::f32::consts::PI;
    while diff > pi {
        diff -= 2.0 * pi;
    }
    while diff < -pi {
        diff += 2.0 * pi;
    }
    a + diff * t
}

fn deduplicate_points(raw: &[Point2D]) -> Vec<Point2D> {
    let mut out = Vec::with_capacity(raw.len());
    for &p in raw {
        if !p.x.is_finite() || !p.y.is_finite() {
            continue;
        }
        let keep = out.last().is_none_or(|prev: &Point2D| prev.distance_to(p) > 0.05);
        if keep {
            out.push(p);
        }
    }
    out
}

fn resample_by_arc_length(points: &[Point2D], step: f32) -> Vec<Point2D> {
    let (cum, total) = compute_arc_lengths(points);
    if total < 0.25 {
        return points.to_vec();
    }
    let count = ((total / step).ceil() as usize).clamp(2, 2048);
    let mut out = Vec::with_capacity(count + 1);
    out.push(points[0]);
    let mut seg = 0usize;
    for i in 1..count {
        let target = total * (i as f32 / count as f32);
        while seg + 1 < cum.len() && cum[seg + 1] < target {
            seg += 1;
        }
        let a_len = cum[seg];
        let b_len = cum.get(seg + 1).copied().unwrap_or(total);
        let span = (b_len - a_len).max(1e-5);
        let local = ((target - a_len) / span).clamp(0.0, 1.0);
        let p0 = points[seg];
        let p1 = points.get(seg + 1).copied().unwrap_or(p0);
        out.push(p0.lerp(p1, local));
    }
    if let Some(&last) = points.last() {
        out.push(last);
    }
    out
}

fn apply_micro_jitter(points: &[Point2D], amp: f32, seed: u64) -> Vec<Point2D> {
    let safe_amp = sanitize_f32(amp, 0.0).max(0.0);
    if safe_amp <= 1e-4 || points.len() < 3 {
        return points.to_vec();
    }
    let last_idx = points.len() - 1;
    let mut out = Vec::with_capacity(points.len());
    for (i, &p) in points.iter().enumerate() {
        if i == 0 || i == last_idx {
            out.push(p);
            continue;
        }
        let fade = ((i as f32 / 3.0).min(1.0)).min(((last_idx - i) as f32 / 3.0).min(1.0));
        let jx = (hash_signed_unit(seed, i as u64 * 2) * 0.6 + hash_signed_unit(seed, (i as u64).saturating_sub(1) * 2) * 0.4)
            * safe_amp
            * fade;
        let jy = (hash_signed_unit(seed, i as u64 * 2 + 1) * 0.6
            + hash_signed_unit(seed, (i as u64).saturating_sub(1) * 2 + 1) * 0.4)
            * safe_amp
            * fade;
        out.push(Point2D::new(p.x + jx, p.y + jy));
    }
    out
}

fn compute_arc_lengths(points: &[Point2D]) -> (Vec<f32>, f32) {
    let mut cum = Vec::with_capacity(points.len());
    let mut total = 0.0_f32;
    cum.push(0.0);
    for pair in points.windows(2) {
        total += pair[0].distance_to(pair[1]);
        cum.push(total);
    }
    (cum, total)
}

/// Menger curvature `4*Area / (|ab|*|bc|*|ca|)` smoothed over neighbors.
fn compute_curvatures(points: &[Point2D]) -> Vec<f32> {
    let n = points.len();
    let mut raw = vec![0.0_f32; n];
    if n < 3 {
        return raw;
    }
    for i in 1..(n - 1) {
        let a = points[i - 1];
        let b = points[i];
        let c = points[i + 1];
        let ab = a.distance_to(b);
        let bc = b.distance_to(c);
        let ca = c.distance_to(a);
        let denom = (ab * bc * ca).max(1e-4);
        let cross = ((b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)).abs();
        raw[i] = (2.0 * cross / denom).min(2.5);
    }
    raw[0] = raw[1];
    raw[n - 1] = raw[n - 2];

    let mut smoothed = vec![0.0_f32; n];
    for i in 0..n {
        let prev = if i > 0 { raw[i - 1] } else { raw[0] };
        let curr = raw[i];
        let next = if i + 1 < n { raw[i + 1] } else { raw[n - 1] };
        smoothed[i] = prev * 0.2 + curr * 0.6 + next * 0.2;
    }
    smoothed
}

/// Combine human two-thirds power law `v ∝ (κ + κ0)^(-1/3)` with minimum-jerk envelope.
fn compute_power_law_speeds(
    curvatures: &[f32],
    arc_lens: &[f32],
    total_len: f32,
    cfg: &KinematicsConfig,
) -> Vec<f32> {
    let bias = cfg.curvature_bias.max(1e-4);
    let exp = cfg.power_law_exponent.clamp(0.1, 0.75);
    let min_v = cfg.min_corner_speed.clamp(0.08, 0.9);
    let base_ref = bias.powf(-exp);
    let mut speeds = Vec::with_capacity(curvatures.len());
    for (i, &k) in curvatures.iter().enumerate() {
        let arc_t = if total_len > 1e-5 { arc_lens[i] / total_len } else { 0.5 };
        // Blend minimum-jerk velocity floor so endpoints accelerate smoothly from near-rest.
        let mj_v = minimum_jerk_velocity(arc_t).max(0.18) / 1.875;
        let power_factor = ((k.max(0.0) + bias).powf(-exp) / base_ref).clamp(min_v, 1.0);
        speeds.push((power_factor * mj_v).max(min_v * 0.15));
    }
    speeds
}

fn integrate_time_profile(arc_lens: &[f32], speeds: &[f32]) -> Vec<f32> {
    let n = arc_lens.len();
    let mut cum_t = Vec::with_capacity(n);
    cum_t.push(0.0_f32);
    let mut acc = 0.0_f32;
    for i in 1..n {
        let ds = (arc_lens[i] - arc_lens[i - 1]).max(0.0);
        let avg_v = ((speeds[i - 1] + speeds[i]) * 0.5).max(1e-4);
        acc += ds / avg_v;
        cum_t.push(acc);
    }
    let total = acc.max(1e-5);
    for t in &mut cum_t {
        *t /= total;
    }
    if let Some(last) = cum_t.last_mut() {
        *last = 1.0;
    }
    cum_t
}

fn compute_tangent(points: &[Point2D], idx: usize) -> f32 {
    let prev = if idx > 0 { points[idx - 1] } else { points[0] };
    let next = if idx + 1 < points.len() { points[idx + 1] } else { points[points.len() - 1] };
    (next.y - prev.y).atan2(next.x - prev.x)
}

fn compute_sample_pressure(arc_t: f32, speed_norm: f32) -> f32 {
    // Natural hand pressure dips gently at entry/exit and rises subtly when slowing into corners.
    let entry = (arc_t / 0.10).clamp(0.0, 1.0);
    let exit = ((1.0 - arc_t) / 0.12).clamp(0.0, 1.0);
    let envelope = (entry.min(exit)).powf(0.55);
    let speed_weight = 1.0 - speed_norm * 0.28;
    (0.35 + 0.65 * envelope) * speed_weight.clamp(0.55, 1.0)
}
