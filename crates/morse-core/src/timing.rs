use rand::SeedableRng;
use rand_distr::{Distribution, Normal};
use serde::{Deserialize, Serialize};

use crate::types::{CoreError, Element};

pub const MIN_WPM: f32 = 5.0;
pub const MAX_WPM: f32 = 60.0;

/// Sending parameters. `jitter` is the standard deviation of each element's
/// length as a fraction of its nominal length (hand-keying model).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TimingParams {
    pub wpm: f32,
    /// Effective (overall) speed for Farnsworth spacing; must be <= `wpm`.
    pub farnsworth_wpm: Option<f32>,
    pub dah_ratio: f32,
    pub jitter: f32,
    pub seed: u64,
}

impl Default for TimingParams {
    fn default() -> Self {
        Self { wpm: 20.0, farnsworth_wpm: None, dah_ratio: 3.0, jitter: 0.0, seed: 0 }
    }
}

/// A contiguous interval of key-down (`on`) or key-up.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct KeySpan {
    pub on: bool,
    pub start_s: f64,
    pub dur_s: f64,
}

/// Dit length in seconds for a PARIS-standard speed.
pub fn dit_s(wpm: f32) -> f64 {
    1.2 / wpm as f64
}

impl TimingParams {
    pub fn validate(&self) -> Result<(), CoreError> {
        let bad = |m: String| Err(CoreError::InvalidTiming(m));
        if !(MIN_WPM..=MAX_WPM).contains(&self.wpm) {
            return bad(format!("wpm {} outside {MIN_WPM}..={MAX_WPM}", self.wpm));
        }
        if let Some(f) = self.farnsworth_wpm {
            if !(2.0..=self.wpm).contains(&f) {
                return bad(format!("farnsworth_wpm {f} must be within 2..={}", self.wpm));
            }
        }
        if !(2.0..=4.5).contains(&self.dah_ratio) {
            return bad(format!("dah_ratio {} outside 2.0..=4.5", self.dah_ratio));
        }
        if !(0.0..=0.35).contains(&self.jitter) {
            return bad(format!("jitter {} outside 0..=0.35", self.jitter));
        }
        Ok(())
    }
}

/// Nominal durations (seconds) of each element under `p`, before jitter.
fn nominal(p: &TimingParams) -> [f64; 5] {
    let u = dit_s(p.wpm);
    let (g3, g7) = match p.farnsworth_wpm {
        Some(s) if s < p.wpm => {
            // ARRL Farnsworth: total extra delay per PARIS word, split 3:7 over 19 units.
            let (c, s) = (p.wpm as f64, s as f64);
            let ta = (60.0 * c - 37.2 * s) / (s * c);
            (3.0 * ta / 19.0, 7.0 * ta / 19.0)
        }
        _ => (3.0 * u, 7.0 * u),
    };
    [u, p.dah_ratio as f64 * u, u, g3, g7]
}

/// Convert elements to contiguous key spans, starting at t = 0.
pub fn timeline(elements: &[Element], p: &TimingParams) -> Result<Vec<KeySpan>, CoreError> {
    p.validate()?;
    let nom = nominal(p);
    let mut rng = rand::rngs::StdRng::seed_from_u64(p.seed);
    let normal = Normal::new(0.0, p.jitter as f64).expect("jitter validated");
    let mut out: Vec<KeySpan> = Vec::with_capacity(elements.len());
    let mut t = 0.0;
    for &e in elements {
        let base = nom[e as usize];
        let factor = if p.jitter > 0.0 { (1.0 + normal.sample(&mut rng)).max(0.2) } else { 1.0 };
        let dur = base * factor;
        out.push(KeySpan { on: e.is_mark(), start_s: t, dur_s: dur });
        t += dur;
    }
    Ok(out)
}
