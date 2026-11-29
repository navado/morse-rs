use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Mono PCM at its native sample rate.
#[derive(Debug, Clone, PartialEq)]
pub struct Pcm {
    pub sr: u32,
    pub samples: Vec<f32>,
}

impl Pcm {
    pub fn duration_s(&self) -> f64 {
        self.samples.len() as f64 / self.sr.max(1) as f64
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Ok,
    NoSignal,
    LowConfidence,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecodeResult {
    pub text: String,
    /// Code groups as sent, e.g. `[".-", "-...", " "]`; `" "` marks a word break.
    pub raw: Vec<String>,
    pub carrier_hz: Option<f32>,
    pub wpm: Option<f32>,
    /// Carrier peak over spectral floor, dB (long-term average, per FFT bin).
    pub snr_db: Option<f32>,
    pub status: Status,
}

impl DecodeResult {
    pub fn no_signal(snr_db: Option<f32>) -> Self {
        Self { text: String::new(), raw: vec![], carrier_hz: None, wpm: None, snr_db, status: Status::NoSignal }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DecoderConfig {
    /// Minimum carrier peak over the spectral floor to attempt decoding.
    pub min_peak_db: f32,
    /// Smoothing for the first (speed-finding) envelope pass.
    pub first_pass_smooth_s: f32,
}

impl Default for DecoderConfig {
    fn default() -> Self {
        Self { min_peak_db: 6.0, first_pass_smooth_s: 0.005 }
    }
}

#[derive(Debug, Error)]
pub enum DecodeError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("wav: {0}")]
    Wav(#[from] hound::Error),
    #[error("unsupported input: {0}")]
    Unsupported(String),
}
