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
//!
//! `channels` (`"all"`, `"strongest"`, `{"top_n": ...}`) selects carriers
//! for the multi-channel batch decode (`decode_channels`) only. The
//! single-result calls (`decode_samples`, `decode_path`, the `_with_priors`
//! variants) read one carrier and a stream follows one carrier, so they
//! reject any value other than the default `"all"` with an error that
//! points at the multi-channel call.
//!
//! Every numeric setting is range-checked (`StreamConfig::validate`), the
//! sample rate must be within `MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE`
//! (1000..=384000 Hz) and `pin_hz` / a prior `carrier_hz` must lie between
//! 0 and the Nyquist frequency: out-of-range values are errors, never hangs
//! or panics.
//!
//! Language packs other than the built-in `en` are not compiled into the
//! bindings: the host loads `.mpk` files (the repository's `packs/`) with
//! `load_pack`, then names their ids in `packs`.

#[cfg(feature = "fixtures")]
pub mod fixtures;

use morse_decoder::{
    check_carrier, check_sample_rate, decode_file, decode_pcm, decode_pcm_channels, decode_pcm_with_priors, now_unix_ms, ChannelMode, DecodeError, Pack, Pcm, SnapshotOptions,
    DEFAULT_HALF_LIFE_S,
};
pub use morse_decoder::{DecodeResult, DecoderConfig, Priors, SessionState, StreamConfig, StreamDecoder, StreamEvent, MAX_SAMPLE_RATE, MIN_SAMPLE_RATE};
use serde_json::{Map, Value};

/// Version of the bindings (the workspace version).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Version of the binary interfaces (C ABI, legacy WASM exports). Bumped
/// when a function changes its signature or meaning; additions keep it.
pub const ABI_VERSION: u32 = 1;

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
/// A `channels` value other than the default is an error: a stream
/// follows one carrier.
pub fn stream_options(json: Option<&str>) -> Result<StreamOptions, Error> {
    let o = parse_options(json)?;
    if o.cfg.decoder.channels != ChannelMode::default() {
        return Err(format!(
            "invalid config: `channels` = {} does not apply to stream decoders (a stream follows one carrier; `pin_hz` picks it); leave `channels` out, or use the multi-channel batch decode",
            to_json(&o.cfg.decoder.channels)
        ));
    }
    Ok(o)
}

/// `stream_options` without the `channels` check.
fn parse_options(json: Option<&str>) -> Result<StreamOptions, Error> {
    let patch = parse_object(json)?;
    let mut stream = serde_json::to_value(StreamConfig::default()).map_err(|e| e.to_string())?;
    let mut pin_hz = None;
    for (k, v) in patch {
        if k == PIN_KEY {
            pin_hz = match v {
                Value::Null => None,
                v => Some(v.as_f64().filter(|f| f.is_finite()).ok_or("`pin_hz` must be a finite number")? as f32),
            };
            continue;
        }
        let obj = stream.as_object_mut().ok_or("stream config is not an object")?;
        let target = if obj.contains_key(&k) { obj.get_mut(&k) } else { obj.get_mut("decoder").and_then(|d| d.get_mut(&k)) };
        let Some(target) = target else { return Err(format!("unknown config key `{k}`")) };
        if target.is_object() && v.is_object() {
            merge(target, &v, &k)?;
        } else {
            *target = v;
        }
    }
    let cfg: StreamConfig = serde_json::from_value(stream).map_err(|e| format!("invalid config: {e}"))?;
    cfg.validate().map_err(|e| format!("invalid config: {e}"))?;
    Ok(StreamOptions { cfg, pin_hz })
}

