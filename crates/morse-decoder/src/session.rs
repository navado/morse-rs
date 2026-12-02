//! Session state (design section 5b): what the decoder has learned about a
//! station, not the audio. A snapshot lets a host pause and resume, move a
//! session between devices, or start a new recording of a known station
//! without a cold start; `Priors` are the same beliefs given by hand.
//!
//! Format: a versioned serde schema (`SESSION_VERSION`), as JSON or as a
//! compact binary (`MSES` + CBOR of the same tree). Readers go through
//! `serde_json::Value` and `migrate`, so an old snapshot is upgraded step by
//! step to the current schema; a newer version is rejected with a clear
//! error (the host then starts fresh). Unknown fields are ignored and missing
//! optional ones take their defaults, so additive changes need no new version.
//!
//! What is used on resume (the rest is kept for diagnostics and later stages):
//! carrier (immediate lock when fresh, a search hint when stale), speed (a
//! prior in the timing fit), packs (activated when the caller set none),
//! polarity (video), front end (batch medium routing).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::codes::ActiveCodes;
use crate::frontend::{baseband, baseband_tracked, Carrier, CarrierSearch};
use crate::pack::{find_pack, registered_packs, ActivePacks, MAX_ACTIVE};
use crate::pipeline::decode_carrier_with;
use crate::timing::SpeedPrior;
use crate::types::{DecodeResult, DecoderConfig, Pcm};
use crate::video::Polarity;

/// Schema version written by this library.
pub const SESSION_VERSION: u32 = 1;
/// Default half-life of a snapshot's beliefs, seconds.
pub const DEFAULT_HALF_LIFE_S: f64 = 600.0;
/// Magic of the binary form.
pub const SESSION_MAGIC: &[u8; 4] = b"MSES";
/// Largest snapshot accepted, bytes (JSON or binary).
pub const MAX_SESSION_BYTES: usize = 256 * 1024;
/// Weight of a full-strength speed prior, in events (about two characters).
pub const SPEED_PRIOR_EVENTS: f64 = 12.0;
/// A carrier prior at least this strong locks at once; weaker ones only
/// steer the search.
pub const LOCK_WEIGHT: f32 = 0.5;
/// A hinted peak may be this much weaker than the strongest and still win, dB.
pub const HINT_DB: f32 = 10.0;
/// A hinted peak must lie this close to the prior carrier, Hz.
pub const HINT_TOL_HZ: f32 = 40.0;
/// Below this weight a prior is dropped.
pub const MIN_WEIGHT: f32 = 0.05;
/// Characters of decoded text kept as context.
pub const TEXT_CONTEXT_CHARS: usize = 16;

/// Why a snapshot could not be read.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SessionError {
    /// Not a valid snapshot (bad JSON or CBOR, wrong field types).
    #[error("session state is not valid: {0}")]
    Invalid(String),
    /// Written by a newer library; start without it.
    #[error("session state version {found} is newer than this decoder (reads up to {SESSION_VERSION}); starting fresh is safe")]
    Newer { found: u32 },
    /// The `version` field is missing or not a positive integer.
    #[error("session state has no or a bad version field")]
    NoVersion,
    /// The binary form does not start with `SESSION_MAGIC`.
    #[error("not a binary session state (bad magic)")]
    Magic,
    /// Larger than `MAX_SESSION_BYTES`.
    #[error("session state is {0} bytes; the limit is {MAX_SESSION_BYTES}")]
    TooLarge(usize),
}

/// Front end a channel was decoded with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrontEnd {
    /// A keyed tone (radio, oscillator).
    Tone,
    /// Key clicks recorded by a microphone.
    Taps,
    /// A keyed light in a video.
    Video,
}

/// Snapshot metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionHeader {
    /// Library version that wrote the snapshot.
    pub core_version: String,
    /// FNV-1a 64 of the decoder settings (JSON), hex.
    pub config_hash: String,
    /// Wall clock at the snapshot, Unix milliseconds (`None`: unknown,
    /// e.g. WebAssembly without a clock; age then comes from the channel).
    #[serde(default)]
    pub created_unix_ms: Option<u64>,
    /// Stream time at the snapshot, seconds.
    #[serde(default)]
    pub stream_time_s: f64,
    /// Sample rate of the stream, Hz.
    #[serde(default)]
    pub sample_rate: Option<u32>,
}

