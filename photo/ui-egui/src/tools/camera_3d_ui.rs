//! Interactive 3D Perspective Camera mode for Photo layers.
//!
//! Provides:
//! - Direct viewport orbit (drag for Pitch/Yaw, Shift-drag or corner handles for Roll,
//!   scroll wheel for Focal Length 18–120mm, Alt+scroll for Z-Distance 0.5–3.0×).
//! - Thin native vanishing-grid, horizon line, and corner handle overlay.
//! - Compact native CoCut / `craft-ui` floating HUD strip with presets, Shadow Lift toggle,
//!   live FOV° readout, Reset, Cancel, and Apply.
//! - Fast downsampled bilinear preview during drags (respecting `low_spec_mode`), settling on
//!   full-resolution Keys Bicubic warp with full Undo via `camera.perspective`.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::ops::RangeInclusive;
use std::sync::Arc;

use craft::behavior::kurbo::Point;
use craft::theme::Variant;
use craft::ui::buttons::{Button, ToggleButton};
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft::ui::display::Divider;
use craft::ui::form::Field;
use craft::ui::text::NumberField;
use egui::{
    CursorIcon, Event, FontId, Id, Key, LayerId as EguiLayerId, Margin, Modifiers, MouseWheelUnit, Order, Pos2, Rect as EguiRect, Stroke, StrokeKind, Vec2,
    pos2, vec2,
};
use photocraft_algo::camera_3d::{
    Camera3DParams, Camera3DPreset, DISTANCE_RANGE, FOCAL_RANGE_MM, PITCH_RANGE, ROLL_RANGE, SHIFT_RANGE, YAW_RANGE, warp_surface_3d,
};
use photocraft_algo::resample::{Resample, resize_surface_in_canvas};
use photocraft_doc::{DocId, Document, LayerContent, LayerId};
use photocraft_engine::camera_3d_cmds::{CAMERA_PERSPECTIVE, params_to_json, source_surface_for_layer};
use photocraft_geom::{Interpolation, Rect};
use photocraft_raster::Surface;

use crate::PhotocraftApp;
use crate::theme::Tokens;

/// Drag gesture currently active over the viewport.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DragMode {
    None,
    Orbit,
    Roll,
    Corner(usize),
}

/// Action requested from the floating HUD or keyboard this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HudAction {
    None,
    Reset,
    Cancel,
    Commit,
}

/// Active interactive 3D Perspective Camera editing session.
pub struct Camera3DSession {
    pub doc_id: DocId,
    pub doc_revision: u64,
    pub layer: LayerId,
    pub canvas: Rect,
    pub params: Camera3DParams,
    /// True while a direct viewport drag is running (enables fast proxy preview).
    pub dragging: bool,
    drag_mode: DragMode,
    drag_start_pos: Pos2,
    drag_start_angle: f64,
    drag_start_params: Camera3DParams,
    last_hud_rect: Option<EguiRect>,
    hud_size: Vec2,
    source_full: Surface,
    source_proxy: Surface,
    proxy_rect: Rect,
    cached_preview: Option<(u64, Arc<Document>)>,
}

impl Camera3DSession {
    /// Release the cached preview document (called when trimming caches or changing params).
    pub fn clear_cache(&mut self) {
        self.cached_preview = None;
    }
}

/// Whether 3D Perspective Camera mode is currently open.
pub fn is_open(app: &PhotocraftApp) -> bool {
    app.camera_3d.is_some()
}

/// Whether 3D Perspective Camera mode is open for document `doc_id`.
pub fn is_open_for(app: &PhotocraftApp, doc_id: DocId) -> bool {
    app.camera_3d.as_ref().is_some_and(|s| s.doc_id == doc_id)
}

