use std::f64::consts::PI;

use morse_core::{encode, timeline, EncodeOpts, TimingParams};
use rand::{RngExt, SeedableRng};
use rand_distr::{Distribution, Normal};
use serde::{Deserialize, Serialize};

use crate::audio::{effective_rise, envelope, oscillate, ToneParams};
use crate::error::SynthError;

/// Reference bandwidth for SNR, as is usual for CW.
pub const SNR_REF_BW_HZ: f64 = 500.0;

/// An interfering CW signal keyed with its own text and speed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QrmTone {
    pub freq_hz: f32,
    /// Level relative to the wanted signal, dB.
    pub rel_db: f32,
    pub wpm: f32,
    pub text: String,
}

/// Flat (single-path) fading of the wanted signal with a Gaussian Doppler
/// spectrum, as one path of the Watterson HF channel model: the complex
/// gain is a sum of 24 phasors with random phases and Doppler shifts drawn
/// from N(0, (spread / 2)^2), so its envelope is Rayleigh (or Rician with
/// a steady component) and its mean power 1 (the SNR is the mean SNR).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FlatFading {
    /// Doppler spread (two-sided, 2 sigma), Hz: 0.1 is slow, 1-2 is fast
    /// (disturbed paths, auroral flutter).
    pub doppler_hz: f32,
    /// Rician K factor, dB (steady over scattered power); `None`: Rayleigh.
    pub k_db: Option<f32>,
}

impl Default for FlatFading {
    fn default() -> Self {
        Self { doppler_hz: 0.5, k_db: None }
    }
}

/// Receiver AGC: a peak detector (fast attack, slow release) sets the gain
/// to bring the peaks to `target`, at most `max_gain_db`. In the gaps the
/// gain recovers and the noise floor rises ("pumping").
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Agc {
    pub attack_s: f32,
    pub release_s: f32,
    pub max_gain_db: f32,
    /// Output peak level, 0..=1.
    pub target: f32,
}

