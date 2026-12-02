//! S2: envelope -> key-down / key-up intervals.

use crate::frontend::Envelope;
use crate::timing::TimingEstimate;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeyEvent {
    pub on: bool,
    pub start_s: f64,
    pub dur_s: f64,
}

/// Noise floor (p20) and mark level (p98) of a non-empty envelope: the
/// same order statistics a full sort gives, found by selection in O(n).
pub(crate) fn floor_peak(values: &[f32]) -> (f32, f32) {
    let mut v = values.to_vec();
    let k = |p: f64| ((v.len() - 1) as f64 * p).round() as usize;
    let (k20, k98) = (k(0.20), k(0.98));
    let (lo, &mut p98, _) = v.select_nth_unstable_by(k98, |a, b| a.total_cmp(b));
    let p98v = p98;
    let p20 = if k20 < lo.len() { *lo.select_nth_unstable_by(k20, |a, b| a.total_cmp(b)).1 } else { p98v };
    (p20, p98v)
}

/// Threshold with hysteresis between the noise floor (p20) and the mark
/// level (p98). Events are contiguous and cover the whole envelope.
pub fn detect(env: &Envelope) -> Vec<KeyEvent> {
    if env.values.is_empty() {
        return vec![];
    }
    let (floor, peak) = floor_peak(&env.values);
    detect_levels(env, floor, peak)
}

/// `detect` with given noise floor and mark level (a streaming tail uses
/// the levels of the last full analysis).
pub(crate) fn detect_levels(env: &Envelope, floor: f32, peak: f32) -> Vec<KeyEvent> {
    if env.values.is_empty() {
        return vec![];
    }
    let dt = 1.0 / env.rate_hz as f64;
    let total = env.values.len() as f64 * dt;
    let span = peak - floor;
    if span <= 1e-6 * peak.abs().max(1e-9) || span <= 0.0 {
        return vec![KeyEvent { on: false, start_s: 0.0, dur_s: total }];
    }
    let (thr_on, thr_off) = (floor + 0.5 * span, floor + 0.35 * span);
    let mut out = Vec::new();
    let mut state = env.values[0] >= thr_on;
    let mut run_start = 0usize;
    for (i, &v) in env.values.iter().enumerate().skip(1) {
        let next = if state { v >= thr_off } else { v >= thr_on };
        if next != state {
            out.push(KeyEvent { on: state, start_s: run_start as f64 * dt, dur_s: (i - run_start) as f64 * dt });
            state = next;
            run_start = i;
        }
    }
    out.push(KeyEvent { on: state, start_s: run_start as f64 * dt, dur_s: (env.values.len() - run_start) as f64 * dt });
    out
}

/// Like `detect`, but the threshold follows fading (decision-directed AGC
/// with hold). Each detected mark contributes its level (mean envelope over
/// its middle half); the mark level at any time is the median of the marks
/// within `window_s / 2`, interpolated between marks and held through
/// pauses, so silence or a station that stopped never pulls the threshold
/// into the noise. The level stays between 35 % and 100 % of the global span
/// (fades up to about 9 dB, the p90 measured on real HF recordings; deeper
/// compensation let a strong neighbour's leakage through). Two refinement
/// rounds recover marks lost in a fade.
/// `window_s <= 0` gives plain `detect`.
pub fn detect_adaptive(env: &Envelope, window_s: f64) -> Vec<KeyEvent> {
    if env.values.is_empty() {
        return vec![];
    }
    let (floor, peak) = floor_peak(&env.values);
    detect_adaptive_levels(env, window_s, floor, peak)
}

