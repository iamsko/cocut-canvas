//! Clean vector, diagram, callout, arrow, and headline stroke planner synced to
//! voiceover timestamps and markers.

use serde::{Deserialize, Serialize};

use crate::brushes::{BrushStyle, NibKind};
use crate::glyphs::{layout_text_polylines, measure_text_width};
use crate::kinematics::{Bounds2D, KinematicsConfig, Point2D, StrokePlan, natural_pen_lift_pause, plan_stroke};
use crate::surfaces::BoardSurface;

/// Voiceover cue used to pace diagram clusters cleanly to narration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VoiceoverMarker {
    pub id: String,
    pub time_s: f32,
    pub duration_s: f32,
    pub label: String,
}

/// Visual silhouette for diagram nodes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DiagramNodeKind {
    #[default]
    RoundedCard,
    Pill,
    Diamond,
    Circle,
    UnderlineBanner,
    BracketCallout,
}

impl DiagramNodeKind {
    pub fn from_slug(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "rounded-card" | "card" | "rect" | "box" => Some(Self::RoundedCard),
            "pill" | "capsule" => Some(Self::Pill),
            "diamond" | "decision" => Some(Self::Diamond),
            "circle" | "ellipse" | "oval" => Some(Self::Circle),
            "underline-banner" | "banner" | "headline" => Some(Self::UnderlineBanner),
            "bracket-callout" | "callout" | "bracket" => Some(Self::BracketCallout),
            _ => None,
        }
    }
}

/// High-level diagram node specification that expands into hand-drawn strokes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DiagramNode {
    pub id: String,
    pub label: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub kind: DiagramNodeKind,
    pub color_rgba: [u8; 4],
    pub nib: NibKind,
    pub start_time_s: f32,
    pub duration_s: f32,
}

/// A curved hand-drawn arrow connecting two world points.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ArrowSpec {
    pub id: String,
    pub from: Point2D,
    pub to: Point2D,
    pub bow: f32,
    pub color_rgba: [u8; 4],
    pub nib: NibKind,
    pub start_time_s: f32,
    pub duration_s: f32,
}

/// One scheduled physical stroke on the whiteboard timeline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WhiteboardStroke {
    pub id: String,
    pub group_id: String,
    pub raw_points: Vec<Point2D>,
    pub brush: BrushStyle,
    pub start_time_s: f32,
    pub duration_s: f32,
    pub lift_pause_after_s: f32,
    pub plan: StrokePlan,
}

impl WhiteboardStroke {
    pub fn end_time_s(&self) -> f32 {
        self.start_time_s + self.duration_s
    }

    pub fn first_point(&self) -> Option<Point2D> {
        self.plan.samples.first().map(|s| s.point)
    }

    pub fn last_point(&self) -> Option<Point2D> {
        self.plan.samples.last().map(|s| s.point)
    }
}

/// Complete serializable whiteboard explainer project document.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WhiteboardBoard {
    pub title: String,
    pub surface: BoardSurface,
    pub world_width: f32,
    pub world_height: f32,
    pub kinematics: KinematicsConfig,
    pub strokes: Vec<WhiteboardStroke>,
    pub nodes: Vec<DiagramNode>,
    pub voiceover_markers: Vec<VoiceoverMarker>,
    pub total_duration_s: f32,
}

impl Default for WhiteboardBoard {
    fn default() -> Self {
        build_sample_explainer_board(BoardSurface::FrostedLightboardGlass)
    }
}

impl WhiteboardBoard {
    /// Create an empty board sized to standard 16:9 drafting units (`1280 x 720`).
    pub fn new(title: impl Into<String>, surface: BoardSurface) -> Self {
        Self {
            title: title.into(),
            surface,
            world_width: 1280.0,
            world_height: 720.0,
            kinematics: KinematicsConfig::default(),
            strokes: Vec::new(),
            nodes: Vec::new(),
            voiceover_markers: Vec::new(),
            total_duration_s: 0.0,
        }
    }

    /// Recompute kinematics for a stroke and append it sequentially after the previous stroke.
    pub fn add_stroke(
        &mut self,
        id: impl Into<String>,
        group_id: impl Into<String>,
        raw_points: Vec<Point2D>,
        brush: BrushStyle,
        duration_s: f32,
    ) -> &WhiteboardStroke {
        let start = self.next_stroke_start(&raw_points);
        self.insert_stroke_at(id, group_id, raw_points, brush, start, duration_s)
    }

