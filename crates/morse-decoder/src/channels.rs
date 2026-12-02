//! Multi-carrier front end: find every steady carrier, follow its drift and
//! decode each one through its own narrow filter.

use serde::{Deserialize, Serialize};

use crate::frontend::{baseband, baseband_tracked, Carrier, CarrierSearch, FreqTrack};
use crate::pipeline::decode_carrier;
use crate::types::{DecodeResult, DecoderConfig, Pcm};

/// Which carriers to decode.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelMode {
    /// Every carrier found (JSON `"all"`).
    #[default]
    All,
    /// The strongest carrier only (JSON `"strongest"`).
    Strongest,
    /// Up to `n` carriers at least `min_snr_db` dB over the floor (JSON
    /// `{"top_n": {"n": 3, "min_snr_db": 6}}`).
    TopN { n: usize, min_snr_db: f32 },
}

/// Minimum spacing between two channels, Hz.
pub const MIN_CHANNEL_SPACING_HZ: f32 = 40.0;

/// One decoded carrier.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Channel {
    /// Rank by strength, 0 = strongest.
    pub id: usize,
    /// Frequency where the long-term spectrum peaks, Hz.
    pub freq_hz: f32,
    /// Peak over the spectral floor, dB.
    pub snr_db: f32,
    /// Lowest and highest frequency of the drift track (equal to `freq_hz`
    /// when the carrier is steady or tracking is off), Hz.
    pub freq_range_hz: (f32, f32),
}

/// One channel of `decode_pcm_channels`: where it is and what it says.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChannelResult {
    pub channel: Channel,
    pub result: DecodeResult,
}

/// Carriers present in the whole input, strongest first, filtered by `mode`.
pub fn find_channels(pcm: &Pcm, mode: ChannelMode, min_peak_db: f32) -> Vec<Carrier> {
    let mut cs = CarrierSearch::new(pcm.sr, None);
    cs.push(&crate::sanitize::clip_outliers(&pcm.samples, pcm.sr));
    let all = cs.peaks(min_peak_db, MIN_CHANNEL_SPACING_HZ);
    match mode {
        ChannelMode::All => all,
        ChannelMode::Strongest => all.into_iter().take(1).collect(),
        ChannelMode::TopN { n, min_snr_db } => all.into_iter().filter(|c| c.peak_db >= min_snr_db).take(n).collect(),
    }
}

/// Decode each selected channel separately, strongest first (none for
/// input `decode_pcm_channels` refuses).
pub fn decode_channels(pcm: &Pcm, cfg: &DecoderConfig, mode: ChannelMode) -> Vec<(Carrier, DecodeResult)> {
    let cfg = DecoderConfig { channels: mode, ..*cfg };
    decode_all(pcm, &cfg).into_iter().map(|(c, r)| (c, r.result)).collect()
}

/// Two tracks follow the same carrier when their absolute frequencies stay
/// within 8 Hz over at least half of the overlap.
fn same_carrier(a: (f32, &FreqTrack), b: (f32, &FreqTrack)) -> bool {
    let (t0, t1) = (a.1.start_s.max(b.1.start_s), (a.1.start_s + a.1.hop_s * a.1.offset_hz.len() as f64).min(b.1.start_s + b.1.hop_s * b.1.offset_hz.len() as f64));
    if t1 <= t0 {
        return false;
    }
    let n = 64;
    let close = (0..n)
        .filter(|i| {
            let t = t0 + (t1 - t0) * (*i as f64 + 0.5) / n as f64;
            ((a.0 + a.1.at(t)) - (b.0 + b.1.at(t))).abs() < 8.0
        })
        .count();
    2 * close >= n
}

/// Batch multi-channel decode: every carrier `cfg.channels` selects, each
/// through its own narrow filter and, with `cfg.track_drift`, mixed down
/// along its own frequency track. A drifting carrier smears its long-term
/// spectrum over several peaks; channels whose tracks converge on the same
/// carrier are decoded once (the strongest peak is kept). A sample rate
/// outside `MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE` or a `cfg` that fails
/// `DecoderConfig::validate` gives no channels.
pub fn decode_pcm_channels(pcm: &Pcm, cfg: &DecoderConfig) -> Vec<ChannelResult> {
    decode_all(pcm, cfg).into_iter().map(|(_, r)| r).collect()
}

fn decode_all(pcm: &Pcm, cfg: &DecoderConfig) -> Vec<(Carrier, ChannelResult)> {
    if crate::types::check_input(pcm.sr, cfg).is_err() {
        return vec![];
    }
    let pcm = &*crate::sanitize::tone_pcm(pcm);
    let carriers = find_channels(pcm, cfg.channels, cfg.min_peak_db);
    let mut kept: Vec<(Carrier, Option<FreqTrack>, crate::frontend::Baseband)> = Vec::new();
    for c in carriers {
        let (bb, track) = if cfg.track_drift { baseband_tracked(pcm, c.freq_hz) } else { (baseband(pcm, c.freq_hz), None) };
        if let Some(t) = &track {
            let dup = kept.iter().any(|(k, kt, _)| kt.as_ref().is_some_and(|kt| same_carrier((k.freq_hz, kt), (c.freq_hz, t))));
            if dup {
                continue;
            }
        }
        kept.push((c, track, bb));
    }
    kept.into_iter()
        .enumerate()
        .map(|(id, (c, track, bb))| {
            let range = track.as_ref().map_or((c.freq_hz, c.freq_hz), |t| {
                let (lo, hi) = t.offset_hz.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), &v| (a.min(v), b.max(v)));
                (c.freq_hz + lo, c.freq_hz + hi)
            });
            (c, ChannelResult { channel: Channel { id, freq_hz: c.freq_hz, snr_db: c.peak_db, freq_range_hz: range }, result: decode_carrier(&bb, c, cfg) })
        })
        .collect()
}
