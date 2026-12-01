use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::channels::ChannelMode;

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
    /// Mean timing misfit of the final pass (0 = perfect Morse timing).
    pub timing_misfit: Option<f32>,
    pub status: Status,
    /// Alphabet per segment (a run of words read with one pack).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub segments: Vec<Segment>,
    /// Recognised code tokens (with code packs active): Q codes,
    /// abbreviations, call signs with their country, contest numbers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tokens: Vec<crate::codes::TokenInfo>,
}

/// A stretch of the text read with one alphabet (language pack).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    /// Pack id, e.g. `"ru"` (`"en"`: built-in ITU Latin).
    pub alphabet: String,
    /// Code table id, e.g. `"cyrillic-ru"`.
    pub table: String,
    /// Text of the segment, composed (kana, Hangul syllables, Hanzi).
    pub text: String,
    pub start_s: f64,
    pub end_s: f64,
}

impl DecodeResult {
    pub fn no_signal(snr_db: Option<f32>) -> Self {
        Self { text: String::new(), raw: vec![], carrier_hz: None, wpm: None, snr_db, timing_misfit: None, status: Status::NoSignal, segments: vec![], tokens: vec![] }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DecoderConfig {
    /// Minimum carrier peak over the spectral floor to attempt decoding.
    pub min_peak_db: f32,
    /// Smoothing widths tried in the first (speed-finding) pass.
    pub first_pass_smooth_s: [f32; 4],
    /// Envelope smoothing in later passes, as a fraction of the dit.
    pub smooth_dits: f32,
    /// Maximum refinement passes after the first.
    pub refine_passes: usize,
    /// Above this timing misfit the result is `LowConfidence`.
    pub max_misfit: f32,
    /// Keep the text of low-confidence results (default: return empty text).
    pub emit_low_confidence: bool,
    /// Cascaded smoothing stages in the envelope (1 = plain boxcar).
    pub smooth_stages: usize,
    /// Window of the fading-adaptive threshold, in dits (0 = one global threshold).
    pub adaptive_window_dits: f32,
    /// Read elements with the per-clip duration model and beam search
    /// (`lattice`); `false` uses the fixed 2-unit / word-split thresholds.
    pub lattice: bool,
    /// Weight of the character prior in the beam search; 0 disables it.
    /// 1.0 was best on the M1 set (penalty for unknown groups 6 nats).
    pub lm_weight: f32,
    /// Beam width of the search.
    pub beam: usize,
    /// Share of uniform mixed into the prior (0.1: keeps most of the gain
    /// on text and removes the penalty on call signs and random groups,
    /// held-out synthetic set).
    pub prior_uniform: f32,
    /// Follow carrier drift (batch): each channel is mixed down along its
    /// own frequency track.
    pub track_drift: bool,
    /// Always use the soft detector (P(key down) from running mark and
    /// noise levels) in place of the fading-adaptive threshold. Off by
    /// default: without fading it was worse on the held-out set (>= 3 dB
    /// 4.94 vs 4.54 %, 0 dB 40.7 vs 31.8 %).
    pub soft: bool,
    /// Use the soft detector when the clip shows fading (see
    /// `pipeline::fading`), the fading-adaptive threshold otherwise.
    pub soft_auto: bool,
    /// Feed the soft detector's per-event evidence into the lattice, which
    /// may then read a weak short event as its opposite.
    pub soft_flips: bool,
    /// Base cost of such a flip, nats, added to the event's evidence
    /// against it. Negative: a short event with no evidence either way is
    /// read whichever way the duration model and prior prefer (held-out
    /// synthetic set: 0 -> -3 lowers CER at 0 dB from 32.5 to 31.8 %, and at
    /// >= 3 dB from 4.59 to 4.55 %; -6 starts to hurt at >= 3 dB).
    pub flip_base: f32,
    /// Return no text for clean keying that is not Morse (`pipeline::non_morse`).
    pub non_morse_gate: bool,
    /// Channels `decode_pcm_channels` decodes.
    pub channels: ChannelMode,
    /// Language packs (alphabet + language model) to read with; empty: the
    /// built-in ITU Latin + English prior. With several, each segment
    /// (words between switches) takes the best-scoring alphabet.
    pub packs: crate::pack::ActivePacks,
    /// Cost of switching alphabet at a word gap, nats (with several packs).
    /// 3 on the multilingual held-out set (tuning seed): 6 kept Latin call
    /// signs inside Russian text in Cyrillic (alphabet sequence right in 53 %
    /// of mixed cases, 100 % at 3); 2 began to misread Bulgarian and Hebrew
    /// words as Latin.
    pub switch_penalty: f32,
    /// Code packs (Q codes, abbreviations, call signs, contest exchanges,
    /// ...): complete tokens score higher in the beam search and are listed
    /// with their meaning in `DecodeResult::tokens`. Layered over any
    /// language pack; several can be active.
    pub codes: crate::codes::ActiveCodes,
    /// Bonus per complete code token in the beam search, nats (times the
    /// token's boost). 0 keeps the annotation but not the scoring.
    pub code_weight: f32,
    /// M12: the small neural net (`neural`, per-frame P(key down) trained
    /// on synthetic audio only) gives the lattice its soft evidence, and
    /// its own key events become a detector candidate (chosen by timing
    /// fit) when the clip is noisy for the net; clips that fade stay with
    /// the soft detector. On by default in batch decoding (held-out 0 dB
    /// CER 31.9 -> 22.7 %, >= 3 dB 4.52 -> 4.48 %); the streaming decoder
    /// does not use it yet.
    pub neural: bool,
}

impl Default for DecoderConfig {
    fn default() -> Self {
        Self {
            min_peak_db: 2.0,
            first_pass_smooth_s: [0.006, 0.012, 0.025, 0.05],
            smooth_dits: 0.5,
            refine_passes: 4,
            max_misfit: 0.14,
            emit_low_confidence: false,
            smooth_stages: 3,
            adaptive_window_dits: 12.0,
            lattice: true,
            lm_weight: 1.0,
            beam: 32,
            prior_uniform: 0.1,
            track_drift: true,
            soft: false,
            soft_auto: true,
            soft_flips: true,
            flip_base: -3.0,
            non_morse_gate: true,
            channels: ChannelMode::All,
            packs: crate::pack::ActivePacks::default(),
            switch_penalty: 3.0,
            codes: crate::codes::ActiveCodes::default(),
            code_weight: 2.0,
            neural: true,
        }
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

impl DecoderConfig {
    /// Beam search settings of this configuration.
    pub fn lattice_config(&self) -> crate::lattice::LatticeConfig {
        crate::lattice::LatticeConfig {
            lm_weight: self.lm_weight,
            beam: self.beam,
            prior_uniform: self.prior_uniform as f64,
            flip_base: self.soft_flips.then_some(self.flip_base as f64),
            packs: self.packs,
            switch_penalty: self.switch_penalty as f64,
            codes: self.codes,
            code_weight: self.code_weight as f64,
            ..Default::default()
        }
    }
}
