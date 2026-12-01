//! Batch pipeline: S1a -> S2 -> S3 -> S4. `analyse` is shared with streaming.

use std::path::Path;

use crate::detector::{detect_adaptive_levels, detect_levels, floor_peak, merge_glitches, KeyEvent};
use crate::frontend::{baseband, baseband_tracked, envelope_bb_k, find_carrier_with, Baseband, Carrier, Envelope};
use crate::ingest::read_wav;
use crate::lattice::{decode_lattice, LatticeConfig};
use crate::lookup::{elements_to_text, tokens, Token};
use crate::prior::Prior;
use crate::timing::{classify, estimate, fit_score, TimingEstimate};
use crate::types::{DecodeError, DecodeResult, DecoderConfig, Pcm, Status};

/// Output of the S2+S3 passes over a baseband.
#[derive(Debug, Clone, PartialEq)]
pub struct Analysis {
    /// Key events in stream time (shifted by the baseband start).
    pub events: Vec<KeyEvent>,
    pub est: TimingEstimate,
    /// Mean timing misfit of the final pass.
    pub misfit: f32,
    /// Detector settings of the final pass (a streaming tail reuses them).
    pub det: DetectorParams,
}

/// How the final pass of an analysis turned the envelope into events.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DetectorParams {
    pub smooth_s: f32,
    pub stages: usize,
    pub glitch_s: f64,
    /// Fading-adaptive window, seconds (0 = one global threshold).
    pub window_s: f64,
    /// Noise floor and mark level of the envelope.
    pub floor: f32,
    pub peak: f32,
}

impl DetectorParams {
    /// Events of `env` (stream time from `t0_s`) with these settings.
    pub fn events(&self, env: &Envelope, t0_s: f64) -> Vec<KeyEvent> {
        let ev = if self.window_s > 0.0 { detect_adaptive_levels(env, self.window_s, self.floor, self.peak) } else { detect_levels(env, self.floor, self.peak) };
        let mut ev = merge_glitches(&ev, self.glitch_s);
        for e in &mut ev {
            e.start_s += t0_s;
        }
        ev
    }
}

fn pass(bb: &Baseband, smooth_s: f32, glitch_s: f64, stages: usize, window_s: f64) -> (Vec<KeyEvent>, DetectorParams) {
    let env = envelope_bb_k(bb, smooth_s, stages);
    let (floor, peak) = if env.values.is_empty() { (0.0, 0.0) } else { floor_peak(&env.values) };
    let p = DetectorParams { smooth_s, stages, glitch_s, window_s, floor, peak };
    (p.events(&env, 0.0), p)
}

