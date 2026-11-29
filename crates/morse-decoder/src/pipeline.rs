//! Batch pipeline: S1a -> S2 -> S3 -> S4. `analyse` is shared with streaming.

use std::path::Path;

use crate::detector::{detect, merge_glitches, KeyEvent};
use crate::frontend::{baseband, envelope_bb_k, find_carrier_with, Baseband, Carrier};
use crate::ingest::read_wav;
use crate::lookup::elements_to_text;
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
}

fn pass(bb: &Baseband, smooth_s: f32, glitch_s: f64, stages: usize) -> Vec<KeyEvent> {
    merge_glitches(&detect(&envelope_bb_k(bb, smooth_s, stages)), glitch_s)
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
            let mut first: Option<(f64, TimingEstimate, Vec<KeyEvent>)> = None;
            for &smooth in &cfg.first_pass_smooth_s {
                let ev = pass(bb, smooth, 0.5 * smooth as f64, cfg.smooth_stages);
                let fit = settled(&ev);
                if let Some(est) = estimate(&fit) {
                    let score = fit_score(&fit, est.dit_s);
                    if first.as_ref().is_none_or(|f| score < f.0) {
                        first = Some((score, est, ev));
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
        let e = pass(bb, smooth, 0.3 * est.dit_s, cfg.smooth_stages);
        let next = estimate(&settled(&e)).unwrap_or(est);
        let stable = (next.dit_s / est.dit_s - 1.0).abs() < 0.02;
        est = next;
        ev = Some(e);
        if stable {
            break;
        }
    }
    let mut events = ev?;
    let misfit = fit_score(&settled(&events), est.dit_s) as f32;
    for e in &mut events {
        e.start_s += bb.start_s;
    }
    Some(Analysis { events, est, misfit })
}

pub fn decode_pcm(pcm: &Pcm, cfg: &DecoderConfig) -> DecodeResult {
    let Some(carrier) = find_carrier_with(pcm, cfg.min_peak_db) else {
        return DecodeResult::no_signal(None);
    };
    if !carrier.present() {
        return DecodeResult::no_signal(Some(carrier.peak_db));
    }
    decode_carrier(&baseband(pcm, carrier.freq_hz), carrier, cfg)
}

/// Decode one carrier from its baseband.
pub fn decode_carrier(bb: &Baseband, carrier: Carrier, cfg: &DecoderConfig) -> DecodeResult {
    let Some(a) = analyse(bb, cfg, None, false) else {
        return DecodeResult::no_signal(Some(carrier.peak_db));
    };
    let (mut text, raw) = elements_to_text(&classify(&a.events, &a.est));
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