/// S2 state: levels of the envelope and how events were cut.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DetectorBelief {
    /// Envelope noise floor and mark level (linear, envelope units).
    pub noise_floor: f32,
    pub peak_level: f32,
    /// The soft detector (P(key down)) cut the events.
    pub soft: bool,
    pub smooth_s: f32,
    /// Fading-adaptive or soft level window, seconds (0: one threshold).
    pub window_s: f64,
    /// P(key down) at the end of the stream (the detector's hidden state);
    /// `None`: the threshold detectors keep none.
    pub p_key_down: Option<f32>,
}

/// S3 state: the duration model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimingBelief {
    pub wpm: f32,
    pub dit_s: f64,
    /// Dah over dit mean (3 for textbook keying).
    pub dah_ratio: f64,
    /// Character gap over 3 dits when it is clearly stretched (> 1.2).
    #[serde(default)]
    pub farnsworth: Option<f64>,
    /// Dit and dah means, seconds.
    pub mark_means_s: [f64; 2],
    /// Element, character and word gap means, seconds.
    pub space_means_s: [f64; 3],
    pub mark_vars_s2: [f64; 2],
    pub space_vars_s2: [f64; 3],
    /// Mean timing misfit of the last analysis.
    #[serde(default)]
    pub misfit: f32,
    /// Marks the model was fitted on.
    #[serde(default)]
    pub marks: usize,
}

/// S1 state of one channel plus its S2/S3 beliefs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChannelBelief {
    pub front_end: FrontEnd,
    #[serde(default)]
    pub carrier_hz: Option<f32>,
    /// Video light region: x, y, w, h in source pixels.
    #[serde(default)]
    pub roi: Option<[usize; 4]>,
    #[serde(default)]
    pub polarity: Option<Polarity>,
    #[serde(default)]
    pub snr_db: Option<f32>,
    /// Stream time of the last confident mark, seconds.
    #[serde(default)]
    pub last_seen_s: f64,
    /// Seconds from `last_seen_s` to the snapshot.
    #[serde(default)]
    pub age_s: f64,
    /// How sure the decoder was, 0..1 (good timing fit and enough marks: 1).
    #[serde(default)]
    pub confidence: f32,
    #[serde(default)]
    pub detector: DetectorBelief,
    #[serde(default)]
    pub timing: Option<TimingBelief>,
}

/// S5 state: alphabets and languages.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AlphabetBelief {
    /// Pack ids the decoder read with (empty: the built-in `en` alone).
    pub active_packs: Vec<String>,
    /// Share of final characters per pack, smoothed (sums to 1).
    pub posterior: BTreeMap<String, f32>,
    /// Pack of the last final character.
    pub current: Option<String>,
    /// Wabun (kana) shift in effect; `None` without a Wabun pack.
    pub wabun_shift: Option<bool>,
    /// Code packs the decoder read with; empty: none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub active_codes: Vec<String>,
}

/// Everything a snapshot holds. See the module docs for the format.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionState {
    /// Schema version (`SESSION_VERSION`).
    pub version: u32,
    pub header: SessionHeader,
    /// Channel beliefs, most confident first.
    #[serde(default)]
    pub channels: Vec<ChannelBelief>,
    #[serde(default)]
    pub alphabet: AlphabetBelief,
    /// Last few decoded characters (S4/S6 context). User data: left out
    /// with `SnapshotOptions::text_context = false`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_context: Option<String>,
}

/// What `snapshot_with` includes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SnapshotOptions {
    /// Keep the last decoded characters (privacy: off leaves them out).
    pub text_context: bool,
    /// Wall clock to stamp, Unix ms; `None` takes the system clock where
    /// there is one.
    pub now_unix_ms: Option<u64>,
}

impl Default for SnapshotOptions {
    fn default() -> Self {
        Self { text_context: true, now_unix_ms: None }
    }
}

/// System clock in Unix ms; `None` on WebAssembly (no clock there).
pub fn now_unix_ms() -> Option<u64> {
    #[cfg(target_arch = "wasm32")]
    {
        None
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_millis() as u64)
    }
}