    /// Append a stroke scheduled at an explicit start time and duration.
    pub fn insert_stroke_at(
        &mut self,
        id: impl Into<String>,
        group_id: impl Into<String>,
        raw_points: Vec<Point2D>,
        brush: BrushStyle,
        start_time_s: f32,
        duration_s: f32,
    ) -> &WhiteboardStroke {
        let safe_dur = duration_s.max(0.05);
        let plan = plan_stroke(&raw_points, safe_dur, brush.seed, &self.kinematics);
        let stroke = WhiteboardStroke {
            id: id.into(),
            group_id: group_id.into(),
            raw_points,
            brush,
            start_time_s: start_time_s.max(0.0),
            duration_s: safe_dur,
            lift_pause_after_s: self.kinematics.base_lift_pause_s,
            plan,
        };
        if let Some(prev) = self.strokes.last_mut()
            && let (Some(p_end), Some(s_start)) = (prev.last_point(), stroke.first_point())
        {
            prev.lift_pause_after_s = natural_pen_lift_pause(p_end, s_start, &self.kinematics);
        }
        self.strokes.push(stroke);
        self.recompute_duration();
        let last_idx = self.strokes.len() - 1;
        &self.strokes[last_idx]
    }

    /// Expand a diagram node (outline + hand-drawn label glyphs) onto the board.
    pub fn add_diagram_node(&mut self, node: DiagramNode) {
        let group = node.id.clone();
        let outline_pts = build_node_outline(&node);
        let base_seed = stable_hash(&node.id);
        let mut cursor = node.start_time_s.max(self.total_duration_s);

        let text_lines = layout_centered_label(&node);
        let total_strokes = 1 + text_lines.len();
        let total_dur = node.duration_s.max(0.28);
        let outline_dur = (total_dur * 0.42).max(0.16);
        let glyph_budget = (total_dur - outline_dur - 0.04 * (total_strokes.saturating_sub(1) as f32)).max(0.12);
        let glyph_dur = glyph_budget / (text_lines.len().max(1) as f32);

        let outline_brush = BrushStyle::new(node.nib, 3.6, node.color_rgba).with_seed(base_seed);
        self.insert_stroke_at(format!("{group}_outline"), group.clone(), outline_pts, outline_brush, cursor, outline_dur);
        cursor += outline_dur + 0.06;

        let text_color = self.default_ink_rgba();
        let text_nib = match node.nib {
            NibKind::ChiselBoardMarker => NibKind::TechnicalFineliner,
            other => other,
        };
        for (idx, poly) in text_lines.into_iter().enumerate() {
            let brush = BrushStyle::new(text_nib, 2.35, text_color).with_seed(base_seed.wrapping_add(idx as u64 + 17));
            let d = glyph_dur.clamp(0.05, 0.42);
            self.insert_stroke_at(format!("{group}_txt_{idx}"), group.clone(), poly, brush, cursor, d);
            cursor += d + 0.025;
        }
        self.nodes.push(node);
        self.recompute_duration();
    }

    /// Add a smooth curved hand-drawn arrow with a drawn arrowhead.
    pub fn add_arrow(&mut self, spec: ArrowSpec) {
        let seed = stable_hash(&spec.id);
        let shaft = build_curved_arrow_shaft(spec.from, spec.to, spec.bow, 20);
        let head = build_arrowhead(spec.from, spec.to, spec.bow, 15.0);
        let start = spec.start_time_s.max(0.0);
        let shaft_dur = (spec.duration_s * 0.72).max(0.12);
        let head_dur = (spec.duration_s * 0.24).max(0.07);
        let brush_shaft = BrushStyle::new(spec.nib, 3.0, spec.color_rgba).with_seed(seed);
        let brush_head = BrushStyle::new(spec.nib, 2.8, spec.color_rgba).with_seed(seed.wrapping_add(9));
        self.insert_stroke_at(format!("{}_shaft", spec.id), spec.id.clone(), shaft, brush_shaft, start, shaft_dur);
        self.insert_stroke_at(
            format!("{}_head", spec.id),
            spec.id,
            head,
            brush_head,
            start + shaft_dur + 0.055,
            head_dur,
        );
    }