/// Decoder settings for a single-result batch decode from a configuration
/// object (stream-only keys ignored). A `channels` value other than the
/// default is an error that points at the multi-channel decode.
pub fn decoder_config(json: Option<&str>) -> Result<DecoderConfig, Error> {
    let cfg = parse_options(json)?.cfg.decoder;
    if cfg.channels != ChannelMode::default() {
        return Err(format!(
            "invalid config: `channels` = {} selects carriers for the multi-channel decode only (C `morse_decode_pcm_channels`, Python `decode_channels`, JavaScript `decodeChannels`, Swift/Kotlin `decodePcmChannels`, JVM `MorseRs.decodeChannels`); this call decodes one carrier, the strongest keyed one: leave `channels` out",
            to_json(&cfg.channels)
        ));
    }
    Ok(cfg)
}

/// Decoder settings for the multi-channel decode (`decode_channels`): as
/// `decoder_config`, `channels` included.
pub fn channels_config(json: Option<&str>) -> Result<DecoderConfig, Error> {
    Ok(parse_options(json)?.cfg.decoder)
}

/// One carrier of a multi-channel decode (`decode_channels`), as the
/// bindings return it: JSON `{"id","freq_hz","snr_db","freq_range_hz","result"}`.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct ChannelDecode {
    /// Rank by strength, 0 = strongest.
    pub id: usize,
    /// Frequency where the long-term spectrum peaks, Hz.
    pub freq_hz: f32,
    /// Peak over the spectral floor, dB.
    pub snr_db: f32,
    /// Lowest and highest frequency of the drift track, Hz (both equal to
    /// `freq_hz` for a steady carrier or with `track_drift` off).
    pub freq_range_hz: [f32; 2],
    /// What the carrier says.
    pub result: DecodeResult,
}

/// Multi-channel batch decode of mono PCM: every carrier the config's
/// `channels` selects (default `"all"`), each decoded on its own, strongest
/// first (`morse_decoder::decode_pcm_channels`). Tone input only: no tap
/// front end, no priors.
pub fn decode_channels(samples: Vec<f32>, sr: u32, json: Option<&str>) -> Result<Vec<ChannelDecode>, Error> {
    check_rate(sr)?;
    let cfg = channels_config(json)?;
    Ok(decode_pcm_channels(&Pcm { sr, samples }, &cfg)
        .into_iter()
        .map(|c| ChannelDecode {
            id: c.channel.id,
            freq_hz: c.channel.freq_hz,
            snr_db: c.channel.snr_db,
            freq_range_hz: [c.channel.freq_range_hz.0, c.channel.freq_range_hz.1],
            result: c.result,
        })
        .collect())
}

/// Defaults as JSON: the stream settings with the decoder's nested under
/// `decoder`. Any key in here may be passed back (flat or nested).
pub fn default_config_json() -> String {
    to_json(&StreamConfig::default())
}

/// `Err` unless `sr` is a supported sample rate (1000..=384000 Hz).
pub fn check_rate(sr: u32) -> Result<(), Error> {
    check_sample_rate(sr)
}

/// Parse a stream configuration for `sr` Hz: also checks the rate and `pin_hz`.
fn stream_options_for(sr: u32, json: Option<&str>) -> Result<StreamOptions, Error> {
    check_rate(sr)?;
    let o = stream_options(json)?;
    if let Some(f) = o.pin_hz {
        check_carrier(PIN_KEY, f, sr)?;
    }
    Ok(o)
}

/// Range checks of manual priors at `sr` Hz.
fn check_priors(p: &Priors, sr: Option<u32>) -> Result<(), Error> {
    if let Some(w) = p.wpm {
        if !(w.is_finite() && (1.0..=300.0).contains(&w)) {
            return Err(format!("invalid priors: `wpm` = {w} is out of range (1..=300)"));
        }
    }
    if let Some(f) = p.carrier_hz {
        match sr {
            Some(sr) => check_carrier("carrier_hz", f, sr).map_err(|e| format!("invalid priors: {e}"))?,
            None if !(f.is_finite() && f > 0.0) => return Err(format!("invalid priors: `carrier_hz` = {f} must be a positive number")),
            None => {}
        }
    }
    if !(0.0..=1.0).contains(&p.weight) {
        return Err(format!("invalid priors: `weight` = {} is out of range (0..=1)", p.weight));
    }
    Ok(())
}