/// FNV-1a 64 of the decoder settings as JSON, hex.
pub fn config_hash(cfg: &DecoderConfig) -> String {
    let s = serde_json::to_string(cfg).unwrap_or_default();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// One upgrade step of the stored tree: `MIGRATIONS[i]` turns version
/// `i + 1` into `i + 2`. Version 1 is current, so the list is empty; when a
/// v2 schema comes, its step is added here (see `migrate_with` and the
/// migration tests), and v1 files keep loading.
type Migration = fn(Value) -> Result<Value, SessionError>;
const MIGRATIONS: &[Migration] = &[];

/// Upgrade a stored tree to the current schema.
pub fn migrate(v: Value) -> Result<Value, SessionError> {
    migrate_with(v, MIGRATIONS)
}

/// `migrate` with an explicit migration chain (the current version is
/// `steps.len() + 1`).
pub fn migrate_with(mut v: Value, steps: &[Migration]) -> Result<Value, SessionError> {
    let current = steps.len() as u32 + 1;
    let found = v.get("version").and_then(Value::as_u64).ok_or(SessionError::NoVersion)?;
    let found = u32::try_from(found).map_err(|_| SessionError::Newer { found: u32::MAX })?;
    if found == 0 {
        return Err(SessionError::NoVersion);
    }
    if found > current {
        return Err(SessionError::Newer { found });
    }
    for (i, step) in steps.iter().enumerate().skip(found as usize - 1) {
        v = step(v)?;
        v["version"] = Value::from(i as u32 + 2);
    }
    Ok(v)
}

impl SessionState {
    /// An empty snapshot (no beliefs) for `cfg`.
    pub fn empty(cfg: &DecoderConfig) -> Self {
        SessionState {
            version: SESSION_VERSION,
            header: SessionHeader {
                core_version: env!("CARGO_PKG_VERSION").into(),
                config_hash: config_hash(cfg),
                created_unix_ms: now_unix_ms(),
                stream_time_s: 0.0,
                sample_rate: None,
            },
            channels: vec![],
            alphabet: AlphabetBelief::default(),
            text_context: None,
        }
    }

    /// Beliefs of a batch decode (one channel), e.g. to start a stream of
    /// the same station later.
    pub fn from_result(r: &DecodeResult, front_end: FrontEnd, cfg: &DecoderConfig) -> Self {
        let mut s = Self::empty(cfg);
        if r.wpm.is_some() || r.carrier_hz.is_some() {
            let ok = r.status == crate::types::Status::Ok;
            let mm = cfg.max_misfit.max(1e-3);
            let conf = if ok { ((mm - r.timing_misfit.unwrap_or(mm)) / (0.5 * mm)).clamp(0.2, 1.0) } else { 0.0 };
            let timing = r.wpm.map(|w| {
                let u = 1.2 / w.max(1.0) as f64;
                TimingBelief {
                    wpm: w,
                    dit_s: u,
                    dah_ratio: 3.0,
                    farnsworth: None,
                    mark_means_s: [u, 3.0 * u],
                    space_means_s: [u, 3.0 * u, 7.0 * u],
                    mark_vars_s2: [0.0; 2],
                    space_vars_s2: [0.0; 3],
                    misfit: r.timing_misfit.unwrap_or(0.0),
                    marks: r.raw.iter().map(|g| g.chars().filter(|c| *c == '.' || *c == '-').count()).sum(),
                }
            });
            s.channels.push(ChannelBelief {
                front_end,
                carrier_hz: r.carrier_hz,
                roi: None,
                polarity: None,
                snr_db: r.snr_db,
                last_seen_s: 0.0,
                age_s: 0.0,
                confidence: conf,
                detector: DetectorBelief::default(),
                timing,
            });
        }
        s.alphabet = alphabet_from_segments(r, cfg);
        s
    }

    /// The snapshot as compact JSON.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("session state serialises")
    }

    /// The snapshot as indented JSON.
    pub fn to_json_pretty(&self) -> String {
        serde_json::to_string_pretty(self).expect("session state serialises")
    }

    /// Read a JSON snapshot of any supported version.
    pub fn from_json(s: &str) -> Result<Self, SessionError> {
        if s.len() > MAX_SESSION_BYTES {
            return Err(SessionError::TooLarge(s.len()));
        }
        let v: Value = serde_json::from_str(s).map_err(|e| SessionError::Invalid(e.to_string()))?;
        Self::from_value(v)
    }

    /// Read a parsed snapshot tree of any supported version.
    pub fn from_value(v: Value) -> Result<Self, SessionError> {
        let v = migrate(v)?;
        serde_json::from_value(v).map_err(|e| SessionError::Invalid(e.to_string()))
    }

    /// Compact binary form: `MSES` + CBOR of the same tree.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = SESSION_MAGIC.to_vec();
        ciborium::into_writer(self, &mut out).expect("session state serialises");
        out
    }

    /// Read the binary form (or, if it starts with `{`, JSON).
    pub fn from_bytes(b: &[u8]) -> Result<Self, SessionError> {
        if b.len() > MAX_SESSION_BYTES {
            return Err(SessionError::TooLarge(b.len()));
        }
        if b.first() == Some(&b'{') {
            return Self::from_json(std::str::from_utf8(b).map_err(|e| SessionError::Invalid(e.to_string()))?);
        }
        let body = b.strip_prefix(SESSION_MAGIC.as_slice()).ok_or(SessionError::Magic)?;
        let v: Value = ciborium::from_reader(body).map_err(|e| SessionError::Invalid(e.to_string()))?;
        Self::from_value(v)
    }

    /// Seconds since the snapshot by the wall clock (`None` if either side
    /// has no clock).
    pub fn elapsed_s(&self, now_unix_ms: Option<u64>) -> Option<f64> {
        let (a, b) = (self.header.created_unix_ms?, now_unix_ms?);
        Some(b.saturating_sub(a) as f64 / 1000.0)
    }
}

