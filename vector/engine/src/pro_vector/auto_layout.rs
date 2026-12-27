//! 7. Auto-Layout Frames & Responsive Constraints ("Figma Killer"):
//! O(N) Flexbox-style horizontal/vertical container solver (`AutoLayoutFrame`: padding, gap,
//! alignment, Hug/Fill/Fixed sizing, responsive constraints) computing exact child bounding boxes.

use serde::{Deserialize, Serialize};

use super::geom2d::{Rect2D, Vec2D};

/// Primary axis layout flow direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LayoutDirection {
    Horizontal,
    Vertical,
}

/// Sizing behavior along an axis.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "camelCase")]
pub enum AxisSizing {
    Fixed { size: f64 },
    Hug,
    Fill,
}

/// Primary-axis item distribution.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MainAlign {
    Start,
    Center,
    End,
    SpaceBetween,
}

/// Cross-axis item alignment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CrossAlign {
    Start,
    Center,
    End,
    Stretch,
}

/// Inner container padding.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Padding {
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub left: f64,
}

impl Padding {
    pub const fn uniform(v: f64) -> Self {
        Self { top: v, right: v, bottom: v, left: v }
    }
}

/// Horizontal responsive constraint when parent frame resizes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConstraintH {
    #[default]
    Left,
    Right,
    LeftAndRight,
    Center,
    Scale,
}

/// Vertical responsive constraint when parent frame resizes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConstraintV {
    #[default]
    Top,
    Bottom,
    TopAndBottom,
    Center,
    Scale,
}

/// Responsive constraints for pinned / absolute-positioned children.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Constraints {
    pub horizontal: ConstraintH,
    pub vertical: ConstraintV,
}

/// One child item inside an `AutoLayoutFrame`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AutoLayoutChild {
    pub id: String,
    pub width_mode: AxisSizing,
    pub height_mode: AxisSizing,
    pub intrinsic_width: f64,
    pub intrinsic_height: f64,
    pub min_width: f64,
    pub max_width: f64,
    pub min_height: f64,
    pub max_height: f64,
    pub grow_weight: f64,
    /// When `Some`, item is absolute-positioned relative to parent and solved with `constraints`.
    pub absolute_rect: Option<Rect2D>,
    pub constraints: Constraints,
}

impl AutoLayoutChild {
    pub fn fixed(id: impl Into<String>, width: f64, height: f64) -> Self {
        Self {
            id: id.into(),
            width_mode: AxisSizing::Fixed { size: width },
            height_mode: AxisSizing::Fixed { size: height },
            intrinsic_width: width,
            intrinsic_height: height,
            min_width: 0.0,
            max_width: f64::INFINITY,
            min_height: 0.0,
            max_height: f64::INFINITY,
            grow_weight: 1.0,
            absolute_rect: None,
            constraints: Constraints::default(),
        }
    }

    pub fn fill(id: impl Into<String>, intrinsic_width: f64, intrinsic_height: f64) -> Self {
        Self {
            id: id.into(),
            width_mode: AxisSizing::Fill,
            height_mode: AxisSizing::Fill,
            intrinsic_width,
            intrinsic_height,
            min_width: 0.0,
            max_width: f64::INFINITY,
            min_height: 0.0,
            max_height: f64::INFINITY,
            grow_weight: 1.0,
            absolute_rect: None,
            constraints: Constraints::default(),
        }
    }
}

/// Flexbox-style Auto-Layout container.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AutoLayoutFrame {
    pub id: String,
    pub origin: Vec2D,
    pub width_mode: AxisSizing,
    pub height_mode: AxisSizing,
    pub direction: LayoutDirection,
    pub padding: Padding,
    pub gap: f64,
    pub main_align: MainAlign,
    pub cross_align: CrossAlign,
    pub children: Vec<AutoLayoutChild>,
}

/// Solved bounding box for a single child.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SolvedChildBox {
    pub id: String,
    pub rect: Rect2D,
}

/// Solved layout for the frame and every child.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AutoLayoutSolution {
    pub frame_id: String,
    pub frame_rect: Rect2D,
    pub children: Vec<SolvedChildBox>,
}

#[inline]
fn clamp_dim(val: f64, min_v: f64, max_v: f64) -> f64 {
    let lo = if min_v.is_finite() { min_v.max(0.0) } else { 0.0 };
    let hi = if max_v.is_finite() && max_v >= lo { max_v } else { f64::INFINITY };
    val.clamp(lo, hi)
}

fn child_base_main(child: &AutoLayoutChild, dir: LayoutDirection) -> (f64, bool) {
    let (mode, intr, lo, hi) = match dir {
        LayoutDirection::Horizontal => (child.width_mode, child.intrinsic_width, child.min_width, child.max_width),
        LayoutDirection::Vertical => (child.height_mode, child.intrinsic_height, child.min_height, child.max_height),
    };
    match mode {
        AxisSizing::Fixed { size } => (clamp_dim(size, lo, hi), false),
        AxisSizing::Hug => (clamp_dim(intr, lo, hi), false),
        AxisSizing::Fill => (clamp_dim(intr, lo, hi), true),
    }
}