/// `detect_adaptive` with given global levels.
pub(crate) fn detect_adaptive_levels(env: &Envelope, window_s: f64, floor: f32, peak: f32) -> Vec<KeyEvent> {
    let mut ev = detect_levels(env, floor, peak);
    let n = env.values.len();
    if n == 0 || window_s <= 0.0 || ev.len() < 3 {
        return ev;
    }
    let dt = 1.0 / env.rate_hz as f64;
    let gspan = peak - floor;
    if gspan <= 0.0 {
        return ev;
    }
    for _ in 0..2 {
        // (centre sample, level) of each mark
        let marks: Vec<(usize, f32)> = ev
            .iter()
            .filter(|e| e.on)
            .filter_map(|e| {
                let (i0, i1) = ((e.start_s / dt) as usize, (((e.start_s + e.dur_s) / dt) as usize).min(n));
                let q = (i1 - i0) / 4;
                let s = &env.values[i0 + q..(i1 - q).max(i0 + q + 1).min(n)];
                (!s.is_empty()).then(|| ((i0 + i1) / 2, s.iter().sum::<f32>() / s.len() as f32))
            })
            .collect();
        if marks.len() < 3 {
            return ev;
        }
        let half = (window_s / 2.0 / dt) as usize;
        let mut tmp = Vec::new();
        let levels: Vec<(usize, f32)> = marks
            .iter()
            .map(|&(c, _)| {
                tmp.clear();
                tmp.extend(marks.iter().filter(|(d, _)| d.abs_diff(c) <= half).map(|m| m.1));
                let m = tmp.len() / 2;
                let med = *tmp.select_nth_unstable_by(m, |a, b| a.total_cmp(b)).1;
                (c, (med - floor).clamp(0.35 * gspan, gspan))
            })
            .collect();
        // levels[j - 1].0 <= i < levels[j].0; j only grows with i
        let mut j = 0usize;
        let mut span_at = |i: usize| -> f32 {
            while j < levels.len() && levels[j].0 <= i {
                j += 1;
            }
            if j == 0 {
                return levels[0].1;
            }
            if j >= levels.len() {
                return levels[levels.len() - 1].1;
            }
            let ((c0, s0), (c1, s1)) = (levels[j - 1], levels[j]);
            s0 + (s1 - s0) * (i - c0) as f32 / (c1 - c0).max(1) as f32
        };
        let mut out = Vec::new();
        let mut state = env.values[0] >= floor + 0.5 * span_at(0);
        let mut run_start = 0usize;
        for (i, &v) in env.values.iter().enumerate().skip(1) {
            let sp = span_at(i);
            let next = if state { v >= floor + 0.35 * sp } else { v >= floor + 0.5 * sp };
            if next != state {
                out.push(KeyEvent { on: state, start_s: run_start as f64 * dt, dur_s: (i - run_start) as f64 * dt });
                state = next;
                run_start = i;
            }
        }
        out.push(KeyEvent { on: state, start_s: run_start as f64 * dt, dur_s: (n - run_start) as f64 * dt });
        ev = out;
    }
    ev
}

/// Remove runs shorter than `min_s`, shortest first, by joining them with
/// their neighbours. Keeps events contiguous. Ties go to the earlier run.
/// A heap over a linked list: O(n log n) (a rescan per merge was quadratic
/// in noise, where most runs are glitches).
pub fn merge_glitches(events: &[KeyEvent], min_s: f64) -> Vec<KeyEvent> {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    let n = events.len();
    if n <= 1 {
        return events.to_vec();
    }
    let mut ev = events.to_vec();
    let mut alive = vec![true; n];
    let mut prev: Vec<usize> = (0..n).map(|i| i.wrapping_sub(1)).collect();
    let mut next: Vec<usize> = (1..=n).collect();
    let mut count = n;
    #[derive(PartialEq)]
    struct K(f64, usize);
    impl Eq for K {}
    impl Ord for K {
        fn cmp(&self, o: &Self) -> std::cmp::Ordering {
            self.0.total_cmp(&o.0).then(self.1.cmp(&o.1))
        }
    }
    impl PartialOrd for K {
        fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
            Some(self.cmp(o))
        }
    }
    let mut heap: BinaryHeap<Reverse<K>> = ev.iter().enumerate().filter(|(_, e)| e.dur_s < min_s).map(|(i, e)| Reverse(K(e.dur_s, i))).collect();
    let none = usize::MAX;
    while let Some(Reverse(K(d, i))) = heap.pop() {
        if !alive[i] || ev[i].dur_s != d {
            continue; // stale entry
        }
        if count == 1 {
            break;
        }
        let (p, q) = (prev[i], if next[i] < n { next[i] } else { none });
        // the run that survives (keeps its polarity and start) and the ones absorbed
        let (keep, gone): (usize, Vec<usize>) = if p == none || p >= n {
            (q, vec![i]) // first run: absorbed into the next
        } else if q == none {
            (p, vec![i]) // last run: absorbed into the previous
        } else {
            (p, vec![i, q])
        };
        let first_start = ev[keep].start_s.min(ev[i].start_s);
        let mut dur = ev[keep].dur_s;
        for &g in &gone {
            dur += ev[g].dur_s;
        }
        ev[keep] = KeyEvent { on: ev[keep].on, start_s: first_start, dur_s: dur };
        for &g in &gone {
            alive[g] = false;
            count -= 1;
            // unlink g
            let (gp, gn) = (prev[g], next[g]);
            if gp < n {
                next[gp] = gn;
            }
            if gn < n {
                prev[gn] = gp;
            }
        }
        if dur < min_s {
            heap.push(Reverse(K(dur, keep)));
        }
    }
    let mut out = Vec::with_capacity(count);
    let mut i = (0..n).find(|&i| alive[i]).unwrap_or(n);
    while i < n {
        out.push(ev[i]);
        i = next[i];
    }
    out
}

