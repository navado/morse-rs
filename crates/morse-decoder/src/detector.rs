//! S2: envelope -> key-down / key-up intervals.

use crate::frontend::Envelope;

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
