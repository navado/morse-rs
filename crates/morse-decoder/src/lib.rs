//! Morse decoder: batch ([`decode_pcm`], [`decode_file`]), streaming
//! ([`StreamDecoder`]), session snapshots ([`SessionState`], [`Priors`])
//! and a live capture session ([`LiveSession`]). One module per pipeline
//! stage; each stage is a pure function, and the streaming decoder wraps
//! them with state.
//!
//! Input is mono `f32` PCM (nominally -1..1) at 1000..=384000 Hz
//! ([`MIN_SAMPLE_RATE`], [`MAX_SAMPLE_RATE`]). The API reference with every
//! type and setting is `docs/api/rust.md`; the JSON schemas the bindings
//! share are in `docs/api/json.md`.
//!
//! # Example
//!
//! Batch decode, stream the same audio in 20 ms chunks, then resume a new
//! stream from the first one's snapshot. The test audio comes from
//! `morse-core` (text to timing) and `morse-synth` (timing to audio).
//!
//! ```
//! use morse_core::{encode, timeline, EncodeOpts, TimingParams};
//! use morse_decoder::{decode_pcm, DecoderConfig, Pcm, SessionState, Status, StreamConfig, StreamDecoder, StreamEvent};
//! use morse_synth::{render_audio, ChannelParams, ToneParams};
//!
//! // "CQ DE W1ABC" at 20 WPM on a 700 Hz tone, 8000 Hz, 0.5 s of silence either side
//! let spans = timeline(&encode("CQ DE W1ABC", EncodeOpts::default())?, &TimingParams { wpm: 20.0, ..Default::default() })?;
//! let tone = ToneParams { freq_hz: 700.0, ..Default::default() };
//! let pcm = Pcm { sr: 8000, samples: render_audio(&spans, &tone, &ChannelParams::default(), 8000, 0.5)? };
//!
//! // batch: the whole clip at once
//! let r = decode_pcm(&pcm, &DecoderConfig::default());
//! assert_eq!((r.text.as_str(), r.status), ("CQ DE W1ABC", Status::Ok));
//!
//! // streaming: push chunks of any size, poll events, flush at the end
//! let mut s = StreamDecoder::new(pcm.sr, StreamConfig::default());
//! let mut final_text = String::new();
//! for chunk in pcm.samples.chunks(160) {
//!     s.push(chunk);
//!     for ev in s.poll() {
//!         if let StreamEvent::Final { text, .. } = ev {
//!             final_text.push_str(&text);
//!         }
//!     }
//! }
//! for ev in s.flush() {
//!     if let StreamEvent::Final { text, .. } = ev {
//!         final_text.push_str(&text);
//!     }
//! }
//! assert_eq!(final_text.trim_end(), "CQ DE W1ABC");
//!
//! // session: store what the decoder learned (no audio), resume later
//! let json = s.snapshot().to_json();
//! let state = SessionState::from_json(&json)?;
//! assert_eq!(state.channels[0].carrier_hz.map(|f| f.round()), Some(700.0));
//! let mut resumed = StreamDecoder::resume(pcm.sr, StreamConfig::default(), &state);
//! resumed.push(&pcm.samples);
//! resumed.flush();
//! assert_eq!(resumed.final_text().trim_end(), "CQ DE W1ABC");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

mod ingest;
mod sanitize;
mod types;
pub use sanitize::{clip_outliers, finite_samples, Clipper, CLIP_RATIO};

pub use hound::Error as HoundError;
pub use ingest::{downmix, read_wav};
pub use types::{check_carrier, check_sample_rate, DecodeError, DecodeResult, DecoderConfig, Pcm, Segment, Status, MAX_SAMPLE_RATE, MIN_SAMPLE_RATE};

