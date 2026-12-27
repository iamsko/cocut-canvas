//! 1. Live Shape Builder Engine:
//! Planar intersection subdivision + region labeling for overlapping polygons/paths,
//! supporting swipe-merge (union selected regions along a drag polyline) and
//! swipe-subtract (punch out regions cleanly).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};

use super::geom2d::{Rect2D, Vec2D, point_in_polygon, polygon_centroid, polygon_signed_area, polygon_to_svg_d};

const SNAP_SCALE: f64 = 1e4;
const EPS: f64 = 1e-7;

/// Operation mode for Shape Builder swipe gestures.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ShapeBuilderOp {
    Merge,
    Subtract,
}

/// One elementary face (region) produced by planar subdivision of overlapping shapes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShapeRegion {
    pub id: usize,
    pub polygon: Vec<Vec2D>,
    pub area: f64,
    pub centroid: Vec2D,
    pub bounds: Rect2D,
    /// Indices of input shapes covering this region.
    pub sources: Vec<usize>,
    pub svg_path: String,
}

/// Output of a Shape Builder merge or subtract operation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShapeBuilderResult {
    pub op: ShapeBuilderOp,
    pub touched_region_ids: Vec<usize>,
    pub merged_polygons: Vec<Vec<Vec2D>>,
    pub remaining_regions: Vec<ShapeRegion>,
    pub svg_paths: Vec<String>,
}

/// Planar subdivision scene holding elementary labeled faces.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ShapeBuilderScene {
    pub regions: Vec<ShapeRegion>,
}

#[derive(Clone, Copy, Debug)]
struct Segment2D {
    a: Vec2D,
    b: Vec2D,
}

