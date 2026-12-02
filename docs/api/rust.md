# Rust API (`morse-decoder`)

The decoder library. Every other binding wraps it. Rust callers use
typed structs instead of JSON; the JSON forms of the same types are in
[json.md](json.md).

- Crate: `crates/morse-decoder` (library name `morse_decoder`).
- Companion crates: `crates/morse-core` (code tables, text to timing) and
  `crates/morse-synth` (timing to audio, WAV writing), used below to make
  test audio and by the CLI's `morse encode`.
- Generated docs: `cargo doc -p morse-decoder --no-deps --open`.

## Setup

Not on crates.io yet; depend on the repository:

```toml
[dependencies]
morse-decoder = { git = "https://github.com/navado/morse-rs" }   # or path = "crates/morse-decoder"
# to generate audio from text:
morse-core = { git = "https://github.com/navado/morse-rs" }
morse-synth = { git = "https://github.com/navado/morse-rs" }
```

Rust 1.88 or newer, edition 2021. No system libraries are needed. Build in release mode: debug builds decode many times slower.

## Typical call sequence

This is the crate-level doctest of `morse-decoder` (`cargo test --doc -p
morse-decoder` runs it): batch decode, stream in 20 ms chunks, snapshot,
resume.

```rust
use morse_core::{encode, timeline, EncodeOpts, TimingParams};
use morse_decoder::{decode_pcm, DecoderConfig, Pcm, SessionState, Status, StreamConfig, StreamDecoder, StreamEvent};
use morse_synth::{render_audio, ChannelParams, ToneParams};

// "CQ DE W1ABC" at 20 WPM on a 700 Hz tone, 8000 Hz, 0.5 s of silence either side
let spans = timeline(&encode("CQ DE W1ABC", EncodeOpts::default())?, &TimingParams { wpm: 20.0, ..Default::default() })?;
let tone = ToneParams { freq_hz: 700.0, ..Default::default() };
let pcm = Pcm { sr: 8000, samples: render_audio(&spans, &tone, &ChannelParams::default(), 8000, 0.5)? };

// batch: the whole clip at once
let r = decode_pcm(&pcm, &DecoderConfig::default());
assert_eq!((r.text.as_str(), r.status), ("CQ DE W1ABC", Status::Ok));

// streaming: push chunks of any size, poll events, flush at the end
let mut s = StreamDecoder::new(pcm.sr, StreamConfig::default());
let mut final_text = String::new();
for chunk in pcm.samples.chunks(160) {
    s.push(chunk);
    for ev in s.poll() {
        if let StreamEvent::Final { text, .. } = ev {
            final_text.push_str(&text);
        }
    }
}
for ev in s.flush() {
    if let StreamEvent::Final { text, .. } = ev {
        final_text.push_str(&text);
    }
}
assert_eq!(final_text.trim_end(), "CQ DE W1ABC");

// session: store what the decoder learned (no audio), resume later
let json = s.snapshot().to_json();
let state = SessionState::from_json(&json)?;
assert_eq!(state.channels[0].carrier_hz.map(|f| f.round()), Some(700.0));
let mut resumed = StreamDecoder::resume(pcm.sr, StreamConfig::default(), &state);
resumed.push(&pcm.samples);
resumed.flush();
assert_eq!(resumed.final_text().trim_end(), "CQ DE W1ABC");
```

From a file: `decode_file(Path::new("clip.wav"), &DecoderConfig::default())?`
for batch, `read_wav(path)?` to get a `Pcm` to stream
(`cargo run --release -p morse-decoder --example quickstart -- clip.wav`).

Order of calls:

1. Optional, once per process: load language packs (`Pack::from_bytes`
   + `try_register_pack`), then put their ids in `DecoderConfig::packs`.
2. Batch: `decode_pcm` (or `try_decode_pcm`) / `decode_file` /
   `decode_pcm_with_priors`, any number of times, from any thread.
3. Stream: `StreamDecoder::new` or `try_new` (or `with_priors`, `resume`,
   `pinned`, `try_pinned`),
   then `push` + `poll` per chunk, `flush` at the end of input. Display
   with the host contract (below) or `text()`.
4. Session: `snapshot()` at any time; serialise with `to_json` /
   `to_bytes`; later `SessionState::from_json` / `from_bytes` and
   `StreamDecoder::resume`.

## Input and validation