/// Build a downsampled proxy surface for smooth interactive dragging on large documents or weak GPUs.
fn build_proxy(source: &Surface, canvas: Rect, low_spec: bool) -> (Surface, Rect) {
    let w = canvas.width().max(1);
    let h = canvas.height().max(1);
    let area = i64::from(w) * i64::from(h);
    let scale = if low_spec && area > 1_000_000 {
        0.25
    } else if area > 250_000 {
        0.5
    } else {
        return (source.clone(), canvas);
    };
    let pw = (f64::from(w) * scale).round().max(1.0) as i32;
    let ph = (f64::from(h) * scale).round().max(1.0) as i32;
    if pw >= w as i32 && ph >= h as i32 {
        return (source.clone(), canvas);
    }
    let sx = f64::from(pw) / f64::from(w);
    let sy = f64::from(ph) / f64::from(h);
    let proxy = resize_surface_in_canvas(source, sx, sy, Resample::Bilinear, canvas);
    (proxy, Rect::new(0, 0, pw, ph))
}

/// Open interactive 3D Perspective Camera mode on the active document's active layer.
pub fn open(app: &mut PhotocraftApp) -> bool {
    let Some(st) = app.session.active() else {
        app.ui.status = tl!("Open a document to use 3D Perspective Camera").to_owned();
        app.ui.status_error = true;
        return false;
    };
    let Some(layer_id) = st.active_layer else {
        app.ui.status = tl!("Select a layer to use 3D Perspective Camera").to_owned();
        app.ui.status_error = true;
        return false;
    };
    let Some(layer) = st.doc.layer(layer_id) else {
        return false;
    };
    if layer.locks.all || layer.locks.pixels {
        app.ui.status = tl!("Unlock the active layer to use 3D Perspective Camera").to_owned();
        app.ui.status_error = true;
        return false;
    }
    let canvas = st.doc.bounds();
    if canvas.is_empty() {
        return false;
    }
    let source_full = source_surface_for_layer(&st.doc, layer, canvas);
    let (source_proxy, proxy_rect) = build_proxy(&source_full, canvas, app.low_spec_mode);
    app.camera_3d = Some(Camera3DSession {
        doc_id: st.doc.id,
        doc_revision: st.revision,
        layer: layer_id,
        canvas,
        params: Camera3DParams::default(),
        dragging: false,
        drag_mode: DragMode::None,
        drag_start_pos: Pos2::ZERO,
        drag_start_angle: 0.0,
        drag_start_params: Camera3DParams::default(),
        last_hud_rect: None,
        hud_size: vec2(740.0, 84.0),
        source_full,
        source_proxy,
        proxy_rect,
        cached_preview: None,
    });
    app.ui.status = tl!("3D Perspective Camera: drag to orbit, Shift-drag or corners to roll, scroll for focal length").to_owned();
    app.ui.status_error = false;
    app.ctx().request_repaint();
    true
}

/// Toggle 3D Perspective Camera mode on or off.
pub fn toggle(app: &mut PhotocraftApp) {
    if is_open(app) {
        cancel(app);
    } else {
        let _ = open(app);
    }
}

/// Cancel 3D Perspective Camera mode without mutating the document.
pub fn cancel(app: &mut PhotocraftApp) {
    if app.camera_3d.take().is_some() {
        app.ui.status.clear();
        app.ui.status_error = false;
        app.ctx().request_repaint();
    }
}

/// Reset camera parameters to Flat (identity).
pub fn reset(app: &mut PhotocraftApp) {
    if let Some(session) = app.camera_3d.as_mut() {
        session.params = Camera3DParams::default();
        session.clear_cache();
        app.ctx().request_repaint();
    }
}

/// Commit the 3D perspective warp through the engine command registry (Keys Bicubic + Undo).
pub fn commit(app: &mut PhotocraftApp) {
    let Some(session) = app.camera_3d.take() else { return };
    if session.params.is_identity() {
        app.ui.status.clear();
        app.ui.status_error = false;
        app.ctx().request_repaint();
        return;
    }
    let mut payload = params_to_json(&session.params);
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("layer".into(), serde_json::json!(session.layer.0));
    }
    match app.run(CAMERA_PERSPECTIVE, payload) {
        Ok(_) => {
            app.ui.status = tl!("Applied 3D Perspective Camera").to_owned();
            app.ui.status_error = false;
        }
        Err(err) => {
            app.ui.status = err;
            app.ui.status_error = true;
        }
    }
    app.ctx().request_repaint();
}

