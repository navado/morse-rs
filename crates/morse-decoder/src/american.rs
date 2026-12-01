//! American (railroad) Morse: a dedicated S3/S4 path.
//!
//! American Morse has four mark lengths (dot 1, dash 3, long dash L 6, the
//! zero's dash 9 units) and four spaces (1 inside a letter, 2 inside the
//! spaced letters C O R Y Z &, 3 between letters, 6 between words), so
//! the International duration model and table do not apply. The key
//! events come from the ordinary front end and detector (`analyse`); this
//! module reads them with a log-normal duration model per class and a
//! beam search over the American table, scored with the built-in English
//! prior. The unit is the dot (the shortest common mark) and is
//! re-estimated from the first reading.

use std::collections::BTreeMap;

use morse_core::{AMERICAN, AMERICAN_UNITS};

use crate::detector::KeyEvent;
use crate::frontend::{baseband, baseband_tracked, find_keyed_carrier};
use crate::lookup::UNKNOWN;
use crate::pipeline::analyse;
use crate::prior::{sym, Prior};
use crate::types::{DecodeResult, DecoderConfig, Pcm, Status};

/// Log-normal spread of every class, ln units (0.15 on the tuning seed of
/// the American cases: CER 0.28 %; 0.2: 0.70 %, 0.25: 3.9 %, 0.28: 4.6 %).
const SIGMA: f64 = 0.15;
const BEAM: usize = 64;
const INVALID: f64 = 8.0;
const MAX_GROUP: usize = 12;

fn code_text(code: &str) -> Option<&'static str> {
    AMERICAN.iter().find(|(_, c)| *c == code).map(|(t, _)| *t)
}

fn ll(d: f64, u: f64, k: f64) -> f64 {
    let z = ((d / u).max(1e-6).ln() - k.ln()) / SIGMA;
    -0.5 * z * z
}

#[derive(Clone)]
struct St {
    score: f64,
    ctx: (usize, usize),
    group: String,
    text: String,
    raw: Vec<String>,
    /// Mark classes chosen (for the unit re-estimate): (duration, units).
    fit: Vec<(f64, f64)>,
}

fn flush(s: &mut St, prior: Option<&Prior>) {
    if s.group.is_empty() {
        return;
    }
    let g = std::mem::take(&mut s.group);
    let g = g.trim_end().to_string();
    let (t, ok) = match code_text(&g) {
        Some(t) => (t.to_string(), true),
        None => (UNKNOWN.to_string(), false),
    };
    let c = if ok { sym(t.chars().next().expect("text")) } else { crate::prior::SYMBOLS - 1 };
    if let Some(p) = prior {
        s.score += p.logp(s.ctx.0, s.ctx.1, c) as f64;
    }
    if !ok {
        s.score -= INVALID;
    }
    s.ctx = (s.ctx.1, c);
    s.text.push_str(&t);
    s.raw.push(g);
}

fn word(s: &mut St, prior: Option<&Prior>) {
    if s.text.is_empty() || s.text.ends_with(' ') {
        return;
    }
    if let Some(p) = prior {
        s.score += p.logp(s.ctx.0, s.ctx.1, 0) as f64;
    }
    s.ctx = (s.ctx.1, 0);
    s.text.push(' ');
    s.raw.push(" ".into());
}