fn child_resolved_cross(child: &AutoLayoutChild, dir: LayoutDirection, avail_cross: f64, cross_align: CrossAlign) -> f64 {
    let (mode, intr, lo, hi) = match dir {
        LayoutDirection::Horizontal => (child.height_mode, child.intrinsic_height, child.min_height, child.max_height),
        LayoutDirection::Vertical => (child.width_mode, child.intrinsic_width, child.min_width, child.max_width),
    };
    let raw = match mode {
        AxisSizing::Fixed { size } => size,
        AxisSizing::Hug => intr,
        AxisSizing::Fill => avail_cross,
    };
    let stretched = if cross_align == CrossAlign::Stretch && !matches!(mode, AxisSizing::Fixed { .. }) {
        avail_cross
    } else {
        raw
    };
    clamp_dim(stretched, lo, hi)
}

/// Apply responsive constraints when a parent container resizes from `old_parent` to `new_parent`.
pub fn apply_constraints(child: Rect2D, old_parent: Rect2D, new_parent: Rect2D, constraints: Constraints) -> Rect2D {
    let (x, w) = resolve_axis_constraint(child.x - old_parent.x, child.width, old_parent.width, new_parent.width, constraints.horizontal);
    let (y, h) = resolve_axis_constraint_v(child.y - old_parent.y, child.height, old_parent.height, new_parent.height, constraints.vertical);
    Rect2D::new(new_parent.x + x, new_parent.y + y, w.max(0.0), h.max(0.0))
}

fn resolve_axis_constraint(rel_pos: f64, size: f64, old_span: f64, new_span: f64, mode: ConstraintH) -> (f64, f64) {
    let old_s = old_span.max(1e-6);
    match mode {
        ConstraintH::Left => (rel_pos, size),
        ConstraintH::Right => {
            let right_margin = old_span - (rel_pos + size);
            (new_span - right_margin - size, size)
        }
        ConstraintH::LeftAndRight => {
            let right_margin = old_span - (rel_pos + size);
            (rel_pos, (new_span - rel_pos - right_margin).max(0.0))
        }
        ConstraintH::Center => {
            let old_center = rel_pos + size * 0.5 - old_span * 0.5;
            (new_span * 0.5 + old_center - size * 0.5, size)
        }
        ConstraintH::Scale => {
            let ratio = new_span / old_s;
            (rel_pos * ratio, size * ratio)
        }
    }
}

fn resolve_axis_constraint_v(rel_pos: f64, size: f64, old_span: f64, new_span: f64, mode: ConstraintV) -> (f64, f64) {
    let mapped = match mode {
        ConstraintV::Top => ConstraintH::Left,
        ConstraintV::Bottom => ConstraintH::Right,
        ConstraintV::TopAndBottom => ConstraintH::LeftAndRight,
        ConstraintV::Center => ConstraintH::Center,
        ConstraintV::Scale => ConstraintH::Scale,
    };
    resolve_axis_constraint(rel_pos, size, old_span, new_span, mapped)
}

struct FlowMeasure {
    flow_count: usize,
    fixed_main_sum: f64,
    hug_main_sum: f64,
    fill_weight_sum: f64,
    max_cross: f64,
}

fn measure_flow_children(frame: &AutoLayoutFrame) -> FlowMeasure {
    let mut m = FlowMeasure { flow_count: 0, fixed_main_sum: 0.0, hug_main_sum: 0.0, fill_weight_sum: 0.0, max_cross: 0.0 };
    for ch in &frame.children {
        if ch.absolute_rect.is_some() {
            continue;
        }
        m.flow_count += 1;
        let (base_m, is_fill) = child_base_main(ch, frame.direction);
        m.hug_main_sum += base_m;
        if is_fill {
            m.fill_weight_sum += ch.grow_weight.max(0.01);
        } else {
            m.fixed_main_sum += base_m;
        }
        m.max_cross = m.max_cross.max(child_resolved_cross(ch, frame.direction, 0.0, CrossAlign::Start));
    }
    m
}

fn compute_flow_main_sizes(frame: &AutoLayoutFrame, m: &FlowMeasure, free_for_fill: f64) -> (Vec<f64>, f64) {
    let mut flow_mains = Vec::with_capacity(m.flow_count);
    let mut used_main = 0.0;
    for ch in &frame.children {
        if ch.absolute_rect.is_some() {
            continue;
        }
        let (base_m, is_fill) = child_base_main(ch, frame.direction);
        let (lo, hi) = match frame.direction {
            LayoutDirection::Horizontal => (ch.min_width, ch.max_width),
            LayoutDirection::Vertical => (ch.min_height, ch.max_height),
        };
        let size = if is_fill && m.fill_weight_sum > 0.0 {
            clamp_dim(free_for_fill * (ch.grow_weight.max(0.01) / m.fill_weight_sum), lo, hi)
        } else {
            base_m
        };
        used_main += size;
        flow_mains.push(size);
    }
    (flow_mains, used_main)
}