/// Drop the 3D camera session if its document closed, switched, or changed externally.
pub(crate) fn prune(app: &mut PhotocraftApp) {
    let keep = app.camera_3d.as_ref().is_some_and(|session| {
        app.session
            .active()
            .is_some_and(|st| st.doc.id == session.doc_id && st.revision == session.doc_revision && st.doc.layer(session.layer).is_some())
    });
    if !keep {
        app.camera_3d = None;
    }
}

/// Hash key for memoized options bar and canvas regions.
pub(crate) fn bar_key(app: &PhotocraftApp) -> Option<u64> {
    let s = app.camera_3d.as_ref()?;
    let mut h = DefaultHasher::new();
    s.doc_id.0.hash(&mut h);
    s.doc_revision.hash(&mut h);
    s.layer.0.hash(&mut h);
    s.dragging.hash(&mut h);
    hash_params(&s.params, &mut h);
    Some(h.finish())
}

fn hash_params(p: &Camera3DParams, h: &mut DefaultHasher) {
    p.pitch_deg.to_bits().hash(h);
    p.yaw_deg.to_bits().hash(h);
    p.roll_deg.to_bits().hash(h);
    p.focal_length_mm.to_bits().hash(h);
    p.distance.to_bits().hash(h);
    p.shift_x.to_bits().hash(h);
    p.shift_y.to_bits().hash(h);
    p.shadow_lift.hash(h);
}

fn preview_key(doc_id: DocId, revision: u64, layer: LayerId, params: &Camera3DParams, fast_mode: bool) -> u64 {
    let mut h = DefaultHasher::new();
    0xC43D_3D01_u64.hash(&mut h);
    doc_id.0.hash(&mut h);
    revision.hash(&mut h);
    layer.0.hash(&mut h);
    fast_mode.hash(&mut h);
    hash_params(params, &mut h);
    // Keep bit 55 set to stay disjoint from other display preview keys.
    (h.finish() & !(1_u64 << 54)) | (1_u64 << 55)
}

/// Live preview document for the canvas renderer (CPU and GPU paths).
pub(crate) fn display_doc(app: &mut PhotocraftApp, idx: usize) -> Option<(Arc<Document>, u64)> {
    let doc_id = app.session.documents().get(idx)?.doc.id;
    let low_spec = app.low_spec_mode;
    let session = app.camera_3d.as_mut()?;
    if session.doc_id != doc_id || session.params.is_identity() {
        return None;
    }
    let area = i64::from(session.canvas.width().max(1)) * i64::from(session.canvas.height().max(1));
    let fast_mode = session.dragging || (low_spec && area > 1_000_000);
    let key = preview_key(session.doc_id, session.doc_revision, session.layer, &session.params, fast_mode);
    if let Some((cached_key, cached_doc)) = &session.cached_preview
        && *cached_key == key
    {
        return Some((Arc::clone(cached_doc), key));
    }

    let warped = if fast_mode && session.proxy_rect != session.canvas {
        let warped_proxy = warp_surface_3d(&session.source_proxy, session.proxy_rect, session.proxy_rect, &session.params, Interpolation::Bilinear).ok()?;
        let inv_sx = f64::from(session.canvas.width().max(1)) / f64::from(session.proxy_rect.width().max(1));
        let inv_sy = f64::from(session.canvas.height().max(1)) / f64::from(session.proxy_rect.height().max(1));
        resize_surface_in_canvas(&warped_proxy, inv_sx, inv_sy, Resample::Bilinear, session.proxy_rect)
    } else {
        warp_surface_3d(&session.source_full, session.canvas, session.canvas, &session.params, Interpolation::Bilinear).ok()?
    };

    let base_doc = &app.session.documents().get(idx)?.doc;
    let mut preview = (**base_doc).clone();
    if let Some(layer) = preview.layer_mut(session.layer) {
        layer.content = LayerContent::Raster(warped);
        layer.locks.transparency = false;
        layer.locks.position = false;
    }
    let arc = Arc::new(preview);
    session.cached_preview = Some((key, Arc::clone(&arc)));
    Some((arc, key))
}