/// Natural log of the modified Bessel function I0 (Abramowitz & Stegun
/// 9.8.1 / 9.8.2; relative error below 2e-7).
fn ln_i0(x: f64) -> f64 {
    let ax = x.abs();
    if ax < 3.75 {
        let y = (x / 3.75).powi(2);
        (1.0 + y * (3.5156229 + y * (3.0899424 + y * (1.2067492 + y * (0.2659732 + y * (0.0360768 + y * 0.0045813)))))).ln()
    } else {
        let y = 3.75 / ax;
        let p = 0.39894228 + y * (0.01328592 + y * (0.00225319 + y * (-0.00157565 + y * (0.00916281 + y * (-0.02057706 + y * (0.02635537 + y * (-0.01647633 + y * 0.00392377)))))));
        ax - 0.5 * ax.ln() + p.ln()
    }
}

/// Levels of the soft detector over time: Rayleigh noise parameter and
/// mark amplitude per block of the envelope.
#[derive(Debug, Clone, PartialEq)]
pub struct SoftLevels {
    /// Envelope samples per block.
    pub block: usize,
    pub sigma: Vec<f32>,
    pub mark: Vec<f32>,
    /// Blocks whose window held marks (the others carry a held level).
    pub seen: Vec<bool>,
}

/// Samples per level block (about 20 ms at 1 kHz).
const SOFT_BLOCK: usize = 20;
/// Prior probability of key down.
/// Blocks between two quantile evaluations.
const SOFT_STRIDE: usize = 5;
const SOFT_PRIOR_ON: f64 = 0.45;
/// Peaks above this multiple of the mark level are clipped (impulses).
const SOFT_CLIP: f32 = 1.5;
/// Below this mark-to-noise ratio a window holds no marks: its mark level
/// is carried over from the nearest windows that do.
const SOFT_MIN_RATIO: f32 = 2.5;

fn quantile(v: &mut [f32], p: f64) -> f32 {
    let k = ((v.len() - 1) as f64 * p).round() as usize;
    *v.select_nth_unstable_by(k, |a, b| a.total_cmp(b)).1
}

