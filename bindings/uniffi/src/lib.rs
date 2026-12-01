//! UniFFI interface (proc macros) for Swift, Kotlin and Python.
//!
//! Configuration is a JSON object string, as in the other bindings, so new
//! decoder settings need no interface change. Results and events are typed
//! records; they are filled from the decoder's JSON, so new fields there do
//! not break this crate (they show up in `json`, and unknown event kinds as
//! `StreamEvent::Other`).

use std::sync::{Arc, Mutex};

use serde_json::Value;

uniffi::setup_scaffolding!();

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum MorseError {
    /// Invalid configuration or arguments.
    #[error("{msg}")]
    Config { msg: String },
    /// The file could not be read or decoded.
    #[error("{msg}")]
    Io { msg: String },
}

fn config_err(msg: String) -> MorseError {
    MorseError::Config { msg }
}

/// Result of a batch decode.
#[derive(Debug, Clone, uniffi::Record)]
pub struct DecodeResult {
    pub text: String,
    /// Code groups as sent, e.g. `[".-", "-...", " "]`; `" "` is a word break.
    pub raw: Vec<String>,
    pub carrier_hz: Option<f32>,
    pub wpm: Option<f32>,
    pub snr_db: Option<f32>,
    pub timing_misfit: Option<f32>,
    /// `ok`, `no_signal` or `low_confidence`.
    pub status: String,
    /// The full result as JSON (includes fields added later).
    pub json: String,
}

/// Streaming event. Host contract: keep the final text and a map
/// seg -> text of provisional segments; show final text + map values in seg
/// order. `Partial` adds a segment, `Revise` replaces its text (empty:
/// removed), `Final` removes it and appends its text to the final text.
#[derive(Debug, Clone, uniffi::Enum)]
pub enum StreamEvent {
    Partial {
        seg: u64,
        text: String,
        raw: String,
        start_s: f64,
        end_s: f64,
    },
    Revise {
        seg: u64,
        text: String,
        raw: String,
    },
    Final {
        seg: u64,
        text: String,
        raw: String,
    },
    Meta {
        status: String,
        carrier_hz: Option<f32>,
        wpm: Option<f32>,
        snr_db: Option<f32>,
    },
    /// An event kind this binding does not know yet, as JSON.
    Other {
        json: String,
    },
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or_default().to_string()
}

fn f(v: &Value, k: &str) -> Option<f32> {
    v.get(k).and_then(Value::as_f64).map(|x| x as f32)
}

fn result_from(v: Value) -> DecodeResult {
    DecodeResult {
        text: s(&v, "text"),
        raw: v.get("raw").and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
        carrier_hz: f(&v, "carrier_hz"),
        wpm: f(&v, "wpm"),
        snr_db: f(&v, "snr_db"),
        timing_misfit: f(&v, "timing_misfit"),
        status: s(&v, "status"),
        json: v.to_string(),
    }
}

fn event_from(v: Value) -> StreamEvent {
    let seg = v.get("seg").and_then(Value::as_u64).unwrap_or_default();
    match v.get("kind").and_then(Value::as_str) {
        Some("partial") => StreamEvent::Partial {
            seg,
            text: s(&v, "text"),
            raw: s(&v, "raw"),
            start_s: v.get("start_s").and_then(Value::as_f64).unwrap_or_default(),
            end_s: v.get("end_s").and_then(Value::as_f64).unwrap_or_default(),
        },
        Some("revise") => StreamEvent::Revise { seg, text: s(&v, "text"), raw: s(&v, "raw") },
        Some("final") => StreamEvent::Final { seg, text: s(&v, "text"), raw: s(&v, "raw") },
        Some("meta") => StreamEvent::Meta { status: s(&v, "status"), carrier_hz: f(&v, "carrier_hz"), wpm: f(&v, "wpm"), snr_db: f(&v, "snr_db") },
        _ => StreamEvent::Other { json: v.to_string() },
    }
}

fn to_value<T: serde::Serialize>(x: &T) -> Value {
    serde_json::from_str(&morse_bind::to_json(x)).unwrap_or(Value::Null)
}

fn events(ev: &[morse_bind::StreamEvent]) -> Vec<StreamEvent> {
    match to_value(&ev) {
        Value::Array(a) => a.into_iter().map(event_from).collect(),
        _ => vec![],
    }
}

/// Library version.
#[uniffi::export]
pub fn version() -> String {
    morse_bind::VERSION.to_string()
}

