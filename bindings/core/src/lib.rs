//! Glue shared by every host binding (C, Python, UniFFI, WASM).
//!
//! Configuration crosses the boundary as a JSON object so that new
//! `DecoderConfig` / `StreamConfig` fields reach every host without an ABI
//! change. The object is merged over the defaults:
//!
//! - keys of `StreamConfig` (`history_s`, `analysis_hop_s`, ...) set the stream;
//! - `decoder` is merged into the decoder settings;
//! - any other key that names a `DecoderConfig` field (`lm_weight`, `beam`,
//!   `channels`, ...) sets that field, so hosts can pass a flat dict;
//! - `pin_hz` fixes a stream decoder to one carrier (band view);
//! - nested objects merge key by key, everything else replaces;
//! - an unknown key is an error (typos do not pass silently).
//!
//! Batch decoding accepts the same object and ignores the stream-only keys.

#[cfg(feature = "fixtures")]
pub mod fixtures;

use morse_decoder::{decode_file, decode_pcm, decode_pcm_with_priors, now_unix_ms, Pcm, SnapshotOptions, DEFAULT_HALF_LIFE_S};
pub use morse_decoder::{DecodeResult, DecoderConfig, Priors, SessionState, StreamConfig, StreamDecoder, StreamEvent};
use serde_json::{Map, Value};

/// Version of the bindings (the workspace version).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Errors are plain strings: every host turns them into its own exception.
pub type Error = String;

/// Key that pins a stream decoder to a carrier frequency, Hz.
pub const PIN_KEY: &str = "pin_hz";

/// Parsed configuration for a stream decoder.
#[derive(Debug, Clone)]
pub struct StreamOptions {
    pub cfg: StreamConfig,
    pub pin_hz: Option<f32>,
}

fn merge(base: &mut Value, patch: &Value, path: &str) -> Result<(), Error> {
    match (base, patch) {
        (Value::Object(b), Value::Object(p)) => {
            for (k, v) in p {
                let here = if path.is_empty() { k.clone() } else { format!("{path}.{k}") };
                match b.get_mut(k) {
                    Some(bv) if bv.is_object() && v.is_object() => merge(bv, v, &here)?,
                    Some(bv) => *bv = v.clone(),
                    None => return Err(format!("unknown config key `{here}`")),
                }
            }
            Ok(())
        }
        (b, p) => {
            *b = p.clone();
            Ok(())
        }
    }
}

fn parse_object(json: Option<&str>) -> Result<Map<String, Value>, Error> {
    let s = json.map(str::trim).unwrap_or("");
    if s.is_empty() || s == "null" {
        return Ok(Map::new());
    }
    match serde_json::from_str::<Value>(s).map_err(|e| format!("config is not valid JSON: {e}"))? {
        Value::Object(m) => Ok(m),
        _ => Err("config must be a JSON object".into()),
    }
}

/// Parse a configuration object (see the crate docs) for a stream decoder.
pub fn stream_options(json: Option<&str>) -> Result<StreamOptions, Error> {
    let patch = parse_object(json)?;
    let mut stream = serde_json::to_value(StreamConfig::default()).map_err(|e| e.to_string())?;
    let mut pin_hz = None;
    for (k, v) in patch {
        if k == PIN_KEY {
            pin_hz = match v {
                Value::Null => None,
                v => Some(v.as_f64().ok_or("`pin_hz` must be a number")? as f32),
            };
            continue;
        }
        let obj = stream.as_object_mut().ok_or("stream config is not an object")?;
        let target = if obj.contains_key(&k) {
            obj.get_mut(&k)
        } else {
            obj.get_mut("decoder").and_then(|d| d.get_mut(&k))
        };
        let Some(target) = target else { return Err(format!("unknown config key `{k}`")) };
        if target.is_object() && v.is_object() {
            merge(target, &v, &k)?;
        } else {
            *target = v;
        }
    }
    let cfg = serde_json::from_value(stream).map_err(|e| format!("invalid config: {e}"))?;
    Ok(StreamOptions { cfg, pin_hz })
}

/// Decoder settings from a configuration object (stream-only keys ignored).
pub fn decoder_config(json: Option<&str>) -> Result<DecoderConfig, Error> {
    Ok(stream_options(json)?.cfg.decoder)
}

/// Defaults as JSON: the stream settings with the decoder's nested under
/// `decoder`. Any key in here may be passed back (flat or nested).
pub fn default_config_json() -> String {
    to_json(&StreamConfig::default())
}

/// A stream decoder for `sr` Hz from a configuration object.
pub fn new_stream(sr: u32, json: Option<&str>) -> Result<StreamDecoder, Error> {
    if sr == 0 {
        return Err("sample rate must be positive".into());
    }
    let o = stream_options(json)?;
    Ok(match o.pin_hz {
        Some(f) => StreamDecoder::pinned(sr, o.cfg, f),
        None => StreamDecoder::new(sr, o.cfg),
    })
}