/// Detect and time the keying. Without `warm`, the first pass tries several
/// smoothing widths and keeps the best timing fit; with `warm`, smoothing
/// starts from that estimate. Then refinement passes until the dit is stable.
/// With `open_end` (a live stream), a mark still in progress at the end is
/// left out of the timing fit: its length is not known yet.
pub fn analyse(bb: &Baseband, cfg: &DecoderConfig, warm: Option<TimingEstimate>, open_end: bool) -> Option<Analysis> {
    let settled = |ev: &[KeyEvent]| -> Vec<KeyEvent> {
        let n = if open_end && ev.last().is_some_and(|e| e.on) { ev.len() - 1 } else { ev.len() };
        ev[..n].to_vec()
    };
    let (mut est, mut ev) = match warm {
        Some(w) => (w, None),
        None => {
            let mut first: Option<(f64, TimingEstimate, (Vec<KeyEvent>, DetectorParams))> = None;
            for &smooth in &cfg.first_pass_smooth_s {
                let w0 = 0.0; // speed search with one global threshold: robust to neighbours
                let (ev, p) = pass(bb, smooth, 0.5 * smooth as f64, cfg.smooth_stages, w0);
                let fit = settled(&ev);
                if let Some(est) = estimate(&fit) {
                    let score = fit_score(&fit, est.dit_s);
                    if first.as_ref().is_none_or(|f| score < f.0) {
                        first = Some((score, est, (ev, p)));
                    }
                }
            }
            let (_, est, ev) = first?;
            (est, Some(ev))
        }
    };
    // smoothing matched to the current dit estimate, until stable
    let passes = if warm.is_some() { cfg.refine_passes.max(1) } else { cfg.refine_passes };
    for _ in 0..passes {
        let smooth = (est.dit_s * cfg.smooth_dits as f64).clamp(0.003, 0.06) as f32;
        let w = (cfg.adaptive_window_dits as f64 * est.dit_s).clamp(0.3, 4.0) * (cfg.adaptive_window_dits > 0.0) as u8 as f64;
        // global and fading-adaptive thresholds: keep the better Morse timing fit
        let mut e = pass(bb, smooth, 0.3 * est.dit_s, cfg.smooth_stages, 0.0);
        let mut next = estimate(&settled(&e.0)).unwrap_or(est);
        if w > 0.0 {
            let ea = pass(bb, smooth, 0.3 * est.dit_s, cfg.smooth_stages, w);
            let na = estimate(&settled(&ea.0)).unwrap_or(est);
            if fit_score(&settled(&ea.0), na.dit_s) < fit_score(&settled(&e.0), next.dit_s) {
                (e, next) = (ea, na);
            }
        }
        let stable = (next.dit_s / est.dit_s - 1.0).abs() < 0.02;
        est = next;
        ev = Some(e);
        if stable {
            break;
        }
    }
    let (mut events, det) = ev?;
    let misfit = fit_score(&settled(&events), est.dit_s) as f32;
    for e in &mut events {
        e.start_s += bb.start_s;
    }
    Some(Analysis { events, est, misfit, det })
}

/// Characters and word breaks of an analysis, read as `cfg` says: the
/// lattice (duration model, beam, prior) or the fixed thresholds.
pub fn read_tokens(a: &Analysis, cfg: &DecoderConfig, closed: bool) -> Vec<Token> {
    if cfg.lattice {
        let lc = LatticeConfig { lm_weight: cfg.lm_weight, beam: cfg.beam, prior_uniform: cfg.prior_uniform as f64, ..LatticeConfig::default() };
        decode_lattice(&a.events, &a.est, Prior::builtin(), lc, closed)
    } else {
        tokens(&a.events, &a.est, closed)
    }
}

pub fn decode_pcm(pcm: &Pcm, cfg: &DecoderConfig) -> DecodeResult {
    let Some(carrier) = find_carrier_with(pcm, cfg.min_peak_db) else {
        return DecodeResult::no_signal(None);
    };
    if !carrier.present() {
        return DecodeResult::no_signal(Some(carrier.peak_db));
    }
    let bb = if cfg.track_drift { baseband_tracked(pcm, carrier.freq_hz).0 } else { baseband(pcm, carrier.freq_hz) };
    decode_carrier(&bb, carrier, cfg)
}

/// Decode one carrier from its baseband.
pub fn decode_carrier(bb: &Baseband, carrier: Carrier, cfg: &DecoderConfig) -> DecodeResult {
    let Some(a) = analyse(bb, cfg, None, false) else {
        return DecodeResult::no_signal(Some(carrier.peak_db));
    };
    let (mut text, raw) = if cfg.lattice {
        let t = read_tokens(&a, cfg, true);
        (t.iter().map(|t| t.text.as_str()).collect::<String>().trim_end().to_string(), t.into_iter().map(|t| t.raw).collect())
    } else {
        elements_to_text(&classify(&a.events, &a.est))
    };
    let status = if text.is_empty() || a.misfit > cfg.max_misfit { Status::LowConfidence } else { Status::Ok };
    if status == Status::LowConfidence && !cfg.emit_low_confidence {
        text.clear();
    }
    DecodeResult {
        status,
        text,
        raw,
        carrier_hz: Some(carrier.freq_hz),
        wpm: Some(a.est.wpm),
        snr_db: Some(carrier.peak_db),
        timing_misfit: Some(a.misfit),
    }
}

pub fn decode_file(path: &Path, cfg: &DecoderConfig) -> Result<DecodeResult, DecodeError> {
    Ok(decode_pcm(&read_wav(path)?, cfg))
}