/// Intercept mouse wheel events over the active canvas before `show_canvas` so scroll adjusts
/// Focal Length (18–120mm) and Alt+scroll adjusts Z-Distance (0.5–3.0×) without fighting zoom.
pub(crate) fn consume_wheel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let Some(active_id) = app.session.active().map(|st| st.doc.id) else { return };
    if !is_open_for(app, active_id) {
        return;
    }
    let Some(view) = crate::canvas::active_view(app) else { return };
    let canvas_rect = view.rect;
    let ctx = ui.ctx();
    let pointer = ctx.input(|i| i.pointer.latest_pos());
    let Some(pos) = pointer else { return };
    if !canvas_rect.contains(pos) {
        return;
    }
    let over_hud = app.camera_3d.as_ref().and_then(|s| s.last_hud_rect).is_some_and(|r| r.contains(pos));
    if over_hud {
        return;
    }

    let mut focal_steps = 0.0_f64;
    let mut depth_steps = 0.0_f64;
    ctx.input_mut(|i| {
        i.events.retain(|ev| {
            let Event::MouseWheel { unit, delta, modifiers, .. } = ev else {
                return true;
            };
            let dy = match unit {
                MouseWheelUnit::Point => f64::from(delta.y) / 28.0,
                MouseWheelUnit::Line => f64::from(delta.y),
                MouseWheelUnit::Page => f64::from(delta.y) * 4.0,
            };
            if modifiers.alt {
                depth_steps += dy;
            } else {
                focal_steps += dy;
            }
            false
        });
    });

    if focal_steps.abs() > 1e-6 || depth_steps.abs() > 1e-6 {
        if let Some(session) = app.camera_3d.as_mut() {
            if focal_steps.abs() > 1e-6 {
                session.params.focal_length_mm = (session.params.focal_length_mm + focal_steps * 2.5).clamp(FOCAL_RANGE_MM.0, FOCAL_RANGE_MM.1);
            }
            if depth_steps.abs() > 1e-6 {
                session.params.distance = (session.params.distance - depth_steps * 0.05).clamp(DISTANCE_RANGE.0, DISTANCE_RANGE.1);
            }
            session.clear_cache();
        }
        ctx.request_repaint();
    }
}

/// Paint the subtle 3D vanishing-grid + horizon overlay, process direct viewport orbit/roll
/// gestures, and show the compact native floating HUD strip.
pub(crate) fn overlay(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let Some(active_id) = app.session.active().map(|st| st.doc.id) else { return };
    if !is_open_for(app, active_id) {
        return;
    }
    let Some(view) = crate::canvas::active_view(app) else { return };
    let canvas_rect = view.rect;
    if canvas_rect.width() < 40.0 || canvas_rect.height() < 40.0 {
        return;
    }

    let ctx = ui.ctx().clone();
    let tokens = Tokens::get(&ctx);

    // Keyboard shortcuts (Enter = Apply, Escape = Cancel, R = Reset) when not typing in a field.
    let mut action = HudAction::None;
    if !ctx.text_edit_focused() && !egui::Popup::is_any_open(&ctx) {
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
            action = HudAction::Commit;
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            action = HudAction::Cancel;
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::R)) {
            action = HudAction::Reset;
        }
    }

    // 1. Paint subtle vanishing-grid, projected quad, horizon line, and corner handles.
    let screen_corners = {
        let Some(session) = app.camera_3d.as_ref() else { return };
        let w = f64::from(session.canvas.width().max(1));
        let h = f64::from(session.canvas.height().max(1));
        let painter = ctx.layer_painter(EguiLayerId::new(Order::Foreground, Id::unique("photocraft.camera-3d-wireframe"))).with_clip_rect(canvas_rect);
        paint_perspective_overlay(&painter, &view, w, h, &session.params, session.drag_mode, &tokens)
    };

    // 2. Draw compact native floating HUD strip at bottom-center of canvas_rect.
    let (hud_rect, hud_hovered, hud_action) = {
        let Some(session) = app.camera_3d.as_mut() else { return };
        show_hud(&ctx, canvas_rect, session, &tokens)
    };
    if hud_action != HudAction::None {
        action = hud_action;
    }

    // 3. Process direct viewport orbit / Shift-drag roll / corner-handle roll (excluding HUD rect).
    if action == HudAction::None
        && let Some(session) = app.camera_3d.as_mut()
    {
        if let Some(r) = hud_rect {
            session.last_hud_rect = Some(r);
            if r.width() > 100.0 && r.height() > 24.0 {
                session.hud_size = r.size();
            }
        }
        handle_viewport_drag(&ctx, canvas_rect, hud_rect, hud_hovered, &screen_corners, session);
    }

    match action {
        HudAction::None => {}
        HudAction::Reset => reset(app),
        HudAction::Cancel => cancel(app),
        HudAction::Commit => commit(app),
    }
}

