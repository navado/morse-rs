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
fn floor_peak(values: &[f32]) -> (f32, f32) {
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
    let dt = 1.0 / env.rate_hz as f64;
    let total = env.values.len() as f64 * dt;
    let (floor, peak) = floor_peak(&env.values);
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
    let mut ev = detect(env);
    let n = env.values.len();
    if n == 0 || window_s <= 0.0 || ev.len() < 3 {
        return ev;
    }
    let dt = 1.0 / env.rate_hz as f64;
    let (floor, peak) = floor_peak(&env.values);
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
        let span_at = |i: usize| -> f32 {
            let j = levels.partition_point(|&(c, _)| c <= i);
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
/// their neighbours. Keeps events contiguous.
pub fn merge_glitches(events: &[KeyEvent], min_s: f64) -> Vec<KeyEvent> {
    let mut ev = events.to_vec();
    while let Some((i, _)) = ev.iter().enumerate().filter(|(_, e)| e.dur_s < min_s).min_by(|a, b| a.1.dur_s.total_cmp(&b.1.dur_s)) {
        if ev.len() == 1 {
            break;
        }
        if i == 0 || i == ev.len() - 1 {
            // edge glitch: absorb into its only neighbour
            let j = if i == 0 { 1 } else { i - 1 };
            let (a, b) = (i.min(j), i.max(j));
            let merged = KeyEvent { on: ev[j].on, start_s: ev[a].start_s, dur_s: ev[a].dur_s + ev[b].dur_s };
            ev.splice(a..=b, [merged]);
        } else {
            let merged = KeyEvent { on: ev[i - 1].on, start_s: ev[i - 1].start_s, dur_s: ev[i - 1].dur_s + ev[i].dur_s + ev[i + 1].dur_s };
            ev.splice(i - 1..=i + 1, [merged]);
        }
    }
    ev
}