    /// Add a hand-drawn headline with optional emphasis underline.
    pub fn add_headline(&mut self, group_id: &str, text: &str, origin: Point2D, cap_height: f32, nib: NibKind, start_time_s: f32) {
        let seed = stable_hash(group_id);
        let ink = self.default_ink_rgba();
        let accent = self.default_accent_rgba();
        let strokes = layout_text_polylines(text, origin, cap_height);
        let mut cursor = start_time_s.max(0.0);
        for (idx, poly) in strokes.into_iter().enumerate() {
            let d = (0.095 + poly.len() as f32 * 0.012).clamp(0.06, 0.24);
            let brush = BrushStyle::new(nib, (cap_height * 0.115).clamp(2.2, 5.2), ink)
                .with_seed(seed.wrapping_add(idx as u64 * 13));
            self.insert_stroke_at(format!("{group_id}_h_{idx}"), group_id, poly, brush, cursor, d);
            cursor += d + 0.025;
        }
        let width = measure_text_width(text, cap_height);
        let uy = origin.y + cap_height * 1.24;
        let underline = vec![
            Point2D::new(origin.x - 4.0, uy + 2.0),
            Point2D::new(origin.x + width * 0.35, uy - 2.5),
            Point2D::new(origin.x + width * 0.72, uy + 1.2),
            Point2D::new(origin.x + width + 8.0, uy - 1.5),
        ];
        let u_brush = BrushStyle::new(NibKind::ChiselBoardMarker, 4.2, accent).with_seed(seed.wrapping_add(99));
        self.insert_stroke_at(format!("{group_id}_ul"), group_id, underline, u_brush, cursor + 0.06, 0.28);
    }

    /// Re-time stroke groups sequentially onto voiceover markers, keeping pen-lift pauses.
    pub fn sync_to_voiceover(&mut self, markers: Vec<VoiceoverMarker>) {
        if markers.is_empty() {
            self.voiceover_markers.clear();
            return;
        }
        let mut sorted = markers;
        sorted.sort_by(|a, b| a.time_s.total_cmp(&b.time_s));
        let group_order = unique_group_order(&self.strokes);
        for (gi, group_id) in group_order.iter().enumerate() {
            let marker = &sorted[gi % sorted.len()];
            let window_start = marker.time_s.max(0.0);
            let window_dur = marker.duration_s.max(0.35);
            retime_group_to_window(&mut self.strokes, group_id, window_start, window_dur, &self.kinematics);
        }
        self.voiceover_markers = sorted;
        self.recompute_duration();
    }

    /// Update board surface and optionally refresh neutral ink strokes so contrast stays crisp.
    pub fn set_surface(&mut self, surface: BoardSurface, adapt_ink_contrast: bool) {
        let prev_ink = self.surface.spec().default_ink_rgb;
        let next_ink = surface.spec().default_ink_rgb;
        self.surface = surface;
        if adapt_ink_contrast {
            for stroke in &mut self.strokes {
                let c = stroke.brush.color_rgba;
                if c[0] == prev_ink[0] && c[1] == prev_ink[1] && c[2] == prev_ink[2] {
                    stroke.brush.color_rgba = [next_ink[0], next_ink[1], next_ink[2], c[3]];
                }
            }
        }
    }

    /// Overall bounding box enclosing all scheduled strokes.
    pub fn content_bounds(&self) -> Option<Bounds2D> {
        let mut acc: Option<Bounds2D> = None;
        for stroke in &self.strokes {
            if let Some(b) = stroke.plan.bounds {
                match &mut acc {
                    Some(existing) => existing.expand_bounds(b),
                    None => acc = Some(b),
                }
            }
        }
        acc
    }

    /// Bounding box enclosing strokes active around `time_s`.
    pub fn active_cluster_bounds(&self, time_s: f32) -> Option<Bounds2D> {
        let active_group = self
            .strokes
            .iter()
            .find(|s| time_s >= s.start_time_s - 0.15 && time_s <= s.end_time_s() + s.lift_pause_after_s)
            .map(|s| s.group_id.as_str())?;
        let mut acc: Option<Bounds2D> = None;
        for stroke in self.strokes.iter().filter(|s| s.group_id == active_group) {
            if let Some(b) = stroke.plan.bounds {
                match &mut acc {
                    Some(existing) => existing.expand_bounds(b),
                    None => acc = Some(b),
                }
            }
        }
        acc
    }

