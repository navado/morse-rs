use std::f64::consts::PI;

use morse_core::{encode, timeline, EncodeOpts, TimingParams};
use rand::{Rng, SeedableRng};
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
}

pub(crate) fn apply_channel(
    x: &mut [f32],
    tone: &ToneParams,
    ch: &ChannelParams,
    sr: u32,
    lead: f64,
) -> Result<(), SynthError> {
    let srf = sr as f64;
    let mut rng = rand::rngs::StdRng::seed_from_u64(ch.seed);

    if !(0.0..=1.0).contains(&ch.fading_depth) || ch.fading_hz < 0.0 {
        return Err(SynthError::InvalidParam("fading_depth must be 0..=1, fading_hz >= 0".into()));
    }
    if ch.fading_depth > 0.0 {
        let ph = rng.gen::<f64>() * 2.0 * PI;
        for (i, v) in x.iter_mut().enumerate() {
            let s = (2.0 * PI * ch.fading_hz as f64 * i as f64 / srf + ph).sin();
            *v *= (1.0 - ch.fading_depth as f64 * (0.5 + 0.5 * s)) as f32;
        }
    }

    for (k, q) in ch.qrm.iter().enumerate() {
        let qt = ToneParams {
            freq_hz: q.freq_hz,
            amplitude: (tone.amplitude as f64 * 10f64.powf(q.rel_db as f64 / 20.0)).min(1.0) as f32,
            ..*tone
        };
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
            if rng.gen::<f64>() < p {
                level = rng.gen_range(0.3..1.0);
            }
            if level > 1e-4 {
                *v += (level * rng.gen_range(-1.0..1.0)) as f32;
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
    Ok(())
}