/// Paint the thin vanishing-grid, outer projected quad, horizon line, and 4 square corner handles.
fn paint_perspective_overlay(
    painter: &egui::Painter,
    view: &craft::behavior::CanvasView,
    w: f64,
    h: f64,
    params: &Camera3DParams,
    drag_mode: DragMode,
    tokens: &Tokens,
) -> Option<[Pos2; 4]> {
    let hom = params.homography(w, h)?;
    let corners_doc = params.projected_corners(w, h)?;
    let to_scr = |x: f64, y: f64| view.to_screen(Point::new(x, y));

    // Thin 4x4 internal perspective grid.
    let grid_stroke = Stroke::new(0.75, tokens.text_dim.gamma_multiply(0.30));
    const GRID_DIVS: usize = 4;
    for i in 1..GRID_DIVS {
        let t = i as f64 / GRID_DIVS as f64;
        let x = w * t;
        if hom.w(x, 0.0) > 0.05 && hom.w(x, h) > 0.05 {
            let (ax, ay) = hom.apply(x, 0.0);
            let (bx, by) = hom.apply(x, h);
            painter.line_segment([to_scr(ax, ay), to_scr(bx, by)], grid_stroke);
        }
        let y = h * t;
        if hom.w(0.0, y) > 0.05 && hom.w(w, y) > 0.05 {
            let (ax, ay) = hom.apply(0.0, y);
            let (bx, by) = hom.apply(w, y);
            painter.line_segment([to_scr(ax, ay), to_scr(bx, by)], grid_stroke);
        }
    }

    // Subtle vanishing / horizon line clipped to an expanded viewport box in document coords.
    let tl_doc = view.to_doc(view.rect.min);
    let br_doc = view.to_doc(view.rect.max);
    let min_x = tl_doc.x.min(br_doc.x);
    let max_x = tl_doc.x.max(br_doc.x);
    let min_y = tl_doc.y.min(br_doc.y);
    let max_y = tl_doc.y.max(br_doc.y);
    if let Some(([hx0, hy0], [hx1, hy1])) = params.horizon_segment(w, h, [min_x, min_y, max_x, max_y]) {
        let p0 = to_scr(hx0, hy0);
        let p1 = to_scr(hx1, hy1);
        painter.line_segment([p0, p1], Stroke::new(1.0, tokens.accent.gamma_multiply(0.45)));
        let mid = pos2((p0.x + p1.x) * 0.5, (p0.y + p1.y) * 0.5);
        if view.rect.shrink(24.0).contains(mid) {
            let galley = painter.layout_no_wrap(tl!("Horizon").to_owned(), FontId::monospace(10.0), tokens.text_dim);
            painter.galley(mid + vec2(6.0, -14.0), galley, tokens.text_dim);
        }
    }

    // Projected outer quad border.
    let screen_corners = [
        to_scr(corners_doc[0][0], corners_doc[0][1]),
        to_scr(corners_doc[1][0], corners_doc[1][1]),
        to_scr(corners_doc[2][0], corners_doc[2][1]),
        to_scr(corners_doc[3][0], corners_doc[3][1]),
    ];
    let quad_stroke = Stroke::new(1.0, tokens.accent.gamma_multiply(0.80));
    for i in 0..4 {
        painter.line_segment([screen_corners[i], screen_corners[(i + 1) % 4]], quad_stroke);
    }

    // Crisp 6x6 square corner handles.
    let pointer = painter.ctx().input(|i| i.pointer.latest_pos());
    for (idx, corner) in screen_corners.iter().enumerate() {
        let active = drag_mode == DragMode::Corner(idx) || pointer.is_some_and(|p| p.distance(*corner) <= 10.0);
        let fill = if active { tokens.accent } else { tokens.card };
        let handle = EguiRect::from_center_size(*corner, vec2(6.5, 6.5));
        painter.rect(handle, 1.0, fill, Stroke::new(1.25, tokens.accent), StrokeKind::Outside);
    }

    Some(screen_corners)
}

