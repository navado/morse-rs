//! Batch pipeline: S1a -> S2 -> S3 -> S4, two passes over the envelope.

use std::path::Path;

use crate::detector::{detect, merge_glitches};
use crate::frontend::{envelope, find_carrier_with};
use crate::ingest::read_wav;
use crate::lookup::elements_to_text;
use crate::timing::{classify, estimate};
use crate::types::{DecodeError, DecodeResult, DecoderConfig, Pcm, Status};

pub fn decode_pcm(pcm: &Pcm, cfg: &DecoderConfig) -> DecodeResult {
    let Some(carrier) = find_carrier_with(pcm, cfg.min_peak_db) else {
        return DecodeResult::no_signal(None);
    };
    if !carrier.present() {
        return DecodeResult::no_signal(Some(carrier.peak_db));
    }
    // pass 1: generic smoothing, to learn the speed
    let env = envelope(pcm, carrier.freq_hz, cfg.first_pass_smooth_s);
    let ev = merge_glitches(&detect(&env), 0.004);
    let Some(est1) = estimate(&ev) else {
        return DecodeResult::no_signal(Some(carrier.peak_db));
    };
    // pass 2: smoothing matched to the dit
    let smooth = (est1.dit_s / 3.0).clamp(0.003, 0.03) as f32;
    let env = envelope(pcm, carrier.freq_hz, smooth);
    let ev = merge_glitches(&detect(&env), 0.3 * est1.dit_s);
    let est = estimate(&ev).unwrap_or(est1);
    let (text, raw) = elements_to_text(&classify(&ev, &est));
    DecodeResult {
        status: if text.is_empty() { Status::LowConfidence } else { Status::Ok },
        text,
        raw,
        carrier_hz: Some(carrier.freq_hz),
        wpm: Some(est.wpm),
        snr_db: Some(carrier.peak_db),
    }
}

pub fn decode_file(path: &Path, cfg: &DecoderConfig) -> Result<DecodeResult, DecodeError> {
    Ok(decode_pcm(&read_wav(path)?, cfg))
}
