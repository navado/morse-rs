//! Keyboard / straight-key click audio (S1k test signals).
//!
//! A key-down is bounded by two broadband transients: a press click at the
//! start of each mark and a release click at its end. There is no carrier.
//! Each of the two sounds has its own spectral colour (a few damped
//! resonances plus a short noise burst), drawn once per recording ("per
//! key"), and every event varies that colour a little ("per event").
//! Optional mechanical bounce adds a weaker second click a few ms later, and
//! an optional room tail adds exponentially decaying noise after each click.

use std::f64::consts::PI;

use morse_core::KeySpan;
use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};
use rand_distr::{Distribution, Normal};
use serde::{Deserialize, Serialize};

use crate::channel::ChannelParams;
use crate::error::SynthError;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TapParams {
    /// Peak amplitude of a press click, 0..=1. The SNR of a taps case is
    /// `20 log10(amplitude / noise_std)` (click peak against white noise).
    pub amplitude: f32,
    /// Level of the release click relative to the press click, dB.
    pub release_rel_db: f32,
    /// Range of the resonance decay times, ms.
    pub decay_ms: (f32, f32),
    /// Per-event variation of frequencies, decays and gains (fraction, 1 sd).
    pub event_var: f32,
    /// Probability that a click bounces (a second, weaker click 1-4 ms later).
    pub bounce_prob: f32,
    /// Room tail RT60, s (0 = no tail).
    pub reverb_rt60_s: f32,
    /// Energy of the room tail relative to the click energy, dB.
    pub reverb_db: f32,
    pub seed: u64,
}

impl Default for TapParams {
    fn default() -> Self {
        Self { amplitude: 0.5, release_rel_db: -3.0, decay_ms: (1.0, 4.0), event_var: 0.15, bounce_prob: 0.3, reverb_rt60_s: 0.0, reverb_db: -12.0, seed: 0 }
    }
}

/// The colour of one key sound.
#[derive(Debug, Clone)]
struct Colour {
    /// (frequency Hz, decay s, gain)
    modes: Vec<(f64, f64, f64)>,
    burst_decay_s: f64,
    burst_gain: f64,
    /// One-pole low-pass coefficient for the noise burst (0 = white).
    burst_lp: f64,
}

fn colour(rng: &mut StdRng, p: &TapParams, sr: u32) -> Colour {
    let (lo, hi) = (300f64.ln(), (0.42 * sr as f64).ln());
    let (d0, d1) = (p.decay_ms.0.min(p.decay_ms.1) as f64 * 1e-3, p.decay_ms.0.max(p.decay_ms.1) as f64 * 1e-3);
    let n = rng.random_range(2..=4);
    Colour {
        modes: (0..n).map(|_| (rng.random_range(lo..hi).exp(), rng.random_range(d0..=d1), rng.random_range(0.3..1.0))).collect(),
        burst_decay_s: rng.random_range(0.2e-3..0.8e-3),
        burst_gain: rng.random_range(0.3..1.0),
        burst_lp: rng.random_range(0.0..0.7),
    }
}

/// One click waveform (peak 1) with the colour varied for this event.
fn click(c: &Colour, var: f64, sr: u32, rng: &mut StdRng) -> Vec<f32> {
    let srf = sr as f64;
    let nrm = Normal::new(0.0, var.max(0.0)).expect("finite");
    let vary = |x: f64, rng: &mut StdRng| x * (1.0 + nrm.sample(rng)).clamp(0.5, 1.5);
    let modes: Vec<(f64, f64, f64, f64)> = c.modes.iter().map(|&(f, d, g)| (vary(f, rng).min(0.45 * srf), vary(d, rng), vary(g, rng), rng.random_range(0.0..2.0 * PI))).collect();
    let bd = vary(c.burst_decay_s, rng);
    let bg = vary(c.burst_gain, rng);
    let longest = modes.iter().map(|m| m.1).fold(bd, f64::max);
    let n = (6.0 * longest * srf).ceil() as usize + 1;
    let mut lp = 0.0f64;
    let mut out: Vec<f32> = (0..n)
        .map(|i| {
            let t = i as f64 / srf;
            let mut v: f64 = modes.iter().map(|&(f, d, g, ph)| g * (-t / d).exp() * (2.0 * PI * f * t + ph).sin()).sum();
            lp = c.burst_lp * lp + (1.0 - c.burst_lp) * rng.random_range(-1.0..1.0);
            v += bg * (-t / bd).exp() * lp;
            v as f32
        })
        .collect();
    let peak = out.iter().fold(0.0f32, |m, v| m.max(v.abs())).max(1e-9);
    out.iter_mut().for_each(|v| *v /= peak);
    out
}

fn add_at(x: &mut [f32], at: usize, w: &[f32], gain: f32) {
    for (v, s) in x.iter_mut().skip(at).zip(w) {
        *v += gain * s;
    }
}