### `Pcm`

```rust
pub struct Pcm { pub sr: u32, pub samples: Vec<f32> }
impl Pcm { pub fn duration_s(&self) -> f64 }
```

Mono samples, nominally -1..1, at `sr` Hz. Supported rates:
`MIN_SAMPLE_RATE` (1000) to `MAX_SAMPLE_RATE` (384000). The entry points
check the rate and the configuration (`DecoderConfig::validate`,
`StreamConfig::validate`) and never panic on them:

- `try_decode_pcm` and `StreamDecoder::try_new` / `try_pinned` return
  `Err(DecodeError::Unsupported(msg))`;
- `decode_pcm` and `decode_pcm_with_priors` return an empty
  `Status::NoSignal` result with the reason in `warnings`;
  `decode_pcm_channels` returns no channels;
- `StreamDecoder::new` (and `pinned`, `with_priors`, `resume`) builds a
  decoder that only counts the samples it is given and never emits an
  event; its text stays empty.

`check_sample_rate(sr)` and `check_carrier(name, hz, sr)` (0 < hz <
sr / 2) do the same checks by hand. NaN and infinite samples count as 0;
single huge outliers are clipped.

### `read_wav(path: &Path) -> Result<Pcm, DecodeError>`

Reads a WAV file (8/16/24/32-bit integer or 32-bit float, any channel
count) and mixes it to mono with `downmix` (the average; the strongest
channel when the average cancels, as with anti-phase stereo). A sample
rate outside 1000..=384000 Hz is `DecodeError::Unsupported`.

### `DecodeError`

`Io(std::io::Error)` (missing file, permissions), `Wav(hound::Error)`
(not a WAV file, corrupt), `Unsupported(String)` (sample rate, a setting
out of range, video format, frame size).

## Batch decoding

### `decode_pcm(pcm: &Pcm, cfg: &DecoderConfig) -> DecodeResult`

Decodes a whole recording. Classifies the medium first: a tone goes
through the carrier search and the tone pipeline, broadband key clicks
(a straight key or keyboard recorded by a microphone) through the tap
front end. Never fails: no signal is `Status::NoSignal`, and a sample
rate or setting out of range gives an empty `NoSignal` result with the
reason in `warnings`. Pure function, safe to call from several threads at
once. Cost grows roughly linearly with the clip length.

### `try_decode_pcm(pcm: &Pcm, cfg: &DecoderConfig) -> Result<DecodeResult, DecodeError>`

`decode_pcm` that checks its input first: `Err(DecodeError::Unsupported)`
for a sample rate outside 1000..=384000 Hz or a `cfg` that fails
`validate`.

### `decode_file(path: &Path, cfg: &DecoderConfig) -> Result<DecodeResult, DecodeError>`

