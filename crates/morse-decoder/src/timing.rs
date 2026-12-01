//! S3: learn the unit length and classify key events into elements.

use morse_core::{Element, MAX_WPM, MIN_WPM};

use crate::detector::KeyEvent;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimingEstimate {
    pub dit_s: f64,
    pub wpm: f32,
    /// Marks longer than this are dahs.
    pub mark_split_s: f64,
    /// Spaces longer than this end a character.
    pub char_split_s: f64,
    /// Spaces longer than this end a word.
    pub word_split_s: f64,
}

/// A soft belief about the unit length (session snapshot or the caller's
/// `--wpm`): a Gaussian on the log unit added to the timing fit as if
/// `strength` events had voted for `dit_s`. As events accumulate the data
/// outweighs it, so a wrong prior is outvoted after a few characters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpeedPrior {
    pub dit_s: f64,
    /// Weight in events (0: no effect).
    pub strength: f64,
    /// Spread on the log unit.
    pub sigma_ln: f64,
}

impl SpeedPrior {
    /// Prior at `wpm` (PARIS timing) with a spread of ln 1.5.
    pub fn at_wpm(wpm: f32, strength: f64) -> Self {
        Self { dit_s: 1.2 / wpm.max(1.0) as f64, strength, sigma_ln: 1.5f64.ln() }
    }

    /// Cost added to the timing fit at log unit `lu`.
    pub fn cost(&self, lu: f64) -> f64 {
        let z = (lu - self.dit_s.ln()) / self.sigma_ln;
        0.5 * self.strength * z * z
    }
}

/// Interior events only: leading and trailing silence carry no timing.
fn interior(events: &[KeyEvent]) -> &[KeyEvent] {
    let a = events.iter().position(|e| e.on).unwrap_or(events.len());
    let b = events.iter().rposition(|e| e.on).map_or(a, |i| i + 1);
    &events[a..b]
}

fn fit_cost(marks: &[f64], spaces: &[f64], u: f64) -> f64 {
    let lm: Vec<f64> = marks.iter().map(|d| d.ln()).collect();
    let ls: Vec<f64> = spaces.iter().map(|d| d.ln()).collect();
    fit_cost_log(&lm, &ls, u.ln())
}

/// `fit_cost` on log durations and log unit: the speed grid search
/// evaluates it hundreds of times per analysis, so the logs are taken once.
fn fit_cost_log(lmarks: &[f64], lspaces: &[f64], lu: f64) -> f64 {
    const L3: f64 = 1.098_612_288_668_109_8; // ln 3
    const L7: f64 = 1.945_910_149_055_313_3; // ln 7
    let cap = 1.8f64.ln().powi(2);
    let m = |x: f64| (x * x).min(((x - L3) * (x - L3)).min(cap));
    let s = |x: f64| m(x).min((x - L7) * (x - L7));
    lmarks.iter().map(|&l| m(l - lu)).sum::<f64>() + lspaces.iter().map(|&l| s(l - lu)).sum::<f64>()
}

/// Two-means on log durations; returns (low centre, high centre) when the
/// data has two well-separated groups.
fn two_means_log(xs: &[f64], min_ratio: f64) -> Option<(f64, f64)> {
    if xs.len() < 2 {
        return None;
    }
    let l: Vec<f64> = xs.iter().map(|x| x.ln()).collect();
    let (mut a, mut b) = (l.iter().cloned().fold(f64::INFINITY, f64::min), l.iter().cloned().fold(f64::NEG_INFINITY, f64::max));
    for _ in 0..20 {
        let mid = 0.5 * (a + b);
        let (lo, hi): (Vec<f64>, Vec<f64>) = l.iter().partition(|&&x| x < mid);
        if lo.is_empty() || hi.is_empty() {
            return None;
        }
        a = lo.iter().sum::<f64>() / lo.len() as f64;
        b = hi.iter().sum::<f64>() / hi.len() as f64;
    }
    ((b - a).exp() >= min_ratio).then(|| (a.exp(), b.exp()))
}

/// Mean per-event misfit (0 = perfect Morse timing) of `events` for unit `dit_s`.
pub fn fit_score(events: &[KeyEvent], dit_s: f64) -> f64 {
    let ev = interior(events);
    if ev.is_empty() {
        return f64::INFINITY;
    }
    let marks: Vec<f64> = ev.iter().filter(|e| e.on).map(|e| e.dur_s).collect();
    let spaces: Vec<f64> = ev.iter().filter(|e| !e.on).map(|e| e.dur_s).collect();
    fit_cost(&marks, &spaces, dit_s) / ev.len() as f64
}

/// Word-gap threshold at the first natural break above the character gaps.
/// The character-gap level is a low quantile of the long gaps (most long gaps
/// are character gaps); the split is the largest jump (at least 1.25x) between
/// consecutive sorted gaps that stays below 4x that level. Pauses between
/// transmissions are far longer and so never set the threshold; Farnsworth
/// spacing scales all gaps together and keeps working. `None` if no such jump.
fn natural_word_split(long: &[f64]) -> Option<f64> {
    if long.len() < 3 {
        return None;
    }
    let mut g = long.to_vec();
    g.sort_by(|a, b| a.total_cmp(b));
    let c = g[(g.len() - 1) * 3 / 10];
    let mut best: Option<(f64, f64)> = None;
    for w in g.windows(2) {
        let (a, b) = (w[0], w[1]);
        if a < c {
            continue;
        }
        if b > 4.0 * c {
            break;
        }
        let r = b / a;
        if r >= 1.25 && best.is_none_or(|x| r > x.0) {
            best = Some((r, (a * b).sqrt()));
        }
    }
    best.map(|b| b.1)
}

