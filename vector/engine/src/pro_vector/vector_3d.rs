//! 2. Live 3D Inflate, Extrude & Revolve:
//! Turn 2D vector contours into shaded 3D extruded badges, smooth balloon-inflated puffy icons,
//! or lathe-revolved 3D silhouettes (bottles/cups/emblems), outputting layered vector shading
//! polygons + SVG/Motion handoff data.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use super::geom2d::{Rect2D, Rgba8, Vec2D, polygon_centroid, polygon_signed_area, polygon_to_svg_d};

#[derive(Clone, Copy, Debug, Default)]
struct Vec3 {
    x: f64,
    y: f64,
    z: f64,
}

impl Vec3 {
    const fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }

    fn sub(self, o: Self) -> Self {
        Self::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }

    fn dot(self, o: Self) -> f64 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }

    fn cross(self, o: Self) -> Self {
        Self::new(self.y * o.z - self.z * o.y, self.z * o.x - self.x * o.z, self.x * o.y - self.y * o.x)
    }

    fn normalized(self) -> Self {
        let l = (self.x * self.x + self.y * self.y + self.z * self.z).sqrt();
        if l > 1e-12 && l.is_finite() { Self::new(self.x / l, self.y / l, self.z / l) } else { Self::new(0.0, 0.0, 1.0) }
    }
}

/// 3D geometric generation mode.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Mode3D {
    Extrude { depth: f64, bevel: f64 },
    Inflate { height: f64, rings: usize },
    Revolve { axis_x: f64, angle_deg: f64, segments: usize },
}

/// Camera rotation and optional perspective strength.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Camera3D {
    pub yaw_deg: f64,
    pub pitch_deg: f64,
    pub roll_deg: f64,
    pub focal_length: f64,
}

impl Default for Camera3D {
    fn default() -> Self {
        Self { yaw_deg: -24.0, pitch_deg: 18.0, roll_deg: 0.0, focal_length: 900.0 }
    }
}

/// Material and directional key light parameters.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Light3D {
    pub dir_x: f64,
    pub dir_y: f64,
    pub dir_z: f64,
    pub ambient: f64,
    pub diffuse: f64,
    pub specular: f64,
    pub shininess: f64,
    pub base_color: Rgba8,
}

impl Default for Light3D {
    fn default() -> Self {
        Self {
            dir_x: -0.45,
            dir_y: -0.55,
            dir_z: 0.70,
            ambient: 0.22,
            diffuse: 0.72,
            specular: 0.35,
            shininess: 24.0,
            base_color: Rgba8::new(92, 162, 255, 255),
        }
    }
}

/// One projected and shaded vector facet in painter's back-to-front order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShadedFacet {
    pub polygon: Vec<Vec2D>,
    pub depth_z: f64,
    pub normal: [f64; 3],
    pub color: Rgba8,
    pub hex: String,
    pub svg_path: String,
}

/// Structured handoff payload for Vector → Motion 3D pipelines.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Motion3DHandoff {
    pub mode: String,
    pub facet_count: usize,
    pub bounds: Rect2D,
    pub depth_span: f64,
    pub contour_svg: String,
}

/// Complete 3D vector shading output.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Vector3DResult {
    pub facets: Vec<ShadedFacet>,
    pub svg: String,
    pub bounds: Rect2D,
    pub motion_handoff: Motion3DHandoff,
}

struct RawFace {
    verts: Vec<Vec3>,
}

/// Precomputed 3×3 yaw→pitch→roll rotation matrix (avoids per-vertex `sin_cos`).
#[derive(Clone, Copy, Debug)]
struct RotMat3 {
    m: [[f64; 3]; 3],
}