    pub fn recompute_duration(&mut self) {
        let stroke_end = self.strokes.iter().map(WhiteboardStroke::end_time_s).fold(0.0_f32, f32::max);
        let marker_end = self
            .voiceover_markers
            .iter()
            .map(|m| m.time_s + m.duration_s)
            .fold(0.0_f32, f32::max);
        self.total_duration_s = stroke_end.max(marker_end);
    }

    pub fn default_ink_rgba(&self) -> [u8; 4] {
        let rgb = self.surface.spec().default_ink_rgb;
        [rgb[0], rgb[1], rgb[2], 255]
    }

    pub fn default_accent_rgba(&self) -> [u8; 4] {
        let rgb = self.surface.spec().accent_rgb;
        [rgb[0], rgb[1], rgb[2], 255]
    }

    fn next_stroke_start(&self, raw_points: &[Point2D]) -> f32 {
        let Some(prev) = self.strokes.last() else {
            return 0.0;
        };
        let pause = match (prev.last_point(), raw_points.first().copied()) {
            (Some(a), Some(b)) => natural_pen_lift_pause(a, b, &self.kinematics),
            _ => self.kinematics.base_lift_pause_s,
        };
        prev.end_time_s() + pause
    }
}

/// Build a refined, studio-grade starter explainer board demonstrating all primitives.
pub fn build_sample_explainer_board(surface: BoardSurface) -> WhiteboardBoard {
    let mut board = WhiteboardBoard::new("System Signal Flow", surface);
    let accent = board.default_accent_rgba();
    let ink = board.default_ink_rgba();
    let primary_nib = match surface {
        BoardSurface::ObsidianSlateChalkboard => NibKind::PressedSlateChalk,
        BoardSurface::WarmCottonPaper => NibKind::ArchivalFountainInk,
        BoardSurface::FrostedLightboardGlass => NibKind::TechnicalFineliner,
        BoardSurface::ArchitectBlueprint => NibKind::TechnicalFineliner,
    };

    board.add_headline("title", "SIGNAL FLOW", Point2D::new(110.0, 95.0), 42.0, primary_nib, 0.25);

    let capture_start = board.total_duration_s + 0.16;
    board.add_diagram_node(DiagramNode {
        id: "node_input".into(),
        label: "CAPTURE".into(),
        x: 110.0,
        y: 265.0,
        width: 245.0,
        height: 118.0,
        kind: DiagramNodeKind::RoundedCard,
        color_rgba: ink,
        nib: primary_nib,
        start_time_s: capture_start,
        duration_s: 1.55,
    });

    let arrow1_start = board.total_duration_s + 0.12;
    board.add_arrow(ArrowSpec {
        id: "arrow_1".into(),
        from: Point2D::new(362.0, 324.0),
        to: Point2D::new(496.0, 324.0),
        bow: -22.0,
        color_rgba: accent,
        nib: NibKind::ArchivalFountainInk,
        start_time_s: arrow1_start,
        duration_s: 0.45,
    });

    let compose_start = board.total_duration_s + 0.14;
    board.add_diagram_node(DiagramNode {
        id: "node_engine".into(),
        label: "COMPOSE".into(),
        x: 505.0,
        y: 265.0,
        width: 265.0,
        height: 118.0,
        kind: DiagramNodeKind::RoundedCard,
        color_rgba: accent,
        nib: NibKind::ChiselBoardMarker,
        start_time_s: compose_start,
        duration_s: 1.65,
    });

    let arrow2_start = board.total_duration_s + 0.12;
    board.add_arrow(ArrowSpec {
        id: "arrow_2".into(),
        from: Point2D::new(778.0, 324.0),
        to: Point2D::new(910.0, 324.0),
        bow: 20.0,
        color_rgba: accent,
        nib: NibKind::ArchivalFountainInk,
        start_time_s: arrow2_start,
        duration_s: 0.45,
    });

    let master_start = board.total_duration_s + 0.14;
    board.add_diagram_node(DiagramNode {
        id: "node_master".into(),
        label: "MASTER".into(),
        x: 920.0,
        y: 265.0,
        width: 245.0,
        height: 118.0,
        kind: DiagramNodeKind::Pill,
        color_rgba: ink,
        nib: primary_nib,
        start_time_s: master_start,
        duration_s: 1.5,
    });

    // Subtle callout bracket beneath center engine node.
    let callout_start = board.total_duration_s + 0.18;
    let callout_pts = vec![
        Point2D::new(485.0, 445.0),
        Point2D::new(495.0, 470.0),
        Point2D::new(780.0, 470.0),
        Point2D::new(790.0, 445.0),
    ];
    let note_brush = BrushStyle::new(NibKind::SketchGraphite, 2.4, ink).with_opacity(0.75).with_seed(777);
    board.insert_stroke_at("callout_bracket", "callout", callout_pts, note_brush, callout_start, 0.55);
    let note_lines = layout_text_polylines("60 FPS REALTIME", Point2D::new(515.0, 492.0), 19.0);
    let mut t = callout_start + 0.60;
    for (idx, poly) in note_lines.into_iter().enumerate() {
        let b = BrushStyle::new(NibKind::SketchGraphite, 1.9, ink).with_opacity(0.85).with_seed(800 + idx as u64);
        board.insert_stroke_at(format!("note_{idx}"), "callout", poly, b, t, 0.08);
        t += 0.095;
    }

    board.voiceover_markers = vec![
        VoiceoverMarker { id: "vo_1".into(), time_s: 0.25, duration_s: (capture_start - 0.35).max(1.2), label: "Hook & Title".into() },
        VoiceoverMarker { id: "vo_2".into(), time_s: capture_start, duration_s: (arrow1_start - capture_start).max(1.2), label: "Capture Stage".into() },
        VoiceoverMarker { id: "vo_3".into(), time_s: compose_start, duration_s: (arrow2_start - compose_start).max(1.2), label: "Compose Engine".into() },
        VoiceoverMarker { id: "vo_4".into(), time_s: master_start, duration_s: (callout_start - master_start).max(1.2), label: "Master Output".into() },
        VoiceoverMarker { id: "vo_5".into(), time_s: callout_start, duration_s: (t - callout_start + 0.2).max(1.2), label: "Performance Note".into() },
    ];
    board.recompute_duration();
    board
}

