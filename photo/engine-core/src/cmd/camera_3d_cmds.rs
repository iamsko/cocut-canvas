//! 3D Perspective Camera transform commands (`camera.perspective` and `layer.perspective3d`).
//!
//! Applies an exact 3D camera rotation + pinhole perspective projection homography
//! ([`photocraft_algo::camera_3d`]) to the active or specified layer with full Undo support.

use photocraft_algo::camera_3d::{Camera3DParams, Camera3DPreset, warp_surface_3d};
use photocraft_doc::{Document, Layer, LayerContent};
use photocraft_geom::{Interpolation, Rect};
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::commands::{CommandSpec, layer_param};
use crate::{EngineError, Result, Session};

pub const CAMERA_PERSPECTIVE: &str = "camera.perspective";
pub const LAYER_PERSPECTIVE_3D: &str = "layer.perspective3d";

const PARAMS_DOC: &str = r#"{"pitch":deg=0,"yaw":deg=0,"roll":deg=0,"focalLength":mm=50,"distance":n=1,"shiftX":n=0,"shiftY":n=0,"shadowLift":bool=false,"preset":"flat|dramaticLowAngle|topDownIsometric|heroTilt|dutchAngle"?,"layer":id?} → {ok,layer,fovDeg,corners,params}"#;

fn enabled(s: &Session) -> std::result::Result<(), String> {
    let st = s.active().ok_or("no document open")?;
    let id = st.active_layer.ok_or("no active layer")?;
    let layer = st.doc.layer(id).ok_or("no active layer")?;
    if layer.locks.all || layer.locks.pixels {
        return Err("the target layer is locked".into());
    }
    Ok(())
}

/// Parse [`Camera3DParams`] from JSON command parameters (applying optional `"preset"` first).
pub fn parse_params(cmd: &str, p: &Value) -> Result<Camera3DParams> {
    let mut out = if let Some(preset_name) = p.get("preset").and_then(Value::as_str) {
        Camera3DPreset::from_id(preset_name)
            .ok_or_else(|| EngineError::BadParams { cmd: cmd.into(), msg: format!("unknown camera preset `{preset_name}`") })?
            .params()
    } else {
        Camera3DParams::default()
    };
    if let Some(v) = p.get("pitch").and_then(Value::as_f64) {
        out.pitch_deg = v;
    }
    if let Some(v) = p.get("yaw").and_then(Value::as_f64) {
        out.yaw_deg = v;
    }
    if let Some(v) = p.get("roll").and_then(Value::as_f64) {
        out.roll_deg = v;
    }
    if let Some(v) = p.get("focalLength").and_then(Value::as_f64) {
        out.focal_length_mm = v;
    }
    if let Some(v) = p.get("distance").and_then(Value::as_f64) {
        out.distance = v;
    }
    if let Some(v) = p.get("shiftX").and_then(Value::as_f64) {
        out.shift_x = v;
    }
    if let Some(v) = p.get("shiftY").and_then(Value::as_f64) {
        out.shift_y = v;
    }
    if let Some(v) = p.get("shadowLift").and_then(Value::as_bool) {
        out.shadow_lift = v;
    }
    Ok(out.clamped())
}

/// Serialize [`Camera3DParams`] into the JSON parameter object format accepted by `camera.perspective`.
pub fn params_to_json(p: &Camera3DParams) -> Value {
    json!({
        "pitch": p.pitch_deg,
        "yaw": p.yaw_deg,
        "roll": p.roll_deg,
        "focalLength": p.focal_length_mm,
        "distance": p.distance,
        "shiftX": p.shift_x,
        "shiftY": p.shift_y,
        "shadowLift": p.shadow_lift,
    })
}

/// Extract or rasterize a layer's pixels at `canvas` into a [`Surface`] for 3D warping.
pub fn source_surface_for_layer(doc: &Document, layer: &Layer, canvas: Rect) -> Surface {
    if let LayerContent::Raster(surface) = &layer.content {
        return surface.clone();
    }
    let buf = photocraft_compose::render_layer_in(doc, layer, canvas);
    let fmt = doc.pixel_format();
    let ch = fmt.channels();
    let w = canvas.width() as usize;
    let h = canvas.height() as usize;
    let mut data = vec![0.0f32; w * h * ch];
    let mut px_buf = vec![0.0f32; ch];
    for (idx, rgba) in buf.px.iter().enumerate() {
        photocraft_raster::from_rgba_into(&fmt, *rgba, &mut px_buf);
        let base = idx * ch;
        if let Some(dst) = data.get_mut(base..base + ch) {
            dst.copy_from_slice(&px_buf);
        }
    }
    let mut surface = Surface::new(fmt);
    surface.write_region(canvas, &data);
    surface
}