impl RotMat3 {
    fn from_camera(cam: Camera3D) -> Self {
        let (sy, cy) = cam.yaw_deg.to_radians().sin_cos();
        let (sp, cp) = cam.pitch_deg.to_radians().sin_cos();
        let (sr, cr) = cam.roll_deg.to_radians().sin_cos();
        // Composition Rz(roll) * Rx(pitch) * Ry(yaw) matching exact yaw -> pitch -> roll order.
        let r00 = cr * cy - sr * sp * sy;
        let r01 = -sr * cp;
        let r02 = cr * sy + sr * sp * cy;
        let r10 = sr * cy + cr * sp * sy;
        let r11 = cr * cp;
        let r12 = sr * sy - cr * sp * cy;
        let r20 = -cp * sy;
        let r21 = sp;
        let r22 = cp * cy;
        Self { m: [[r00, r01, r02], [r10, r11, r12], [r20, r21, r22]] }
    }

    #[inline]
    fn apply(self, p: Vec3, pivot: Vec3) -> Vec3 {
        let q = p.sub(pivot);
        Vec3::new(
            self.m[0][0] * q.x + self.m[0][1] * q.y + self.m[0][2] * q.z + pivot.x,
            self.m[1][0] * q.x + self.m[1][1] * q.y + self.m[1][2] * q.z + pivot.y,
            self.m[2][0] * q.x + self.m[2][1] * q.y + self.m[2][2] * q.z + pivot.z,
        )
    }
}

/// Precomputed directional light & Blinn-Phong half-vector cache.
#[derive(Clone, Copy, Debug)]
struct ShadingCache {
    ldir: Vec3,
    half_vec: Vec3,
    shininess: f64,
    light: Light3D,
}

impl ShadingCache {
    fn new(light: Light3D) -> Self {
        let ldir = Vec3::new(light.dir_x, light.dir_y, light.dir_z).normalized();
        let half_vec = Vec3::new(ldir.x, ldir.y, ldir.z + 1.0).normalized();
        Self { ldir, half_vec, shininess: light.shininess.clamp(1.0, 128.0), light }
    }

    #[inline]
    fn shade(self, normal: Vec3) -> Rgba8 {
        let n = if normal.z < 0.0 { Vec3::new(-normal.x, -normal.y, -normal.z) } else { normal };
        let ndotl = n.dot(self.ldir).max(0.0);
        let spec = n.dot(self.half_vec).max(0.0).powf(self.shininess) * self.light.specular;
        let lum = (self.light.ambient + self.light.diffuse * ndotl).clamp(0.05, 1.5);
        let ch = |base: u8| -> u8 {
            let v = (f64::from(base) / 255.0) * lum + spec;
            (v.clamp(0.0, 1.0) * 255.0).round() as u8
        };
        Rgba8::new(
            ch(self.light.base_color.r),
            ch(self.light.base_color.g),
            ch(self.light.base_color.b),
            self.light.base_color.a,
        )
    }
}

fn project_point(p: Vec3, pivot: Vec3, cam: Camera3D) -> Vec2D {
    let f = cam.focal_length;
    if f <= 1.0 || !f.is_finite() {
        return Vec2D::new(p.x, p.y);
    }
    let rel_z = (p.z - pivot.z).clamp(-f * 0.75, f * 4.0);
    let scale = f / (f - rel_z).max(1.0);
    Vec2D::new(pivot.x + (p.x - pivot.x) * scale, pivot.y + (p.y - pivot.y) * scale)
}

fn ensure_ccw(contour: &[Vec2D]) -> Vec<Vec2D> {
    if polygon_signed_area(contour) < 0.0 {
        let mut rev = contour.to_vec();
        rev.reverse();
        rev
    } else {
        contour.to_vec()
    }
}

