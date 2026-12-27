//! Variable Weight/Slant interpolation between Light & Bold masters,
//! quadratic contour flattening, and optical kerning pair calculation.

use std::collections::BTreeMap;

use crate::glyph::{Contour, CurvePoint, FontMaster, FontProject, Glyph, KerningPair};

/// Interpolate a single glyph between `light` and `bold` masters and apply shear slant.
pub fn interpolate_glyph(light: &Glyph, bold: &Glyph, weight_t: f32, slant_deg: f32) -> Glyph {
    let t = weight_t.clamp(0.0, 1.5);
    let tan_slant = slant_deg.clamp(-25.0, 25.0).to_radians().tan();
    let contours = if compatible_topology(light, bold) {
        interpolate_contours(&light.contours, &bold.contours, t, tan_slant)
    } else {
        shear_contours(&light.contours, tan_slant)
    };
    let adv = lerp_f32(light.advance_width as f32, bold.advance_width as f32, t).round().max(0.0) as u16;
    let lsb = lerp_f32(light.left_side_bearing as f32, bold.left_side_bearing as f32, t).round() as i16;
    Glyph {
        codepoint: light.codepoint,
        name: light.name.clone(),
        contours,
        advance_width: adv,
        left_side_bearing: lsb,
    }
}

/// Interpolate an entire font master at `(weight_t, slant_deg)`.
pub fn interpolate_master(
    light: &FontMaster,
    bold: &FontMaster,
    weight_t: f32,
    slant_deg: f32,
) -> FontMaster {
    let mut glyphs = BTreeMap::new();
    for (&cp, lg) in &light.glyphs {
        let out = match bold.glyphs.get(&cp) {
            Some(bg) => interpolate_glyph(lg, bg, weight_t, slant_deg),
            None => interpolate_glyph(lg, lg, 0.0, slant_deg),
        };
        glyphs.insert(cp, out);
    }
    let weight = lerp_f32(light.weight as f32, bold.weight as f32, weight_t)
        .round()
        .clamp(100.0, 900.0) as u16;
    FontMaster { name: format!("Instance-{weight}"), weight, glyphs }
}

/// Materialize the active variable instance of a `FontProject` applying tracking.
pub fn materialize_instance(project: &FontProject) -> FontMaster {
    let span = (project.bold_master.weight as f32 - project.light_master.weight as f32).max(1.0);
    let t = (project.weight - project.light_master.weight as f32) / span;
    let mut inst = interpolate_master(&project.light_master, &project.bold_master, t, project.slant_deg);
    if project.tracking != 0 {
        for g in inst.glyphs.values_mut() {
            let next_adv = (g.advance_width as i32 + project.tracking as i32).max(0);
            g.advance_width = next_adv.min(u16::MAX as i32) as u16;
        }
    }
    inst
}

fn compatible_topology(a: &Glyph, b: &Glyph) -> bool {
    if a.contours.len() != b.contours.len() {
        return false;
    }
    a.contours.iter().zip(b.contours.iter()).all(|(ca, cb)| ca.points.len() == cb.points.len())
}

fn interpolate_contours(a: &[Contour], b: &[Contour], t: f32, tan_slant: f32) -> Vec<Contour> {
    a.iter()
        .zip(b.iter())
        .map(|(ca, cb)| {
            let pts = ca
                .points
                .iter()
                .zip(cb.points.iter())
                .map(|(pa, pb)| {
                    let y = lerp_f32(pa.y, pb.y, t);
                    let x = lerp_f32(pa.x, pb.x, t) + y * tan_slant;
                    CurvePoint { x, y, on_curve: pa.on_curve }
                })
                .collect();
            Contour { points: pts }
        })
        .collect()
}

fn shear_contours(contours: &[Contour], tan_slant: f32) -> Vec<Contour> {
    contours
        .iter()
        .map(|c| Contour {
            points: c
                .points
                .iter()
                .map(|p| CurvePoint { x: p.x + p.y * tan_slant, y: p.y, on_curve: p.on_curve })
                .collect(),
        })
        .collect()
}

