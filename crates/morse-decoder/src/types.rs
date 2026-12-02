use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::channels::ChannelMode;

/// Mono PCM at its native sample rate.
#[derive(Debug, Clone, PartialEq)]
pub struct Pcm {
    /// Sample rate, Hz (the decoders accept `MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE`).
    pub sr: u32,
    /// Mono samples, nominally -1..1.
    pub samples: Vec<f32>,
}

impl Pcm {
    /// Length in seconds.
    pub fn duration_s(&self) -> f64 {
        self.samples.len() as f64 / self.sr.max(1) as f64
    }
}

/// Outcome of a decode (JSON: `"ok"`, `"no_signal"`, `"low_confidence"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Morse decoded with a good timing fit.
    Ok,
    /// No carrier, or nothing that keys.
    NoSignal,
    /// Poor timing fit, keying that is not Morse, or a warning; the text is
    /// empty unless `DecoderConfig::emit_low_confidence`.
    LowConfidence,
}

/// Result of a batch decode.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecodeResult {
    /// Decoded text, words separated by one space.
    pub text: String,
    /// Code groups as sent, e.g. `[".-", "-...", " "]`; `" "` marks a word break.
    pub raw: Vec<String>,
    /// Carrier frequency, Hz.
    pub carrier_hz: Option<f32>,
    /// Speed, words per minute (PARIS).
    pub wpm: Option<f32>,
    /// Carrier peak over spectral floor, dB (long-term average, per FFT bin).
    pub snr_db: Option<f32>,
    /// Mean timing misfit of the final pass (0 = perfect Morse timing).
    pub timing_misfit: Option<f32>,
    /// Outcome; see `Status`.
    pub status: Status,
    /// Alphabet per segment (a run of words read with one pack).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub segments: Vec<Segment>,
    /// Recognised code tokens (with code packs active): Q codes,
    /// abbreviations, call signs with their country, contest numbers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tokens: Vec<crate::codes::TokenInfo>,
    /// Conditions the decoder detected but cannot handle, e.g. keying
    /// faster than the supported 60 WPM (then the status is
    /// `LowConfidence`: the text would be garbage).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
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
    /// Start of the segment, seconds.
    pub start_s: f64,
    /// End of the segment, seconds.
    pub end_s: f64,
}

impl DecodeResult {
    /// An empty `NoSignal` result.
    pub fn no_signal(snr_db: Option<f32>) -> Self {
        Self {
            text: String::new(),
            raw: vec![],
            carrier_hz: None,
            wpm: None,
            snr_db,
            timing_misfit: None,
            status: Status::NoSignal,
            segments: vec![],
            tokens: vec![],
            warnings: vec![],
        }
    }
}

/// Decoder settings (batch, and the analysis of a stream decoder).
/// `Default` gives the tuned defaults; `validate` checks the ranges. The
/// JSON form (field names as here) is what the bindings accept.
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
    /// Weight of the character prior in the beam search; 0 disables it
    /// (penalty for unknown groups 6 nats).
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
    /// The small neural net (`neural`, per-frame P(key down) trained on
    /// synthetic audio only) gives the lattice its soft evidence, and its
    /// own key events become a detector candidate (chosen by timing fit)
    /// when the clip is noisy for the net; clips that fade stay with the
    /// soft detector. Used by batch decoding only (held-out 0 dB CER 31.9
    /// -> 22.7 %, >= 3 dB 4.52 -> 4.48 %); the streaming decoder ignores it.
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