impl Segment2D {
    #[inline]
    fn bounds(self) -> (f64, f64, f64, f64) {
        (self.a.x.min(self.b.x), self.a.x.max(self.b.x), self.a.y.min(self.b.y), self.a.y.max(self.b.y))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct GridKey(i64, i64);

fn quantize(p: Vec2D) -> GridKey {
    GridKey((p.x * SNAP_SCALE).round() as i64, (p.y * SNAP_SCALE).round() as i64)
}

fn segment_intersection_params(s1: Segment2D, s2: Segment2D) -> Option<(f64, f64)> {
    let r = s1.b.sub(s1.a);
    let s = s2.b.sub(s2.a);
    let denom = r.cross(s);
    if denom.abs() < 1e-11 {
        return None;
    }
    let qp = s2.a.sub(s1.a);
    let t = qp.cross(s) / denom;
    let u = qp.cross(r) / denom;
    if (-EPS..=1.0 + EPS).contains(&t) && (-EPS..=1.0 + EPS).contains(&u) {
        Some((t.clamp(0.0, 1.0), u.clamp(0.0, 1.0)))
    } else {
        None
    }
}

fn collect_segments(polygons: &[Vec<Vec2D>]) -> Vec<Segment2D> {
    let mut segs = Vec::new();
    for poly in polygons {
        if poly.len() < 3 {
            continue;
        }
        for i in 0..poly.len() {
            let a = poly[i];
            let b = poly[(i + 1) % poly.len()];
            if a.is_finite() && b.is_finite() && a.dist(b) > 1e-5 {
                segs.push(Segment2D { a, b });
            }
        }
    }
    segs
}

fn push_collinear_splits(s1: Segment2D, s2: Segment2D, t1: &mut Vec<f64>, t2: &mut Vec<f64>) {
    let r = s1.b.sub(s1.a);
    let r_len_sq = r.len_sq();
    let s = s2.b.sub(s2.a);
    let s_len_sq = s.len_sq();
    if r_len_sq < 1e-10 || s_len_sq < 1e-10 {
        return;
    }
    if s2.a.sub(s1.a).cross(r).abs() > 1e-5 * r_len_sq.sqrt() {
        return;
    }
    for p in [s2.a, s2.b] {
        let proj = p.sub(s1.a).dot(r) / r_len_sq;
        if proj > EPS && proj < 1.0 - EPS {
            t1.push(proj);
        }
    }
    for p in [s1.a, s1.b] {
        let proj = p.sub(s2.a).dot(s) / s_len_sq;
        if proj > EPS && proj < 1.0 - EPS {
            t2.push(proj);
        }
    }
}

fn split_all_segments(segs: &[Segment2D]) -> Vec<Segment2D> {
    // Sweep-line sort by min_x for O((N + K) log N) intersection culling with AABB rejection.
    let mut ordered: Vec<(Segment2D, f64, f64, f64, f64)> = segs
        .iter()
        .map(|&s| {
            let (min_x, max_x, min_y, max_y) = s.bounds();
            (s, min_x, max_x, min_y, max_y)
        })
        .collect();
    ordered.sort_by(|a, b| a.1.total_cmp(&b.1));

    let n = ordered.len();
    let mut splits: Vec<Vec<f64>> = vec![vec![0.0, 1.0]; n];
    for i in 0..n {
        let (si, _, max_xi, min_yi, max_yi) = ordered[i];
        for j in (i + 1)..n {
            let (sj, min_xj, _, min_yj, max_yj) = ordered[j];
            if min_xj > max_xi + EPS {
                break;
            }
            if max_yj + EPS < min_yi || min_yj > max_yi + EPS {
                continue;
            }
            if let Some((t, u)) = segment_intersection_params(si, sj) {
                splits[i].push(t);
                splits[j].push(u);
            } else {
                let (left, right) = splits.split_at_mut(j);
                push_collinear_splits(si, sj, &mut left[i], &mut right[0]);
            }
        }
    }
    let mut out = Vec::new();
    for (idx, (seg, _, _, _, _)) in ordered.iter().enumerate() {
        let ts = &mut splits[idx];
        ts.sort_by(f64::total_cmp);
        ts.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        for w in ts.windows(2) {
            let p0 = seg.a.lerp(seg.b, w[0]);
            let p1 = seg.a.lerp(seg.b, w[1]);
            if p0.dist(p1) > 1e-4 {
                out.push(Segment2D { a: p0, b: p1 });
            }
        }
    }
    out
}

struct PlanarGraph {
    vertices: Vec<Vec2D>,
    edges: Vec<(usize, usize)>,
    outgoing: Vec<Vec<(usize, f64)>>,
}

fn build_planar_graph(sub_segs: &[Segment2D]) -> PlanarGraph {
    let mut key_to_idx: HashMap<GridKey, usize> = HashMap::new();
    let mut vertices: Vec<Vec2D> = Vec::new();
    let mut unique_undirected: BTreeSet<(usize, usize)> = BTreeSet::new();

    let mut intern = |p: Vec2D| -> usize {
        let key = quantize(p);
        if let Some(&idx) = key_to_idx.get(&key) {
            return idx;
        }
        let idx = vertices.len();
        vertices.push(p);
        key_to_idx.insert(key, idx);
        idx
    };

    for seg in sub_segs {
        let u = intern(seg.a);
        let v = intern(seg.b);
        if u != v {
            let edge = if u < v { (u, v) } else { (v, u) };
            unique_undirected.insert(edge);
        }
    }

    let mut edges = Vec::with_capacity(unique_undirected.len() * 2);
    let mut outgoing: Vec<Vec<(usize, f64)>> = vec![Vec::new(); vertices.len()];
    for (u, v) in unique_undirected {
        let e_uv = edges.len();
        edges.push((u, v));
        let e_vu = edges.len();
        edges.push((v, u));
        let d_uv = vertices[v].sub(vertices[u]);
        let d_vu = vertices[u].sub(vertices[v]);
        outgoing[u].push((e_uv, d_uv.y.atan2(d_uv.x)));
        outgoing[v].push((e_vu, d_vu.y.atan2(d_vu.x)));
    }
    for adj in &mut outgoing {
        adj.sort_by(|a, b| a.1.total_cmp(&b.1));
    }
    PlanarGraph { vertices, edges, outgoing }
}

fn next_half_edge(graph: &PlanarGraph, edge_idx: usize) -> Option<usize> {
    let (u, v) = graph.edges[edge_idx];
    let rev_idx = edge_idx ^ 1;
    let adj = &graph.outgoing[v];
    if adj.is_empty() {
        return None;
    }
    let pos = adj.iter().position(|(e, _)| *e == rev_idx)?;
    // Walk clockwise around the vertex to keep the face on the left (positive area).
    let next_pos = if pos == 0 { adj.len() - 1 } else { pos - 1 };
    let _ = u;
    Some(adj[next_pos].0)
}

fn extract_faces(graph: &PlanarGraph) -> Vec<Vec<Vec2D>> {
    let mut visited = vec![false; graph.edges.len()];
    let mut faces = Vec::new();
    let max_steps = graph.edges.len().max(1);

    for start in 0..graph.edges.len() {
        if visited[start] {
            continue;
        }
        let mut curr = start;
        let mut loop_pts = Vec::new();
        let mut closed = false;
        for _ in 0..max_steps {
            if visited[curr] {
                break;
            }
            visited[curr] = true;
            let (u, _) = graph.edges[curr];
            loop_pts.push(graph.vertices[u]);
            let Some(next) = next_half_edge(graph, curr) else {
                break;
            };
            curr = next;
            if curr == start {
                closed = true;
                break;
            }
        }
        if closed && loop_pts.len() >= 3 {
            let area = polygon_signed_area(&loop_pts);
            if area > 1e-4 {
                faces.push(loop_pts);
            }
        }
    }
    faces
}

/// Find a guaranteed interior sample point for any simple polygon (centroid if inside, else ear midpoint).
fn interior_sample_point(poly: &[Vec2D]) -> Vec2D {
    let c = polygon_centroid(poly);
    if point_in_polygon(c, poly) {
        return c;
    }
    let n = poly.len();
    for i in 0..n {
        let prev = poly[(i + n - 1) % n];
        let curr = poly[i];
        let next = poly[(i + 1) % n];
        let mid = Vec2D::new((prev.x + curr.x + next.x) / 3.0, (prev.y + curr.y + next.y) / 3.0);
        if point_in_polygon(mid, poly) {
            return mid;
        }
    }
    c
}

fn segment_hits_polygon(seg: Segment2D, poly: &[Vec2D]) -> bool {
    if point_in_polygon(seg.a, poly) || point_in_polygon(seg.b, poly) {
        return true;
    }
    let mid = seg.a.lerp(seg.b, 0.5);
    if point_in_polygon(mid, poly) {
        return true;
    }
    for i in 0..poly.len() {
        let edge = Segment2D { a: poly[i], b: poly[(i + 1) % poly.len()] };
        if segment_intersection_params(seg, edge).is_some() {
            return true;
        }
    }
    false
}

/// Union a set of elementary planar faces by canceling oppositely-directed shared boundary edges.
fn union_face_polygons(faces: &[&[Vec2D]]) -> Vec<Vec<Vec2D>> {
    let mut directed_counts: BTreeMap<(GridKey, GridKey), (i32, Vec2D, Vec2D)> = BTreeMap::new();
    for face in faces {
        if face.len() < 3 {
            continue;
        }
        let oriented: Vec<Vec2D> = if polygon_signed_area(face) >= 0.0 {
            face.to_vec()
        } else {
            let mut rev = face.to_vec();
            rev.reverse();
            rev
        };
        for i in 0..oriented.len() {
            let a = oriented[i];
            let b = oriented[(i + 1) % oriented.len()];
            let ka = quantize(a);
            let kb = quantize(b);
            if ka == kb {
                continue;
            }
            let cancel_res = if let Some(entry) = directed_counts.get_mut(&(kb, ka))
                && entry.0 > 0
            {
                entry.0 -= 1;
                Some(entry.0 == 0)
            } else {
                None
            };
            if let Some(empty) = cancel_res {
                if empty {
                    directed_counts.remove(&(kb, ka));
                }
                continue;
            }
            let entry = directed_counts.entry((ka, kb)).or_insert((0, a, b));
            entry.0 += 1;
        }
    }

    let mut adj: HashMap<GridKey, Vec<(GridKey, Vec2D)>> = HashMap::new();
    let mut key_pos: HashMap<GridKey, Vec2D> = HashMap::new();
    for ((ka, kb), (count, pa, pb)) in directed_counts {
        if count <= 0 {
            continue;
        }
        key_pos.entry(ka).or_insert(pa);
        key_pos.entry(kb).or_insert(pb);
        for _ in 0..count {
            adj.entry(ka).or_default().push((kb, pb));
        }
    }

    trace_boundary_loops(&mut adj, &key_pos)
}

fn trace_boundary_loops(adj: &mut HashMap<GridKey, Vec<(GridKey, Vec2D)>>, key_pos: &HashMap<GridKey, Vec2D>) -> Vec<Vec<Vec2D>> {
    let mut loops = Vec::new();
    let keys: Vec<GridKey> = adj.keys().copied().collect();
    for start_key in keys {
        loop {
            let next_opt = adj.get_mut(&start_key).and_then(Vec::pop);
            let Some((mut curr_key, mut curr_pt)) = next_opt else {
                break;
            };
            let Some(&start_pt) = key_pos.get(&start_key) else {
                break;
            };
            let mut poly = vec![start_pt];
            let mut guard = 0usize;
            while curr_key != start_key && guard < 10_000 {
                poly.push(curr_pt);
                guard += 1;
                let Some((nk, np)) = adj.get_mut(&curr_key).and_then(Vec::pop) else {
                    break;
                };
                curr_key = nk;
                curr_pt = np;
            }
            if curr_key == start_key && poly.len() >= 3 {
                loops.push(poly);
            }
        }
    }
    loops
}

impl ShapeBuilderScene {
    /// Subdivide overlapping input polygons into elementary planar regions labeled by source indices.
    pub fn from_polygons(polygons: &[Vec<Vec2D>]) -> Self {
        let raw_segs = collect_segments(polygons);
        if raw_segs.is_empty() {
            return Self::default();
        }
        let split_segs = split_all_segments(&raw_segs);
        let graph = build_planar_graph(&split_segs);
        let faces = extract_faces(&graph);

        let poly_bounds: Vec<Rect2D> = polygons.iter().map(|p| Rect2D::from_points(p)).collect();
        let mut regions = Vec::new();
        for poly in faces {
            let sample = interior_sample_point(&poly);
            let mut sources = Vec::new();
            for (idx, src) in polygons.iter().enumerate() {
                if poly_bounds[idx].contains(sample) && point_in_polygon(sample, src) {
                    sources.push(idx);
                }
            }
            if sources.is_empty() {
                continue;
            }
            let area = polygon_signed_area(&poly).abs();
            let centroid = polygon_centroid(&poly);
            let bounds = Rect2D::from_points(&poly);
            let svg_path = polygon_to_svg_d(&poly, true);
            let id = regions.len();
            regions.push(ShapeRegion { id, polygon: poly, area, centroid, bounds, sources, svg_path });
        }
        Self { regions }
    }

    /// Return IDs of all regions touched by a swipe polyline (or single click point).
    pub fn hit_regions(&self, drag_polyline: &[Vec2D]) -> Vec<usize> {
        if drag_polyline.is_empty() {
            return Vec::new();
        }
        let mut hit = BTreeSet::new();
        if drag_polyline.len() == 1 {
            let p = drag_polyline[0];
            for r in &self.regions {
                if r.bounds.contains(p) && point_in_polygon(p, &r.polygon) {
                    hit.insert(r.id);
                }
            }
            return hit.into_iter().collect();
        }
        for w in drag_polyline.windows(2) {
            let seg = Segment2D { a: w[0], b: w[1] };
            let seg_bounds = Rect2D::from_points(w);
            for r in &self.regions {
                if r.bounds.intersects(seg_bounds) && segment_hits_polygon(seg, &r.polygon) {
                    hit.insert(r.id);
                }
            }
        }
        hit.into_iter().collect()
    }

    /// Merge all regions touched by `drag_polyline` into unified boundary polygon(s).
    pub fn swipe_merge(&self, drag_polyline: &[Vec2D]) -> ShapeBuilderResult {
        let touched = self.hit_regions(drag_polyline);
        self.apply_op(&touched, ShapeBuilderOp::Merge)
    }

    /// Subtract (punch out) all regions touched by `drag_polyline`.
    pub fn swipe_subtract(&self, drag_polyline: &[Vec2D]) -> ShapeBuilderResult {
        let touched = self.hit_regions(drag_polyline);
        self.apply_op(&touched, ShapeBuilderOp::Subtract)
    }

    /// Execute merge or subtract on explicit region IDs.
    pub fn apply_op(&self, region_ids: &[usize], op: ShapeBuilderOp) -> ShapeBuilderResult {
        let selected: BTreeSet<usize> = region_ids.iter().copied().collect();
        let mut selected_faces: Vec<&[Vec2D]> = Vec::new();
        let mut remaining_regions = Vec::new();

        for r in &self.regions {
            if selected.contains(&r.id) {
                selected_faces.push(r.polygon.as_slice());
            } else {
                remaining_regions.push(r.clone());
            }
        }

        let merged_polygons = match op {
            ShapeBuilderOp::Merge => union_face_polygons(&selected_faces),
            ShapeBuilderOp::Subtract => Vec::new(),
        };

        let mut svg_paths = Vec::new();
        for poly in &merged_polygons {
            svg_paths.push(polygon_to_svg_d(poly, true));
        }
        for rem in &remaining_regions {
            svg_paths.push(rem.svg_path.clone());
        }

        ShapeBuilderResult {
            op,
            touched_region_ids: selected.into_iter().collect(),
            merged_polygons,
            remaining_regions,
            svg_paths,
        }
    }
}
