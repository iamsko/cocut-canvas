//! Music Video & Lyric Visualizer — band-energy reactive radial/bar/waveform
//! RGBA visualizers, beat-locked kinetic lyric choreography, and bass-transient
//! camera micro-impulse.

use serde::{Deserialize, Serialize};

use crate::canvas::{RectF, RgbaImage, lerp_rgb};

/// Visual mode for audio-reactive rendering.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VizStyle {
    #[default]
    RadialRing,
    SpectrumBars,
    MirroredWaveform,
    DualPulse,
}

/// Timed lyric cue for kinetic choreography.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LyricCue {
    pub start_sec: f32,
    pub end_sec: f32,
    pub text: String,
    #[serde(default)]
    pub energy_accent: bool,
}

/// 16-band spectrum and beat transient frame.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpectrumFrame {
    pub bands: [f32; 16],
    pub bass_energy: f32,
    pub mid_energy: f32,
    pub high_energy: f32,
    pub beat_phase: f32,
    pub is_beat: bool,
}

impl Default for SpectrumFrame {
    fn default() -> Self {
        let mut bands = [0.0f32; 16];
        for (i, b) in bands.iter_mut().enumerate() {
            *b = (0.28 + (i as f32 * 0.55).sin().abs() * 0.62).clamp(0.0, 1.0);
        }
        Self { bands, bass_energy: 0.72, mid_energy: 0.54, high_energy: 0.36, beat_phase: 0.15, is_beat: true }
    }
}

/// Bass-transient camera micro-impulse transform.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraImpulse {
    pub offset_x_px: f32,
    pub offset_y_px: f32,
    pub zoom_scale: f32,
    pub roll_deg: f32,
    pub flash_alpha: f32,
}

/// Beat-locked choreographed state for the currently active lyric line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChoreographedLyric {
    pub text: String,
    pub progress_01: f32,
    pub scale: f32,
    pub y_offset_px: f32,
    pub glow_intensity: f32,
}

/// Render specification for a music visualizer frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MusicVizSpec {
    pub width: u32,
    pub height: u32,
    pub style: VizStyle,
    pub time_sec: f32,
    pub accent_rgb: [u8; 3],
    pub secondary_rgb: [u8; 3],
    pub bg_rgb: [u8; 3],
    pub frame: SpectrumFrame,
    pub waveform: Vec<f32>,
    pub lyrics: Vec<LyricCue>,
}

impl Default for MusicVizSpec {
    fn default() -> Self {
        let waveform: Vec<f32> = (0..128)
            .map(|i| {
                let x = i as f32 * 0.22;
                (x.sin() * 0.62 + (x * 2.3).cos() * 0.28).clamp(-1.0, 1.0)
            })
            .collect();
        Self {
            width: 560,
            height: 320,
            style: VizStyle::RadialRing,
            time_sec: 1.25,
            accent_rgb: [0x4C, 0x9E, 0xFF],
            secondary_rgb: [0xE6, 0x8A, 0x45],
            bg_rgb: [0x0C, 0x0E, 0x14],
            frame: SpectrumFrame::default(),
            waveform,
            lyrics: vec![LyricCue { start_sec: 0.0, end_sec: 4.0, text: "CHASING THE HORIZON".into(), energy_accent: true }],
        }
    }
}

const BAND_FREQS_HZ: [f32; 16] = [
    45.0, 70.0, 105.0, 155.0, 225.0, 325.0, 470.0, 680.0,
    980.0, 1_400.0, 2_000.0, 2_850.0, 4_100.0, 5_900.0, 8_400.0, 12_000.0,
];