/// The tap SNR (click peak over full-band noise std) on the tone path's
/// scale: peak power `A^2 / 2` over the noise power in `SNR_REF_BW_HZ`
/// (500 Hz), as `ChannelParams::snr_db` is defined for a tone of peak `A`.
/// At 16 kHz this adds 9.0 dB, at 8 kHz 6.0 dB.
pub fn taps_snr_ref_db(snr_peak_db: f32, sr: u32) -> f32 {
    snr_peak_db - 10.0 * 2f32.log10() + 10.0 * (sr as f32 / 2.0 / crate::channel::SNR_REF_BW_HZ as f32).log10()
}

/// Click times (press, release) of each mark, relative to the timeline start.
pub fn tap_events(spans: &[KeySpan]) -> Vec<(f64, bool)> {
    spans.iter().filter(|s| s.on).flat_map(|s| [(s.start_s, true), (s.start_s + s.dur_s, false)]).collect()
}

/// Render `spans` as key clicks plus white noise at `ch.snr_db` (click peak
/// over noise std). Output length is `lead + timeline + lead` seconds; if the
/// mix would clip, the whole signal is scaled to peak at 0.99.
pub fn render_taps(spans: &[KeySpan], p: &TapParams, ch: &ChannelParams, sr: u32, lead_s: f32) -> Result<Vec<f32>, SynthError> {
    if !(4000..=192_000).contains(&sr) {
        return Err(SynthError::InvalidParam(format!("sample rate {sr}")));
    }
    if !(0.0..=1.0).contains(&p.amplitude) || p.amplitude <= 0.0 {
        return Err(SynthError::InvalidParam(format!("amplitude {} outside (0, 1]", p.amplitude)));
    }
    if !(0.05..=50.0).contains(&p.decay_ms.0) || !(0.05..=50.0).contains(&p.decay_ms.1) {
        return Err(SynthError::InvalidParam("decay_ms outside 0.05..=50".into()));
    }
    if !(0.0..=1.0).contains(&p.bounce_prob) || !(0.0..=0.5).contains(&p.event_var) || !(0.0..=2.0).contains(&p.reverb_rt60_s) {
        return Err(SynthError::InvalidParam("bounce_prob 0..=1, event_var 0..=0.5, reverb_rt60_s 0..=2".into()));
    }
    let srf = sr as f64;
    let end = spans.last().map(|s| s.start_s + s.dur_s).unwrap_or(0.0);
    let lead = lead_s.max(0.0) as f64;
    let n = ((2.0 * lead + end) * srf).round() as usize;
    let mut x = vec![0.0f32; n];
    let mut rng = StdRng::seed_from_u64(p.seed);
    let press = colour(&mut rng, p, sr);
    let release = colour(&mut rng, p, sr);
    let rel_gain = 10f32.powf(p.release_rel_db / 20.0);
    let rt = p.reverb_rt60_s as f64;
    let tail_gain = 10f64.powf(p.reverb_db as f64 / 20.0);
    for (t, is_press) in tap_events(spans) {
        let at = ((lead + t) * srf).round() as usize;
        let (c, g) = if is_press { (&press, p.amplitude) } else { (&release, p.amplitude * rel_gain) };
        let level = g * 10f32.powf(rng.random_range(-1.0..1.0) * p.event_var * 6.0 / 20.0);
        let w = click(c, p.event_var as f64, sr, &mut rng);
        add_at(&mut x, at, &w, level);
        if rng.random::<f32>() < p.bounce_prob {
            let d = (rng.random_range(1e-3..4e-3) * srf) as usize;
            let w2 = click(c, p.event_var as f64, sr, &mut rng);
            add_at(&mut x, at + d, &w2, level * rng.random_range(0.2..0.5));
        }
        if rt > 0.0 {
            // diffuse tail: low-passed noise decaying 60 dB over rt60, with
            // energy tied to the click energy
            let e_click: f64 = w.iter().map(|v| (v * level) as f64 * (v * level) as f64).sum();
            let len = (rt * srf) as usize;
            let k = 6.9 / (rt * srf);
            let e_shape = 1.0 / (1.0 - (-2.0 * k).exp());
            let a0 = tail_gain * (e_click / e_shape).sqrt() * 3f64.sqrt();
            let mut lp = 0.0f64;
            let start = at + (1e-3 * srf) as usize;
            for (i, v) in x.iter_mut().skip(start).take(len).enumerate() {
                lp = 0.6 * lp + 0.4 * rng.random_range(-1.0..1.0);
                *v += (a0 * (-k * i as f64).exp() * lp * 2.0) as f32;
            }
        }
    }
    if let Some(snr) = ch.snr_db {
        if !(-20.0..=60.0).contains(&snr) {
            return Err(SynthError::InvalidParam(format!("snr_db {snr} outside -20..=60")));
        }
        let sd = p.amplitude as f64 / 10f64.powf(snr as f64 / 20.0);
        let normal = Normal::new(0.0, sd).expect("finite");
        let mut nrng = StdRng::seed_from_u64(ch.seed);
        for v in x.iter_mut() {
            *v += normal.sample(&mut nrng) as f32;
        }
    }
    let peak = x.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    if peak > 1.0 {
        let g = 0.99 / peak;
        x.iter_mut().for_each(|v| *v *= g);
    }
    Ok(x)
}