/// Why reading a file failed.
#[derive(Debug, Error)]
pub enum DecodeError {
    /// The file could not be read (missing, permissions).
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    /// Not a WAV file, or a corrupt one.
    #[error("wav: {0}")]
    Wav(#[from] hound::Error),
    /// Not supported: a sample rate outside `MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE`,
    /// a setting out of range (`try_decode_pcm`, `StreamDecoder::try_new`),
    /// a video format or frame size.
    #[error("unsupported input: {0}")]
    Unsupported(String),
}

/// Lowest sample rate the decoders accept, Hz (the carrier search covers
/// 150 Hz to 0.45 of the rate).
pub const MIN_SAMPLE_RATE: u32 = 1000;
/// Highest sample rate the decoders accept, Hz.
pub const MAX_SAMPLE_RATE: u32 = 384_000;

/// `Err` unless `sr` is within `MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE`.
pub fn check_sample_rate(sr: u32) -> Result<(), String> {
    if (MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&sr) {
        Ok(())
    } else {
        Err(format!("sample rate {sr} Hz is out of range ({MIN_SAMPLE_RATE}..={MAX_SAMPLE_RATE} Hz)"))
    }
}

/// `Err` unless `sr` is a supported rate and `cfg` passes `validate`
/// (the checks of `try_decode_pcm`).
pub(crate) fn check_input(sr: u32, cfg: &DecoderConfig) -> Result<(), DecodeError> {
    check_sample_rate(sr).map_err(DecodeError::Unsupported)?;
    cfg.validate().map_err(|e| DecodeError::Unsupported(format!("invalid config: {e}")))
}

impl DecodeResult {
    /// The empty result of a decode that refused its input: `NoSignal`,
    /// with the reason in `warnings`.
    pub(crate) fn refused(e: &DecodeError) -> Self {
        Self { warnings: vec![e.to_string()], ..Self::no_signal(None) }
    }
}

/// `Err` unless `hz` is a usable carrier at `sr`: above 0 and below the
/// Nyquist frequency (`what` names the setting in the message).
pub fn check_carrier(what: &str, hz: f32, sr: u32) -> Result<(), String> {
    let nyquist = sr as f32 / 2.0;
    if hz.is_finite() && hz > 0.0 && hz < nyquist {
        Ok(())
    } else {
        Err(format!("`{what}` = {hz} Hz must be above 0 and below the Nyquist frequency ({nyquist} Hz at {sr} Hz)"))
    }
}

/// `Err` unless `x` is finite and within `lo..=hi`.
pub(crate) fn check_range<T: PartialOrd + Copy + std::fmt::Display>(key: &str, x: T, lo: T, hi: T) -> Result<(), String> {
    if x >= lo && x <= hi {
        Ok(())
    } else {
        Err(format!("`{key}` = {x} is out of range ({lo}..={hi})"))
    }
}

impl DecoderConfig {
    /// Check every numeric setting against a sane range (NaN and infinite
    /// values fail too). Host bindings call this before decoding; a config
    /// that fails could make the decoder allocate without bound or spin.
    pub fn validate(&self) -> Result<(), String> {
        check_range("min_peak_db", self.min_peak_db, -100.0, 100.0)?;
        for (i, &s) in self.first_pass_smooth_s.iter().enumerate() {
            check_range(&format!("first_pass_smooth_s[{i}]"), s, 0.0005, 1.0)?;
        }
        check_range("smooth_dits", self.smooth_dits, 0.01, 10.0)?;
        check_range("refine_passes", self.refine_passes, 0, 16)?;
        check_range("max_misfit", self.max_misfit, 0.0, 10.0)?;
        check_range("smooth_stages", self.smooth_stages, 1, 8)?;
        check_range("adaptive_window_dits", self.adaptive_window_dits, 0.0, 1000.0)?;
        check_range("lm_weight", self.lm_weight, 0.0, 100.0)?;
        check_range("beam", self.beam, 1, 1024)?;
        check_range("prior_uniform", self.prior_uniform, 0.0, 1.0)?;
        check_range("flip_base", self.flip_base, -100.0, 100.0)?;
        check_range("switch_penalty", self.switch_penalty, 0.0, 100.0)?;
        check_range("code_weight", self.code_weight, 0.0, 100.0)?;
        Ok(())
    }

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