/// Compute 16 log-spaced band energies and detect bass-transient beats via Goertzel DFT.
pub fn analyze_audio_spectrum(samples: &[f32], sample_rate: u32, prev_bass_energy: f32) -> SpectrumFrame {
    if samples.is_empty() {
        return SpectrumFrame { bands: [0.0; 16], bass_energy: 0.0, mid_energy: 0.0, high_energy: 0.0, beat_phase: 0.0, is_beat: false };
    }
    let sr = sample_rate.max(8_000) as f32;
    let window_len = samples.len().min(1024);
    let slice = &samples[..window_len];
    let mut bands = [0.0f32; 16];
    for (i, &freq) in BAND_FREQS_HZ.iter().enumerate() {
        let mag = goertzel_magnitude(slice, sr, freq.min(sr * 0.46));
        bands[i] = (mag * 3.2).clamp(0.0, 1.0);
    }
    let bass = (bands[0] + bands[1] + bands[2] + bands[3]) * 0.25;
    let mid = (bands[4] + bands[5] + bands[6] + bands[7] + bands[8] + bands[9]) / 6.0;
    let high = (bands[10] + bands[11] + bands[12] + bands[13] + bands[14] + bands[15]) / 6.0;
    let delta = bass - prev_bass_energy;
    let is_beat = bass > 0.28 && delta > 0.09;
    SpectrumFrame {
        bands,
        bass_energy: bass.clamp(0.0, 1.0),
        mid_energy: mid.clamp(0.0, 1.0),
        high_energy: high.clamp(0.0, 1.0),
        beat_phase: (bass * 1.35).fract(),
        is_beat,
    }
}