/// Running levels of `env` over a window of `window_s`: the noise floor
/// from the 20th percentile (Rayleigh: p20 = 0.668 sigma) and the mark
/// level from the 85th, both on 20 ms block means. With about three
/// characters in the window the mark level follows fading (QSB) while a
/// character's own marks still fill the upper quantile; windows without
/// marks hold the level of their neighbours.
pub fn soft_levels(env: &Envelope, window_s: f64) -> SoftLevels {
    let n = env.values.len();
    let nb = n.div_ceil(SOFT_BLOCK);
    let means: Vec<f32> = (0..nb)
        .map(|b| {
            let s = &env.values[b * SOFT_BLOCK..((b + 1) * SOFT_BLOCK).min(n)];
            s.iter().sum::<f32>() / s.len() as f32
        })
        .collect();
    let half = ((window_s * env.rate_hz as f64 / SOFT_BLOCK as f64 / 2.0).round() as usize).max(2);
    // noise: a longer window (noise is steadier than the signal), at least 3 s
    let nhalf = half.max((1.5 * env.rate_hz as f64 / SOFT_BLOCK as f64) as usize);
    let mut tmp = Vec::with_capacity(2 * nhalf + 1);
    let mut sigma = vec![0.0f32; nb];
    let mut mark = vec![f32::NAN; nb];
    // quantiles every SOFT_STRIDE blocks (100 ms), linear in between
    let mut prev: Option<(usize, f32, f32)> = None;
    let mut b = 0;
    while b < nb {
        tmp.clear();
        tmp.extend_from_slice(&means[b.saturating_sub(nhalf)..(b + nhalf + 1).min(nb)]);
        let s = (quantile(&mut tmp, 0.2) / 0.668).max(1e-12);
        tmp.clear();
        tmp.extend_from_slice(&means[b.saturating_sub(half)..(b + half + 1).min(nb)]);
        let m = quantile(&mut tmp, 0.85);
        let m = if m >= SOFT_MIN_RATIO * s { m } else { f32::NAN };
        match prev {
            Some((p, ps, pm)) => {
                for k in p + 1..=b {
                    let f = (k - p) as f32 / (b - p) as f32;
                    sigma[k] = ps + (s - ps) * f;
                    mark[k] = if pm.is_finite() && m.is_finite() {
                        pm + (m - pm) * f
                    } else if f < 0.5 {
                        pm
                    } else {
                        m
                    };
                }
            }
            None => {
                sigma[b] = s;
                mark[b] = m;
            }
        }
        prev = Some((b, s, m));
        if b == nb - 1 {
            break;
        }
        b = (b + SOFT_STRIDE).min(nb - 1);
    }
    let seen: Vec<bool> = mark.iter().map(|m| m.is_finite()).collect();
    // hold: fill windows without marks from the nearest ones that have them
    let known: Vec<usize> = (0..nb).filter(|&b| mark[b].is_finite()).collect();
    if known.is_empty() {
        let mut all = env.values.clone();
        let g = if all.is_empty() { 0.0 } else { quantile(&mut all, 0.98) };
        mark.iter_mut().for_each(|m| *m = g);
    } else {
        let mut j = 0;
        for b in 0..nb {
            while j + 1 < known.len() && known[j + 1] <= b {
                j += 1;
            }
            if mark[b].is_finite() {
                continue;
            }
            let (k0, k1) = (known[j], known[(j + 1).min(known.len() - 1)]);
            mark[b] = if b <= k0 || k0 == k1 {
                mark[k0]
            } else if b >= k1 {
                mark[k1]
            } else {
                mark[k0] + (mark[k1] - mark[k0]) * (b - k0) as f32 / (k1 - k0) as f32
            };
        }
    }
    SoftLevels { block: SOFT_BLOCK, sigma, mark, seen }
}

/// Window of the soft detector's levels: about three characters (30 dits),
/// 1.5 s without a timing estimate, kept within 0.6-4 s.
pub fn soft_window_s(est: Option<&TimingEstimate>) -> f64 {
    est.map_or(1.5, |e| 4.0 * e.dit_s).clamp(0.2, 4.0)
}

/// Per-sample log-likelihood ratio (key down vs up) of `env` given levels:
/// a Rician mark of amplitude A against Rayleigh noise, both with the same
/// noise parameter sigma; values above 1.5 A are clipped first (impulses).
pub fn soft_llr(env: &Envelope, lv: &SoftLevels) -> Vec<f32> {
    env.values
        .iter()
        .enumerate()
        .map(|(i, &r)| {
            let b = (i / lv.block).min(lv.sigma.len() - 1);
            let (s, a) = (lv.sigma[b] as f64, lv.mark[b] as f64);
            let r = (r as f64).min(SOFT_CLIP as f64 * a);
            let s2 = s * s;
            (-a * a / (2.0 * s2) + ln_i0(r * a / s2)) as f32
        })
        .collect()
}

/// S2 soft: per-sample probability that the key is down.
pub fn soft_detect(env: &Envelope, est: Option<&TimingEstimate>) -> Vec<f32> {
    if env.values.is_empty() {
        return vec![];
    }
    let lv = soft_levels(env, soft_window_s(est));
    let prior = (SOFT_PRIOR_ON / (1.0 - SOFT_PRIOR_ON)).ln() as f32;
    soft_llr(env, &lv).into_iter().map(|l| 1.0 / (1.0 + (-(l + prior)).exp())).collect()
}