fn alphabet_from_segments(r: &DecodeResult, cfg: &DecoderConfig) -> AlphabetBelief {
    let ids: Vec<String> = cfg.packs.list().iter().map(|&i| crate::pack::pack(i).id.clone()).collect();
    let mut counts: BTreeMap<String, f32> = BTreeMap::new();
    for s in &r.segments {
        *counts.entry(s.alphabet.clone()).or_default() += s.text.chars().filter(|c| !c.is_whitespace()).count() as f32;
    }
    let names: Vec<String> = if ids.is_empty() { vec!["en".into()] } else { ids.clone() };
    let counts: Vec<f32> =
        names.iter().map(|n| counts.get(n).copied().unwrap_or(if ids.is_empty() { r.text.chars().filter(|c| !c.is_whitespace()).count() as f32 } else { 0.0 })).collect();
    AlphabetBelief {
        active_packs: ids,
        posterior: posterior(&names, &counts),
        current: r.segments.last().map(|s| s.alphabet.clone()).or_else(|| Some(names[0].clone())),
        wabun_shift: None,
        active_codes: code_ids(cfg),
    }
}

/// Ids of the code packs active in `cfg`.
pub(crate) fn code_ids(cfg: &DecoderConfig) -> Vec<String> {
    cfg.codes.packs().iter().map(|p| p.id.clone()).collect()
}

/// Smoothed shares (add one) of `counts` per name.
pub(crate) fn posterior(names: &[String], counts: &[f32]) -> BTreeMap<String, f32> {
    let n: f32 = counts.iter().sum::<f32>() + names.len() as f32;
    names.iter().zip(counts).map(|(k, &c)| (k.clone(), (c + 1.0) / n.max(1.0))).collect()
}

/// Manual priors, or the decayed beliefs of a snapshot (`from_session`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Priors {
    /// Speed, words per minute.
    pub wpm: Option<f32>,
    /// Carrier frequency, Hz.
    pub carrier_hz: Option<f32>,
    /// Alphabet: a pack id (`"ru"`), a table id (`"cyrillic-ru"`) or a
    /// script (`"cyrillic"`: every loaded pack with a Cyrillic table).
    pub alphabet: Option<String>,
    /// Pack ids to read with (added to `alphabet`'s).
    pub packs: Vec<String>,
    /// Code packs to score in the beam (`"ham"` for the ham set).
    pub codes: Vec<String>,
    /// Video: which brightness is key down.
    pub polarity: Option<Polarity>,
    /// Batch: front end to use instead of classifying the medium.
    pub front_end: Option<FrontEnd>,
    /// Strength of these beliefs, 0..1 (1: given by hand or a fresh
    /// snapshot; staleness lowers it).
    pub weight: f32,
}

impl Default for Priors {
    fn default() -> Self {
        Self { wpm: None, carrier_hz: None, alphabet: None, packs: vec![], codes: vec![], polarity: None, front_end: None, weight: 1.0 }
    }
}

/// Staleness factor: 1 when fresh, 0.5 after one half-life.
pub fn decay(elapsed_s: f64, half_life_s: f64) -> f32 {
    if half_life_s <= 0.0 {
        return if elapsed_s <= 0.0 { 1.0 } else { 0.0 };
    }
    0.5f64.powf(elapsed_s.max(0.0) / half_life_s) as f32
}

