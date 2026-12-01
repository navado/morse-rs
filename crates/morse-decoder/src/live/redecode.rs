//! Window re-decode (batch pipeline over the ring, with token times) and
//! audio/video envelope alignment.

use crate::frontend::{baseband, baseband_tracked, envelope, find_keyed_carrier};
use crate::lookup::Token;
use crate::pipeline::{analyse, non_morse, read_tokens};
use crate::types::{DecoderConfig, Pcm};

/// Text of a re-decoded window, in shared-clock time.
#[derive(Debug, Clone, PartialEq)]
pub struct Redecoded {
    /// Characters and word breaks; times are `t0 + ` stream time.
    pub tokens: Vec<Token>,
    pub carrier_hz: f32,
    pub wpm: f32,
    /// Timing misfit of the analysis (0 = perfect Morse timing).
    pub misfit: f32,
}

/// Batch-decode a window of PCM that starts at shared time `t0` and may
/// continue (the end is open: a character still being sent is left out).
/// `hint_hz` is the carrier the live decoder locked on (none: search). A
/// character cut by the start of the window is dropped. `None` when there is
/// no confident Morse in the window.
pub fn redecode_window(pcm: &Pcm, t0: f64, hint_hz: Option<f32>, cfg: &DecoderConfig) -> Option<Redecoded> {
    if pcm.samples.is_empty() {
        return None;
    }
    let pcm = &*crate::sanitize::tone_pcm(pcm);
    let carrier = match hint_hz {
        Some(f) => f,
        None => find_keyed_carrier(pcm, cfg.min_peak_db).filter(|c| c.present())?.freq_hz,
    };
    let bb = if cfg.track_drift { baseband_tracked(pcm, carrier).0 } else { baseband(pcm, carrier) };
    let a = analyse(&bb, cfg, None, true)?;
    if a.misfit > cfg.max_misfit || (cfg.non_morse_gate && non_morse(&a)) || crate::pipeline::speed_out_of_range(&bb, &a).is_some() {
        return None;
    }
    let cut = a.events.first().filter(|e| e.on).map(|e| e.start_s);
    let mut tokens = read_tokens(&a, cfg, false);
    tokens.retain(|t| cut.is_none_or(|c| (t.start_s - c).abs() > 1e-9));
    let lead = tokens.iter().take_while(|t| t.text == " ").count();
    tokens.drain(..lead);
    while tokens.last().is_some_and(|t| t.text == " ") {
        tokens.pop();
    }
    if tokens.is_empty() {
        return None;
    }
    for t in &mut tokens {
        t.start_s += t0;
        t.end_s += t0;
    }
    Some(Redecoded { tokens, carrier_hz: carrier, wpm: a.est.wpm, misfit: a.misfit })
}

/// Envelope step of the alignment, seconds.
const STEP_S: f64 = 0.01;

/// Keying envelope of a tone at `STEP_S`, normalised to zero mean and unit
/// spread.
fn env_100hz(pcm: &Pcm, freq_hz: f32) -> Vec<f32> {
    let e = envelope(pcm, freq_hz, 0.005);
    let k = ((e.rate_hz as f64 * STEP_S).round() as usize).max(1);
    e.values.chunks(k).map(|c| c.iter().sum::<f32>() / c.len() as f32).collect()
}

/// Lag (seconds, within `max_lag_s`) at which the keying of `v` (starting at
/// shared time `v_t0`, tone `v_hz`) best matches that of `a`: video time =
/// audio time + lag. Returns the lag and the normalised correlation there.
pub fn align_envelopes(a: &Pcm, a_t0: f64, a_hz: f32, v: &Pcm, v_t0: f64, v_hz: f32, max_lag_s: f64) -> Option<(f64, f32)> {
    let ea = env_100hz(a, a_hz);
    let ev = env_100hz(v, v_hz);
    if ea.len() < 100 || ev.len() < 100 {
        return None;
    }
    let off = ((a_t0 - v_t0) / STEP_S).round() as i64; // index in ev of ea[0] at lag 0
    let max = (max_lag_s / STEP_S).round() as i64;
    let corr = |lag: i64| -> Option<f32> {
        let shift = off + lag;
        let k0 = (-shift).max(0);
        let k1 = (ea.len() as i64).min(ev.len() as i64 - shift);
        if k1 - k0 < 100 {
            return None;
        }
        let n = (k1 - k0) as f64;
        let (mut sa, mut sv) = (0.0f64, 0.0f64);
        for k in k0..k1 {
            sa += ea[k as usize] as f64;
            sv += ev[(k + shift) as usize] as f64;
        }
        let (ma, mv) = (sa / n, sv / n);
        let (mut num, mut da, mut dv) = (0.0f64, 0.0f64, 0.0f64);
        for k in k0..k1 {
            let x = ea[k as usize] as f64 - ma;
            let y = ev[(k + shift) as usize] as f64 - mv;
            num += x * y;
            da += x * x;
            dv += y * y;
        }
        (da > 0.0 && dv > 0.0).then(|| (num / (da * dv).sqrt()) as f32)
    };
    let cs: Vec<(i64, f32)> = (-max..=max).filter_map(|l| corr(l).map(|c| (l, c))).collect();
    let &(best, c) = cs.iter().max_by(|x, y| x.1.total_cmp(&y.1))?;
    // parabolic refinement between the neighbouring lags
    let at = |l: i64| cs.iter().find(|x| x.0 == l).map(|x| x.1);
    let frac = match (at(best - 1), at(best + 1)) {
        (Some(l), Some(r)) => {
            let d = l - 2.0 * c + r;
            if d < 0.0 {
                (0.5 * (l - r) / d) as f64
            } else {
                0.0
            }
        }
        _ => 0.0,
    };
    Some(((best as f64 + frac.clamp(-0.5, 0.5)) * STEP_S, c))
}
