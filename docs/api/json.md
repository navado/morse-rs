# JSON schemas (shared by every binding)

The C, Python, WebAssembly, UniFFI (Swift, Kotlin) and JVM bindings all go
through one Rust layer, `bindings/core` (crate `morse-bind`). It moves
these kinds of JSON across the boundary:

| JSON | Direction | Where it is used |
|---|---|---|
| [Configuration](#configuration) | host to decoder | every decode call and stream constructor |
| [Priors](#priors) | host to decoder | `*_with_priors` calls, stream constructors |
| [Decode result](#decode-result) | decoder to host | batch decode |
| [Multi-channel result](#multi-channel-result) | decoder to host | multi-channel batch decode |
| [Stream events](#stream-events) | decoder to host | `push` / `poll` / `flush` of a stream |
| [Session snapshot](#session-snapshot) | both ways | `snapshot` and `resume` |
| [Pack info](#pack-info) | decoder to host | `load_pack`, `loaded_packs` |

The Rust library uses the same structures as typed values
(`DecoderConfig`, `StreamConfig`, `Priors`, `DecodeResult`, `StreamEvent`,
`SessionState`); their serde form is exactly the JSON below. Python returns
these objects as `dict`s, JavaScript as plain objects, C as `char *` JSON
strings. UniFFI and the JVM facade turn results and events into typed
records and keep the full JSON in a `json` field.

Units: frequencies in Hz, times in seconds of stream time (from the first
sample pushed), speeds in words per minute (PARIS standard: one dit =
1.2 / WPM seconds), levels in dB, costs in nats (natural-log units of the
beam search).

## Configuration

A JSON object merged over the defaults. `null`, an empty string or `{}`
mean the defaults. Every binding has a `default_config` call that returns
the full default object:

```json
{
  "decoder": {
    "min_peak_db": 2.0,
    "first_pass_smooth_s": [0.006, 0.012, 0.025, 0.05],
    "smooth_dits": 0.5,
    "refine_passes": 4,
    "max_misfit": 0.14,
    "emit_low_confidence": false,
    "smooth_stages": 3,
    "adaptive_window_dits": 12.0,
    "lattice": true,
    "lm_weight": 1.0,
    "beam": 32,
    "prior_uniform": 0.1,
    "track_drift": true,
    "soft": false,
    "soft_auto": true,
    "soft_flips": true,
    "flip_base": -3.0,
    "non_morse_gate": true,
    "channels": "all",
    "packs": [],
    "switch_penalty": 3.0,
    "codes": [],
    "code_weight": 2.0,
    "neural": true
  },
  "history_s": 30.0,
  "analysis_hop_s": 0.05,
  "min_acquire_s": 0.5,
  "carrier_forget_s": 4.0,
  "final_lookahead_words": 1,
  "max_partial_s": 10.0,
  "reset_silence_s": 5.0,
  "cold_marks": 30,
  "full_every_s": 2.0,
  "final_needs_agreement": true
}
```

### Merge rules

- A key of the stream settings (`history_s`, `analysis_hop_s`, ...) sets
  that stream setting.
- `decoder` is merged key by key into the decoder settings.
- Any other key that names a decoder setting sets it, so a flat object
  works: `{"beam": 16}` is the same as `{"decoder": {"beam": 16}}`.
- `pin_hz` fixes a stream decoder to one carrier (see below).
- Nested objects merge key by key; any other value replaces the default.
- An unknown key is an error (`unknown config key `bema``), so typos do
  not pass silently. So is a value of the wrong type (`"beam": "wide"`,
  or `16.5` for an integer setting).
- Every numeric setting is range-checked; a value out of range (NaN and
  infinity included) is an error, never a hang or a huge allocation.
- Batch decoding accepts the same object and ignores the stream-only keys
  and `pin_hz`.
- `channels` applies to the multi-channel decode only. The single-result
  calls (`decode_pcm`, `decode_file`, the `_with_priors` variants) and
  stream constructors reject a value other than the default `"all"` with
  a configuration error that names the multi-channel call.

### Stream settings

Used by stream decoders only.

| Key | Type | Default | Range | Meaning |
|---|---|---|---|---|
| `history_s` | number, s | 30 | 0.5 to 600 | Baseband look-back kept for re-analysis. Memory and analysis cost grow with it. |
| `analysis_hop_s` | number, s | 0.05 | 0.001 to 10 | Stream time between two analyses. Events can appear at most this often. |
| `min_acquire_s` | number, s | 0.5 | 0 to 600 | Audio needed before the carrier may lock. |
| `carrier_forget_s` | number, s | 4 | 0.01 to 3600 | Time constant of the running spectrum used to find the carrier while acquiring. |
| `final_lookahead_words` | integer | 1 | 0 to 64 | Complete words that must follow a segment before it becomes final. |
| `max_partial_s` | number, s | 10 | 0.1 to 3600 | A segment older than this becomes final regardless of look-ahead. |
| `reset_silence_s` | number, s | 5 | 0.1 to 3600 | Silence after which everything is final and the timing model resets (a new operator is learned fresh). |
| `cold_marks` | integer | 30 | 0 to 100000 | Below this many marks the speed search starts cold at every analysis. |
| `full_every_s` | number, s | 2 | 0.01 to 600 | Stream time between full re-analyses of the history (speed, levels, duration model). In between, each hop re-reads only the tail. |
| `final_needs_agreement` | boolean | true | | Final segments also need the top beam hypotheses (within 6 nats of the best) to agree on them. |
| `pin_hz` | number, Hz, or `null` | not set | above 0, below the Nyquist frequency (sample rate / 2) | Fix the decoder to this carrier: no carrier search, lock as soon as audio arrives. For a band view where each station gets its own decoder. Not part of `default_config`. |

### Decoder settings

Used by batch decoding and, unless marked "batch", by stream decoders.
Top level or under `decoder`.

| Key | Type | Default | Range | Meaning |
|---|---|---|---|---|
| `min_peak_db` | number, dB | 2 | -100 to 100 | Minimum carrier peak over the spectral floor to attempt decoding. Lower finds weaker signals and more false ones. |
| `first_pass_smooth_s` | array of 4 numbers, s | `[0.006, 0.012, 0.025, 0.05]` | each 0.0005 to 1 | Envelope smoothing widths tried in the first (speed-finding) pass. |
| `smooth_dits` | number, dits | 0.5 | 0.01 to 10 | Envelope smoothing in later passes, as a fraction of the dit. |
| `refine_passes` | integer | 4 | 0 to 16 | Maximum refinement passes after the first. |
| `max_misfit` | number | 0.14 | 0 to 10 | Above this mean timing misfit the result is `low_confidence`. |
| `emit_low_confidence` | boolean | false | | Keep the text of `low_confidence` results (default: the text is empty). |
| `smooth_stages` | integer | 3 | 1 to 8 | Cascaded smoothing stages in the envelope (1 = plain boxcar). |
| `adaptive_window_dits` | number, dits | 12 | 0 to 1000 | Window of the fading-adaptive threshold (0 = one global threshold). |
| `lattice` | boolean | true | | Read elements with the per-clip duration model and beam search; `false` uses fixed 2-unit / word-split thresholds. |
| `lm_weight` | number | 1 | 0 to 100 | Weight of the character prior (language model) in the beam search; 0 disables it. |
| `beam` | integer | 32 | 1 to 1024 | Beam width. Smaller is faster and slightly less accurate. |
| `prior_uniform` | number | 0.1 | 0 to 1 | Share of a uniform distribution mixed into the character prior, so call signs and random groups are not penalised. |
| `track_drift` | boolean | true | | Batch: follow carrier drift (each channel is mixed down along its own frequency track). |
| `soft` | boolean | false | | Always use the soft detector (P(key down) from running mark and noise levels) instead of the fading-adaptive threshold. |
| `soft_auto` | boolean | true | | Use the soft detector when the clip shows fading, the adaptive threshold otherwise. |
| `soft_flips` | boolean | true | | Feed the soft detector's per-event evidence into the beam search, which may then read a weak short event as its opposite. |
| `flip_base` | number, nats | -3 | -100 to 100 | Base cost of such a flip, added to the event's evidence against it. |
| `non_morse_gate` | boolean | true | | Return no text for clean keying that is not Morse. |
| `channels` | string or object | `"all"` | `"all"`, `"strongest"`, `{"top_n": {"n": N, "min_snr_db": dB}}` | Multi-channel decode only (C `morse_decode_pcm_channels`, Python `decode_channels`, JS `decodeChannels`, Swift/Kotlin `decodePcmChannels`, JVM `MorseRs.decodeChannels`, Rust `decode_pcm_channels`, the CLI's `--channels`): which carriers to decode. Every carrier found, the strongest only, or up to `n` carriers at least `min_snr_db` over the floor. Single-result calls read the strongest keyed carrier and streams one carrier; both reject a value other than `"all"`. |
| `packs` | array of strings | `[]` | at most 16 ids, each loaded | Language packs to read with. Empty: the built-in `en` (ITU Latin with an English + amateur-radio prior). With several, each stretch of words takes the best-scoring alphabet. See [packs](#language-packs). |
| `switch_penalty` | number, nats | 3 | 0 to 100 | Cost of switching alphabet at a word gap (with several packs). |
| `codes` | array of strings | `[]` | at most 12 ids | Code packs: complete tokens (Q codes, abbreviations, call signs, contest exchanges) score higher in the beam search and are listed in the result's `tokens` and as `code` events. See [code packs](#code-packs). |
| `code_weight` | number, nats | 2 | 0 to 100 | Bonus per complete code token (times the token's boost). 0 keeps the annotation but not the scoring. |
| `neural` | boolean | true | | Batch: the small neural net supplies per-frame P(key down) evidence and a detector candidate on noisy clips. Stream decoders ignore it. |

### Language packs

Only `en` is built into the bindings. Other packs (`packs/*.mpk` in the
repository: for example `ru`, `uk`, `el`, `he`, `ar`, `fa`, `ja`, `ko`,
`zh`, ...) are loaded at run time from their bytes with the binding's
`load_pack` call, then named in `packs`:

```json
{"packs": ["en", "ru"]}
```

- An id that is not loaded is an error when the configuration is parsed.
- Loading the same pack again returns the same info and takes no memory. A
  different pack with the same id replaces it for decoders created later.
- The process-wide registry holds at most 1024 distinct packs; packs stay
  loaded for the life of the process (there is no unload). A pack file is
  at most 300 KiB.
- The registry is shared by all decoders and threads of the process (in
  WebAssembly: of the instance).

### Code packs

Compiled into the library, nothing to load: `ham-q`, `ham-abbr`,
`callsign`, `contest`, `maritime`, `aviation`, `z-codes`, `ru-shch`.
`"ham"` stands for `ham-q`, `ham-abbr`, `callsign` and `contest`;
`"none"` adds nothing. Up to 12 can be active. An unknown id is an error.

```json
{"codes": ["ham"], "code_weight": 2.0}
```

## Priors

What the caller already knows about the station, as a JSON object. Every
key is optional; `null` or `{}` mean no priors (the same as the call
without priors). Unknown keys are errors.

| Key | Type | Range | Meaning |
|---|---|---|---|
| `wpm` | number, WPM | 1 to 300 | Expected speed. Joins the timing fit with the weight of 12 key events (about two characters) times `weight`, until the decoder has marks of its own; dropped when the keying clearly disagrees. |
| `carrier_hz` | number, Hz | above 0, below the Nyquist frequency | Expected carrier. With `weight` 0.5 or more a stream decoder locks on it at once (it still moves to a carrier 3 dB stronger early on, and then forgets the priors); a weaker prior only steers the carrier search to a peak within 40 Hz that is at most 10 dB weaker than the strongest. |
| `alphabet` | string | a loaded pack id (`"ru"`), a table id (`"cyrillic-ru"`), a script prefix (`"cyrillic"`: every loaded pack with such a table), or `"latin"` / `"itu"` | Alphabet to read with. Resolved to pack ids, with `en` added first so Latin call signs still read. |
| `packs` | array of strings | loaded pack ids | Packs to read with, added to `alphabet`'s. |
| `codes` | array of strings | code pack ids, `"ham"` | Code packs to score. |
| `polarity` | `"bright"` or `"dark"` | | Video: which brightness is key down. |
| `front_end` | `"tone"`, `"taps"` or `"video"` | | Batch: decode as a tone or as key clicks instead of classifying the medium. |
| `weight` | number | 0 to 1, default 1 | Strength of these beliefs. 1: given by hand or a fresh snapshot. |

`alphabet`, `packs` and `codes` apply only when the configuration names
no `packs` (respectively `codes`): an explicit configuration wins.
`alphabet` and `packs` must name loaded packs (error otherwise).

```json
{"wpm": 22, "carrier_hz": 700, "alphabet": "cyrillic", "codes": ["ham"]}
```

The priors a snapshot gives after some time (the binding's
`priors_from_snapshot` call) come back in the same form, with `weight`
lowered by the time elapsed:

```json
{"wpm":19.89,"carrier_hz":699.9,"alphabet":null,"packs":[],"codes":["ham-q","ham-abbr","callsign","contest"],"polarity":null,"front_end":"tone","weight":0.9988}
```

## Decode result

```json
{
  "text": "CQ DE W1ABC 5NN K",
  "raw": ["-.-.", "--.-", " ", "-..", ".", " ", ".--", ".----", ".-", "-...", "-.-.", " ", ".....", "-.", "-.", " ", "-.-"],
  "carrier_hz": 699.95,
  "wpm": 19.9,
  "snr_db": 98.5,
  "timing_misfit": 0.0005,
  "status": "ok",
  "tokens": [
    {"text": "CQ", "start_s": 0.503, "end_s": 2.121, "pack": "ham-abbr", "kind": "procedure", "meaning": "General call to any station"},
    {"text": "W1ABC", "start_s": 3.623, "end_s": 7.401, "pack": "callsign", "kind": "callsign", "meaning": "Call sign: United States (prefix W1)", "value": "United States"},
    {"text": "5NN", "start_s": 7.823, "end_s": 9.322, "pack": "contest", "kind": "report", "meaning": "Signal report 599 (cut numbers, as sent)", "value": "599"}
  ]
}
```

(With `{"codes": ["ham"]}`; synthetic clean audio, hence the high `snr_db`.
Some tokens left out.) A clip without a signal gives
`{"text":"","raw":[],"carrier_hz":null,"wpm":null,"snr_db":0.0,"timing_misfit":null,"status":"no_signal"}`.

| Field | Type | Meaning |
|---|---|---|
| `text` | string | Decoded text. Words are separated by one space. Empty for `no_signal`, and for `low_confidence` unless `emit_low_confidence` is set. Unknown code groups read as `*`. |
| `raw` | array of strings | Code groups as received (`"-.-."`); `" "` marks a word break. |
| `carrier_hz` | number or `null` | Carrier frequency found, Hz. |
| `wpm` | number or `null` | Estimated speed, WPM. |
| `snr_db` | number or `null` | Carrier peak over the spectral floor, dB (long-term average per FFT bin; not the SNR in a 500 Hz bandwidth). |
| `timing_misfit` | number or `null` | Mean timing misfit of the final pass; 0 is perfect Morse timing. Above `max_misfit` the status is `low_confidence`. |
| `status` | string | `ok`; `no_signal` (no carrier, or nothing that keys); `low_confidence` (timing fit poor, text empty, non-Morse keying, or a warning). |
| `segments` | array, present when not empty | With language packs: one entry per stretch of words read with one alphabet: `{"alphabet": "ru", "table": "cyrillic-ru", "text": "...", "start_s": 0.5, "end_s": 4.2}` (text composed for display: kana, Hangul syllables, Chinese telegraph groups). |
| `tokens` | array, present when not empty | With code packs: recognised tokens, see below. |
| `warnings` | array of strings, present when not empty | Conditions the decoder detected but cannot handle, e.g. keying outside 5-60 WPM (the status is then `low_confidence`). |

Token (in `tokens` and in `code` events):

| Field | Type | Meaning |
|---|---|---|
| `text` | string | The word as decoded (cut numbers as sent, e.g. `5NN`). |
| `start_s`, `end_s` | number, s | Where the word was keyed. |
| `pack` | string | Code pack id, e.g. `"ham-q"`. |
| `kind` | string | `q-code`, `q-question`, `abbreviation`, `procedure`, `prosign`, `callsign`, `number`, `report`, `exchange`, `distress`, `z-code`, ... |
| `meaning` | string | Meaning in English. |
| `value` | string, optional | Normalised value: the digits of a cut number (`A4` gives `14`), the country of a call sign. |

## Multi-channel result

The multi-channel decode returns an array, strongest carrier first, with
one object per carrier that `channels` selects; `[]` when none is found.
Tone input only (no tap front end, no priors).

```json
[{"id": 0, "freq_hz": 700.0, "snr_db": 96.1, "freq_range_hz": [699.8, 700.1],
  "result": {"text": "CQ CQ DE W1ABC", "raw": ["-.-.", "--.-", " ", "..."], "carrier_hz": 700.0, "wpm": 20.0, "snr_db": 96.1, "timing_misfit": 0.001, "status": "ok"}},
 {"id": 1, "freq_hz": 1300.0, "snr_db": 90.2, "freq_range_hz": [1300.0, 1300.0],
  "result": {"text": "TEST DE K9XYZ", "...": "..."}}]
```

| Field | Type | Meaning |
|---|---|---|
| `id` | integer | Rank by strength, 0 = strongest. |
| `freq_hz` | number, Hz | Where the long-term spectrum peaks. |
| `snr_db` | number, dB | Peak over the spectral floor. |
| `freq_range_hz` | `[lo, hi]`, Hz | Lowest and highest frequency of the drift track (both `freq_hz` for a steady carrier or with `track_drift` off). |
| `result` | object | What the carrier says: a [decode result](#decode-result). |

UniFFI and the JVM facade return typed records with `freqLoHz` /
`freqHiHz` in place of `freq_range_hz`.

## Stream events

A stream returns events as a JSON array (in order). Each event has a
`kind`:

| `kind` | Fields | Meaning |
|---|---|---|
| `partial` | `seg` (integer), `text`, `raw`, `start_s`, `end_s` | A new provisional segment with id `seg`: one character (`raw` its code group, e.g. `"-.-."`) or a word space (`text` and `raw` `" "`), keyed from `start_s` to `end_s` (stream time, s). |
| `revise` | `seg`, `text`, `raw` | New text for a provisional segment; empty `text` removes it. |
| `final` | `seg`, `text`, `raw` | The segment is final: remove it from the provisional map and append `text` to the final text. A word space between two overs can arrive as a `final` with `text` `" "` and an id that never had a `partial`. |
| `meta` | `status`, `carrier_hz`, `wpm`, `snr_db` | Decoder state. Sent when the status changes, the carrier moves by more than 2 Hz or the speed by more than 1 WPM. `null` fields are unknown. After `flush` or a silence reset the decoder sends `no_signal` with `null` fields until it locks again. |
| `code` | `token` (a token object, see above) | A final word recognised by the active code packs. Sent after the `final` events of that word. Only with `codes`. |

```json
[{"kind":"meta","status":"ok","carrier_hz":699.9,"wpm":19.67,"snr_db":94.7},
 {"kind":"partial","seg":0,"text":"C","raw":"-.-.","start_s":0.503,"end_s":1.161},
 {"kind":"partial","seg":1,"text":"Q","raw":"--.-","start_s":1.343,"end_s":2.121},
 {"kind":"partial","seg":2,"text":" ","raw":" ","start_s":2.123,"end_s":2.529},
 {"kind":"final","seg":0,"text":"C","raw":"-.-."},
 {"kind":"final","seg":1,"text":"Q","raw":"--.-"},
 {"kind":"final","seg":2,"text":" ","raw":" "},
 {"kind":"code","token":{"text":"CQ","start_s":0.503,"end_s":2.121,"pack":"ham-abbr","kind":"procedure","meaning":"General call to any station"}}]
```

### Host contract and guarantees

Keep a final text string and a map `seg -> text` of provisional segments.
Show `final text + provisional texts in seg order`.

- `partial` adds an entry, `revise` replaces its text (empty: delete the
  entry), `final` deletes the entry and appends the text to the final
  text.
- Final text is never revised: once a segment is `final` it does not
  change. A `partial` may be revised any number of times, or removed.
- Segment ids are unique and increase over the life of the stream
  (also across silence resets and `flush`).
- Every provisional segment eventually becomes `final` or is removed;
  after `flush` there are no provisional segments left.
- Work happens inside `push`, on a fixed grid of `analysis_hop_s` in
  stream time, so the events do not depend on chunk sizes or on when the
  host polls. A chunk of 10 to 50 ms is typical; any size works.
- Nothing becomes final until the decoder trusts its lock: it needs
  `cold_marks` (30) marks, a stable speed and, with `non_morse_gate`, a
  verdict that the keying is Morse (about 40 marks), or 80 % of
  `history_s` since the lock. After that a character is `final` one
  complete word after it was keyed (`final_lookahead_words`), or once it
  is older than `max_partial_s`. `flush` and a silence of
  `reset_silence_s` make everything final. A short clip may therefore
  produce only `partial` events until `flush`.
- Letters are usually shown as `partial` within 200 ms of their letter
  gap once the decoder has locked.
- The streaming decoder reads tone audio only. Key-click recordings and
  video are decoded in batch.

Every binding also has a `text` call that returns what a host following
this contract would show now.

## Session snapshot

What a stream decoder has learned about the station (carrier, levels,
timing model, alphabets), not the audio. A versioned JSON object, at most
256 KiB:

```json
{
  "version": 1,
  "header": {"core_version": "0.1.0", "config_hash": "d11ea9112738dd8c",
             "created_unix_ms": 1796211358266, "stream_time_s": 17.4, "sample_rate": 8000},
  "channels": [{
    "front_end": "tone", "carrier_hz": 699.9, "roi": null, "polarity": null,
    "snr_db": 94.7, "last_seen_s": 16.401, "age_s": 0.999, "confidence": 1.0,
    "detector": {"noise_floor": 0.0, "peak_level": 0.5, "soft": false,
                 "smooth_s": 0.0302, "window_s": 0.724, "p_key_down": null},
    "timing": {"wpm": 19.89, "dit_s": 0.0603, "dah_ratio": 3.04, "farnsworth": null,
               "mark_means_s": [0.0586, 0.1782], "space_means_s": [0.0616, 0.1816, 0.4215],
               "mark_vars_s2": [5.5e-6, 5.08e-5], "space_vars_s2": [6.07e-6, 5.28e-5, 2.84e-4],
               "misfit": 0.00046, "marks": 67}
  }],
  "alphabet": {"active_packs": [], "posterior": {"en": 1.0}, "current": "en", "wabun_shift": null,
               "active_codes": ["ham-q", "ham-abbr", "callsign", "contest"]},
  "text_context": "QTH BOSTON 5NN K"
}
```

| Field | Meaning |
|---|---|
| `version` | Schema version (currently 1). A snapshot with a newer version than the library reads is rejected with an error ("starting fresh is safe"); older ones are upgraded. |
| `header.core_version` | Library version that wrote it. |
| `header.config_hash` | FNV-1a 64 of the decoder settings, hex (diagnostics). |
| `header.created_unix_ms` | Wall clock at the snapshot, Unix ms; `null` where there was no clock. Used to compute the time elapsed at resume. |
| `header.stream_time_s` | Stream time at the snapshot, s. |
| `header.sample_rate` | Sample rate of the stream, Hz. |
| `channels` | Channel beliefs, most confident first: `front_end`, `carrier_hz`, video `roi` (`[x, y, w, h]`, px) and `polarity`, `snr_db`, `last_seen_s` (stream time of the last confident mark), `age_s` (silence before the snapshot), `confidence` (0 to 1), `detector` levels and `timing` model. Empty when nothing was learned. |
| `alphabet` | `active_packs`, `posterior` (share of final characters per pack), `current` (pack of the last final character), `wabun_shift`, and `active_codes` (when not empty). |
| `text_context` | The last 16 decoded characters. Left out when the snapshot is taken with text context off (privacy). |

Readers ignore unknown fields and take defaults for missing optional ones.
Treat the snapshot as opaque: store it as a string and give it back to
`resume` (or `priors_from_snapshot`).

On resume the beliefs are weakened by the time since the snapshot:
`weight = confidence * 0.5 ^ ((elapsed_s + age_s) / half_life_s)`, with a
default half-life of 600 s. Beliefs below a weight of 0.05 are dropped. A
fresh, confident snapshot (weight 0.5 or more) locks on its carrier at
once; an older one only steers the search. The speed joins the timing fit,
and the packs and code packs are used when the configuration names none
(packs not loaded in this process are skipped). Stream time and text
start afresh.

## Pack info

Returned by `load_pack` (one object) and `loaded_packs` (an array, the
built-in `en` first):

```json
{"id": "ru", "name": "Russian", "lang": "ru", "table": "cyrillic-ru"}
```

| Field | Meaning |
|---|---|
| `id` | Id to name in `packs` or `alphabet`. |
| `name` | Human-readable name. |
| `lang` | BCP 47 language tag. |
| `table` | Code table id, e.g. `"cyrillic-ru"`. |

## Errors

Errors are plain messages; each binding raises them its own way (C:
`NULL` plus `morse_last_error`; Python: `MorseError`; JS: `MorseError`;
UniFFI: `MorseError.Config` / `.Io` / `.Internal`; JVM: `MorseException`).
Typical messages:

- `unknown config key `bema``, `unknown config key `decoder.nope``
- `invalid config: `beam` = 0 is out of range (1..=1024)`
- `invalid config: `channels` = "strongest" selects carriers for the multi-channel decode only (...)`
- `sample rate 100 Hz is out of range (1000..=384000 Hz)`
- `` `pin_hz` = 5000 Hz must be above 0 and below the Nyquist frequency (4000 Hz at 8000 Hz) ``
- `unknown priors key `wmp``, `invalid priors: `wpm` = 1e30 is out of range (1..=300)`
- `pack "ru" is not loaded`, `invalid pack: ...`
- `session state version 7 is newer than this decoder (reads up to 1); starting fresh is safe`