impl Priors {
    /// No belief set: decoding with these is decoding without priors.
    pub fn is_empty(&self) -> bool {
        self.wpm.is_none()
            && self.carrier_hz.is_none()
            && self.alphabet.is_none()
            && self.packs.is_empty()
            && self.codes.is_empty()
            && self.polarity.is_none()
            && self.front_end.is_none()
    }

    /// Beliefs of a snapshot `elapsed_s` after it was taken, weakened by
    /// `0.5^(age / half_life_s)` (age includes the channel's silence before
    /// the snapshot). Beliefs below `MIN_WEIGHT` are dropped.
    pub fn from_session(s: &SessionState, elapsed_s: f64, half_life_s: f64) -> Priors {
        let mut p = Priors::default();
        let ch = s.channels.iter().max_by(|a, b| a.confidence.total_cmp(&b.confidence));
        if let Some(c) = ch {
            let w = c.confidence.clamp(0.0, 1.0) * decay(elapsed_s + c.age_s.max(0.0), half_life_s);
            if w >= MIN_WEIGHT {
                p.weight = w;
                p.carrier_hz = c.carrier_hz.filter(|f| f.is_finite() && *f > 0.0);
                p.wpm = c.timing.as_ref().map(|t| t.wpm).filter(|w| w.is_finite() && *w > 0.0);
                p.polarity = c.polarity;
                p.front_end = Some(c.front_end);
            }
        }
        // alphabet beliefs are pulled toward "no preference" with the same clock
        if decay(elapsed_s, half_life_s) >= MIN_WEIGHT {
            p.packs = s.alphabet.active_packs.clone();
            p.codes = s.alphabet.active_codes.clone();
        }
        if p.carrier_hz.is_none() && p.wpm.is_none() && p.polarity.is_none() {
            p.front_end = None;
            if !p.packs.is_empty() || !p.codes.is_empty() {
                p.weight = decay(elapsed_s, half_life_s);
            }
        }
        p
    }

    /// Speed prior for the timing fit, scaled by `weight`.
    pub fn speed(&self) -> Option<SpeedPrior> {
        self.wpm.filter(|w| w.is_finite() && *w > 0.0 && self.weight >= MIN_WEIGHT).map(|w| SpeedPrior::at_wpm(w, SPEED_PRIOR_EVENTS * self.weight as f64))
    }

    /// Carrier to lock at once (fresh, strong prior).
    pub fn lock_hz(&self) -> Option<f32> {
        self.carrier_hz.filter(|f| f.is_finite() && *f > 0.0 && self.weight >= LOCK_WEIGHT)
    }

    /// Pack ids these priors ask for (`alphabet` resolved against the loaded
    /// packs, then `packs`), with the built-in `en` first so Latin call signs
    /// still read. Empty when nothing is asked. Unknown names are an error.
    pub fn pack_ids(&self) -> Result<Vec<String>, String> {
        ActiveCodes::from_ids(&self.codes)?;
        let mut ids: Vec<String> = vec![];
        if let Some(a) = self.alphabet.as_deref() {
            ids.extend(resolve_alphabet(a)?);
        }
        for p in &self.packs {
            find_pack(p).ok_or_else(|| format!("pack {p:?} is not loaded"))?;
            ids.push(p.clone());
        }
        if ids.is_empty() {
            return Ok(ids);
        }
        if !ids.iter().any(|i| i == "en") {
            ids.insert(0, "en".into());
        }
        let mut seen = vec![];
        ids.retain(|i| {
            let new = !seen.contains(i);
            seen.push(i.clone());
            new
        });
        ids.truncate(MAX_ACTIVE);
        Ok(ids)
    }

    /// Apply the alphabet and code-pack beliefs to `cfg` where the caller
    /// chose none (explicit configuration wins). Unknown packs are an error.
    pub fn apply(&self, cfg: &mut DecoderConfig) -> Result<(), String> {
        if cfg.packs.is_empty() {
            let ids = self.pack_ids()?;
            if ids.len() > 1 || ids.first().is_some_and(|i| i != "en") {
                cfg.packs = ActivePacks::from_ids(&ids)?;
            }
        }
        if cfg.codes.is_empty() && !self.codes.is_empty() {
            cfg.codes = ActiveCodes::from_ids(&self.codes)?;
        }
        Ok(())
    }

