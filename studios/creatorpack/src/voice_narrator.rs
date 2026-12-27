//! Voice & Narrator Studio — broadcast DSP voice chains (`CinemaTrailer`,
//! `IntimatePodcast`, `VintageRadio`, `DocumentaryNarrator`, `CrispExplainer`)
//! plus script-line timing calculator and breath/room-tone pacing builder.

use serde::{Deserialize, Serialize};

/// Signature broadcast voice processing presets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VoicePreset {
    CinemaTrailer,
    #[default]
    IntimatePodcast,
    VintageRadio,
    DocumentaryNarrator,
    CrispExplainer,
}

impl VoicePreset {
    /// Human-readable display title.
    pub const fn label(self) -> &'static str {
        match self {
            Self::CinemaTrailer => "Cinema Trailer",
            Self::IntimatePodcast => "Intimate Podcast",
            Self::VintageRadio => "Vintage Radio",
            Self::DocumentaryNarrator => "Documentary Narrator",
            Self::CrispExplainer => "Crisp Explainer",
        }
    }

    /// Canonical list of all 5 voice chain presets.
    pub const fn all() -> [Self; 5] {
        [
            Self::CinemaTrailer,
            Self::IntimatePodcast,
            Self::VintageRadio,
            Self::DocumentaryNarrator,
            Self::CrispExplainer,
        ]
    }
}

/// Tunable DSP parameters defining a broadcast voice chain.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct VoiceChainParams {
    pub highpass_hz: f32,
    pub lowpass_hz: f32,
    pub warmth_db: f32,
    pub presence_hz: f32,
    pub presence_db: f32,
    pub comp_threshold_db: f32,
    pub comp_ratio: f32,
    pub saturation: f32,
    pub room_tone_db: f32,
    pub output_gain_db: f32,
}

/// Build the calibrated DSP chain parameters for a given `VoicePreset`.
pub const fn preset_params(preset: VoicePreset) -> VoiceChainParams {
    match preset {
        VoicePreset::CinemaTrailer => VoiceChainParams {
            highpass_hz: 65.0,
            lowpass_hz: 11_500.0,
            warmth_db: 5.5,
            presence_hz: 2_800.0,
            presence_db: 3.0,
            comp_threshold_db: -20.0,
            comp_ratio: 4.5,
            saturation: 0.34,
            room_tone_db: -52.0,
            output_gain_db: 2.5,
        },
        VoicePreset::IntimatePodcast => VoiceChainParams {
            highpass_hz: 80.0,
            lowpass_hz: 14_000.0,
            warmth_db: 3.0,
            presence_hz: 3_600.0,
            presence_db: 2.5,
            comp_threshold_db: -18.0,
            comp_ratio: 3.2,
            saturation: 0.14,
            room_tone_db: -58.0,
            output_gain_db: 1.5,
        },
        VoicePreset::VintageRadio => VoiceChainParams {
            highpass_hz: 280.0,
            lowpass_hz: 3_400.0,
            warmth_db: -1.5,
            presence_hz: 1_550.0,
            presence_db: 4.8,
            comp_threshold_db: -22.0,
            comp_ratio: 6.0,
            saturation: 0.52,
            room_tone_db: -44.0,
            output_gain_db: 2.0,
        },
        VoicePreset::DocumentaryNarrator => VoiceChainParams {
            highpass_hz: 70.0,
            lowpass_hz: 13_000.0,
            warmth_db: 3.8,
            presence_hz: 3_200.0,
            presence_db: 2.0,
            comp_threshold_db: -17.0,
            comp_ratio: 2.8,
            saturation: 0.18,
            room_tone_db: -56.0,
            output_gain_db: 1.8,
        },
        VoicePreset::CrispExplainer => VoiceChainParams {
            highpass_hz: 105.0,
            lowpass_hz: 16_000.0,
            warmth_db: 0.8,
            presence_hz: 4_500.0,
            presence_db: 3.8,
            comp_threshold_db: -16.0,
            comp_ratio: 3.5,
            saturation: 0.10,
            room_tone_db: -62.0,
            output_gain_db: 2.0,
        },
    }
}

/// Processed audio summary returned by `process_voice_chain`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VoiceProcessReport {
    pub sample_rate: u32,
    pub sample_count: usize,
    pub peak_before: f32,
    pub peak_after: f32,
    pub rms_before: f32,
    pub rms_after: f32,
    pub preset: VoicePreset,
}

/// Timing breakdown for one narrated script line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScriptLineTiming {
    pub index: usize,
    pub text: String,
    pub word_count: usize,
    pub start_sec: f32,
    pub end_sec: f32,
    pub speech_sec: f32,
    pub breath_before_sec: f32,
    pub pause_after_sec: f32,
    pub emphasis_note: String,
}