/// Best American reading of key events with unit `u` (seconds).
fn read(events: &[KeyEvent], u: f64, prior: Option<&Prior>) -> St {
    let first = events.iter().position(|e| e.on).unwrap_or(events.len());
    let last = events.iter().rposition(|e| e.on).map_or(first, |i| i + 1);
    let mut states = vec![St { score: 0.0, ctx: (0, 0), group: String::new(), text: String::new(), raw: vec![], fit: vec![] }];
    let marks = [('.', AMERICAN_UNITS[0]), ('-', AMERICAN_UNITS[1]), ('L', AMERICAN_UNITS[2]), ('0', AMERICAN_UNITS[3])];
    for e in &events[first..last] {
        let mut next = Vec::with_capacity(states.len() * 4);
        for s in &states {
            if e.on {
                for (c, k) in marks {
                    let mut n = s.clone();
                    if n.group.len() >= MAX_GROUP {
                        // too long for any code: start a new group
                        flush(&mut n, prior);
                    }
                    n.group.push(c);
                    n.score += ll(e.dur_s, u, k);
                    n.fit.push((e.dur_s, k));
                    next.push(n);
                }
            } else {
                for (i, k) in AMERICAN_UNITS[4..].iter().enumerate() {
                    // a gap past the word length is a word gap
                    let l = if i == 3 && e.dur_s > k * u { 0.0 } else { ll(e.dur_s, u, *k) };
                    let mut n = s.clone();
                    n.score += l;
                    match i {
                        0 => {}
                        1 => n.group.push(' '),
                        2 => flush(&mut n, prior),
                        _ => {
                            flush(&mut n, prior);
                            word(&mut n, prior);
                        }
                    }
                    next.push(n);
                }
            }
        }
        let mut best: BTreeMap<((usize, usize), String), St> = BTreeMap::new();
        for s in next {
            let k = (s.ctx, s.group.clone());
            if best.get(&k).is_none_or(|b| b.score < s.score) {
                best.insert(k, s);
            }
        }
        let mut v: Vec<St> = best.into_values().collect();
        v.sort_by(|a, b| b.score.total_cmp(&a.score));
        v.truncate(BEAM);
        states = v;
    }
    for s in &mut states {
        flush(s, prior);
    }
    states.sort_by(|a, b| b.score.total_cmp(&a.score));
    states.into_iter().next().expect("one state")
}

/// The dot: median of the marks no longer than 1.8 times the 10th
/// percentile mark.
fn unit_guess(events: &[KeyEvent]) -> Option<f64> {
    let mut m: Vec<f64> = events.iter().filter(|e| e.on).map(|e| e.dur_s).collect();
    if m.len() < 3 {
        return None;
    }
    m.sort_by(|a, b| a.total_cmp(b));
    let p10 = m[m.len() / 10];
    let short: Vec<f64> = m.iter().copied().filter(|&d| d <= 1.8 * p10).collect();
    Some(short[short.len() / 2])
}

/// Read key events as American Morse: (text, raw groups).
pub fn read_american(events: &[KeyEvent]) -> (String, Vec<String>) {
    let Some(mut u) = unit_guess(events) else { return (String::new(), vec![]) };
    let prior = Prior::builtin();
    let mut best = read(events, u, prior);
    for _ in 0..2 {
        let n = best.fit.len().max(1) as f64;
        let nu = (best.fit.iter().map(|(d, k)| (d / k).ln()).sum::<f64>() / n).exp();
        if (nu / u - 1.0).abs() < 0.01 {
            break;
        }
        u = nu;
        best = read(events, u, prior);
    }
    (best.text.trim_end().to_string(), best.raw)
}

/// Decode a recording sent in American Morse (tone input).
pub fn decode_american(pcm: &Pcm, cfg: &DecoderConfig) -> DecodeResult {
    let pcm = &*crate::sanitize::tone_pcm(pcm);
    let Some(carrier) = find_keyed_carrier(pcm, cfg.min_peak_db) else {
        return DecodeResult::no_signal(None);
    };
    if !carrier.present() {
        return DecodeResult::no_signal(Some(carrier.peak_db));
    }
    let bb = if cfg.track_drift { baseband_tracked(pcm, carrier.freq_hz).0 } else { baseband(pcm, carrier.freq_hz) };
    let Some(a) = analyse(&bb, cfg, None, false) else {
        return DecodeResult::no_signal(Some(carrier.peak_db));
    };
    let (text, raw) = read_american(&a.events);
    let u = unit_guess(&a.events).unwrap_or(a.est.dit_s);
    DecodeResult {
        status: if text.is_empty() { Status::LowConfidence } else { Status::Ok },
        text,
        raw,
        carrier_hz: Some(carrier.freq_hz),
        wpm: Some((1.2 / u) as f32),
        snr_db: Some(carrier.peak_db),
        timing_misfit: None,
        segments: vec![],
        tokens: vec![],
        warnings: vec![],
    }
}