/// A stream decoder for `sr` Hz from a configuration object.
pub fn new_stream(sr: u32, json: Option<&str>) -> Result<StreamDecoder, Error> {
    let o = stream_options_for(sr, json)?;
    Ok(match o.pin_hz {
        Some(f) => StreamDecoder::pinned(sr, o.cfg, f),
        None => StreamDecoder::new(sr, o.cfg),
    })
}

/// Batch-decode mono PCM.
pub fn decode_samples(samples: Vec<f32>, sr: u32, json: Option<&str>) -> Result<DecodeResult, Error> {
    check_rate(sr)?;
    let cfg = decoder_config(json)?;
    Ok(decode_pcm(&Pcm { sr, samples }, &cfg))
}

/// Why `decode_path_detailed` failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathError {
    /// Invalid configuration.
    Config(Error),
    /// The file could not be read (missing, permissions, a directory).
    Io(Error),
    /// The file was read but is not audio this library decodes.
    Decode(Error),
}

impl std::fmt::Display for PathError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PathError::Config(m) | PathError::Io(m) | PathError::Decode(m) => f.write_str(m),
        }
    }
}

/// Batch-decode a file: WAV audio, or a `.y4m` video through the video
/// front end (the name is kept for compatibility).
pub fn decode_path(path: &str, json: Option<&str>) -> Result<DecodeResult, Error> {
    decode_path_detailed(path, json).map_err(|e| e.to_string())
}

/// `decode_path` with the kind of failure, for hosts that map them to
/// different exceptions.
pub fn decode_path_detailed(path: &str, json: Option<&str>) -> Result<DecodeResult, PathError> {
    let cfg = decoder_config(json).map_err(PathError::Config)?;
    decode_file(std::path::Path::new(path), &cfg).map_err(|e| {
        let msg = format!("{path}: {e}");
        match e {
            DecodeError::Io(_) | DecodeError::Wav(morse_decoder::HoundError::IoError(_)) => PathError::Io(msg),
            _ => PathError::Decode(msg),
        }
    })
}

// ------------------------------------------------------------ language packs

/// A loaded language pack.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct PackInfo {
    /// Id to name in `packs` (e.g. `"ru"`).
    pub id: String,
    pub name: String,
    /// BCP 47 language tag.
    pub lang: String,
    /// Code table id, e.g. `"cyrillic-ru"`.
    pub table: String,
}

impl PackInfo {
    fn of(p: &Pack) -> Self {
        Self { id: p.id.clone(), name: p.name.clone(), lang: p.lang.clone(), table: p.table.id.clone() }
    }
}

/// Load a language pack (`.mpk` bytes, e.g. a file from `packs/`) so its
/// id can be named in `packs`. Loading the same pack again is free; a
/// different pack with the same id replaces it for later decoders.
pub fn load_pack(bytes: &[u8]) -> Result<PackInfo, Error> {
    let p = Pack::from_bytes(bytes).map_err(|e| format!("invalid pack: {e}"))?;
    let info = PackInfo::of(&p);
    morse_decoder::try_register_pack(p).map_err(|e| e.to_string())?;
    Ok(info)
}

/// `load_pack` from a file.
pub fn load_pack_file(path: &str) -> Result<PackInfo, Error> {
    let b = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    load_pack(&b).map_err(|e| format!("{path}: {e}"))
}

/// Every loaded pack (the built-in `en` first).
pub fn loaded_packs() -> Vec<PackInfo> {
    morse_decoder::registered_packs().into_iter().map(PackInfo::of).collect()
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
    check_priors(&p, None)?;
    Ok(p)
}