/// Default configuration as JSON (stream keys, decoder keys under `decoder`).
#[uniffi::export]
pub fn default_config_json() -> String {
    morse_bind::default_config_json()
}

/// Batch-decode mono PCM at `sample_rate` Hz.
#[uniffi::export]
pub fn decode_pcm(samples: Vec<f32>, sample_rate: u32, config_json: Option<String>) -> Result<DecodeResult, MorseError> {
    morse_bind::decode_samples(samples, sample_rate, config_json.as_deref()).map(|r| result_from(to_value(&r))).map_err(config_err)
}

/// Batch-decode an audio file (WAV).
#[uniffi::export]
pub fn decode_file(path: String, config_json: Option<String>) -> Result<DecodeResult, MorseError> {
    morse_bind::decoder_config(config_json.as_deref()).map_err(config_err)?;
    morse_bind::decode_path(&path, config_json.as_deref()).map(|r| result_from(to_value(&r))).map_err(|msg| MorseError::Io { msg })
}

/// Batch-decode mono PCM with manual priors (JSON object: `wpm`,
/// `carrier_hz`, `alphabet`, `packs`, `polarity`, `front_end`, `weight`).
#[uniffi::export]
pub fn decode_pcm_with_priors(samples: Vec<f32>, sample_rate: u32, config_json: Option<String>, priors_json: Option<String>) -> Result<DecodeResult, MorseError> {
    morse_bind::decode_samples_with_priors(samples, sample_rate, config_json.as_deref(), priors_json.as_deref()).map(|r| result_from(to_value(&r))).map_err(config_err)
}

/// Priors (JSON) a snapshot gives `elapsed_s` after it was taken (`None`:
/// by the wall clock), half-life `half_life_s` (`None`: 600 s).
#[uniffi::export]
pub fn priors_from_snapshot(snapshot_json: String, elapsed_s: Option<f64>, half_life_s: Option<f64>) -> Result<String, MorseError> {
    morse_bind::priors_from_snapshot(&snapshot_json, elapsed_s, half_life_s).map_err(config_err)
}

/// A loaded language pack.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PackInfo {
    /// Id to name in a config's `packs`, e.g. `"ru"`.
    pub id: String,
    pub name: String,
    /// BCP 47 language tag.
    pub lang: String,
    /// Code table id, e.g. `"cyrillic-ru"`.
    pub table: String,
}

impl From<morse_bind::PackInfo> for PackInfo {
    fn from(p: morse_bind::PackInfo) -> Self {
        Self { id: p.id, name: p.name, lang: p.lang, table: p.table }
    }
}

/// Load a language pack from `.mpk` bytes (ship the files you need from
/// the repository's `packs/` as app resources; only `en` is built in).
/// Name its id in a config's `packs` afterwards. Loading the same pack
/// again is free.
#[uniffi::export]
pub fn load_pack(bytes: Vec<u8>) -> Result<PackInfo, MorseError> {
    morse_bind::load_pack(&bytes).map(PackInfo::from).map_err(config_err)
}

/// Every loaded language pack, the built-in `en` first.
#[uniffi::export]
pub fn loaded_packs() -> Vec<PackInfo> {
    morse_bind::loaded_packs().into_iter().map(PackInfo::from).collect()
}

/// Streaming decoder. Thread-safe (calls are serialised); feed it from one
/// audio thread for meaningful stream time.
#[derive(uniffi::Object)]
pub struct StreamDecoder {
    inner: Mutex<morse_bind::StreamDecoder>,
}

impl StreamDecoder {
    fn with<T>(&self, f: impl FnOnce(&mut morse_bind::StreamDecoder) -> T) -> T {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut g)
    }
}

#[uniffi::export]
impl StreamDecoder {
    /// `config_json` may include `pin_hz` to fix the carrier.
    #[uniffi::constructor]
    pub fn new(sample_rate: u32, config_json: Option<String>) -> Result<Arc<Self>, MorseError> {
        let d = morse_bind::new_stream(sample_rate, config_json.as_deref()).map_err(config_err)?;
        Ok(Arc::new(Self { inner: Mutex::new(d) }))
    }

    /// A decoder starting from manual priors (JSON, see `decode_pcm_with_priors`).
    #[uniffi::constructor]
    pub fn with_priors(sample_rate: u32, config_json: Option<String>, priors_json: Option<String>) -> Result<Arc<Self>, MorseError> {
        let d = morse_bind::new_stream_with_priors(sample_rate, config_json.as_deref(), priors_json.as_deref()).map_err(config_err)?;
        Ok(Arc::new(Self { inner: Mutex::new(d) }))
    }