/// Deterministic breath / room-tone bed span inserted between lines.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoomToneSpan {
    pub start_sec: f32,
    pub end_sec: f32,
    pub level_db: f32,
    pub is_breath: bool,
}

/// Complete narrator pacing plan produced from a raw script.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VoicePlan {
    pub preset: VoicePreset,
    pub wpm: f32,
    pub total_duration_sec: f32,
    pub lines: Vec<ScriptLineTiming>,
    pub room_tone_segments: Vec<RoomToneSpan>,
}

#[derive(Clone, Copy)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    fn highpass(sr: f32, freq: f32, q: f32) -> Self {
        let w0 = std::f32::consts::TAU * freq.clamp(20.0, sr * 0.45) / sr;
        let alpha = w0.sin() / (2.0 * q.max(0.2));
        let cos_w0 = w0.cos();
        let a0 = 1.0 + alpha;
        Self::new((1.0 + cos_w0) * 0.5 / a0, -(1.0 + cos_w0) / a0, (1.0 + cos_w0) * 0.5 / a0, -2.0 * cos_w0 / a0, (1.0 - alpha) / a0)
    }

    fn lowpass(sr: f32, freq: f32, q: f32) -> Self {
        let w0 = std::f32::consts::TAU * freq.clamp(120.0, sr * 0.48) / sr;
        let alpha = w0.sin() / (2.0 * q.max(0.2));
        let cos_w0 = w0.cos();
        let a0 = 1.0 + alpha;
        Self::new((1.0 - cos_w0) * 0.5 / a0, (1.0 - cos_w0) / a0, (1.0 - cos_w0) * 0.5 / a0, -2.0 * cos_w0 / a0, (1.0 - alpha) / a0)
    }

    fn peaking(sr: f32, freq: f32, q: f32, gain_db: f32) -> Self {
        let a = 10.0f32.powf(gain_db / 40.0);
        let w0 = std::f32::consts::TAU * freq.clamp(40.0, sr * 0.45) / sr;
        let alpha = w0.sin() / (2.0 * q.max(0.2));
        let cos_w0 = w0.cos();
        let a0 = 1.0 + alpha / a;
        Self::new(
            (1.0 + alpha * a) / a0,
            (-2.0 * cos_w0) / a0,
            (1.0 - alpha * a) / a0,
            (-2.0 * cos_w0) / a0,
            (1.0 - alpha / a) / a0,
        )
    }

    const fn new(b0: f32, b1: f32, b2: f32, a1: f32, a2: f32) -> Self {
        Self { b0, b1, b2, a1, a2, z1: 0.0, z2: 0.0 }
    }

    #[inline]
    fn tick(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        if y.is_finite() { y } else { 0.0 }
    }
}

/// Apply one of the 5 broadcast voice DSP presets to a mono `f32` PCM buffer.
pub fn process_voice_chain(samples: &[f32], sample_rate: u32, preset: VoicePreset) -> (Vec<f32>, VoiceProcessReport) {
    let params = preset_params(preset);
    let out = process_voice_chain_custom(samples, sample_rate, &params);
    let (peak_before, rms_before) = measure_levels(samples);
    let (peak_after, rms_after) = measure_levels(&out);
    let report = VoiceProcessReport {
        sample_rate: sample_rate.max(8_000),
        sample_count: out.len(),
        peak_before,
        peak_after,
        rms_before,
        rms_after,
        preset,
    };
    (out, report)
}

/// Apply custom voice chain DSP parameters to mono PCM samples (peak-safe limiter).
pub fn process_voice_chain_custom(samples: &[f32], sample_rate: u32, params: &VoiceChainParams) -> Vec<f32> {
    let sr = sample_rate.max(8_000) as f32;
    let mut hp = Biquad::highpass(sr, params.highpass_hz, 0.707);
    let mut lp = Biquad::lowpass(sr, params.lowpass_hz, 0.707);
    let mut warmth = Biquad::peaking(sr, 185.0, 0.9, params.warmth_db);
    let mut presence = Biquad::peaking(sr, params.presence_hz, 1.1, params.presence_db);
    let threshold = db_to_lin(params.comp_threshold_db);
    let ratio = params.comp_ratio.max(1.0);
    let makeup = db_to_lin(params.output_gain_db);
    let room_amp = db_to_lin(params.room_tone_db);
    let sat_drive = 1.0 + params.saturation.clamp(0.0, 1.5) * 2.2;
    let mut env = 0.0f32;
    let mut noise_state = 0x51A7_C0DEu32;
    let mut out = Vec::with_capacity(samples.len());

    for &raw in samples {
        let s = if raw.is_finite() { raw } else { 0.0 };
        let filtered = presence.tick(warmth.tick(lp.tick(hp.tick(s))));
        let level = filtered.abs();
        let coeff = if level > env { 0.015 } else { 0.0012 };
        env += (level - env) * coeff;
        let gain = if env > threshold {
            let over = env / threshold.max(1e-5);
            over.powf((1.0 / ratio) - 1.0)
        } else {
            1.0
        };
        let shaped = (filtered * gain * sat_drive).tanh() / sat_drive.tanh().max(0.2);
        noise_state = noise_state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let grain = ((noise_state >> 16) as f32 / 32768.0 - 1.0) * room_amp;
        out.push((shaped * makeup + grain).clamp(-0.98, 0.98));
    }
    out
}