/// Handle direct viewport drag for orbit (Pitch/Yaw) and roll (Shift-drag or corner handles).
fn handle_viewport_drag(
    ctx: &egui::Context,
    canvas_rect: EguiRect,
    hud_rect: Option<EguiRect>,
    hud_hovered: bool,
    screen_corners: &Option<[Pos2; 4]>,
    session: &mut Camera3DSession,
) {
    let (pointer_pos, primary_pressed, primary_down, modifiers) =
        ctx.input(|i| (i.pointer.latest_pos(), i.pointer.primary_pressed(), i.pointer.primary_down(), i.modifiers));

    let projected_center = screen_corners.map_or(canvas_rect.center(), |c| {
        pos2((c[0].x + c[1].x + c[2].x + c[3].x) * 0.25, (c[0].y + c[1].y + c[2].y + c[3].y) * 0.25)
    });

    // Start a drag when primary is pressed over the canvas outside the HUD.
    if session.drag_mode == DragMode::None {
        if let Some(pos) = pointer_pos {
            let in_hud = hud_hovered || hud_rect.is_some_and(|r| r.contains(pos));
            if canvas_rect.contains(pos) && !in_hud && !egui::Popup::is_any_open(ctx) {
                let near_corner = screen_corners.and_then(|corners| {
                    corners
                        .iter()
                        .enumerate()
                        .filter_map(|(i, c)| {
                            let d = pos.distance(*c);
                            (d <= 12.0).then_some((i, d))
                        })
                        .min_by(|a, b| a.1.total_cmp(&b.1))
                        .map(|(i, _)| i)
                });
                if near_corner.is_some() {
                    ctx.set_cursor_icon(CursorIcon::PointingHand);
                } else {
                    ctx.set_cursor_icon(CursorIcon::Grab);
                }
                if primary_pressed {
                    session.drag_start_pos = pos;
                    session.drag_start_params = session.params;
                    session.drag_start_angle = f64::from(pos.y - projected_center.y).atan2(f64::from(pos.x - projected_center.x));
                    session.drag_mode = if let Some(idx) = near_corner {
                        DragMode::Corner(idx)
                    } else if modifiers.shift {
                        DragMode::Roll
                    } else {
                        DragMode::Orbit
                    };
                    session.dragging = true;
                    ctx.request_repaint();
                }
            }
        }
        return;
    }

    // End drag when mouse button releases; trigger crisp settled redraw.
    if !primary_down {
        session.drag_mode = DragMode::None;
        session.dragging = false;
        session.clear_cache();
        ctx.request_repaint();
        return;
    }

    ctx.set_cursor_icon(CursorIcon::Grabbing);
    let Some(pos) = pointer_pos else { return };
    let prev = session.params;
    match session.drag_mode {
        DragMode::None => {}
        DragMode::Orbit => {
            if modifiers.shift {
                let ang = f64::from(pos.y - projected_center.y).atan2(f64::from(pos.x - projected_center.x));
                let delta_deg = normalize_angle_deg((ang - session.drag_start_angle).to_degrees());
                session.params.roll_deg = (session.drag_start_params.roll_deg + delta_deg).clamp(ROLL_RANGE.0, ROLL_RANGE.1);
            } else {
                let dx = f64::from(pos.x - session.drag_start_pos.x);
                let dy = f64::from(pos.y - session.drag_start_pos.y);
                session.params.yaw_deg = (session.drag_start_params.yaw_deg + dx * 0.25).clamp(YAW_RANGE.0, YAW_RANGE.1);
                session.params.pitch_deg = (session.drag_start_params.pitch_deg + dy * 0.25).clamp(PITCH_RANGE.0, PITCH_RANGE.1);
            }
        }
        DragMode::Roll | DragMode::Corner(_) => {
            let ang = f64::from(pos.y - projected_center.y).atan2(f64::from(pos.x - projected_center.x));
            let delta_deg = normalize_angle_deg((ang - session.drag_start_angle).to_degrees());
            session.params.roll_deg = (session.drag_start_params.roll_deg + delta_deg).clamp(ROLL_RANGE.0, ROLL_RANGE.1);
        }
    }
    if session.params != prev {
        session.clear_cache();
        ctx.request_repaint();
    }
}

