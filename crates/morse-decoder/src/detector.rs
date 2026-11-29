//! S2: envelope -> key-down / key-up intervals.

use crate::frontend::Envelope;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeyEvent {
    pub on: bool,
    pub start_s: f64,
    pub dur_s: f64,
}

fn percentile(sorted: &[f32], p: f64) -> f32 {
    sorted[((sorted.len() - 1) as f64 * p).round() as usize]
}

/// Threshold with hysteresis between the noise floor (p20) and the mark
/// level (p98). Events are contiguous and cover the whole envelope.
pub fn detect(env: &Envelope) -> Vec<KeyEvent> {
    if env.values.is_empty() {
        return vec![];
    }
    let dt = 1.0 / env.rate_hz as f64;
    let total = env.values.len() as f64 * dt;
    let mut sorted = env.values.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let floor = percentile(&sorted, 0.20);
    let peak = percentile(&sorted, 0.98);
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

/// Remove runs shorter than `min_s`, shortest first, by joining them with
/// their neighbours. Keeps events contiguous.
pub fn merge_glitches(events: &[KeyEvent], min_s: f64) -> Vec<KeyEvent> {
    let mut ev = events.to_vec();
    loop {
        let Some((i, _)) = ev.iter().enumerate().filter(|(_, e)| e.dur_s < min_s).min_by(|a, b| a.1.dur_s.total_cmp(&b.1.dur_s)) else {
            break;
        };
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