fn build_extrude_faces(contour: &[Vec2D], depth: f64, bevel: f64) -> Vec<RawFace> {
    let pts = ensure_ccw(contour);
    let n = pts.len();
    if n < 3 {
        return Vec::new();
    }
    let d = depth.abs().max(1.0);
    let b = bevel.clamp(0.0, d * 0.45);
    let c = polygon_centroid(&pts);
    let inset_scale = if b > 0.0 { (1.0 - (b / (Rect2D::from_points(&pts).width.max(1.0) * 2.0))).clamp(0.65, 0.99) } else { 1.0 };

    let front: Vec<Vec3> = pts
        .iter()
        .map(|p| {
            let q = c.lerp(*p, inset_scale);
            Vec3::new(q.x, q.y, d * 0.5)
        })
        .collect();
    let mid_front: Vec<Vec3> = pts.iter().map(|p| Vec3::new(p.x, p.y, d * 0.5 - b)).collect();
    let back: Vec<Vec3> = pts.iter().map(|p| Vec3::new(p.x, p.y, -d * 0.5)).collect();

    let mut faces = Vec::with_capacity(n * 2 + 2);
    faces.push(RawFace { verts: back.iter().copied().rev().collect() });
    for i in 0..n {
        let j = (i + 1) % n;
        faces.push(RawFace { verts: vec![back[i], back[j], mid_front[j], mid_front[i]] });
        if b > 1e-4 {
            faces.push(RawFace { verts: vec![mid_front[i], mid_front[j], front[j], front[i]] });
        }
    }
    faces.push(RawFace { verts: front });
    faces
}

fn build_inflate_faces(contour: &[Vec2D], height: f64, rings: usize) -> Vec<RawFace> {
    let pts = ensure_ccw(contour);
    let n = pts.len();
    if n < 3 {
        return Vec::new();
    }
    let h = height.abs().max(1.0);
    let ring_count = rings.clamp(2, 16);
    let center = polygon_centroid(&pts);

    let mut levels: Vec<Vec<Vec3>> = Vec::with_capacity(ring_count + 1);
    for r in 0..=ring_count {
        let t = (r as f64) / (ring_count as f64);
        let radial = 1.0 - t;
        let z = h * (1.0 - radial * radial).max(0.0).sqrt();
        let ring: Vec<Vec3> = pts
            .iter()
            .map(|p| {
                let q = center.lerp(*p, radial);
                Vec3::new(q.x, q.y, z)
            })
            .collect();
        levels.push(ring);
    }

    let mut faces = Vec::with_capacity(ring_count * n);
    for r in 0..ring_count {
        for i in 0..n {
            let j = (i + 1) % n;
            let a = levels[r][i];
            let b = levels[r][j];
            let c = levels[r + 1][j];
            let d = levels[r + 1][i];
            if r + 1 == ring_count {
                faces.push(RawFace { verts: vec![a, b, Vec3::new(center.x, center.y, h)] });
            } else {
                faces.push(RawFace { verts: vec![a, b, c, d] });
            }
        }
    }
    faces
}

fn build_revolve_faces(profile: &[Vec2D], axis_x: f64, angle_deg: f64, segments: usize) -> Vec<RawFace> {
    if profile.len() < 2 {
        return Vec::new();
    }
    let segs = segments.clamp(4, 48);
    let sweep = angle_deg.clamp(15.0, 360.0).to_radians();
    let rings: Vec<Vec<Vec3>> = (0..=segs)
        .map(|s| {
            let theta = sweep * (s as f64) / (segs as f64);
            let (st, ct) = theta.sin_cos();
            profile
                .iter()
                .map(|p| {
                    let r = p.x - axis_x;
                    Vec3::new(axis_x + r * ct, p.y, r * st)
                })
                .collect()
        })
        .collect();

    let mut faces = Vec::with_capacity(segs * (profile.len() - 1));
    for s in 0..segs {
        for k in 0..(profile.len() - 1) {
            faces.push(RawFace { verts: vec![rings[s][k], rings[s + 1][k], rings[s + 1][k + 1], rings[s][k + 1]] });
        }
    }
    faces
}