mod frontend;
pub use frontend::{
    baseband, baseband_tracked, carrier_offset, envelope, envelope_bb, envelope_bb_k, find_carrier, find_carrier_with, find_keyed_carrier, keying_depth, pick_carrier, retune,
    track_carrier, Baseband, Carrier, CarrierSearch, Envelope, FreqTrack, Mixer, ENVELOPE_RATE_HZ, MIN_CARRIER_HZ, MIN_DRIFT_HZ,
};
pub use rustfft::num_complex::Complex;

mod detector;
pub use detector::{detect, detect_adaptive, detect_soft, event_evidence, fade_stats, merge_glitches, soft_detect, soft_levels, soft_llr, soft_window_s, KeyEvent, SoftLevels};

mod timing;
pub use timing::{classify, estimate, fit_score, TimingEstimate};

mod lookup;
mod pipeline;
pub use lookup::{elements_to_text, tokens, Token, UNKNOWN};
pub use pipeline::{
    analyse, decode_at, decode_carrier, decode_file, decode_pcm, decode_tone, evidence_for, fading, non_morse, non_morse_verdict, read_hyp, read_tokens, segments, try_decode_pcm,
    Analysis, DetectorParams,
};

pub mod neural;

mod american;
pub use american::{decode_american, read_american};
mod codes;
pub use codes::{
    annotate, annotate_text, code_pack, country_in, cut_digits, find_code_pack, register_code_pack, registered_code_packs, try_register_code_pack, ActiveCodes, CodeId, CodePack,
    CodePackError, CodePattern, CodeSet, CodeToken, PrefixRange, TokenInfo, BUILTIN_CODE_PACKS, CODE_DEAD, CODE_PACK_VERSION, HAM_CODE_PACKS, MAX_ACTIVE_CODES, MAX_CODE_PACKS,
    MAX_CODE_PACK_BYTES, PAT_CALLSIGN, PAT_CUT, PAT_NEED_DIGIT,
};
mod lattice;
mod pack;
mod prior;
pub use lattice::{decode_lattice, decode_lattice_nbest, decode_lattice_soft, DurClass, DurationModel, Hyp, LatticeConfig};
pub use pack::{
    find_pack, pack, register_pack, registered_packs, try_register_pack, ActivePacks, NgramLm, Pack, PackError, PackId, MAX_ACTIVE, MAX_PACKS, MAX_PACK_BYTES, PACK_VERSION,
};
pub use prior::{sym, sym_of, Prior, SYMBOLS};

mod stream;
pub use stream::{StreamConfig, StreamDecoder, StreamEvent, StreamStats};

mod session;
pub use pipeline::{analyse_with, decode_carrier_with};
pub use session::{
    config_hash, decay, decode_pcm_with_priors, migrate, migrate_with, now_unix_ms, resolve_alphabet, AlphabetBelief, ChannelBelief, DetectorBelief, FrontEnd, Priors,
    SessionError, SessionHeader, SessionState, SnapshotOptions, TimingBelief, DEFAULT_HALF_LIFE_S, SESSION_MAGIC, SESSION_VERSION,
};
pub use timing::{estimate_with, wide_unit, SpeedPrior};

mod channels;
pub use channels::{decode_channels, decode_pcm_channels, find_channels, Channel, ChannelMode, ChannelResult, MIN_CHANNEL_SPACING_HZ};

mod video;
pub use video::{
    decode_frames, decode_y4m, decode_y4m_file, is_y4m, max_wpm, parse_y4m_header, Polarity, VideoConfig, VideoDecode, VideoMeta, Y4mHeader, Y4mReader, MAX_VIDEO_DIM,
    MIN_FRAMES_PER_DIT,
};

mod taps;
pub use taps::{
    classify_medium, decode_pcm_as, decode_taps, detect_onsets, detect_onsets_min, label_onsets, medium_evidence, pair_onsets, tap_baseband, tap_marks, Medium, MediumEvidence,
    MediumMode, Onset, TapLabel, ONSET_SIGMA, STRONG_TAP, TAP_BANDS,
};

pub mod live;
pub use live::{LiveConfig, LiveEvent, LiveSession, LiveText};