/// A stream decoder starting from manual priors (see `priors_from_json`).
pub fn new_stream_with_priors(sr: u32, config: Option<&str>, priors: Option<&str>) -> Result<StreamDecoder, Error> {
    let o = stream_options_for(sr, config)?;
    let p = priors_from_json(priors)?;
    check_priors(&p, Some(sr))?;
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
    let o = stream_options_for(sr, config)?;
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
    check_rate(sr)?;
    let cfg = decoder_config(config)?;
    let p = priors_from_json(priors)?;
    check_priors(&p, Some(sr))?;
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

/// Read a little-endian signed 16-bit byte buffer, scaled to [-1, 1).
pub fn f32_from_i16_le_bytes(b: &[u8]) -> Result<Vec<f32>, Error> {
    if !b.len().is_multiple_of(2) {
        return Err(format!("sample buffer of {} bytes is not a whole number of int16", b.len()));
    }
    Ok(b.as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes(*c) as f32 / 32768.0).collect())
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
        let c = channels_config(Some(r#"{"channels":"strongest","emit_low_confidence":true}"#)).unwrap();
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
        assert!(f32_from_i16_le_bytes(&[0, 0, 0]).is_err());
        assert_eq!(f32_from_i16_le_bytes(&[0, 0x80, 0, 0x40]).unwrap(), [-1.0, 0.5]);
    }

    #[test]
    fn ranges_are_checked() {
        for sr in [0, 1, 100, 999, 384_001, u32::MAX] {
            assert!(new_stream(sr, None).err().unwrap().contains("sample rate"), "{sr}");
            assert!(decode_samples(vec![0.0; 100], sr, None).is_err(), "{sr}");
            assert!(new_stream_with_priors(sr, None, None).is_err());
            assert!(decode_samples_with_priors(vec![], sr, None, None).is_err());
        }
        assert!(new_stream(1000, None).is_ok() && new_stream(384_000, None).is_ok());
        for cfg in [
            r#"{"analysis_hop_s":0}"#,
            r#"{"analysis_hop_s":-1}"#,
            r#"{"analysis_hop_s":1e-12}"#,
            r#"{"history_s":1e300}"#,
            r#"{"smooth_stages":1000000000}"#,
            r#"{"refine_passes":1000000000000}"#,
            r#"{"beam":0}"#,
            r#"{"first_pass_smooth_s":[0,0,0,0]}"#,
        ] {
            let e = stream_options(Some(cfg)).unwrap_err();
            assert!(e.contains("out of range"), "{cfg}: {e}");
            assert!(decoder_config(Some(cfg)).is_err(), "{cfg}");
        }
        for pin in ["0", "-700", "4000", "1e30"] {
            let e = new_stream(8000, Some(&format!(r#"{{"pin_hz":{pin}}}"#))).err().unwrap();
            assert!(e.contains("pin_hz"), "{e}");
        }
        assert!(new_stream(8000, Some(r#"{"pin_hz":700}"#)).is_ok());
        for p in [r#"{"carrier_hz":0}"#, r#"{"carrier_hz":-5}"#, r#"{"carrier_hz":5000}"#, r#"{"wpm":1e30}"#, r#"{"weight":-1}"#] {
            assert!(new_stream_with_priors(8000, None, Some(p)).err().unwrap().contains("priors"), "{p}");
            assert!(decode_samples_with_priors(vec![], 8000, None, Some(p)).is_err(), "{p}");
        }
    }

    #[test]
    fn packs_load_and_decode() {
        let ru = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../packs/ru.mpk")).unwrap();
        let info = load_pack(&ru).unwrap();
        assert_eq!((info.id.as_str(), info.lang.as_str()), ("ru", "ru"));
        assert_eq!(load_pack(&ru).unwrap(), info);
        assert!(loaded_packs().iter().any(|p| p.id == "ru"));
        assert!(loaded_packs()[0].id == "en");
        assert!(load_pack(b"MPK1\x01\x00").unwrap_err().contains("invalid pack"));
        assert!(load_pack_file("/nonexistent.mpk").is_err());
        assert!(decoder_config(Some(r#"{"packs":["en","ru"]}"#)).is_ok());
    }

    #[test]
    fn file_errors_have_a_kind() {
        assert!(matches!(decode_path_detailed("/nonexistent.wav", None), Err(PathError::Io(_))));
        assert!(matches!(decode_path_detailed(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"), None), Err(PathError::Decode(_))));
        assert!(matches!(decode_path_detailed("/nonexistent.wav", Some(r#"{"x":1}"#)), Err(PathError::Config(_))));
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
    fn channels_only_for_the_multi_channel_call() {
        // the default passes everywhere
        for cfg in [r#"{"channels":"all"}"#, r#"{"decoder":{"channels":"all"}}"#] {
            assert!(decoder_config(Some(cfg)).is_ok() && stream_options(Some(cfg)).is_ok() && channels_config(Some(cfg)).is_ok(), "{cfg}");
        }
        for cfg in [r#"{"channels":"strongest"}"#, r#"{"decoder":{"channels":{"top_n":{"n":2,"min_snr_db":6}}}}"#] {
            assert!(channels_config(Some(cfg)).is_ok(), "{cfg}");
            let e = decoder_config(Some(cfg)).unwrap_err();
            assert!(e.contains("multi-channel") && e.contains("decode_channels"), "{e}");
            assert!(decode_samples(vec![0.0; 800], 8000, Some(cfg)).is_err());
            assert!(decode_samples_with_priors(vec![0.0; 800], 8000, Some(cfg), None).is_err());
            assert!(matches!(decode_path_detailed("/nonexistent.wav", Some(cfg)), Err(PathError::Config(_))));
            let e = new_stream(8000, Some(cfg)).err().unwrap();
            assert!(e.contains("stream"), "{e}");
            assert!(new_stream_with_priors(8000, Some(cfg), None).is_err());
        }
    }

    #[cfg(feature = "fixtures")]
    #[test]
    fn multi_channel_decode() {
        use morse_decoder::Status;
        // two stations: 700 Hz, and 1300 Hz at half the amplitude
        let a = fixtures::render_text_at("CQ CQ DE W1ABC", "itu", 20.0, 8000, 700.0, 0.5).unwrap();
        let b = fixtures::render_text_at("TEST DE K9XYZ", "itu", 24.0, 8000, 1300.0, 0.25).unwrap();
        let x: Vec<f32> = (0..a.len().max(b.len())).map(|i| a.get(i).unwrap_or(&0.0) + b.get(i).unwrap_or(&0.0)).collect();
        let all = decode_channels(x.clone(), 8000, None).unwrap();
        let texts: Vec<(f32, &str)> = all.iter().map(|c| (c.freq_hz, c.result.text.as_str())).collect();
        assert!(all.len() >= 2, "{texts:?}");
        assert!((all[0].freq_hz - 700.0).abs() < 10.0 && all[0].result.text == "CQ CQ DE W1ABC" && all[0].result.status == Status::Ok, "{texts:?}");
        assert!(all.iter().any(|c| (c.freq_hz - 1300.0).abs() < 10.0 && c.result.text == "TEST DE K9XYZ"), "{texts:?}");
        let one = decode_channels(x.clone(), 8000, Some(r#"{"channels":"strongest"}"#)).unwrap();
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].result.text, "CQ CQ DE W1ABC");
        let j = to_json(&one);
        assert!(j.starts_with(r#"[{"id":0,"freq_hz":"#) && j.contains(r#""freq_range_hz":["#) && j.contains(r#""result":{"text":"#), "{j}");
        // the single-result call takes the strongest keyed carrier
        assert_eq!(decode_samples(x, 8000, None).unwrap().text, "CQ CQ DE W1ABC");
        assert!(decode_channels(vec![], 8000, None).unwrap().is_empty());
        assert!(decode_channels(vec![0.0; 10], 100, None).is_err());
        assert!(decode_channels(vec![0.0; 10], 8000, Some(r#"{"bema":1}"#)).is_err());
    }

    #[test]
    fn defaults_round_trip() {
        let o = stream_options(Some(&default_config_json())).unwrap();
        assert_eq!(o.cfg, StreamConfig::default());
    }
}
