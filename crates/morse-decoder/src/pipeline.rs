//! Batch pipeline: S1a -> S2 -> S3 -> S4, two passes over the envelope.

use std::path::Path;

use crate::detector::{detect, merge_glitches};
use crate::frontend::{envelope, find_carrier_with};
use crate::ingest::read_wav;
use crate::lookup::elements_to_text;
use crate::timing::{classify, estimate, fit_score};
use crate::types::{DecodeError, DecodeResult, DecoderConfig, Pcm, Status};

pub fn decode_pcm(pcm: &Pcm, cfg: &DecoderConfig) -> DecodeResult {
    let Some(carrier) = find_carrier_with(pcm, cfg.min_peak_db) else {
        return DecodeResult::no_signal(None);
    };
    if !carrier.present() {
        return DecodeResult::no_signal(Some(carrier.peak_db));
    }
    // pass 1: several smoothing widths; keep the one that fits Morse timing best
    let mut first: Option<(f64, crate::timing::TimingEstimate, Vec<crate::detector::KeyEvent>)> = None;
    for &smooth in &cfg.first_pass_smooth_s {
        let env = envelope(pcm, carrier.freq_hz, smooth);
        let ev = merge_glitches(&detect(&env), 0.5 * smooth as f64);
        if let Some(est) = estimate(&ev) {
            let score = fit_score(&ev, est.dit_s);
            if first.as_ref().is_none_or(|f| score < f.0) {
                first = Some((score, est, ev));
            }
        }
    }
    let Some((_, est1, ev)) = first else {
        return DecodeResult::no_signal(Some(carrier.peak_db));
    };
    // passes 2..: smoothing matched to the current dit estimate, until stable
    let (mut est, mut ev) = (est1, ev);
    for _ in 0..cfg.refine_passes {
        let smooth = (est.dit_s * cfg.smooth_dits as f64).clamp(0.003, 0.06) as f32;
        let env = envelope(pcm, carrier.freq_hz, smooth);
        ev = merge_glitches(&detect(&env), 0.3 * est.dit_s);
        let next = estimate(&ev).unwrap_or(est);
        let stable = (next.dit_s / est.dit_s - 1.0).abs() < 0.02;
        est = next;
        if stable {
            break;
        }
    }
    let (mut text, raw) = elements_to_text(&classify(&ev, &est));
    let misfit = fit_score(&ev, est.dit_s) as f32;
    let status = if text.is_empty() || misfit > cfg.max_misfit { Status::LowConfidence } else { Status::Ok };
    if status == Status::LowConfidence && !cfg.emit_low_confidence {
        text.clear();
    }
    DecodeResult {
        status,
        text,
        raw,
        carrier_hz: Some(carrier.freq_hz),
        wpm: Some(est.wpm),
        snr_db: Some(carrier.peak_db),
        timing_misfit: Some(misfit),
    }
}

pub fn decode_file(path: &Path, cfg: &DecoderConfig) -> Result<DecodeResult, DecodeError> {
    Ok(decode_pcm(&read_wav(path)?, cfg))
}