fn build_node_outline(node: &DiagramNode) -> Vec<Point2D> {
    let x = node.x;
    let y = node.y;
    let w = node.width.max(40.0);
    let h = node.height.max(30.0);
    match node.kind {
        DiagramNodeKind::RoundedCard => build_rounded_rect(x, y, w, h, (h * 0.16).min(20.0)),
        DiagramNodeKind::Pill => build_rounded_rect(x, y, w, h, h * 0.48),
        DiagramNodeKind::Diamond => vec![
            Point2D::new(x + w * 0.5, y),
            Point2D::new(x + w, y + h * 0.5),
            Point2D::new(x + w * 0.5, y + h),
            Point2D::new(x, y + h * 0.5),
            Point2D::new(x + w * 0.5 + 3.0, y + 1.5),
        ],
        DiagramNodeKind::Circle => build_ellipse(x + w * 0.5, y + h * 0.5, w * 0.5, h * 0.5, 42),
        DiagramNodeKind::UnderlineBanner => vec![
            Point2D::new(x, y + h * 0.85),
            Point2D::new(x + w * 0.5, y + h * 0.82),
            Point2D::new(x + w, y + h * 0.86),
        ],
        DiagramNodeKind::BracketCallout => vec![
            Point2D::new(x + 14.0, y),
            Point2D::new(x, y + 10.0),
            Point2D::new(x, y + h - 10.0),
            Point2D::new(x + 14.0, y + h),
        ],
    }
}

fn build_rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Vec<Point2D> {
    let rad = r.min(w * 0.48).min(h * 0.48).max(2.0);
    let mut pts = Vec::with_capacity(32);
    let corners = [
        (x + w - rad, y + rad, -std::f32::consts::FRAC_PI_2, 0.0),
        (x + w - rad, y + h - rad, 0.0, std::f32::consts::FRAC_PI_2),
        (x + rad, y + h - rad, std::f32::consts::FRAC_PI_2, std::f32::consts::PI),
        (x + rad, y + rad, std::f32::consts::PI, std::f32::consts::PI * 1.5),
    ];
    for &(cx, cy, a0, a1) in &corners {
        for s in 0..=5 {
            let a = a0 + (a1 - a0) * (s as f32 / 5.0);
            pts.push(Point2D::new(cx + a.cos() * rad, cy + a.sin() * rad));
        }
    }
    // Slight natural closure overlap at start corner.
    pts.push(Point2D::new(x + w * 0.62, y));
    pts
}

