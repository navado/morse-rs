//! Hand-sending styles beyond i.i.d. jitter: bug (semi-automatic key),
//! weighting and slow, correlated speed drift.
//!
//! `apply_fist` rewrites the durations of a key timeline made by
//! `morse_core::timeline` (usually without jitter) and lays the spans out
//! again from t = 0. Elements are recognised from their nominal lengths at
//! `wpm`: marks under two dits are dits, spaces under two dits are element
//! gaps, under five letter gaps, longer ones word gaps.

use morse_core::{dit_s, KeySpan};
use rand::rngs::StdRng;
use rand::SeedableRng;
use rand_distr::{Distribution, Normal};
use serde::{Deserialize, Serialize};

use crate::error::SynthError;

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Fist {
    /// Bug (Vibroplex-style) key: dits come from the pendulum, fast and
    /// regular (`bug_dit_speedup` times the dah speed, 2 % spread, element
    /// gaps after dits as regular); dahs are made by hand, long (3.6 dits
    /// on average) and variable (12 % sd), as are the letter and word gaps
    /// (15 %).
    pub bug: bool,
    /// Speed of the bug's dits over the operator's speed (1.0-1.4; 0 = 1.15).
    pub bug_dit_speedup: f32,
    /// Weighting, in dits: added to every mark and taken from the space
    /// after it (negative: light keying). A space keeps at least 0.3 dit.
    pub weight_dits: f32,
    /// Correlated speed drift: the log of the speed follows an
    /// Ornstein-Uhlenbeck process with this standard deviation (0.1 = the
    /// speed wanders by about 10 %) ...
    pub drift_sd: f32,
    /// ... and this correlation time, seconds (0 = 8 s).
    pub drift_tau_s: f32,
    pub seed: u64,
}

impl Fist {
    pub fn validate(&self) -> Result<(), SynthError> {
        let bad = |m: &str| Err(SynthError::InvalidParam(m.into()));
        if !(self.bug_dit_speedup == 0.0 || (1.0..=1.4).contains(&self.bug_dit_speedup)) {
            return bad("bug_dit_speedup must be 0 or 1.0..=1.4");
        }
        if !(-0.6..=0.8).contains(&self.weight_dits) {
            return bad("weight_dits must be -0.6..=0.8");
        }
        if !(0.0..=0.5).contains(&self.drift_sd) || !(0.0..=600.0).contains(&self.drift_tau_s) {
            return bad("drift_sd must be 0..=0.5, drift_tau_s 0..=600");
        }
        Ok(())
    }
}

/// `spans` as sent with `fist` by an operator keying at `wpm`.
pub fn apply_fist(spans: &[KeySpan], wpm: f32, fist: &Fist) -> Result<Vec<KeySpan>, SynthError> {
    fist.validate()?;
    let u = dit_s(wpm);
    let mut rng = StdRng::seed_from_u64(fist.seed ^ 0xf157_0000);
    let n01 = Normal::new(0.0, 1.0).expect("unit normal");
    let speedup = if fist.bug_dit_speedup == 0.0 { 1.15 } else { fist.bug_dit_speedup as f64 };
    let tau = if fist.drift_tau_s == 0.0 { 8.0 } else { fist.drift_tau_s as f64 };
    let mut drift = if fist.drift_sd > 0.0 { fist.drift_sd as f64 * n01.sample(&mut rng) } else { 0.0 };
    let mut out = Vec::with_capacity(spans.len());
    let mut t = 0.0;
    let mut carry = 0.0; // weighting taken from the next space
    let mut prev_dit = false;
    for s in spans {
        let mut d = s.dur_s;
        if fist.bug {
            let var = |sd: f64, rng: &mut StdRng| (1.0 + sd * n01.sample(rng)).max(0.3);
            d = if s.on && s.dur_s < 2.0 * u {
                u / speedup * var(0.02, &mut rng)
            } else if s.on {
                3.6 * u * var(0.12, &mut rng)
            } else if s.dur_s < 2.0 * u {
                // element gap: after a dit the pendulum's, after a dah the hand's
                if prev_dit {
                    u / speedup * var(0.02, &mut rng)
                } else {
                    u * var(0.15, &mut rng)
                }
            } else {
                s.dur_s * var(0.15, &mut rng)
            };
            if s.on {
                prev_dit = s.dur_s < 2.0 * u;
            }
        }
        if s.on {
            let w = fist.weight_dits as f64 * u;
            let nd = (d + w).max(0.3 * u);
            carry = nd - d;
            d = nd;
        } else {
            d = (d - carry).max(0.3 * u);
            carry = 0.0;
        }
        if fist.drift_sd > 0.0 {
            // OU step over this span: speed exp(drift), durations divided by it
            let a = (-d / tau).exp();
            drift = a * drift + fist.drift_sd as f64 * (1.0 - a * a).sqrt() * n01.sample(&mut rng);
            d /= drift.exp();
        }
        out.push(KeySpan { on: s.on, start_s: t, dur_s: d });
        t += d;
    }
    Ok(out)
}