/// Key events from the soft detector: on where P(key down) reaches 0.5,
/// i.e. the amplitude where the Rician and Rayleigh likelihoods (with the
/// prior) balance; off below the noise floor plus 0.7 of the way up to that
/// amplitude. The hysteresis is in amplitude, as in `detect` (in P it
/// would be almost none at good SNR, where P jumps from 0 to 1). Same
/// event contract as `detect`: contiguous, covering the whole envelope.
pub fn detect_soft(env: &Envelope, est: Option<&TimingEstimate>) -> Vec<KeyEvent> {
    if env.values.is_empty() {
        return vec![];
    }
    events_soft(env, &soft_levels(env, soft_window_s(est)))
}

/// Amplitude where P(key down) = 0.5 for noise `sigma` and mark `a`.
/// The balance point scales with `sigma` at a given `a / sigma`, so it is
/// read from a table of that ratio (log-spaced, interpolated; relative
/// error under 1e-5) and solved directly only outside its range.
fn balance_amplitude(sigma: f64, a: f64) -> f64 {
    use std::sync::OnceLock;
    const N: usize = 8192;
    const LO: f64 = -4.6; // ln 0.01
    const HI: f64 = 20.0; // ln 4.9e8
    static TABLE: OnceLock<Vec<f64>> = OnceLock::new();
    if !(sigma > 0.0 && a > 0.0 && sigma.is_finite() && a.is_finite()) {
        return balance_exact(sigma, a);
    }
    let x = (a / sigma).ln();
    if x >= HI {
        // asymptote of the balance at a huge mark-to-noise ratio (a noise
        // floor of digital silence): rho = alpha / 2 + (ln(pi alpha^2) / 2 - prior) / alpha
        let al = a / sigma;
        let prior = (SOFT_PRIOR_ON / (1.0 - SOFT_PRIOR_ON)).ln();
        return sigma * (0.5 * al + (0.5 * (std::f64::consts::PI * al * al).ln() - prior) / al);
    }
    if x < LO {
        return balance_exact(sigma, a);
    }
    let t = TABLE.get_or_init(|| (0..N).map(|i| balance_exact(1.0, (LO + (HI - LO) * i as f64 / (N - 1) as f64).exp())).collect());
    let p = (x - LO) / (HI - LO) * (N - 1) as f64;
    let i = (p.floor() as usize).min(N - 2);
    let f = p - i as f64;
    sigma * (t[i] + (t[i + 1] - t[i]) * f)
}

fn balance_exact(sigma: f64, a: f64) -> f64 {
    let prior = (SOFT_PRIOR_ON / (1.0 - SOFT_PRIOR_ON)).ln();
    let s2 = sigma * sigma;
    let f = |r: f64| -a * a / (2.0 * s2) + ln_i0(r * a / s2) + prior;
    let (mut lo, mut hi) = (0.0, (SOFT_CLIP as f64 * a).max(4.0 * sigma));
    if f(hi) < 0.0 {
        return hi;
    }
    if f(lo) >= 0.0 {
        return lo;
    }
    for _ in 0..40 {
        let m = 0.5 * (lo + hi);
        if f(m) >= 0.0 {
            hi = m;
        } else {
            lo = m;
        }
    }
    hi
}

pub(crate) fn events_soft(env: &Envelope, lv: &SoftLevels) -> Vec<KeyEvent> {
    events_soft_thr(env, &soft_thresholds(lv), lv.block, 0)
}

/// On and off thresholds per level block of the soft detector (see
/// `events_soft`); a stream computes them once per full analysis.
pub(crate) fn soft_thresholds(lv: &SoftLevels) -> Vec<(f32, f32)> {
    lv.sigma
        .iter()
        .zip(&lv.mark)
        .map(|(&s, &a)| {
            let on = balance_amplitude(s as f64, a as f64) as f32;
            let floor = 0.668 * s;
            (on, floor + 0.7 * (on - floor).max(0.0))
        })
        .collect()
}