#[inline]
fn lerp_f32(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Flatten a quadratic TrueType contour (including implied on-curve midpoints)
/// into a closed polyline suitable for rasterization and optical kerning profiles.
pub fn flatten_contour_to_quads(contour: &Contour, subdivisions: usize) -> Vec<(f32, f32)> {
    let pts = &contour.points;
    let n = pts.len();
    if n < 2 {
        return Vec::new();
    }
    let segs = expanded_quad_segments(pts);
    let mut out = Vec::with_capacity(segs.len() * subdivisions.max(1));
    let steps = subdivisions.max(1);
    for (p0, ctrl, p1) in segs {
        match ctrl {
            None => out.push(p0),
            Some(c) => {
                for i in 0..steps {
                    let t = i as f32 / steps as f32;
                    out.push(eval_quad(p0, c, p1, t));
                }
            }
        }
    }
    out
}

fn expanded_quad_segments(pts: &[CurvePoint]) -> Vec<((f32, f32), Option<(f32, f32)>, (f32, f32))> {
    let n = pts.len();
    let start = if pts[0].on_curve {
        (pts[0].x, pts[0].y)
    } else if pts[n - 1].on_curve {
        (pts[n - 1].x, pts[n - 1].y)
    } else {
        (0.5 * (pts[0].x + pts[n - 1].x), 0.5 * (pts[0].y + pts[n - 1].y))
    };
    let mut segs = Vec::with_capacity(n);
    let mut curr = start;
    let mut off: Option<(f32, f32)> = None;
    for p in pts {
        if p.on_curve {
            let next = (p.x, p.y);
            segs.push((curr, off, next));
            curr = next;
            off = None;
        } else if let Some(prev_off) = off {
            let mid = (0.5 * (prev_off.0 + p.x), 0.5 * (prev_off.1 + p.y));
            segs.push((curr, Some(prev_off), mid));
            curr = mid;
            off = Some((p.x, p.y));
        } else {
            off = Some((p.x, p.y));
        }
    }
    if let Some(last_off) = off {
        segs.push((curr, Some(last_off), start));
    } else if (curr.0 - start.0).abs() > 0.01 || (curr.1 - start.1).abs() > 0.01 {
        segs.push((curr, None, start));
    }
    segs
}

fn eval_quad(p0: (f32, f32), c: (f32, f32), p1: (f32, f32), t: f32) -> (f32, f32) {
    let u = 1.0 - t;
    (u * u * p0.0 + 2.0 * u * t * c.0 + t * t * p1.0, u * u * p0.1 + 2.0 * u * t * c.1 + t * t * p1.1)
}

const BANDS: usize = 16;

struct EdgeProfile {
    left: [f32; BANDS],
    right: [f32; BANDS],
}

fn compute_edge_profile(glyph: &Glyph, y_min: f32, y_max: f32) -> EdgeProfile {
    let mut left = [f32::INFINITY; BANDS];
    let mut right = [f32::NEG_INFINITY; BANDS];
    let span = (y_max - y_min).max(1.0);
    for c in &glyph.contours {
        let poly = flatten_contour_to_quads(c, 4);
        for &(x, y) in &poly {
            let norm = ((y - y_min) / span).clamp(0.0, 0.9999);
            let band = (norm * BANDS as f32) as usize;
            if x < left[band] {
                left[band] = x;
            }
            if x > right[band] {
                right[band] = x;
            }
        }
    }
    EdgeProfile { left, right }
}

/// Automatically compute optical kerning pairs for a font master by comparing
/// horizontal silhouette bands against `target_gap` (design units).
pub fn compute_optical_kerning(master: &FontMaster, target_gap: f32, y_max: f32) -> Vec<KerningPair> {
    let candidates = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    let mut profiles: Vec<(u32, u16, EdgeProfile)> = Vec::new();
    for ch in candidates.chars() {
        let cp = ch as u32;
        if let Some(g) = master.glyphs.get(&cp)
            && !g.contours.is_empty()
        {
            profiles.push((cp, g.advance_width, compute_edge_profile(g, 0.0, y_max)));
        }
    }
    let mut pairs = Vec::new();
    for (l_cp, l_adv, lp) in &profiles {
        for (r_cp, _r_adv, rp) in &profiles {
            if let Some(adj) = optical_pair_adjustment(lp, rp, *l_adv as f32, target_gap)
                && adj.abs() >= 12
            {
                pairs.push(KerningPair { left: *l_cp, right: *r_cp, adjustment: adj });
            }
        }
    }
    pairs
}

fn optical_pair_adjustment(lp: &EdgeProfile, rp: &EdgeProfile, l_adv: f32, target_gap: f32) -> Option<i16> {
    let mut min_gap = f32::INFINITY;
    for b in 0..BANDS {
        if lp.right[b].is_finite() && rp.left[b].is_finite() {
            let gap = (l_adv + rp.left[b]) - lp.right[b];
            if gap < min_gap {
                min_gap = gap;
            }
        }
    }
    if !min_gap.is_finite() {
        return None;
    }
    let raw = target_gap - min_gap;
    Some(raw.clamp(-140.0, 60.0).round() as i16)
}
