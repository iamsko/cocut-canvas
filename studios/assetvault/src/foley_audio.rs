//! Pure-Rust 48 kHz procedural Foley stem synthesizer and 16-bit RIFF WAV encoder.

use serde::{Deserialize, Serialize};

use crate::catalog::VaultError;

pub const SAMPLE_RATE_48K: u32 = 48_000;

/// Built-in Foley stem presets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FoleyPreset {
    WhooshCrisp,
    RiserTension,
    SubDrop,
    ShutterTick,
}

impl FoleyPreset {
    pub fn from_asset_id(id: &str) -> Result<Self, VaultError> {
        match id {
            "foley.whoosh_crisp" => Ok(Self::WhooshCrisp),
            "foley.riser_tension" => Ok(Self::RiserTension),
            "foley.sub_drop" => Ok(Self::SubDrop),
            "foley.shutter_tick" => Ok(Self::ShutterTick),
            other => Err(VaultError::UnsupportedOutput(other.into(), "wav_48k".into())),
        }
    }
}

/// Synthesize a normalized 48 kHz mono `f32` PCM buffer in `-0.92..=0.92`.
pub fn generate_foley_stem(preset: FoleyPreset, seed: u64, duration_secs: f32) -> Vec<f32> {
    let dur = duration_secs.clamp(0.05, 6.0);
    let len = (dur * SAMPLE_RATE_48K as f32).round() as usize;
    let mut rng = seed.max(1);
    let mut samples = Vec::with_capacity(len);
    match preset {
        FoleyPreset::WhooshCrisp => synth_whoosh(&mut samples, len, &mut rng),
        FoleyPreset::RiserTension => synth_riser(&mut samples, len, &mut rng),
        FoleyPreset::SubDrop => synth_sub_drop(&mut samples, len),
        FoleyPreset::ShutterTick => synth_shutter(&mut samples, len, &mut rng),
    }
    normalize_peak(&mut samples, 0.90);
    samples
}

fn synth_whoosh(out: &mut Vec<f32>, len: usize, rng: &mut u64) {
    let mut lp = 0.0f32;
    let mut hp = 0.0f32;
    for i in 0..len {
        let u = i as f32 / len.max(1) as f32;
        let env = (u * std::f32::consts::PI).sin().powf(1.8);
        let cutoff = 0.03 + 0.34 * (u * std::f32::consts::PI).sin();
        let n = next_white(rng);
        lp += cutoff * (n - lp);
        hp = 0.85 * (hp + lp - n * 0.15);
        out.push(hp * env);
    }
}

fn synth_riser(out: &mut Vec<f32>, len: usize, rng: &mut u64) {
    let mut phase = 0.0f32;
    let mut lp = 0.0f32;
    for i in 0..len {
        let u = i as f32 / len.max(1) as f32;
        let freq = 110.0 * (2.0f32).powf(u * 2.8);
        phase += freq / SAMPLE_RATE_48K as f32;
        let tone = (phase * std::f32::consts::TAU).sin() * 0.45
            + (phase * 2.0 * std::f32::consts::TAU).sin() * 0.25;
        let cutoff = 0.02 + u * u * 0.38;
        lp += cutoff * (next_white(rng) - lp);
        let env = u.powf(1.4) * (1.0 - (u - 0.97).max(0.0) / 0.03).clamp(0.0, 1.0);
        out.push((tone + lp * 0.65) * env);
    }
}

fn synth_sub_drop(out: &mut Vec<f32>, len: usize) {
    let mut phase = 0.0f32;
    for i in 0..len {
        let u = i as f32 / len.max(1) as f32;
        let freq = 32.0 + 118.0 * (-u * 5.2).exp();
        phase += freq / SAMPLE_RATE_48K as f32;
        let raw = (phase * std::f32::consts::TAU).sin();
        let sat = (raw * 1.35).tanh();
        let env = (1.0 - (-u * 120.0).exp()) * (-u * 2.8).exp();
        out.push(sat * env);
    }
}

fn synth_shutter(out: &mut Vec<f32>, len: usize, rng: &mut u64) {
    for i in 0..len {
        let t = i as f32 / SAMPLE_RATE_48K as f32;
        let click1 = (t * 2_400.0 * std::f32::consts::TAU).sin() * (-t * 140.0).exp();
        let t2 = (t - 0.018).max(0.0);
        let click2 = if t >= 0.018 {
            next_white(rng) * (-t2 * 220.0).exp() * 0.7
        } else {
            0.0
        };
        out.push(click1 + click2);
    }
}

fn next_white(state: &mut u64) -> f32 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    ((x as f64 / u64::MAX as f64) * 2.0 - 1.0) as f32
}

fn normalize_peak(samples: &mut [f32], target: f32) {
    let peak = samples.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
    if peak > 1e-5 {
        let gain = target / peak;
        for s in samples.iter_mut() {
            *s *= gain;
        }
    }
}

/// Encode mono `f32` PCM samples into a standard 16-bit PCM RIFF WAV byte buffer.
pub fn encode_wav_16bit_mono(samples: &[f32], sample_rate: u32) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let riff_size = 36u32.saturating_add(data_bytes);
    let mut buf = Vec::with_capacity(44 + samples.len() * 2);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&riff_size.to_le_bytes());
    buf.extend_from_slice(b"WAVE");
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16u32.to_le_bytes()); // PCM fmt chunk size
    buf.extend_from_slice(&1u16.to_le_bytes()); // PCM format = 1
    buf.extend_from_slice(&1u16.to_le_bytes()); // mono
    buf.extend_from_slice(&sample_rate.to_le_bytes());
    let byte_rate = sample_rate * 2;
    buf.extend_from_slice(&byte_rate.to_le_bytes());
    buf.extend_from_slice(&2u16.to_le_bytes()); // block align
    buf.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        let q = (s.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
        buf.extend_from_slice(&q.to_le_bytes());
    }
    buf
}