/// `events_soft` with thresholds per block of `block` samples; sample 0 of
/// `env` is sample `offset` of the blocks' time line (blocks before the
/// first or after the last are held).
pub(crate) fn events_soft_thr(env: &Envelope, thr: &[(f32, f32)], block: usize, offset: i64) -> Vec<KeyEvent> {
    let n = env.values.len();
    if n == 0 || thr.is_empty() {
        return vec![];
    }
    let dt = 1.0 / env.rate_hz as f64;
    let at = |i: usize| thr[(((i as i64 + offset).max(0) as usize) / block).min(thr.len() - 1)];
    let mut out = Vec::new();
    let mut state = env.values[0] >= at(0).0;
    let mut run_start = 0usize;
    for (i, &v) in env.values.iter().enumerate().skip(1) {
        let (on, off) = at(i);
        let next = if state { v >= off } else { v >= on };
        if next != state {
            out.push(KeyEvent { on: state, start_s: run_start as f64 * dt, dur_s: (i - run_start) as f64 * dt });
            state = next;
            run_start = i;
        }
    }
    out.push(KeyEvent { on: state, start_s: run_start as f64 * dt, dur_s: (n - run_start) as f64 * dt });
    out
}

/// Evidence of each event from the soft detector, in nats (> 0: key down):
/// the per-sample log-likelihood ratios over the event, each clipped to
/// +-8, summed and divided by the smoothing length in samples (the
/// envelope's samples are not independent within it). `env` starts at
/// stream time `t0_s`; `lv` was computed on an envelope starting at
/// `lv_t0_s` (a stream reuses the levels of its last full analysis).
/// Events longer than `max_dur_s` get NaN (not computed: they are never
/// flipped, and a long event is sure anyway).
pub fn event_evidence(events: &[KeyEvent], env: &Envelope, t0_s: f64, lv: &SoftLevels, lv_t0_s: f64, smooth_s: f32, max_dur_s: f64) -> Vec<f32> {
    let rate = env.rate_hz as f64;
    let ns = (smooth_s as f64 * rate).max(1.0) as f32;
    let n = env.values.len();
    let nb = lv.sigma.len();
    if nb == 0 {
        return vec![0.0; events.len()];
    }
    let shift = ((t0_s - lv_t0_s) * rate).round() as i64;
    events
        .iter()
        .map(|e| {
            if e.dur_s > max_dur_s {
                return f32::NAN;
            }
            let i0 = (((e.start_s - t0_s) * rate).round().max(0.0) as usize).min(n);
            let i1 = (((e.start_s + e.dur_s - t0_s) * rate).round().max(0.0) as usize).min(n);
            let mut sum = 0.0f32;
            for (i, &v) in env.values.iter().enumerate().take(i1).skip(i0) {
                let b = (((i as i64 + shift).max(0) as usize) / lv.block).min(nb - 1);
                let (sg, a) = (lv.sigma[b] as f64, lv.mark[b] as f64);
                let r = (v as f64).min(SOFT_CLIP as f64 * a);
                let s2 = sg * sg;
                sum += ((-a * a / (2.0 * s2) + ln_i0(r * a / s2)) as f32).clamp(-8.0, 8.0);
            }
            sum / ns
        })
        .collect()
}

/// Fading of the keyed signal seen by the soft detector's levels: the
/// spread of the mark level (90th over 10th percentile over the blocks that
/// held marks, dB) and the median mark-to-noise ratio of the envelope.
pub fn fade_stats(lv: &SoftLevels) -> Option<(f32, f32)> {
    let mut m: Vec<f32> = lv.mark.iter().zip(&lv.seen).filter(|(_, &s)| s).map(|(m, _)| *m).collect();
    if m.len() < 10 {
        return None;
    }
    let (p10, p90, med) = (quantile(&mut m, 0.1), quantile(&mut m, 0.9), quantile(&mut m, 0.5));
    let mut sg = lv.sigma.clone();
    let s = quantile(&mut sg, 0.5);
    Some((20.0 * (p90 / p10.max(1e-12)).log10(), med / s.max(1e-12)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn balance_table_matches_the_solver() {
        for &s in &[1e-6, 0.01, 1.0, 37.0] {
            for k in 0..400 {
                let a = s * (0.02f64 * 1.07f64.powi(k));
                let (t, e) = (balance_amplitude(s, a), balance_exact(s, a));
                assert!((t - e).abs() <= 2e-5 * e.max(s), "sigma {s} a {a}: {t} vs {e}");
            }
        }
    }
}
