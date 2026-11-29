//! Multi-carrier front end: find every steady carrier and decode each one.

use serde::{Deserialize, Serialize};

use crate::frontend::{baseband, Carrier, CarrierSearch};
use crate::pipeline::decode_carrier;
use crate::types::{DecodeResult, DecoderConfig, Pcm};

/// Which carriers to decode.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelMode {
    All,
    Strongest,
    TopN { n: usize, min_snr_db: f32 },
}

/// Minimum spacing between two channels, Hz.
pub const MIN_CHANNEL_SPACING_HZ: f32 = 40.0;

/// Carriers present in the whole input, strongest first, filtered by `mode`.
pub fn find_channels(pcm: &Pcm, mode: ChannelMode, min_peak_db: f32) -> Vec<Carrier> {
    let mut cs = CarrierSearch::new(pcm.sr, None);
    cs.push(&pcm.samples);
    let all = cs.peaks(min_peak_db, MIN_CHANNEL_SPACING_HZ);
    match mode {
        ChannelMode::All => all,
        ChannelMode::Strongest => all.into_iter().take(1).collect(),
        ChannelMode::TopN { n, min_snr_db } => all.into_iter().filter(|c| c.peak_db >= min_snr_db).take(n).collect(),
    }
}

/// Decode each selected channel separately, strongest first.
pub fn decode_channels(pcm: &Pcm, cfg: &DecoderConfig, mode: ChannelMode) -> Vec<(Carrier, DecodeResult)> {
    find_channels(pcm, mode, cfg.min_peak_db).into_iter().map(|c| (c, decode_carrier(&baseband(pcm, c.freq_hz), c, cfg))).collect()
}