/// Calculate word-aware narration line timings, breath pauses, and room-tone pacing spans.
pub fn calculate_script_timing(script: &str, preset: VoicePreset, target_wpm: f32) -> VoicePlan {
    let default_wpm = match preset {
        VoicePreset::CinemaTrailer => 118.0,
        VoicePreset::DocumentaryNarrator => 136.0,
        VoicePreset::IntimatePodcast => 152.0,
        VoicePreset::VintageRadio => 162.0,
        VoicePreset::CrispExplainer => 168.0,
    };
    let wpm = if target_wpm > 60.0 { target_wpm.clamp(75.0, 260.0) } else { default_wpm };
    let sec_per_word = 60.0 / wpm;
    let room_db = preset_params(preset).room_tone_db;
    let mut cursor = 0.2f32;
    let mut lines = Vec::new();
    let mut room_tone_segments = vec![RoomToneSpan { start_sec: 0.0, end_sec: 0.2, level_db: room_db, is_breath: false }];

    for (idx, raw_line) in script.lines().map(str::trim).filter(|l| !l.is_empty()).enumerate() {
        let word_count = raw_line.split_whitespace().count();
        let breath_before = if idx > 0 && word_count >= 7 { 0.28 } else { 0.0 };
        if breath_before > 0.0 {
            room_tone_segments.push(RoomToneSpan {
                start_sec: cursor,
                end_sec: cursor + breath_before,
                level_db: room_db + 8.0,
                is_breath: true,
            });
            cursor += breath_before;
        }
        let speech_sec = (word_count as f32 * sec_per_word).max(0.45);
        let pause_after = punctuation_pause(raw_line, preset);
        let start_sec = cursor;
        let end_sec = cursor + speech_sec;
        lines.push(ScriptLineTiming {
            index: idx,
            text: raw_line.to_string(),
            word_count,
            start_sec,
            end_sec,
            speech_sec,
            breath_before_sec: breath_before,
            pause_after_sec: pause_after,
            emphasis_note: line_emphasis_note(raw_line),
        });
        cursor = end_sec;
        room_tone_segments.push(RoomToneSpan {
            start_sec: cursor,
            end_sec: cursor + pause_after,
            level_db: room_db,
            is_breath: false,
        });
        cursor += pause_after;
    }

    VoicePlan { preset, wpm, total_duration_sec: cursor, lines, room_tone_segments }
}

fn punctuation_pause(line: &str, preset: VoicePreset) -> f32 {
    let base = if line.ends_with('?') || line.ends_with('!') {
        0.65
    } else if line.ends_with("...") {
        0.95
    } else if line.ends_with('.') {
        0.48
    } else {
        0.32
    };
    if matches!(preset, VoicePreset::CinemaTrailer) { base * 1.35 } else { base }
}

fn line_emphasis_note(line: &str) -> String {
    if line.ends_with('?') {
        "lift pitch on closing word".into()
    } else if line.ends_with('!') {
        "punch final consonant cleanly".into()
    } else if line.contains("...") {
        "hold tension through silence".into()
    } else {
        "steady chest resonance".into()
    }
}

fn measure_levels(samples: &[f32]) -> (f32, f32) {
    if samples.is_empty() {
        return (0.0, 0.0);
    }
    let mut peak = 0.0f32;
    let mut sq_sum = 0.0f64;
    for &s in samples {
        let a = s.abs();
        peak = peak.max(a);
        sq_sum += f64::from(s) * f64::from(s);
    }
    (peak, (sq_sum / samples.len() as f64).sqrt() as f32)
}

#[inline]
fn db_to_lin(db: f32) -> f32 {
    10.0f32.powf(db / 20.0)
}