    /// A decoder resuming a JSON snapshot; its beliefs fade with the time
    /// since it was taken (half-life `half_life_s`, `None`: 600 s).
    #[uniffi::constructor]
    pub fn resume(sample_rate: u32, config_json: Option<String>, snapshot_json: String, half_life_s: Option<f64>) -> Result<Arc<Self>, MorseError> {
        let d = morse_bind::resume_stream(sample_rate, config_json.as_deref(), &snapshot_json, half_life_s).map_err(config_err)?;
        Ok(Arc::new(Self { inner: Mutex::new(d) }))
    }

    /// What the decoder has learned, as a versioned JSON snapshot (no
    /// audio); `text_context: false` leaves the decoded characters out.
    pub fn snapshot(&self, text_context: bool) -> String {
        self.with(|d| morse_bind::snapshot_json(d, text_context))
    }

    /// Feed samples; returns the events since the last call.
    pub fn push(&self, samples: Vec<f32>) -> Vec<StreamEvent> {
        self.with(|d| {
            d.push(&samples);
            events(&d.poll())
        })
    }

    /// End of input: finalise everything (stream time continues).
    pub fn flush(&self) -> Vec<StreamEvent> {
        self.with(|d| events(&d.flush()))
    }

    /// Final text followed by the provisional segments.
    pub fn text(&self) -> String {
        self.with(|d| d.text())
    }

    pub fn sample_rate(&self) -> u32 {
        self.with(|d| d.sample_rate())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_and_silence() {
        assert!(matches!(decode_pcm(vec![0.0; 10], 8000, Some(r#"{"x":1}"#.into())), Err(MorseError::Config { .. })));
        assert!(matches!(decode_file("/nonexistent.wav".into(), None), Err(MorseError::Io { .. })));
        let r = decode_pcm(vec![0.0; 8000], 8000, None).unwrap();
        assert_eq!(r.status, "no_signal");
        assert!(StreamDecoder::new(0, None).is_err());
    }

    #[test]
    fn session_state() {
        let d = StreamDecoder::with_priors(8000, None, Some(r#"{"wpm":24,"carrier_hz":800}"#.into())).unwrap();
        let snap = d.snapshot(true);
        assert!(snap.contains("\"carrier_hz\":800"), "{snap}");
        assert!(StreamDecoder::resume(8000, None, snap.clone(), Some(120.0)).is_ok());
        assert!(matches!(StreamDecoder::resume(8000, None, "{}".into(), None), Err(MorseError::Config { .. })));
        let p = priors_from_snapshot(snap, Some(0.0), None).unwrap();
        assert!(p.contains("\"wpm\":24"), "{p}");
        assert_eq!(decode_pcm_with_priors(vec![0.0; 8000], 8000, None, Some(p)).unwrap().status, "no_signal");
        assert!(StreamDecoder::with_priors(8000, None, Some(r#"{"wpm":"fast"}"#.into())).is_err());
    }

    #[test]
    fn packs_load_and_decode_russian() {
        let ru = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../packs/ru.mpk")).unwrap();
        let p = load_pack(ru.clone()).unwrap();
        assert_eq!(p.id, "ru");
        assert_eq!(load_pack(ru).unwrap(), p);
        assert!(loaded_packs().iter().any(|q| q.id == "ru"));
        assert!(matches!(load_pack(vec![0; 37]), Err(MorseError::Config { .. })));
        let x = morse_bind::fixtures::render_text(morse_bind::fixtures::RU_TEXT, "cyrillic-ru", 20.0, 8000).unwrap();
        assert_eq!(decode_pcm(x, 8000, Some(r#"{"packs":["ru"]}"#.into())).unwrap().text, morse_bind::fixtures::RU_TEXT);
        assert!(StreamDecoder::new(100, None).is_err());
        assert!(StreamDecoder::new(8000, Some(r#"{"analysis_hop_s":0}"#.into())).is_err());
    }

    #[test]
    fn unknown_event_kind_is_kept() {
        let e = event_from(serde_json::json!({"kind": "alphabet", "name": "latin"}));
        assert!(matches!(e, StreamEvent::Other { json } if json.contains("alphabet")));
    }
}