impl Default for Agc {
    fn default() -> Self {
        Self { attack_s: 0.002, release_s: 0.25, max_gain_db: 40.0, target: 0.5 }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ChannelParams {
    /// SNR of the wanted tone in a 500 Hz bandwidth. `None` = no noise.
    pub snr_db: Option<f32>,
    /// QSB: gain dips to `1 - depth` at the trough.
    pub fading_depth: f32,
    pub fading_hz: f32,
    pub qrm: Vec<QrmTone>,
    /// Mean number of static crashes per second.
    pub impulse_rate_hz: f32,
    pub seed: u64,
    /// Flat Rayleigh / Rician fading of the wanted signal (applied before
    /// QRM, impulses and noise).
    pub flat_fading: Option<FlatFading>,
    /// Receiver CW filter: a 4-pole band-pass of this -3 dB bandwidth (Hz)
    /// centred on the tone, applied to everything after the noise.
    pub rx_filter_hz: Option<f32>,
    /// Receiver AGC, after the filter.
    pub agc: Option<Agc>,
}

/// Complex gain of `FlatFading` at `n` samples, its own random stream.
fn flat_gain(f: &FlatFading, n: usize, sr: u32, seed: u64) -> Vec<(f32, f32)> {
    const PHASORS: usize = 24;
    let mut rng = rand::rngs::StdRng::seed_from_u64(seed ^ 0xfade_5eed);
    let sd = (f.doppler_hz as f64 / 2.0).max(1e-6);
    let dop = Normal::new(0.0, sd).expect("finite spread");
    let ph: Vec<(f64, f64)> = (0..PHASORS).map(|_| (2.0 * PI * dop.sample(&mut rng), rng.random::<f64>() * 2.0 * PI)).collect();
    let (los, sc) = match f.k_db {
        Some(k) => {
            let k = 10f64.powf(k as f64 / 10.0);
            ((k / (k + 1.0)).sqrt(), (1.0 / (k + 1.0)).sqrt())
        }
        None => (0.0, 1.0),
    };
    let los_ph = rng.random::<f64>() * 2.0 * PI;
    let norm = sc / (PHASORS as f64).sqrt();
    (0..n)
        .map(|i| {
            let t = i as f64 / sr as f64;
            let (mut re, mut im) = (los * los_ph.cos(), los * los_ph.sin());
            for &(w, p) in &ph {
                re += norm * (w * t + p).cos();
                im += norm * (w * t + p).sin();
            }
            (re as f32, im as f32)
        })
        .collect()
}

/// Two identical RBJ band-pass sections (0 dB at the centre) in cascade,
/// each `1 / 0.6436` times as wide, so the pair is `bw_hz` wide at -3 dB.
fn band_pass(x: &mut [f32], centre_hz: f64, bw_hz: f64, sr: u32) {
    let w0 = 2.0 * PI * centre_hz / sr as f64;
    let q = centre_hz / (bw_hz / 0.6436);
    let alpha = w0.sin() / (2.0 * q);
    let a0 = 1.0 + alpha;
    let (b0, b2, a1, a2) = (alpha / a0, -alpha / a0, -2.0 * w0.cos() / a0, (1.0 - alpha) / a0);
    for _ in 0..2 {
        let (mut x1, mut x2, mut y1, mut y2) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
        for v in x.iter_mut() {
            let x0 = *v as f64;
            let y0 = b0 * x0 + b2 * x2 - a1 * y1 - a2 * y2;
            (x2, x1, y2, y1) = (x1, x0, y1, y0);
            *v = y0 as f32;
        }
    }
}

fn agc(x: &mut [f32], a: &Agc, sr: u32) {
    let srf = sr as f64;
    let att = 1.0 - (-1.0 / (a.attack_s.max(1e-5) as f64 * srf)).exp();
    let rel = (-1.0 / (a.release_s.max(1e-4) as f64 * srf)).exp();
    let min_level = a.target as f64 / 10f64.powf(a.max_gain_db as f64 / 20.0);
    let mut level = min_level;
    for v in x.iter_mut() {
        let r = (*v as f64).abs();
        level = if r > level { level + att * (r - level) } else { level * rel };
        *v = (*v as f64 * a.target as f64 / level.max(min_level)) as f32;
    }
}

/// `quad`: the wanted tone shifted by 90 degrees (needed with `flat_fading`).
pub(crate) fn apply_channel(x: &mut [f32], quad: &[f32], tone: &ToneParams, ch: &ChannelParams, sr: u32, lead: f64) -> Result<(), SynthError> {
    let srf = sr as f64;
    let mut rng = rand::rngs::StdRng::seed_from_u64(ch.seed);

    if let Some(f) = &ch.flat_fading {
        if !(f.doppler_hz.is_finite() && (0.0..=50.0).contains(&f.doppler_hz)) || f.k_db.is_some_and(|k| !(-30.0..=40.0).contains(&k)) {
            return Err(SynthError::InvalidParam("flat_fading: doppler_hz must be 0..=50, k_db -30..=40".into()));
        }
        if quad.len() != x.len() {
            return Err(SynthError::InvalidParam("flat_fading needs the quadrature tone".into()));
        }
        for ((v, q), (gr, gi)) in x.iter_mut().zip(quad).zip(flat_gain(f, quad.len(), sr, ch.seed)) {
            *v = gr * *v + gi * q;
        }
    }

    if !(0.0..=1.0).contains(&ch.fading_depth) || ch.fading_hz < 0.0 {
        return Err(SynthError::InvalidParam("fading_depth must be 0..=1, fading_hz >= 0".into()));
    }
    if ch.fading_depth > 0.0 {
        let ph = rng.random::<f64>() * 2.0 * PI;
        for (i, v) in x.iter_mut().enumerate() {
            let s = (2.0 * PI * ch.fading_hz as f64 * i as f64 / srf + ph).sin();
            *v *= (1.0 - ch.fading_depth as f64 * (0.5 + 0.5 * s)) as f32;
        }
    }

    for (k, q) in ch.qrm.iter().enumerate() {
        let qt = ToneParams { freq_hz: q.freq_hz, amplitude: (tone.amplitude as f64 * 10f64.powf(q.rel_db as f64 / 20.0)).min(1.0) as f32, ..*tone };
        crate::audio::validate_tone(&qt, sr)?;
        let p = TimingParams { wpm: q.wpm, seed: ch.seed.wrapping_add(k as u64 + 1), ..Default::default() };
        let spans = timeline(&encode(&q.text, EncodeOpts { skip_unsupported: true })?, &p)?;
        let env = envelope(&spans, effective_rise(qt.rise_s, &spans), sr, lead, x.len());
        for (v, q) in x.iter_mut().zip(oscillate(&env, &qt, sr, 0.0)) {
            *v += q;
        }
    }

    if ch.impulse_rate_hz < 0.0 {
        return Err(SynthError::InvalidParam("impulse_rate_hz must be >= 0".into()));
    }
    if ch.impulse_rate_hz > 0.0 {
        let p = ch.impulse_rate_hz as f64 / srf;
        let decay = (-1.0 / (0.002 * srf)).exp();
        let mut level = 0.0f64;
        for v in x.iter_mut() {
            if rng.random::<f64>() < p {
                level = rng.random_range(0.3..1.0);
            }
            if level > 1e-4 {
                *v += (level * rng.random_range(-1.0..1.0)) as f32;
                level *= decay;
            }
        }
    }

    if let Some(snr) = ch.snr_db {
        if !(-20.0..=60.0).contains(&snr) {
            return Err(SynthError::InvalidParam(format!("snr_db {snr} outside -20..=60")));
        }
        let sig_power = (tone.amplitude as f64).powi(2) / 2.0;
        let var = sig_power / 10f64.powf(snr as f64 / 10.0) * (srf / 2.0) / SNR_REF_BW_HZ;
        let normal = Normal::new(0.0, var.sqrt()).expect("finite variance");
        for v in x.iter_mut() {
            *v += normal.sample(&mut rng) as f32;
        }
    }
    if let Some(bw) = ch.rx_filter_hz {
        if !(bw.is_finite() && bw >= 50.0 && (bw as f64) < 1.5 * tone.freq_hz as f64) {
            return Err(SynthError::InvalidParam(format!("rx_filter_hz {bw} must be at least 50 and below 1.5 times the tone frequency")));
        }
        band_pass(x, tone.freq_hz as f64, bw as f64, sr);
    }
    if let Some(a) = &ch.agc {
        if !(a.target > 0.0 && a.target <= 1.0 && (0.0..=80.0).contains(&a.max_gain_db)) {
            return Err(SynthError::InvalidParam("agc: target must be 0..=1, max_gain_db 0..=80".into()));
        }
        agc(x, a, sr);
    }
    Ok(())
}