fn normalize_angle_deg(mut deg: f64) -> f64 {
    while deg > 180.0 {
        deg -= 360.0;
    }
    while deg < -180.0 {
        deg += 360.0;
    }
    deg
}

fn preset_matches(a: &Camera3DParams, b: &Camera3DParams) -> bool {
    (a.pitch_deg - b.pitch_deg).abs() < 0.05
        && (a.yaw_deg - b.yaw_deg).abs() < 0.05
        && (a.roll_deg - b.roll_deg).abs() < 0.05
        && (a.focal_length_mm - b.focal_length_mm).abs() < 0.05
        && (a.distance - b.distance).abs() < 0.005
        && (a.shift_x - b.shift_x).abs() < 0.005
        && (a.shift_y - b.shift_y).abs() < 0.005
        && a.shadow_lift == b.shadow_lift
}

/// Compact native `craft-ui` number scrubber with built-in label scrubbing and popup slider.
fn compact_number(ui: &mut egui::Ui, label: &str, value: f64, range: RangeInclusive<f64>, step: f64, decimals: usize, unit: &'static str) -> Option<f64> {
    Field::new(label.to_owned())
        .show(ui, |ui, _| {
            let mut field = NumberField::new(label.to_owned(), Bind::given(Some(value)))
                .range(range.clone())
                .step(step)
                .commit_decimals(decimals)
                .popup_slider(range.clone());
            if !unit.is_empty() {
                field = field.unit(unit);
            }
            field.show(ui).edit.value().copied().flatten()
        })
        .inner
        .flatten()
}