/// Estimate the unit (dit) length and the decision thresholds.
pub fn estimate(events: &[KeyEvent]) -> Option<TimingEstimate> {
    estimate_with(events, None)
}

/// `estimate` with a speed prior added to the grid search of the unit.
pub fn estimate_with(events: &[KeyEvent], prior: Option<&SpeedPrior>) -> Option<TimingEstimate> {
    let ev = interior(events);
    let marks: Vec<f64> = ev.iter().filter(|e| e.on).map(|e| e.dur_s).collect();
    if marks.is_empty() {
        return None;
    }
    let spaces: Vec<f64> = ev.iter().filter(|e| !e.on).map(|e| e.dur_s).collect();
    // grid search the unit over the supported speed range (with margin)
    let (u_min, u_max) = (1.2 / (MAX_WPM as f64 * 1.3), 1.2 / (MIN_WPM as f64 * 0.7));
    let steps = 600;
    let lm: Vec<f64> = marks.iter().map(|d| d.ln()).collect();
    let ls: Vec<f64> = spaces.iter().map(|d| d.ln()).collect();
    let grid: Vec<(f64, f64)> = (0..=steps)
        .map(|i| {
            let u = u_min * (u_max / u_min).powf(i as f64 / steps as f64);
            let c = fit_cost_log(&lm, &ls, u.ln());
            (u, prior.map_or(c, |p| c + p.cost(u.ln())))
        })
        .collect();
    let min_cost = grid.iter().map(|g| g.1).fold(f64::INFINITY, f64::min);
    // near-ties (e.g. a lone mark: E or T?) resolve to the longer unit, i.e. dits
    let u0 = grid.iter().rev().find(|g| g.1 <= min_cost + 1e-3).map_or(u_min, |g| g.0);
    // refine: average of durations that sit at 1 unit
    let ones: Vec<f64> = marks.iter().chain(spaces.iter()).copied().filter(|&d| d < 2.0 * u0).collect();
    let u = if ones.is_empty() { u0 } else { ones.iter().sum::<f64>() / ones.len() as f64 };
    let u = u.clamp(1.2 / MAX_WPM as f64, 1.2 / MIN_WPM as f64);

    // two clear mark groups split between them; dahs of 2 dits (light
    // keying) still form the upper group
    let mark_split = match two_means_log(&marks, 1.8) {
        Some((d, dd)) if d < 2.0 * u && dd > 1.6 * u => (d * dd).sqrt(),
        _ => 2.0 * u,
    };
    let long: Vec<f64> = spaces.iter().copied().filter(|&d| d >= 2.0 * u).collect();
    let word_split = natural_word_split(&long).unwrap_or_else(|| match two_means_log(&long, 1.6) {
        Some((c, w)) => (c * w).sqrt(),
        None => match long.first() {
            // one kind of long gap: char gaps unless they sit near 7 units
            Some(_) => {
                let m = long.iter().sum::<f64>() / long.len() as f64;
                if m > 5.0 * u {
                    0.9 * long.iter().cloned().fold(f64::INFINITY, f64::min)
                } else {
                    5.0 * u
                }
            }
            None => 5.0 * u,
        },
    });
    Some(TimingEstimate { dit_s: u, wpm: (1.2 / u) as f32, mark_split_s: mark_split, char_split_s: 2.0 * u, word_split_s: word_split })
}

/// Best unit over a wide speed range (`wpm_lo..wpm_hi`, PARIS) and its
/// mean misfit, on the same cost as `estimate`; for telling keying outside
/// the supported range from noise.
pub fn wide_unit(events: &[KeyEvent], wpm_lo: f64, wpm_hi: f64) -> Option<(f64, f64)> {
    let ev = interior(events);
    let marks: Vec<f64> = ev.iter().filter(|e| e.on).map(|e| e.dur_s.ln()).collect();
    if marks.is_empty() {
        return None;
    }
    let spaces: Vec<f64> = ev.iter().filter(|e| !e.on).map(|e| e.dur_s.ln()).collect();
    let (u_min, u_max) = (1.2 / wpm_hi, 1.2 / wpm_lo);
    let steps = 800;
    (0..=steps)
        .map(|i| {
            let u = u_min * (u_max / u_min).powf(i as f64 / steps as f64);
            (u, fit_cost_log(&marks, &spaces, u.ln()) / ev.len() as f64)
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

/// Map interior events to elements using the estimate.
pub fn classify(events: &[KeyEvent], est: &TimingEstimate) -> Vec<Element> {
    interior(events)
        .iter()
        .map(|e| match (e.on, e.dur_s) {
            (true, d) if d > est.mark_split_s => Element::Dah,
            (true, _) => Element::Dit,
            (false, d) if d > est.word_split_s => Element::Gap7,
            (false, d) if d > est.char_split_s => Element::Gap3,
            (false, _) => Element::Gap1,
        })
        .collect()
}
