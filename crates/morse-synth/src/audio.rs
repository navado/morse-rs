use std::f64::consts::PI;
use std::path::Path;

use morse_core::KeySpan;
use serde::{Deserialize, Serialize};

use crate::channel::{apply_channel, ChannelParams};
use crate::error::SynthError;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToneParams {
    pub freq_hz: f32,
    /// Peak amplitude of the tone, 0..=1.
    pub amplitude: f32,
    /// Raised-cosine edge length.
    pub rise_s: f32,
    /// Linear carrier drift.
    pub drift_hz_per_s: f32,
}

impl Default for ToneParams {
    fn default() -> Self {
        Self { freq_hz: 700.0, amplitude: 0.5, rise_s: 0.005, drift_hz_per_s: 0.0 }
    }
}

/// Edge length actually used: never longer than a quarter of the shortest mark.
pub fn effective_rise(rise_s: f32, spans: &[KeySpan]) -> f32 {
    let shortest = spans.iter().filter(|s| s.on).map(|s| s.dur_s).fold(f64::INFINITY, f64::min);
    if shortest.is_finite() {
        rise_s.min((shortest / 4.0) as f32)
    } else {
        rise_s
    }
}

/// Keyed tone envelope (0..=1) for `spans`, offset by `lead_s`, `n` samples long.
pub(crate) fn envelope(spans: &[KeySpan], rise_s: f32, sr: u32, lead_s: f64, n: usize) -> Vec<f32> {
    let mut env = vec![0.0f32; n];
    let srf = sr as f64;
    let r = rise_s as f64;
    for s in spans.iter().filter(|s| s.on) {
        let a = lead_s + s.start_s;
        let b = a + s.dur_s;
        let i0 = (a * srf).ceil() as usize;
        let i1 = ((b * srf).ceil() as usize).min(n);
        for (i, e) in env.iter_mut().enumerate().take(i1).skip(i0) {
            let t = i as f64 / srf;
            let edge = ((t - a).min(b - t) / r).clamp(0.0, 1.0);
            *e = (0.5 - 0.5 * (PI * edge).cos()) as f32;
        }
    }
    env
}

/// Phase-continuous tone with optional linear drift, multiplied by `env`.
pub(crate) fn oscillate(env: &[f32], tone: &ToneParams, sr: u32, t0: f64) -> Vec<f32> {
    oscillate_iq(env, tone, sr, t0, false).0
}

/// `oscillate`, and with `quadrature` also the same tone shifted by 90
/// degrees (cosine), for a complex channel gain (flat fading).
pub(crate) fn oscillate_iq(env: &[f32], tone: &ToneParams, sr: u32, t0: f64, quadrature: bool) -> (Vec<f32>, Vec<f32>) {
    let mut phase = 0.0f64;
    let srf = sr as f64;
    let mut q = Vec::with_capacity(if quadrature { env.len() } else { 0 });
    let i = env
        .iter()
        .enumerate()
        .map(|(i, &e)| {
            let f = tone.freq_hz as f64 + tone.drift_hz_per_s as f64 * (t0 + i as f64 / srf);
            phase = (phase + 2.0 * PI * f / srf) % (2.0 * PI);
            let a = tone.amplitude as f64 * e as f64;
            if quadrature {
                q.push((a * phase.cos()) as f32);
            }
            (a * phase.sin()) as f32
        })
        .collect();
    (i, q)
}

pub(crate) fn validate_tone(tone: &ToneParams, sr: u32) -> Result<(), SynthError> {
    let nyq = 0.45 * sr as f32;
    if !(100.0..=nyq).contains(&tone.freq_hz) {
        return Err(SynthError::InvalidParam(format!("freq_hz {} outside 100..={nyq}", tone.freq_hz)));
    }
    if !(0.0..=1.0).contains(&tone.amplitude) {
        return Err(SynthError::InvalidParam(format!("amplitude {} outside 0..=1", tone.amplitude)));
    }
    if !(0.0..=0.05).contains(&tone.rise_s) {
        return Err(SynthError::InvalidParam(format!("rise_s {} outside 0..=0.05", tone.rise_s)));
    }
    Ok(())
}

/// Render keyed tone plus channel impairments. Output length is
/// `lead + timeline + lead` seconds. If the mix would clip, the whole signal
/// is scaled down so it peaks at 0.99 (SNR is preserved).
pub fn render_audio(spans: &[KeySpan], tone: &ToneParams, ch: &ChannelParams, sr: u32, lead_s: f32) -> Result<Vec<f32>, SynthError> {
    if !(4000..=192_000).contains(&sr) {
        return Err(SynthError::InvalidParam(format!("sample rate {sr}")));
    }
    validate_tone(tone, sr)?;
    let end = spans.last().map(|s| s.start_s + s.dur_s).unwrap_or(0.0);
    let lead = lead_s.max(0.0) as f64;
    let n = ((2.0 * lead + end) * sr as f64).round() as usize;
    let rise = effective_rise(tone.rise_s, spans);
    let env = envelope(spans, rise, sr, lead, n);
    let (mut x, q) = oscillate_iq(&env, tone, sr, 0.0, ch.flat_fading.is_some());
    apply_channel(&mut x, &q, tone, ch, sr, lead)?;
    let peak = x.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    if peak > 1.0 {
        let g = 0.99 / peak;
        x.iter_mut().for_each(|v| *v *= g);
    }
    Ok(x)
}

/// Write mono 16-bit PCM WAV.
pub fn write_wav(path: &Path, samples: &[f32], sr: u32) -> Result<(), SynthError> {
    let spec = hound::WavSpec { channels: 1, sample_rate: sr, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(path, spec)?;
    for &s in samples {
        w.write_sample((s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16)?;
    }
    w.finalize()?;
    Ok(())
}