/// Render the compact native CoCut-styled floating HUD strip anchored at bottom-center of `canvas_rect`.
fn show_hud(ctx: &egui::Context, canvas_rect: EguiRect, session: &mut Camera3DSession, tokens: &Tokens) -> (Option<EguiRect>, bool, HudAction) {
    let hud_w = session.hud_size.x.clamp(320.0, (canvas_rect.width() - 20.0).max(320.0));
    let hud_h = session.hud_size.y.clamp(68.0, (canvas_rect.height() - 20.0).max(68.0));
    let min_x = canvas_rect.left() + 8.0;
    let max_x = (canvas_rect.right() - hud_w - 8.0).max(min_x);
    let min_y = canvas_rect.top() + 8.0;
    let max_y = (canvas_rect.bottom() - hud_h - 12.0).max(min_y);
    let hud_pos = pos2((canvas_rect.center().x - hud_w * 0.5).clamp(min_x, max_x), max_y);

    let mut action = HudAction::None;
    let mut changed = false;

    let response = egui::Window::new(tl!("3D Camera"))
        .id(Id::unique("photocraft.camera-3d-hud"))
        .order(Order::Foreground)
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .fixed_pos(hud_pos)
        .frame(
            egui::Frame::window(&ctx.global_style())
                .fill(tokens.card)
                .stroke(Stroke::new(1.0, tokens.card_border))
                .inner_margin(Margin::symmetric(10, 7)),
        )
        .show(ctx, |ui| {
            let max_hud_w = (canvas_rect.width() - 36.0).max(300.0);
            ui.set_max_width(max_hud_w);

            // Row 1: Presets, Shadow Lift toggle, and Reset / Cancel / Apply.
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                ui.colored_label(tokens.text_dim, tl!("3D Camera"));
                Divider::vertical().show(ui);

                for preset in Camera3DPreset::ALL {
                    let active = preset_matches(&session.params, &preset.params());
                    let btn = ToggleButton::new(preset.label().to_owned(), Bind::given(active)).show(ui);
                    if btn.value().is_some() {
                        session.params = preset.params();
                        changed = true;
                    }
                }

                Divider::vertical().show(ui);
                let before_shadow = session.params.shadow_lift;
                Checkbox::new(Bind::bound(&mut session.params.shadow_lift)).label(tl!("Shadow Lift").to_owned()).show(ui);
                if session.params.shadow_lift != before_shadow {
                    changed = true;
                }

                Divider::vertical().show(ui);
                if Button::new(tl!("Reset")).variant(Variant::SECONDARY).show(ui).clicked() {
                    action = HudAction::Reset;
                }
                if Button::new(tl!("Cancel")).variant(Variant::GHOST).show(ui).clicked() {
                    action = HudAction::Cancel;
                }
                if Button::new(tl!("Apply")).show(ui).clicked() {
                    action = HudAction::Commit;
                }
            });

            ui.add_space(5.0);

            // Row 2: Precision camera parameters + live FOV° readout.
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
                if let Some(v) = compact_number(ui, tl!("Pitch"), session.params.pitch_deg, PITCH_RANGE.0..=PITCH_RANGE.1, 0.5, 1, "°") {
                    session.params.pitch_deg = v.clamp(PITCH_RANGE.0, PITCH_RANGE.1);
                    changed = true;
                }
                if let Some(v) = compact_number(ui, tl!("Yaw"), session.params.yaw_deg, YAW_RANGE.0..=YAW_RANGE.1, 0.5, 1, "°") {
                    session.params.yaw_deg = v.clamp(YAW_RANGE.0, YAW_RANGE.1);
                    changed = true;
                }
                if let Some(v) = compact_number(ui, tl!("Roll"), session.params.roll_deg, ROLL_RANGE.0..=ROLL_RANGE.1, 0.5, 1, "°") {
                    session.params.roll_deg = v.clamp(ROLL_RANGE.0, ROLL_RANGE.1);
                    changed = true;
                }
                if let Some(v) = compact_number(ui, tl!("Focal"), session.params.focal_length_mm, FOCAL_RANGE_MM.0..=FOCAL_RANGE_MM.1, 1.0, 0, "mm") {
                    session.params.focal_length_mm = v.clamp(FOCAL_RANGE_MM.0, FOCAL_RANGE_MM.1);
                    changed = true;
                }
                let fov_text = format!("FOV {:.1}°", session.params.fov_deg());
                ui.label(egui::RichText::new(fov_text).font(FontId::monospace(11.0)).color(tokens.text_dim));

                if let Some(v) = compact_number(ui, tl!("Depth"), session.params.distance, DISTANCE_RANGE.0..=DISTANCE_RANGE.1, 0.05, 2, "×") {
                    session.params.distance = v.clamp(DISTANCE_RANGE.0, DISTANCE_RANGE.1);
                    changed = true;
                }
                if let Some(v) = compact_number(ui, tl!("Shift X"), session.params.shift_x, SHIFT_RANGE.0..=SHIFT_RANGE.1, 0.01, 2, "") {
                    session.params.shift_x = v.clamp(SHIFT_RANGE.0, SHIFT_RANGE.1);
                    changed = true;
                }
                if let Some(v) = compact_number(ui, tl!("Shift Y"), session.params.shift_y, SHIFT_RANGE.0..=SHIFT_RANGE.1, 0.01, 2, "") {
                    session.params.shift_y = v.clamp(SHIFT_RANGE.0, SHIFT_RANGE.1);
                    changed = true;
                }
            });
        });

    if changed {
        session.clear_cache();
        ctx.request_repaint();
    }

    match response {
        Some(inner) => (Some(inner.response.rect), inner.response.hovered(), action),
        None => (None, false, action),
    }
}