fn goertzel_magnitude(samples: &[f32], sample_rate: f32, target_hz: f32) -> f32 {
    let n = samples.len().max(1);
    let w = std::f32::consts::TAU * target_hz / sample_rate;
    let coeff = 2.0 * w.cos();
    let mut s1 = 0.0f32;
    let mut s2 = 0.0f32;
    for &x in samples {
        let s0 = if x.is_finite() { x } else { 0.0 } + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    let power = (s1 * s1 + s2 * s2 - coeff * s1 * s2).max(0.0);
    power.sqrt() / (n as f32 * 0.5).max(1.0)
}

/// Compute subtle bass-transient camera micro-impulse for kinetic punch.
pub fn compute_camera_impulse(frame: &SpectrumFrame, time_sec: f32) -> CameraImpulse {
    let punch = if frame.is_beat { frame.bass_energy } else { frame.bass_energy * 0.35 };
    let osc_x = (time_sec * 17.3).sin();
    let osc_y = (time_sec * 23.1).cos();
    CameraImpulse {
        offset_x_px: osc_x * punch * 7.5,
        offset_y_px: osc_y * punch * 5.0,
        zoom_scale: 1.0 + punch * 0.055,
        roll_deg: osc_x * punch * 1.6,
        flash_alpha: if frame.is_beat { (punch * 0.22).clamp(0.0, 0.25) } else { 0.0 },
    }
}

/// Resolve the active lyric cue and compute beat-locked scale/motion choreography.
pub fn choreograph_lyric(lyrics: &[LyricCue], time_sec: f32, frame: &SpectrumFrame) -> Option<ChoreographedLyric> {
    let cue = lyrics.iter().find(|l| time_sec >= l.start_sec && time_sec <= l.end_sec)?;
    let dur = (cue.end_sec - cue.start_sec).max(0.1);
    let progress = ((time_sec - cue.start_sec) / dur).clamp(0.0, 1.0);
    let entry = (progress * 5.0).min(1.0);
    let ease = 1.0 - (1.0 - entry).powi(3);
    let beat_pop = if frame.is_beat || cue.energy_accent { frame.bass_energy * 0.14 } else { 0.0 };
    Some(ChoreographedLyric {
        text: cue.text.clone(),
        progress_01: progress,
        scale: 0.92 + ease * 0.08 + beat_pop,
        y_offset_px: (1.0 - ease) * 14.0 - frame.bass_energy * 4.0,
        glow_intensity: (0.25 + frame.mid_energy * 0.55 + beat_pop).clamp(0.0, 1.0),
    })
}

/// Render an RGBA frame of the music video & lyric visualizer.
pub fn render_music_viz(spec: &MusicVizSpec) -> RgbaImage {
    let mut img = RgbaImage::filled(spec.width, spec.height, [spec.bg_rgb[0], spec.bg_rgb[1], spec.bg_rgb[2], 255]);
    let impulse = compute_camera_impulse(&spec.frame, spec.time_sec);
    let top_bg = lerp_rgb(spec.bg_rgb, spec.accent_rgb, 0.08 + spec.frame.bass_energy * 0.08);
    img.fill_vertical_gradient(top_bg, spec.bg_rgb);

    match spec.style {
        VizStyle::RadialRing => draw_radial_ring(&mut img, spec, impulse),
        VizStyle::SpectrumBars => draw_spectrum_bars(&mut img, spec, impulse),
        VizStyle::MirroredWaveform => draw_mirrored_waveform(&mut img, spec, impulse),
        VizStyle::DualPulse => {
            draw_radial_ring(&mut img, spec, impulse);
            draw_mirrored_waveform(&mut img, spec, impulse);
        }
    }

    if let Some(lyric) = choreograph_lyric(&spec.lyrics, spec.time_sec, &spec.frame) {
        let scale = if lyric.scale > 1.08 { 2 } else { 1 };
        let text_w = (lyric.text.chars().count() as i32) * 6 * scale;
        let x = ((img.width as i32 - text_w) / 2).max(12);
        let y = (img.height as f32 * 0.80 + lyric.y_offset_px) as i32;
        img.fill_round_rect(RectF::new((x - 14) as f32, (y - 8) as f32, (text_w + 28) as f32, (12 * scale + 12) as f32), 10.0, [0, 0, 0, 128]);
        img.draw_text(x, y, &lyric.text, scale, [246, 248, 255, 255]);
    }
    img
}

fn draw_radial_ring(img: &mut RgbaImage, spec: &MusicVizSpec, impulse: CameraImpulse) {
    let cx = img.width as f32 * 0.5 + impulse.offset_x_px;
    let cy = img.height as f32 * 0.45 + impulse.offset_y_px;
    let base_r = (img.width.min(img.height) as f32 * 0.20) * impulse.zoom_scale;
    img.fill_circle(cx, cy, base_r * 0.92, [spec.accent_rgb[0], spec.accent_rgb[1], spec.accent_rgb[2], 32]);
    let rays = 32usize;
    for i in 0..rays {
        let angle = (i as f32 / rays as f32) * std::f32::consts::TAU + spec.time_sec * 0.35;
        let energy = spec.frame.bands[i % 16];
        let len = base_r + 12.0 + energy * (img.height as f32 * 0.22);
        let p0 = [cx + angle.cos() * base_r, cy + angle.sin() * base_r];
        let p1 = [cx + angle.cos() * len, cy + angle.sin() * len];
        let rgb = lerp_rgb(spec.accent_rgb, spec.secondary_rgb, i as f32 / rays as f32);
        img.draw_line(p0, p1, 4.0, [rgb[0], rgb[1], rgb[2], 240]);
    }
}

fn draw_spectrum_bars(img: &mut RgbaImage, spec: &MusicVizSpec, impulse: CameraImpulse) {
    let pad = 34.0;
    let avail_w = (img.width as f32 - pad * 2.0).max(80.0);
    let slot = avail_w / 16.0;
    let bar_w = (slot * 0.68).max(4.0);
    let base_y = img.height as f32 * 0.72 + impulse.offset_y_px;
    let max_h = img.height as f32 * 0.52;
    for (i, &val) in spec.frame.bands.iter().enumerate() {
        let bh = (val.clamp(0.05, 1.0) * max_h * impulse.zoom_scale).max(6.0);
        let x = pad + i as f32 * slot + impulse.offset_x_px * 0.4;
        let rgb = lerp_rgb(spec.accent_rgb, spec.secondary_rgb, i as f32 / 15.0);
        img.fill_round_rect(RectF::new(x, base_y - bh, bar_w, bh), 4.0, [rgb[0], rgb[1], rgb[2], 235]);
        img.fill_round_rect(RectF::new(x, base_y - bh - 5.0, bar_w, 3.0), 1.5, [250, 252, 255, 220]);
    }
}

fn draw_mirrored_waveform(img: &mut RgbaImage, spec: &MusicVizSpec, impulse: CameraImpulse) {
    if spec.waveform.is_empty() {
        return;
    }
    let cy = img.height as f32 * 0.46 + impulse.offset_y_px;
    let max_amp = img.height as f32 * 0.24 * impulse.zoom_scale;
    let pad = 28.0;
    let step = (img.width as f32 - pad * 2.0) / spec.waveform.len().max(1) as f32;
    for (i, &s) in spec.waveform.iter().enumerate() {
        let x = pad + i as f32 * step;
        let amp = (s.abs().clamp(0.02, 1.0) * max_amp).max(2.0);
        let rgb = lerp_rgb(spec.accent_rgb, spec.secondary_rgb, i as f32 / spec.waveform.len().max(1) as f32);
        img.draw_line([x, cy - amp], [x, cy + amp], (step * 0.58).clamp(1.5, 4.0), [rgb[0], rgb[1], rgb[2], 220]);
    }
}