    /// `apply`, skipping packs that are not loaded (a snapshot from a host
    /// with more packs).
    pub fn apply_lenient(&self, cfg: &mut DecoderConfig) {
        if self.apply(cfg).is_ok() {
            return;
        }
        let keep: Vec<String> = self.packs.iter().filter(|p| find_pack(p).is_some()).cloned().collect();
        let alphabet = self.alphabet.clone().filter(|a| resolve_alphabet(a).is_ok());
        let codes: Vec<String> = self.codes.iter().filter(|c| ActiveCodes::from_ids(&[c.as_str()]).is_ok()).cloned().collect();
        let _ = Priors { packs: keep, alphabet, codes, ..self.clone() }.apply(cfg);
    }

    /// Preferred carrier among the peaks of `search`: a peak within
    /// `HINT_TOL_HZ` of the prior that is present and, unless the prior is
    /// strong, within `HINT_DB` of the strongest. `None`: no preference.
    pub fn prefer_carrier(&self, search: &CarrierSearch, min_peak_db: f32, best: &Carrier) -> Option<Carrier> {
        let f = self.carrier_hz.filter(|f| f.is_finite() && self.weight >= MIN_WEIGHT)?;
        let slack = if self.weight >= LOCK_WEIGHT { f32::INFINITY } else { HINT_DB };
        search
            .peaks(min_peak_db, crate::channels::MIN_CHANNEL_SPACING_HZ)
            .into_iter()
            .find(|c| (c.freq_hz - f).abs() <= HINT_TOL_HZ && c.present() && c.peak_db >= best.peak_db - slack)
    }
}

/// Pack ids for an alphabet name: a pack id, a table id, a table-id prefix
/// (`"cyrillic"`), or `"latin"` / `"itu"` for the built-in `en`.
pub fn resolve_alphabet(name: &str) -> Result<Vec<String>, String> {
    let n = name.trim().to_lowercase();
    if n == "latin" || n == "itu" {
        return Ok(vec!["en".into()]);
    }
    if find_pack(&n).is_some() {
        return Ok(vec![n]);
    }
    let ids: Vec<String> = registered_packs().into_iter().filter(|p| p.table.id == n || p.table.id.starts_with(&format!("{n}-"))).map(|p| p.id.clone()).collect();
    if ids.is_empty() {
        return Err(format!("no loaded pack reads alphabet {name:?}"));
    }
    Ok(ids)
}

/// Batch decode with priors: the front end, carrier choice, speed and packs
/// follow them. With empty priors this is `decode_pcm`. Input `decode_pcm`
/// refuses (sample rate, settings) gives the same empty `NoSignal` result.
pub fn decode_pcm_with_priors(pcm: &Pcm, cfg: &DecoderConfig, priors: &Priors) -> DecodeResult {
    if let Err(e) = crate::types::check_input(pcm.sr, cfg) {
        return DecodeResult::refused(&e);
    }
    if priors.is_empty() {
        return crate::pipeline::decode_pcm(pcm, cfg);
    }
    let mut cfg = *cfg;
    priors.apply_lenient(&mut cfg);
    let pcm = &*crate::sanitize::finite_pcm(pcm);
    let medium = match priors.front_end {
        Some(FrontEnd::Taps) => crate::taps::Medium::Taps,
        Some(FrontEnd::Tone) => crate::taps::Medium::Tone,
        _ => crate::taps::classify_medium(&pcm.samples, pcm.sr),
    };
    if medium == crate::taps::Medium::Taps {
        return crate::taps::decode_taps(pcm, &cfg);
    }
    let pcm = &*crate::sanitize::tone_pcm(pcm);
    let mut cs = CarrierSearch::new(pcm.sr, None);
    cs.push(&pcm.samples);
    let Some(best) = crate::frontend::pick_carrier(&cs, &pcm.samples, pcm.sr, cfg.min_peak_db) else {
        return DecodeResult::no_signal(None);
    };
    let carrier = priors.prefer_carrier(&cs, cfg.min_peak_db, &best).unwrap_or(best);
    if !carrier.present() {
        return DecodeResult::no_signal(Some(carrier.peak_db));
    }
    let bb = if cfg.track_drift { baseband_tracked(pcm, carrier.freq_hz).0 } else { baseband(pcm, carrier.freq_hz) };
    decode_carrier_with(&bb, carrier, &cfg, priors.speed().as_ref())
}