fn build_ellipse(cx: f32, cy: f32, rx: f32, ry: f32, segments: usize) -> Vec<Point2D> {
    let mut pts = Vec::with_capacity(segments + 3);
    for i in 0..=(segments + 2) {
        let a = -std::f32::consts::FRAC_PI_2 + (i as f32 / segments as f32) * std::f32::consts::TAU;
        pts.push(Point2D::new(cx + a.cos() * rx, cy + a.sin() * ry));
    }
    pts
}

fn build_curved_arrow_shaft(from: Point2D, to: Point2D, bow: f32, steps: usize) -> Vec<Point2D> {
    let mid = from.lerp(to, 0.5);
    let dx = to.x - from.x;
    let dy = to.y - from.y;
    let len = (dx * dx + dy * dy).sqrt().max(1.0);
    let ctrl = Point2D::new(mid.x - (dy / len) * bow, mid.y + (dx / len) * bow);
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let inv = 1.0 - t;
        let px = inv * inv * from.x + 2.0 * inv * t * ctrl.x + t * t * to.x;
        let py = inv * inv * from.y + 2.0 * inv * t * ctrl.y + t * t * to.y;
        pts.push(Point2D::new(px, py));
    }
    pts
}

fn build_arrowhead(from: Point2D, to: Point2D, bow: f32, size: f32) -> Vec<Point2D> {
    let mid = from.lerp(to, 0.5);
    let dx = to.x - from.x;
    let dy = to.y - from.y;
    let len = (dx * dx + dy * dy).sqrt().max(1.0);
    let ctrl = Point2D::new(mid.x - (dy / len) * bow, mid.y + (dx / len) * bow);
    let angle = (to.y - ctrl.y).atan2(to.x - ctrl.x);
    let spread = 0.52_f32;
    let left = Point2D::new(to.x - (angle - spread).cos() * size, to.y - (angle - spread).sin() * size);
    let right = Point2D::new(to.x - (angle + spread).cos() * size, to.y - (angle + spread).sin() * size);
    vec![left, to, right]
}

fn layout_centered_label(node: &DiagramNode) -> Vec<Vec<Point2D>> {
    let cap_h = (node.height * 0.24).clamp(14.0, 28.0);
    let label_w = measure_text_width(&node.label, cap_h);
    let origin = Point2D::new(
        node.x + (node.width - label_w) * 0.5,
        node.y + (node.height - cap_h) * 0.5,
    );
    layout_text_polylines(&node.label, origin, cap_h)
}

fn unique_group_order(strokes: &[WhiteboardStroke]) -> Vec<String> {
    let mut order = Vec::new();
    for s in strokes {
        if !order.iter().any(|g: &String| g == &s.group_id) {
            order.push(s.group_id.clone());
        }
    }
    order
}

fn retime_group_to_window(
    strokes: &mut [WhiteboardStroke],
    group_id: &str,
    window_start: f32,
    window_dur: f32,
    cfg: &KinematicsConfig,
) {
    let indices: Vec<usize> = strokes
        .iter()
        .enumerate()
        .filter_map(|(i, s)| if s.group_id == group_id { Some(i) } else { None })
        .collect();
    if indices.is_empty() {
        return;
    }
    let total_raw: f32 = indices.iter().map(|&i| strokes[i].duration_s.max(0.05)).sum();
    let pause_total = (indices.len().saturating_sub(1) as f32) * cfg.base_lift_pause_s.min(0.05);
    let usable = (window_dur - pause_total).max(0.15);
    let scale = usable / total_raw.max(0.05);

    let mut cursor = window_start;
    for &i in &indices {
        let s = &mut strokes[i];
        let new_dur = (s.duration_s * scale).max(0.05);
        s.start_time_s = cursor;
        s.duration_s = new_dur;
        s.plan.duration_s = new_dur;
        cursor += new_dur + cfg.base_lift_pause_s.min(0.05);
    }
}

fn stable_hash(text: &str) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    for b in text.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}