fn run_camera_3d(s: &mut Session, cmd: &str, p: &Value) -> Result<Value> {
    let params = parse_params(cmd, p)?;
    let target = layer_param(s, p)?;
    let (canvas, w_f, h_f) = {
        let st = s.active().ok_or(EngineError::NoDocument)?;
        let bounds = st.doc.bounds();
        (bounds, f64::from(bounds.width().max(1)), f64::from(bounds.height().max(1)))
    };
    let corners = params
        .projected_corners(w_f, h_f)
        .ok_or_else(|| EngineError::BadParams { cmd: cmd.into(), msg: "camera angle clips behind the lens plane".into() })?;

    if params.is_identity() {
        return Ok(json!({
            "ok": true,
            "layer": target.0,
            "fovDeg": params.fov_deg(),
            "corners": corners,
            "params": params_to_json(&params),
        }));
    }

    let (warped_pixels, warped_mask) = {
        let st = s.active().ok_or(EngineError::NoDocument)?;
        let layer = st.doc.layer(target).ok_or_else(|| EngineError::NoLayer(target))?;
        if layer.locks.all || layer.locks.pixels {
            return Err(EngineError::Other("the target layer is locked".into()));
        }
        let src = source_surface_for_layer(&st.doc, layer, canvas);
        let warped = warp_surface_3d(&src, canvas, canvas, &params, Interpolation::Bicubic).map_err(|err| EngineError::Other(err.to_string()))?;
        let mask = if let Some(m) = layer.mask.as_ref().filter(|m| m.linked) {
            let no_shadow = Camera3DParams { shadow_lift: false, ..params };
            Some(warp_surface_3d(&m.surface, canvas, canvas, &no_shadow, Interpolation::Bicubic).map_err(|err| EngineError::Other(err.to_string()))?)
        } else {
            None
        };
        (warped, mask)
    };

    s.edit("3D Perspective Camera", |doc, active| {
        let layer = doc.layer_mut(target).ok_or(EngineError::NoLayer(target))?;
        layer.content = LayerContent::Raster(warped_pixels);
        layer.locks.transparency = false;
        layer.locks.position = false;
        if let (Some(mask), Some(warped_m)) = (layer.mask.as_mut(), warped_mask) {
            mask.surface = warped_m;
        }
        *active = Some(target);
        Ok(())
    })?;

    Ok(json!({
        "ok": true,
        "layer": target.0,
        "fovDeg": params.fov_deg(),
        "corners": corners,
        "params": params_to_json(&params),
    }))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: CAMERA_PERSPECTIVE,
            label: "3D Perspective Camera…",
            menu: &["Edit", "Transform"],
            shortcut: None,
            params: PARAMS_DOC,
            enabled,
            run: |s, p| run_camera_3d(s, CAMERA_PERSPECTIVE, p),
            journal: true,
        },
        CommandSpec {
            id: LAYER_PERSPECTIVE_3D,
            label: "3D Perspective Layer…",
            menu: &[],
            shortcut: None,
            params: PARAMS_DOC,
            enabled,
            run: |s, p| run_camera_3d(s, LAYER_PERSPECTIVE_3D, p),
            journal: true,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_color::{Color, ColorMode, SampleType};
    use photocraft_doc::Size;

    #[test]
    fn camera_perspective_command_is_registered_and_warps_with_undo() {
        let _ = crate::install();
        let specs = crate::command_specs();
        assert!(specs.iter().any(|s| s.id == CAMERA_PERSPECTIVE));
        assert!(specs.iter().any(|s| s.id == LAYER_PERSPECTIVE_3D));

        let mut session = Session::new();
        let doc = Document::with_background("CameraTest", Size::new(64, 64), ColorMode::Rgb, SampleType::U8, Color::rgb(1.0, 0.25, 0.1));
        let layer_id = doc.layers[0].id;
        session.add_document(doc, None);
        if let Some(st) = session.active_mut()
            && let Some(layer) = std::sync::Arc::make_mut(st.doc_mut()).layer_mut(layer_id)
        {
            layer.locks = Default::default();
        }

        let res = session.execute(CAMERA_PERSPECTIVE, json!({"pitch": 28.0, "yaw": -14.0, "focalLength": 24.0, "distance": 1.25}));
        assert!(res.is_ok(), "execute failed: {res:?}");
        if let Ok(reply) = res {
            assert_eq!(reply["ok"], true);
            assert!(reply["fovDeg"].as_f64().is_some_and(|f| f > 70.0));
            assert!(reply["corners"].as_array().is_some_and(|c| c.len() == 4));
        }

        // Corner pixel became transparent due to perspective foreshortening; undo restores opaque corner.
        let corner_after = session.active().and_then(|st| st.doc.layer(layer_id)).and_then(|l| l.surface()).map(|s| s.rgba(0, 0)[3]);
        assert!(corner_after.is_some_and(|a| a < 0.05), "expected transparent corner after warp, got {corner_after:?}");

        assert!(session.undo());
        let corner_undone = session.active().and_then(|st| st.doc.layer(layer_id)).and_then(|l| l.surface()).map(|s| s.rgba(0, 0)[3]);
        assert!(corner_undone.is_some_and(|a| a > 0.95), "expected opaque corner after undo, got {corner_undone:?}");
    }

    #[test]
    fn layer_perspective3d_alias_accepts_presets() {
        let _ = crate::install();
        let mut session = Session::new();
        let mut doc = Document::new("PresetTest", Size::new(48, 48), ColorMode::Rgb, SampleType::U8);
        let mut layer = Layer::raster("Photo", doc.pixel_format());
        if let Some(s) = layer.surface_mut() {
            s.fill_rect(doc.bounds(), &[0.1, 0.5, 0.9, 1.0]);
        }
        doc.layers.push(layer);
        session.add_document(doc, None);

        let res = session.execute(LAYER_PERSPECTIVE_3D, json!({"preset": "heroTilt"}));
        assert!(res.is_ok(), "preset execute failed: {res:?}");
    }
}