/// Batch-decode mono PCM.
pub fn decode_samples(samples: Vec<f32>, sr: u32, json: Option<&str>) -> Result<DecodeResult, Error> {
    if sr == 0 {
        return Err("sample rate must be positive".into());
    }
    let cfg = decoder_config(json)?;
    Ok(decode_pcm(&Pcm { sr, samples }, &cfg))
}

/// Batch-decode an audio file (WAV).
pub fn decode_path(path: &str, json: Option<&str>) -> Result<DecodeResult, Error> {
    let cfg = decoder_config(json)?;
    decode_file(std::path::Path::new(path), &cfg).map_err(|e| format!("{path}: {e}"))
}

// ------------------------------------------------------------ session state

/// Manual priors from a JSON object: `wpm`, `carrier_hz`, `alphabet`
/// (pack id, table id or script such as `"cyrillic"`), `packs`, `polarity`
/// (`"bright"`/`"dark"`), `front_end` (`"tone"`/`"taps"`/`"video"`),
/// `weight` (0..1, default 1). Unknown keys and unloaded packs are errors.
pub fn priors_from_json(json: Option<&str>) -> Result<Priors, Error> {
    let m = parse_object(json)?;
    let known = serde_json::to_value(Priors::default()).map_err(|e| e.to_string())?;
    if let Some(k) = m.keys().find(|k| known.get(k.as_str()).is_none()) {
        return Err(format!("unknown priors key `{k}`"));
    }
    let p: Priors = serde_json::from_value(Value::Object(m)).map_err(|e| format!("invalid priors: {e}"))?;
    p.pack_ids()?;
    Ok(p)
}

/// A stream decoder starting from manual priors (see `priors_from_json`).
pub fn new_stream_with_priors(sr: u32, config: Option<&str>, priors: Option<&str>) -> Result<StreamDecoder, Error> {
    if sr == 0 {
        return Err("sample rate must be positive".into());
    }
    let o = stream_options(config)?;
    let p = priors_from_json(priors)?;
    Ok(match o.pin_hz {
        Some(f) => StreamDecoder::pinned_with_priors(sr, o.cfg, f, &p),
        None => StreamDecoder::with_priors(sr, o.cfg, &p),
    })
}

/// Parse a snapshot (JSON of any supported version).
pub fn session_from_json(json: &str) -> Result<SessionState, Error> {
    SessionState::from_json(json).map_err(|e| e.to_string())
}

/// A stream decoder resuming a snapshot (JSON). `half_life_s`: how fast
/// its beliefs fade (default `DEFAULT_HALF_LIFE_S`); the wall clock gives
/// the elapsed time where there is one.
pub fn resume_stream(sr: u32, config: Option<&str>, snapshot: &str, half_life_s: Option<f64>) -> Result<StreamDecoder, Error> {
    resume_stream_at(sr, config, snapshot, None, half_life_s)
}

/// `resume_stream` with the time since the snapshot given by the host
/// (`None`: by the wall clock; hosts without one, such as WebAssembly, pass it).
pub fn resume_stream_at(sr: u32, config: Option<&str>, snapshot: &str, elapsed_s: Option<f64>, half_life_s: Option<f64>) -> Result<StreamDecoder, Error> {
    if sr == 0 {
        return Err("sample rate must be positive".into());
    }
    let o = stream_options(config)?;
    let s = session_from_json(snapshot)?;
    let hl = half_life_s.unwrap_or(DEFAULT_HALF_LIFE_S);
    let el = elapsed_s.or_else(|| s.elapsed_s(now_unix_ms())).unwrap_or(0.0);
    let p = Priors::from_session(&s, el, hl);
    Ok(match o.pin_hz {
        Some(f) => StreamDecoder::pinned_with_priors(sr, o.cfg, f, &p),
        None => StreamDecoder::with_priors(sr, o.cfg, &p),
    })
}

/// A stream decoder's snapshot as JSON; `text_context: false` leaves the
/// decoded characters out (privacy).
pub fn snapshot_json(dec: &StreamDecoder, text_context: bool) -> String {
    snapshot_json_at(dec, text_context, None)
}

/// `snapshot_json` stamped with the host's clock (Unix ms; `None`: the
/// system clock where there is one).
pub fn snapshot_json_at(dec: &StreamDecoder, text_context: bool, now_unix_ms: Option<u64>) -> String {
    dec.snapshot_with(SnapshotOptions { text_context, now_unix_ms }).to_json()
}

/// Batch-decode mono PCM with manual priors.
pub fn decode_samples_with_priors(samples: Vec<f32>, sr: u32, config: Option<&str>, priors: Option<&str>) -> Result<DecodeResult, Error> {
    if sr == 0 {
        return Err("sample rate must be positive".into());
    }
    let cfg = decoder_config(config)?;
    let p = priors_from_json(priors)?;
    Ok(decode_pcm_with_priors(&Pcm { sr, samples }, &cfg, &p))
}