fn compute_pivot(faces: &[RawFace]) -> Vec3 {
    let mut sum = Vec3::default();
    let mut count = 0usize;
    for f in faces {
        for v in &f.verts {
            sum.x += v.x;
            sum.y += v.y;
            sum.z += v.z;
            count += 1;
        }
    }
    if count == 0 {
        return Vec3::default();
    }
    let inv = 1.0 / (count as f64);
    Vec3::new(sum.x * inv, sum.y * inv, sum.z * inv)
}

fn shade_and_project_faces(faces: &[RawFace], cam: Camera3D, light: Light3D) -> (Vec<ShadedFacet>, f64) {
    let pivot = compute_pivot(faces);
    let rot_mat = RotMat3::from_camera(cam);
    let shading = ShadingCache::new(light);
    let mut min_z = f64::INFINITY;
    let mut max_z = f64::NEG_INFINITY;
    let mut out = Vec::with_capacity(faces.len());

    for face in faces {
        if face.verts.len() < 3 {
            continue;
        }
        let rot: Vec<Vec3> = face.verts.iter().map(|&v| rot_mat.apply(v, pivot)).collect();
        let e1 = rot[1].sub(rot[0]);
        let e2 = rot[2].sub(rot[0]);
        let normal = e1.cross(e2).normalized();
        let avg_z = rot.iter().map(|v| v.z).sum::<f64>() / (rot.len() as f64);
        min_z = min_z.min(avg_z);
        max_z = max_z.max(avg_z);

        let poly: Vec<Vec2D> = rot.iter().map(|&v| project_point(v, pivot, cam)).collect();
        if polygon_signed_area(&poly).abs() < 1e-4 {
            continue;
        }
        let color = shading.shade(normal);
        let hex = color.to_hex();
        let svg_path = polygon_to_svg_d(&poly, true);
        out.push(ShadedFacet {
            polygon: poly,
            depth_z: avg_z,
            normal: [normal.x, normal.y, normal.z],
            color,
            hex,
            svg_path,
        });
    }

    // Painter's algorithm: draw farthest Z first.
    out.sort_by(|a, b| a.depth_z.total_cmp(&b.depth_z));
    let span = if min_z.is_finite() && max_z.is_finite() { (max_z - min_z).max(0.0) } else { 0.0 };
    (out, span)
}

/// Generate layered shaded 3D vector facets, SVG document, and Motion 3D handoff data.
pub fn generate_vector_3d(contour: &[Vec2D], mode: Mode3D, cam: Camera3D, light: Light3D) -> Vector3DResult {
    let (raw_faces, mode_name) = match mode {
        Mode3D::Extrude { depth, bevel } => (build_extrude_faces(contour, depth, bevel), "extrude"),
        Mode3D::Inflate { height, rings } => (build_inflate_faces(contour, height, rings), "inflate"),
        Mode3D::Revolve { axis_x, angle_deg, segments } => (build_revolve_faces(contour, axis_x, angle_deg, segments), "revolve"),
    };

    let (facets, depth_span) = shade_and_project_faces(&raw_faces, cam, light);
    let all_pts: Vec<Vec2D> = facets.iter().flat_map(|f| f.polygon.iter().copied()).collect();
    let bounds = Rect2D::from_points(&all_pts);

    let mut svg = String::new();
    let _ = write!(
        svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{:.2} {:.2} {:.2} {:.2}\">",
        bounds.x,
        bounds.y,
        bounds.width.max(1.0),
        bounds.height.max(1.0)
    );
    for f in &facets {
        let _ = write!(svg, "<path d=\"{}\" fill=\"{}\"/>", f.svg_path, f.hex);
    }
    svg.push_str("</svg>");

    let motion_handoff = Motion3DHandoff {
        mode: mode_name.to_owned(),
        facet_count: facets.len(),
        bounds,
        depth_span,
        contour_svg: polygon_to_svg_d(contour, !matches!(mode, Mode3D::Revolve { .. })),
    };

    Vector3DResult { facets, svg, bounds, motion_handoff }
}