fn align_flow_distribution(frame: &AutoLayoutFrame, flow_count: usize, inner_main: f64, used_main: f64, total_gap: f64) -> (f64, f64) {
    let gap = frame.gap.max(0.0);
    let leftover = (inner_main - used_main - total_gap).max(0.0);
    match frame.main_align {
        MainAlign::Start => (0.0, gap),
        MainAlign::Center => (leftover * 0.5, gap),
        MainAlign::End => (leftover, gap),
        MainAlign::SpaceBetween if flow_count > 1 => (0.0, (inner_main - used_main).max(0.0) / ((flow_count - 1) as f64)),
        MainAlign::SpaceBetween => (0.0, gap),
    }
}

/// Solve an `AutoLayoutFrame` in strict O(N) time (two linear passes over children).
pub fn solve_auto_layout(frame: &AutoLayoutFrame) -> AutoLayoutSolution {
    let gap = frame.gap.max(0.0);
    let (pad_main, pad_cross) = match frame.direction {
        LayoutDirection::Horizontal => (frame.padding.left + frame.padding.right, frame.padding.top + frame.padding.bottom),
        LayoutDirection::Vertical => (frame.padding.top + frame.padding.bottom, frame.padding.left + frame.padding.right),
    };
    let m = measure_flow_children(frame);
    let total_gap = if m.flow_count > 1 { gap * ((m.flow_count - 1) as f64) } else { 0.0 };
    let (main_mode, cross_mode) = match frame.direction {
        LayoutDirection::Horizontal => (frame.width_mode, frame.height_mode),
        LayoutDirection::Vertical => (frame.height_mode, frame.width_mode),
    };
    let frame_main = match main_mode {
        AxisSizing::Fixed { size } => size.max(0.0),
        AxisSizing::Hug | AxisSizing::Fill => (m.hug_main_sum + total_gap + pad_main).max(pad_main),
    };
    let frame_cross = match cross_mode {
        AxisSizing::Fixed { size } => size.max(0.0),
        AxisSizing::Hug | AxisSizing::Fill => (m.max_cross + pad_cross).max(pad_cross),
    };
    let inner_main = (frame_main - pad_main).max(0.0);
    let inner_cross = (frame_cross - pad_cross).max(0.0);
    let free_for_fill = (inner_main - m.fixed_main_sum - total_gap).max(0.0);
    let (flow_mains, used_main) = compute_flow_main_sizes(frame, &m, free_for_fill);
    let (start_offset, effective_gap) = align_flow_distribution(frame, m.flow_count, inner_main, used_main, total_gap);

    let (fw, fh) = match frame.direction {
        LayoutDirection::Horizontal => (frame_main, frame_cross),
        LayoutDirection::Vertical => (frame_cross, frame_main),
    };
    let frame_rect = Rect2D::new(frame.origin.x, frame.origin.y, fw, fh);
    let children = place_layout_children(frame, frame_rect, inner_cross, &flow_mains, start_offset, effective_gap);
    AutoLayoutSolution { frame_id: frame.id.clone(), frame_rect, children }
}

fn place_layout_children(
    frame: &AutoLayoutFrame,
    frame_rect: Rect2D,
    inner_cross: f64,
    flow_mains: &[f64],
    start_offset: f64,
    effective_gap: f64,
) -> Vec<SolvedChildBox> {
    let mut cursor = start_offset;
    let mut flow_idx = 0usize;
    let mut solved = Vec::with_capacity(frame.children.len());
    let old_parent = Rect2D::new(frame.origin.x, frame.origin.y, frame_rect.width.max(1.0), frame_rect.height.max(1.0));

    for ch in &frame.children {
        if let Some(abs_rect) = ch.absolute_rect {
            let r = apply_constraints(abs_rect, old_parent, frame_rect, ch.constraints);
            solved.push(SolvedChildBox { id: ch.id.clone(), rect: r });
            continue;
        }
        let m_size = flow_mains.get(flow_idx).copied().unwrap_or(0.0);
        flow_idx += 1;
        let c_size = child_resolved_cross(ch, frame.direction, inner_cross, frame.cross_align);
        let c_off = match frame.cross_align {
            CrossAlign::Start | CrossAlign::Stretch => 0.0,
            CrossAlign::Center => (inner_cross - c_size) * 0.5,
            CrossAlign::End => inner_cross - c_size,
        };
        let rect = match frame.direction {
            LayoutDirection::Horizontal => Rect2D::new(
                frame.origin.x + frame.padding.left + cursor,
                frame.origin.y + frame.padding.top + c_off,
                m_size,
                c_size,
            ),
            LayoutDirection::Vertical => Rect2D::new(
                frame.origin.x + frame.padding.left + c_off,
                frame.origin.y + frame.padding.top + cursor,
                c_size,
                m_size,
            ),
        };
        solved.push(SolvedChildBox { id: ch.id.clone(), rect });
        cursor += m_size + effective_gap;
    }
    solved
}