/// Priors a snapshot gives `elapsed_s` after it was taken, as JSON (what
/// `resume_stream` would use), e.g. for a batch decode of the same station.
pub fn priors_from_snapshot(snapshot: &str, elapsed_s: Option<f64>, half_life_s: Option<f64>) -> Result<String, Error> {
    let s = session_from_json(snapshot)?;
    let el = elapsed_s.or_else(|| s.elapsed_s(now_unix_ms())).unwrap_or(0.0);
    Ok(to_json(&Priors::from_session(&s, el, half_life_s.unwrap_or(DEFAULT_HALF_LIFE_S))))
}

/// Any serialisable value as JSON (results, events).
pub fn to_json<T: serde::Serialize + ?Sized>(v: &T) -> String {
    serde_json::to_string(v).unwrap_or_else(|e| format!("{{\"error\":{}}}", Value::String(e.to_string())))
}

/// Read a little-endian f32 byte buffer (hosts that pass raw bytes).
pub fn f32_from_le_bytes(b: &[u8]) -> Result<Vec<f32>, Error> {
    if !b.len().is_multiple_of(4) {
        return Err(format!("sample buffer of {} bytes is not a whole number of f32", b.len()));
    }
    Ok(b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_config_is_default() {
        assert_eq!(stream_options(None).unwrap().cfg, StreamConfig::default());
        assert_eq!(stream_options(Some("  ")).unwrap().cfg, StreamConfig::default());
        assert_eq!(decoder_config(Some("{}")).unwrap(), DecoderConfig::default());
    }

    #[test]
    fn flat_and_nested_keys() {
        let o = stream_options(Some(r#"{"beam":8,"history_s":12,"decoder":{"lm_weight":0.5},"pin_hz":700}"#)).unwrap();
        assert_eq!(o.cfg.decoder.beam, 8);
        assert_eq!(o.cfg.decoder.lm_weight, 0.5);
        assert_eq!(o.cfg.history_s, 12.0);
        assert_eq!(o.pin_hz, Some(700.0));
        let c = decoder_config(Some(r#"{"channels":"strongest","emit_low_confidence":true}"#)).unwrap();
        assert!(c.emit_low_confidence);
        assert_eq!(serde_json::to_value(c.channels).unwrap(), serde_json::json!("strongest"));
    }

    #[test]
    fn errors() {
        assert!(stream_options(Some(r#"{"bema":8}"#)).unwrap_err().contains("bema"));
        assert!(stream_options(Some(r#"{"decoder":{"nope":1}}"#)).unwrap_err().contains("decoder.nope"));
        assert!(stream_options(Some(r#"{"beam":"wide"}"#)).unwrap_err().contains("invalid config"));
        assert!(stream_options(Some("[1]")).is_err());
        assert!(stream_options(Some("{")).is_err());
        assert!(new_stream(0, None).is_err());
        assert!(f32_from_le_bytes(&[0, 0, 0]).is_err());
    }

    #[test]
    fn priors_and_snapshots() {
        let p = priors_from_json(Some(r#"{"wpm":22,"carrier_hz":700,"alphabet":"latin"}"#)).unwrap();
        assert_eq!((p.wpm, p.carrier_hz, p.weight), (Some(22.0), Some(700.0), 1.0));
        assert!(priors_from_json(Some(r#"{"wmp":22}"#)).unwrap_err().contains("wmp"));
        assert!(priors_from_json(Some(r#"{"alphabet":"klingon"}"#)).is_err());
        assert!(priors_from_json(None).unwrap().is_empty());
        let d = new_stream_with_priors(8000, Some(r#"{"beam":16}"#), Some(r#"{"wpm":20}"#)).unwrap();
        let snap = snapshot_json(&d, true);
        let s = session_from_json(&snap).unwrap();
        assert_eq!(s.version, morse_decoder::SESSION_VERSION);
        assert_eq!(s.channels[0].timing.as_ref().unwrap().wpm, 20.0);
        assert!(resume_stream(8000, None, &snap, Some(60.0)).is_ok());
        assert!(resume_stream(8000, None, r#"{"version":99,"header":{}}"#, None).err().unwrap().contains("newer"));
        let pj = priors_from_snapshot(&snap, Some(0.0), None).unwrap();
        assert!(pj.contains("\"wpm\":20"), "{pj}");
        let r = decode_samples_with_priors(vec![0.0; 8000], 8000, None, Some(&pj)).unwrap();
        assert_eq!(r.status, morse_decoder::Status::NoSignal);
    }

    #[test]
    fn code_packs_pass_through() {
        // the C, Python, UniFFI and WASM hosts all go through here
        let c = decoder_config(Some(r#"{"codes":["ham-q","contest"],"code_weight":3}"#)).unwrap();
        let ids: Vec<&str> = c.codes.packs().iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["ham-q", "contest"]);
        assert_eq!(c.code_weight, 3.0);
        let s = stream_options(Some(r#"{"decoder":{"codes":["ham"]}}"#)).unwrap();
        assert_eq!(s.cfg.decoder.codes.list().len(), 4);
        assert!(decoder_config(Some(r#"{"codes":["nope"]}"#)).unwrap_err().contains("nope"));
    }

    #[test]
    fn defaults_round_trip() {
        let o = stream_options(Some(&default_config_json())).unwrap();
        assert_eq!(o.cfg, StreamConfig::default());
    }
}
