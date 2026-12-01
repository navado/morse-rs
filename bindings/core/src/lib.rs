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

use morse_decoder::{decode_file, decode_pcm, Pcm};
pub use morse_decoder::{DecodeResult, DecoderConfig, StreamConfig, StreamDecoder, StreamEvent};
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