`read_wav` + `decode_pcm`; a file whose extension is `.y4m` is decoded as
video (see [Video](#video)) and its `DecodeResult` returned. The name
covers both, here and in every binding.

### `decode_pcm_with_priors(pcm, cfg, priors: &Priors) -> DecodeResult`

`decode_pcm` steered by priors: `priors.front_end` picks tone or taps,
the carrier prior picks among the spectral peaks, the speed prior joins
the timing fit, and alphabet/packs/codes apply when `cfg` names none.
Empty priors: the same as `decode_pcm`.

### `DecodeResult`

```rust
pub struct DecodeResult {
    pub text: String,              // decoded text, words separated by one space
    pub raw: Vec<String>,          // code groups as received, " " = word break
    pub carrier_hz: Option<f32>,   // Hz
    pub wpm: Option<f32>,          // words per minute
    pub snr_db: Option<f32>,       // carrier peak over spectral floor, dB
    pub timing_misfit: Option<f32>,// 0 = perfect timing
    pub status: Status,            // Ok | NoSignal | LowConfidence
    pub segments: Vec<Segment>,    // alphabet per stretch (with several packs)
    pub tokens: Vec<TokenInfo>,    // recognised code tokens (with code packs)
    pub warnings: Vec<String>,     // e.g. keying outside 5-60 WPM
}
```

`Status::LowConfidence` means the timing fit is poor, the keying is not
Morse, or there is a warning; `text` is then empty unless
`cfg.emit_low_confidence`. `Segment { alphabet, table, text, start_s,
end_s }` and `TokenInfo { text, start_s, end_s, pack, kind, meaning,
value }` are described field by field in [json.md](json.md#decode-result).

### `DecoderConfig`

`#[derive(Clone, Copy, Default, Serialize, Deserialize)]`, with
`#[serde(default)]`. Fields, defaults and ranges are the decoder settings
in [json.md](json.md#decoder-settings) (same names). Typical changes:

```rust
let cfg = DecoderConfig { beam: 16, emit_low_confidence: true, ..Default::default() };
let cfg = DecoderConfig { packs: ActivePacks::from_ids(&["en", "ru"])?, ..Default::default() };
let cfg = DecoderConfig { codes: ActiveCodes::from_ids(&["ham"])?, ..Default::default() };
```

`validate(&self) -> Result<(), String>` checks every numeric field against
its range. The decode entry points call it (see
[Input and validation](#input-and-validation)); call it yourself to get
the message before decoding. `lattice_config()` gives the beam-search settings.

## Streaming

### `StreamDecoder`

| Method | Description |
|---|---|
| `new(sr: u32, cfg: StreamConfig) -> Self` | Decoder for mono audio at `sr` Hz. Searches for the carrier, locks after `min_acquire_s`. A rate or setting out of range gives a decoder that emits nothing. |
| `try_new(sr, cfg) -> Result<Self, DecodeError>` | `new` that returns `Err(DecodeError::Unsupported)` for a rate outside 1000..=384000 Hz or a `cfg` that fails `StreamConfig::validate`. |
| `pinned(sr, cfg, freq_hz: f32) -> Self` | Fixed to one carrier (no search); for a band view with one decoder per station. `freq_hz` must be 0 < f < sr / 2. |
| `try_pinned(sr, cfg, freq_hz) -> Result<Self, DecodeError>` | `pinned` with the checks of `try_new`, and `freq_hz` checked too. |
| `with_priors(sr, cfg, priors: &Priors) -> Self` | Starts from priors: a carrier prior with weight >= 0.5 locks at once, a speed prior joins the timing fit, alphabet priors set the packs when `cfg` has none (packs not loaded are skipped). Empty priors: as `new`. |
| `pinned_with_priors(sr, cfg, freq_hz, priors) -> Self` | Both; the pinned carrier wins over a carrier prior. |
| `resume(sr, cfg, state: &SessionState) -> Self` | Continue a session: the snapshot's beliefs weakened by the wall-clock time since it was taken (half-life `DEFAULT_HALF_LIFE_S` = 600 s). Stream time and text start afresh. |
| `resume_with(sr, cfg, state, half_life_s: f64, now_unix_ms: Option<u64>) -> Self` | `resume` with an explicit half-life (s) and clock (`None`: only the channel's silence before the snapshot counts). |
| `push(&mut self, samples: &[f32])` | Feed samples at the decoder's rate. All work happens here, on a fixed grid of `analysis_hop_s` of stream time; cost per call is proportional to the samples pushed. |
| `poll(&mut self) -> Vec<StreamEvent>` | Events produced since the last call (drains the queue). |
| `flush(&mut self) -> Vec<StreamEvent>` | End of input: finalise everything, reset the model, return the remaining events (includes anything not yet polled). Stream time continues; the decoder may be fed again. |
| `text(&self) -> String` | Final text followed by the current provisional text (what the host contract shows). |
| `final_text(&self) -> &str` | Final text only. |
| `snapshot(&self) -> SessionState` | What the decoder has learned, with the last characters as text context and the system clock. |
| `snapshot_with(&self, opts: SnapshotOptions) -> SessionState` | `SnapshotOptions { text_context: bool, now_unix_ms: Option<u64> }`; `text_context: false` leaves the decoded characters out. |
| `sample_rate(&self) -> u32` | Hz. |
| `stats(&self) -> StreamStats` | Buffer sizes: `raw_len`, `baseband_len` (samples), `shown` (provisional segments). |

The constructors check the rate and `cfg` (see
[Input and validation](#input-and-validation)); use `try_new` /
`try_pinned` to get the error. `StreamDecoder` is `Send`; its methods take
`&mut self`, so one thread at a time. Memory is bounded by `history_s` (30 s of baseband plus
10 s of raw audio).

### `StreamConfig`

```rust
pub struct StreamConfig {
    pub decoder: DecoderConfig,
    pub history_s: f64, pub analysis_hop_s: f64, pub min_acquire_s: f64,
    pub carrier_forget_s: f64, pub final_lookahead_words: usize,
    pub max_partial_s: f64, pub reset_silence_s: f64, pub cold_marks: usize,
    pub full_every_s: f64, pub final_needs_agreement: bool,
}
```

Defaults and ranges: [json.md](json.md#stream-settings).
`validate()` checks them and the decoder's. The streaming decoder ignores
`decoder.neural`, `decoder.channels` and `decoder.track_drift` (it follows
drift on its own).

### `StreamEvent`

```rust
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StreamEvent {
    Partial { seg: u64, text: String, raw: String, start_s: f64, end_s: f64 },
    Revise  { seg: u64, text: String, raw: String },
    Final   { seg: u64, text: String, raw: String },
    Meta    { status: Status, carrier_hz: Option<f32>, wpm: Option<f32>, snr_db: Option<f32> },
    Code    { token: TokenInfo },
}
```

Host contract: keep `final_text` and a map `seg -> text` of non-final
segments; display `final_text` + map values in `seg` order. `Partial`
adds a segment, `Revise` replaces its text (empty: removed), `Final`
removes it and appends its text. Final text never changes; segment ids
increase. Word spaces are segments with text `" "`. Times are stream time
in seconds since the first sample. Guarantees in detail:
[json.md](json.md#host-contract-and-guarantees).

## Sessions and priors

### `SessionState`

A versioned snapshot (`SESSION_VERSION` = 1; schema in
[json.md](json.md#session-snapshot)).

| Item | Description |
|---|---|
| `to_json(&self) -> String`, `to_json_pretty` | JSON form. |
| `from_json(s: &str) -> Result<Self, SessionError>` | Reads any supported version (older ones are migrated). |
| `to_bytes(&self) -> Vec<u8>` | Compact binary form: `MSES` + CBOR of the same tree. |
| `from_bytes(b: &[u8]) -> Result<Self, SessionError>` | Binary form, or JSON if it starts with `{`. |
| `from_value(v: serde_json::Value)` | From a parsed tree. |
| `empty(cfg: &DecoderConfig) -> Self` | No beliefs. |
| `from_result(r: &DecodeResult, front_end: FrontEnd, cfg) -> Self` | Beliefs of a batch decode (carrier, speed, alphabets), to start a stream of the same station. |
| `elapsed_s(&self, now_unix_ms: Option<u64>) -> Option<f64>` | Seconds since the snapshot by the wall clock (`None` if either side has no clock). |

`SessionError`: `Invalid(String)`, `Newer { found }` (written by a newer
library; starting fresh is safe), `NoVersion`, `Magic` (binary form with
a bad magic), `TooLarge(usize)` (over 256 KiB).

### `Priors`

```rust
pub struct Priors {
    pub wpm: Option<f32>, pub carrier_hz: Option<f32>, pub alphabet: Option<String>,
    pub packs: Vec<String>, pub codes: Vec<String>, pub polarity: Option<Polarity>,
    pub front_end: Option<FrontEnd>, pub weight: f32,   // default 1.0
}
```

Meaning of each field: [json.md](json.md#priors). Methods:
`from_session(state, elapsed_s, half_life_s) -> Priors` (decayed beliefs
of a snapshot; `decay(elapsed, half_life) = 0.5^(elapsed / half_life)`),
`is_empty()`, `pack_ids() -> Result<Vec<String>, String>` (resolve
`alphabet` and `packs`; unknown names are errors), `apply(&mut
DecoderConfig) -> Result<(), String>` and `apply_lenient` (set packs and
codes where the configuration has none), `speed()`, `lock_hz()`.
`resolve_alphabet(name)` maps an alphabet name to pack ids.

## Language and code packs

| Item | Description |
|---|---|
| `Pack::from_bytes(b: &[u8]) -> Result<Pack, PackError>` | Parse an `.mpk` file (`packs/` in the repository; at most `MAX_PACK_BYTES` = 300 KiB). |
| `try_register_pack(p: Pack) -> Result<PackId, PackError>` | Make it available by id. Registering an equal pack again reuses its slot; a different pack with the same id replaces it for later lookups. `PackError::Full` after `MAX_PACKS` (1024) distinct packs. Packs live for the rest of the process. |
| `register_pack(p) -> PackId` | Same, panics when full. |
| `find_pack(id) -> Option<PackId>`, `pack(id) -> &'static Pack`, `registered_packs()` | Look-ups; the built-in `en` is always index 0. |
| `ActivePacks::from_ids(&[&str]) -> Result<ActivePacks, String>` | The value of `DecoderConfig::packs` (at most `MAX_ACTIVE` = 16; each must be registered). Serialises as an array of ids. |
| `ActiveCodes::from_ids(&[&str]) -> Result<ActiveCodes, String>` | The value of `DecoderConfig::codes`: built-in code packs `ham-q`, `ham-abbr`, `callsign`, `contest`, `maritime`, `aviation`, `z-codes`, `ru-shch`; `"ham"` = the first four. At most `MAX_ACTIVE_CODES` = 12. |
| `CodePack::from_bytes`, `try_register_code_pack`, `registered_code_packs` | Your own code packs (`.mcp`, compiled from TOML by the build tools). |

The registries are process-wide (`RwLock`), safe from any thread.

```rust
let ru = std::fs::read("packs/ru.mpk")?;
morse_decoder::try_register_pack(morse_decoder::Pack::from_bytes(&ru)?)?;
let cfg = DecoderConfig { packs: ActivePacks::from_ids(&["en", "ru"])?, ..Default::default() };
```

## Multi-channel batch

`decode_pcm_channels(pcm, cfg) -> Vec<ChannelResult>`: every carrier that
`cfg.channels` selects (`ChannelMode::All`, `Strongest`, `TopN { n,
min_snr_db }`), each through its own narrow filter and, with
`track_drift`, along its own frequency track; carriers at least
`MIN_CHANNEL_SPACING_HZ` (40 Hz) apart. `ChannelResult { channel:
Channel { id, freq_hz, snr_db, freq_range_hz }, result: DecodeResult }`,
strongest first. `find_channels(pcm, mode, min_peak_db)` lists the
carriers without decoding. The bindings expose this call as
`decode_channels` / `decodeChannels` / `decodePcmChannels` /
`morse_decode_pcm_channels` ([multi-channel result](json.md#multi-channel-result));
their single-result calls reject a `channels` value other than `All`.

## Key clicks (taps)

`decode_pcm_as(pcm, cfg, mode: MediumMode) -> (Medium, DecodeResult)`
forces `MediumMode::Tone` or `Taps`, or classifies (`Auto`, what
`decode_pcm` does). `classify_medium(samples, sr) -> Medium` and
`medium_evidence(samples, sr)` expose the classifier; `decode_taps(pcm,
cfg)` decodes straight-key clicks (press and release) directly.

## Video

A keyed light in a video, as uncompressed YUV4MPEG2 (`.y4m`; convert
other formats with ffmpeg, as the CLI does).

| Item | Description |
|---|---|
| `decode_y4m_file(path, cfg) -> Result<VideoDecode, DecodeError>` | Decode a `.y4m` file with the default `VideoConfig`. |
| `decode_y4m(reader: impl Read, cfg, vcfg: &VideoConfig)` | From any reader. Frames larger than `MAX_VIDEO_DIM` (8192 px) either way are refused. |
| `decode_frames(frames, width, height, fps, cfg, vcfg) -> VideoDecode` | From luma frames you already have (`width * height` bytes each, an iterator of `&[u8]`). |
| `VideoDecode { result: DecodeResult, video: VideoMeta }` | `VideoMeta`: `width`, `height`, `fps`, `frames`, `roi` (`[x, y, w, h]`, px), `moved_px`, `polarity`, `max_wpm`, `frames_per_dit`, `speed_exceeds_frame_rate`, `video_snr_db`, `candidates`. |
| `VideoConfig { grid_w: 80, candidates: 4, follow_r: 5, polarity: None }` | Grid width in cells, spots decoded, follow radius in cells, known polarity. |
| `max_wpm(fps) -> f32` | Highest reliable speed at a frame rate: `0.6 * fps` (2 frames per dit, `MIN_FRAMES_PER_DIT`). |

## Live capture session

`LiveSession` (module `live`) is the engine behind `morse listen` and the
live web page: audio and video pushed by the host with timestamps on one
shared clock, a rolling window (30 s), live decoding of each source,
background re-decodes of the window with the batch pipeline when a source
locks, and audio/video fusion.

| Method | Description |
|---|---|
| `LiveSession::new(cfg: LiveConfig)` | `LiveConfig { stream, window_s: 30, sample_rate: 8000, redecode: true, background: true (false on wasm32), lock_delay_s: 3, min_redecode_gap_s: 2, carrier_change_hz: 20, speed_change: 0.2, clock_tolerance_s: 0.08, clock_slew: 0.02, max_fill_s: 12, video, fusion: true, max_lag_s: 1, min_align_corr: 0.6 }`. Audio is resampled to `sample_rate`. |
| `push_audio(&mut self, t0: f64, samples: &[f32], sr: u32)` | Mono audio whose first sample was captured at `t0` (s, any origin). Gaps beyond `clock_tolerance_s` are filled with silence (up to `max_fill_s`), overlaps dropped. Ignored for `sr` outside 1000..=384000 Hz or a non-finite `t0`. |
| `push_frame(&mut self, t: f64, luma: &[u8], width, height)` | A grey frame captured at `t`. |
| `poll(&mut self) -> Vec<LiveEvent>` | Events since the last call, finished background work included. |
| `request_redecode(&mut self)` | Re-decode the window of every source now. |
| `sync(&mut self)` | Wait for background work in flight. |
| `finish(&mut self) -> Vec<LiveEvent>` | End of input: flush, wait, make everything final. |
| `words()`, `now()`, `lag_s()`, `light()`, `stats()`, `config()` | State for display and monitoring. |

`LiveEvent` (JSON tag `kind`): `partial { t, text }` (the whole text still
in the window; replaces the previous partial), `final { t, text }` (text
that left the window; append, never revised), `meta { t, source, status,
carrier_hz, wpm, snr_db }`, `redecode { t, source, reason, start_s, end_s,
ok, text }`, `light { t, roi, polarity }`, `light_lost { t }`, `aligned {
t, lag_s, corr }`, `gap { t, source, gap_s }`. Host contract: final text +
latest partial (`LiveText::apply` and `LiveText::text` implement it).
With `background: true` a worker thread runs the re-decodes; dropping the
session stops it.

## Encoding text to Morse audio (`morse-core`, `morse-synth`)

What `morse encode` uses.

| Item | Description |
|---|---|
| `morse_core::encode(text, EncodeOpts { skip_unsupported }) -> Result<Vec<Element>, CoreError>` | ITU Latin, digits, punctuation, prosigns as `<SK>`. Whitespace runs are one word gap. |
| `morse_core::encode_with(text, &CodeTable, codebook, skip_unsupported)` | Other tables: `CodeTable::builtin("cyrillic-ru")`, ids in `morse_core::TABLES`. |
| `morse_core::timeline(&elements, &TimingParams) -> Result<Vec<KeySpan>, CoreError>` | `TimingParams { wpm: 20 (5..=60), farnsworth_wpm: None, dah_ratio: 3 (2..=4.5), jitter: 0 (0..=0.35), seed: 0 }`. `KeySpan { on, start_s, dur_s }`. |
| `morse_synth::render_audio(&spans, &ToneParams, &ChannelParams, sr, lead_s) -> Result<Vec<f32>, SynthError>` | `sr` 4000..=192000 Hz. `ToneParams { freq_hz: 700, amplitude: 0.5, rise_s: 0.005, drift_hz_per_s: 0 }`. `ChannelParams::default()` is clean; set `snr_db: Some(10.0)` (in 500 Hz), `fading_depth`, `qrm`, `rx_filter_hz`, ... for impairments. `lead_s` of silence before and after. |
| `morse_synth::write_wav(path, &samples, sr)` | Mono 16-bit WAV. |

## Advanced: stage functions

Re-exported for tools and experiments; their signatures may change
between versions and they are not covered here: `find_carrier`,
`find_keyed_carrier`, `CarrierSearch`, `baseband`, `baseband_tracked`,
`envelope`, `detect`, `detect_adaptive`, `soft_detect`, `estimate`,
`classify`, `decode_lattice*`, `analyse`, `decode_carrier`,
`decode_tone`, `decode_at`, `tokens`, `elements_to_text`,
`decode_american`, `annotate`, `detect_onsets`, `label_onsets`,
`tap_marks`, `Y4mReader`, `parse_y4m_header`, `migrate`, `neural`, and
the `live::{fuse, redecode_window, align_envelopes}` helpers.
