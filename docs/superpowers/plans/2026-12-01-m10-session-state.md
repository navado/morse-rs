# M10 session state: results

Roadmap phase 6. Spec: design doc section 5b "Session state" and the API sketch
(`dec.snapshot()`, `StreamDecoder.resume(state, config)`,
`StreamDecoder(config, priors=Priors(wpm=22, alphabet="cyrillic"))`).

## What was built

- **`SessionState`** (`crates/morse-decoder/src/session.rs`), serde, `version: u32` (now 1):
  - `header`: core version, config hash (FNV-1a of the decoder settings), `created_unix_ms`, stream time, sample rate.
  - `channels[]`: front end (tone/taps/video), carrier Hz or video ROI, polarity, SNR, last-seen stream time, age at snapshot, confidence (0..1).
  - `detector`: noise floor, mark level, soft/threshold detector, smoothing, level window, `p_key_down`. The decoder has no HMM; the soft detector's levels stand in for that state, and `p_key_down` stays `null` for now.
  - `timing`: WPM, dit, dah ratio, Farnsworth ratio (only when the character gap is stretched past 1.2), mark and space cluster means and variances, misfit, mark count.
  - `alphabet`: active packs, posterior per pack (smoothed share of final characters), current pack, Wabun shift (`null` for now).
  - `text_context`: the last 16 final characters. `SnapshotOptions { text_context: false }` leaves them out.
  - No audio. A snapshot is about 1.3 KB as JSON per channel and about 1 KB as binary.
- **Formats.** JSON, and a compact binary form: `MSES` plus CBOR of the same tree (`ciborium`, already in `Cargo.lock` through criterion). `from_bytes` also accepts JSON. Both readers go through `serde_json::Value` and `migrate`:
  - `MIGRATIONS[i]` upgrades version i+1 to i+2. The list is empty today.
  - A newer version is rejected with `SessionError::Newer` ("starting fresh is safe").
  - Unknown fields are ignored and missing optional fields get defaults, so additive changes need no new version.
  - The test `migration_chain_upgrades_v1` shows how a v2 step plugs in (it renames a field and adds channel ids).
  - Fixtures that must keep loading: `crates/morse-decoder/tests/fixtures/session-v1.json` (full) and `session-v1-minimal.json` (header only).
- **API.**
  - `StreamDecoder::snapshot()` / `snapshot_with(opts)`.
  - `StreamDecoder::resume(sr, cfg, &state)`, and `resume_with(..., half_life_s, now_unix_ms)` to pass the half-life and clock explicitly.
  - `StreamDecoder::with_priors(sr, cfg, &Priors)` and `pinned_with_priors`.
  - Batch: `decode_pcm_with_priors(pcm, cfg, &Priors)`.
  - `SessionState::from_result` builds a snapshot from a batch result.
  - `Priors` fields: `wpm`, `carrier_hz`, `alphabet` (a pack id, a table id, a script such as `"cyrillic"` meaning every loaded pack with a `cyrillic-*` table, or `"latin"`), `packs`, `polarity`, `front_end`, `weight`. Use them by hand, or build them with `Priors::from_session(&state, elapsed_s, half_life_s)`.
- **How priors act:**
  - **Carrier.** With weight ≥ 0.5 the decoder locks at once, without the 0.5 s acquisition wait. It keeps that carrier while there is a signal there, even when a stronger station is elsewhere. It moves only when, after 2 s, its own frequency is empty and another carrier is present; it then drops the carrier and speed priors. A carrier prior that stays silent until the reset is dropped too. A weaker prior is only a hint: it picks the nearest peak (±40 Hz) if that peak is within 10 dB of the strongest. In batch the same choice is made over the clip.
  - **Speed.** A Gaussian on the log unit is added to the timing grid search, worth 12 events × weight, with σ = ln 1.5. It applies only until the decoder has 30 marks of its own. It is dropped earlier when, on at least 8 marks, the free fit is better by 0.03 misfit at a speed at least 15 % away.
  - **Packs.** They are activated when the caller's config has none. Packs that are not loaded are skipped on resume; with manual priors they are an error.
  - **Polarity.** Video only: `VideoConfig::polarity`, so only that polarity is decoded.
  - **Front end.** Batch only: forces tone or taps routing.
  - **Staleness.** weight = confidence × 0.5^((elapsed + channel age) / half-life). The default half-life is 600 s and can be configured. Below 0.05 a belief is dropped. Alphabet beliefs fade on the same clock.
- **Bindings** (all JSON over `bindings/core`):
  - C: `morse_stream_new_with_priors`, `morse_stream_resume`, `morse_stream_snapshot`, `morse_decode_pcm_with_priors`, `morse_priors_from_snapshot`. The header is edited by hand (no cbindgen here).
  - Python: `StreamDecoder(sr, priors=Priors(...))`, `StreamDecoder.resume(snapshot, sr, half_life_s=)`, `.snapshot(text_context=True) -> dict`, `decode_pcm(..., priors=)`, `priors_from_snapshot`.
  - UniFFI: `StreamDecoder.with_priors` / `.resume` / `.snapshot`, `decode_pcm_with_priors`, `priors_from_snapshot`.
  - WASM: new exports only (`md_new_priors`, `md_resume`, `md_snapshot`, `md_decode_priors`). The JS wrapper adds `stream(sr, cfg, priors)`, `resume`, `snapshot` and `decodePcmWithPriors`. WebAssembly has no clock, so the page passes `Date.now()`.
- **CLI.** `morse stream FILE --snapshot out.json [--no-text-context]`, `--resume in.json [--half-life S]`, and `--wpm 22 --carrier 700 [--alphabet cyrillic]`. Manual values override the snapshot's.

## Measured benefit (`morse-session --cases 16`, synthetic)

Test set:
- Ham traffic at 16–30 WPM, 550–900 Hz, jitter 0.1, 8 kHz, pushed in 20 ms chunks.
- The window is 10 s; the message is keyed within the first 8 s.
- The snapshot comes from a different, earlier 20 s message of the same station at the same SNR.

Metrics:
- TTFC: time from the first key-down until the shown text starts with the right character.
- CER live: the text shown at 10 s.
- CER final: after flush.
- Settled: the time from which carrier (±20 Hz) and speed (±15 %) stay right.

| SNR | mode | TTFC median s | CER live % | CER final % | settled median s |
|---|---|---|---|---|---|
| 12 dB | cold | 0.50 | 0.0 | 0.0 | 0.36 |
| 12 dB | resume fresh | 0.50 | 0.0 | 0.0 | 0.16 |
| 6 dB | cold | 0.56 | 0.9 | 0.9 | 0.26 |
| 6 dB | resume fresh | 0.56 | 0.9 | 0.9 | 0.16 |
| 3 dB | cold | 0.60 | 2.5 | 0.0 | 0.30 |
| 3 dB | resume fresh | 0.60 | 4.5 | 0.0 | 0.26 |
| 0 dB | cold | 0.60 | 16.5 | 15.5 | 0.80 |
| 0 dB | resume fresh | 0.60 | 18.7 | 17.6 | 0.30 |
| 0 dB | resume 15 min old | 0.60 | 16.3 | 15.2 | 0.30 |
| 0 dB | manual wpm+carrier | 0.60 | 16.4 | 16.6 | 0.30 |

Wrong priors at full weight (recovery = settled, median):

| mode | 12 dB | 6 dB | 3 dB | 0 dB |
|---|---|---|---|---|
| speed ×2: settled s / CER final % | 2.00 / 0.0 (1 of 16 never) | 1.60 / 0.9 | 1.56 / 0.0 | 1.60 / 16.6 |
| speed ×0.5 | 1.40 / 0.0 | 1.26 / 0.9 | 1.26 / 0.0 | 1.20 / 16.6 |
| carrier +300 Hz | 1.66 / 0.0 | 1.66 / 0.9 | 1.66 / 0.0 | 1.66 / 27.4 (1 of 16 never) |
| both wrong, 2 h old (dropped by decay) | = cold | = cold | = cold | = cold |

The QRM case has a station 3 dB stronger, 250 Hz above the wanted one. A cold decoder follows the stronger station:

| SNR | stream cold CER % | stream resume fresh CER % | batch cold | batch snapshot priors | batch manual |
|---|---|---|---|---|---|
| 12 dB | 135.8 | 17.5 | 135.8 | 0.0 | 0.0 |
| 6 dB | 125.1 | 8.6 | 125.1 | 0.0 | 0.0 |
| 3 dB | 125.0 | 10.7 | 125.0 | 0.0 | 0.0 |
| 0 dB | 106.3 | 18.0 | 106.3 | 22.8 | 22.8 |

Batch on a clean channel at 0 dB: cold 25.6 %, snapshot priors 15.3 %, manual 16.4 %.

Reading:
- **Cold start is already short.** The stream decoder re-decodes its 10 s raw buffer once it locks, so the first character shows when it ends (about 0.5 s) in both cases. A fresh snapshot does not improve TTFC or the clean-channel CER of the first 10 s.
- **Faster lock.** It halves the time until carrier and speed are right (0.36 → 0.16 s at 12 dB, 0.80 → 0.30 s at 0 dB).
- **Picking the station.** The large gain is choosing the right station next to a stronger one: CER 106–136 % falls to 0 % in batch and to 9–18 % in streaming.
- **Wrong priors.** They are outvoted within about 1.2–2 s (speed) or 1.7 s (carrier: it waits 2 s before leaving a prior carrier, so that interference that starts first does not win). A stale snapshot (2 h) is ignored.
- **Not met.** At 0 dB a fresh snapshot is 2 pp worse live and on final (17.6 vs 15.5 %, 16 cases, within noise). One 0 dB case with a carrier 300 Hz off never recovered (27.4 % vs 15.5 %). In the stream QRM case, one of 16 clips at 12, 6 and 3 dB still followed the interferer. In one of them the earlier session had reset and left a low-confidence belief (7 marks), so only the weak hint applied.

## Default path unchanged

No priors, no snapshot: the same code paths with `None`. `with_priors(Priors::default())` gives an identical event sequence, and `decode_pcm_with_priors` with empty priors gives an identical result (tests).

| check | before | after |
|---|---|---|
| M1 batch (`kind=audio`, 108 cases) | 28.31 % | 28.31 % (all hypotheses identical) |
| M1 stream | 27.64 % | 27.64 % (all 108 hypotheses identical) |
| held-out batch (540) | 10.00 % (≥ 3 dB 4.52 %) | 10.00 % (report byte-identical) |
| held-out stream (540) | 9.75 % (≥ 3 dB 4.55 %) | 9.75 % (report byte-identical) |

## Tests

- `crates/morse-decoder/tests/session.rs` (13 tests):
  - fixtures load;
  - versions and errors;
  - the migration chain;
  - JSON and binary round trip;
  - privacy flag;
  - a fresh snapshot locks earlier;
  - stale and empty priors change nothing;
  - half-life;
  - wrong speed and wrong carrier recover;
  - QRM picks the wanted station;
  - priors JSON and alphabets;
  - snapshot from a batch result.
- `bindings/core` unit test.
- C: Rust-side ABI test, plus `bindings/c/tests/session.c` compiled and run by `tests/c_abi.rs`.
- Python: `test_session_snapshot_resume_priors`.
- UniFFI: Rust test, plus a Python test in `test_uniffi.py`, not run here.
- WASM: a Node test on the release build, 11/11 pass.

## Not done / open

- The text context is stored but not fed back into the beam: that needs a change in `lattice.rs`, which was left to M11.
- The per-pack posterior is stored and fades, but the lattice has no per-alphabet start bias, so only the active pack set is used.
- Wabun shift and `p_key_down` are always `null`.
- Taps: no speed prior; their timing is a separate path.
- Video: polarity prior in batch only; there is no video stream decoder.
- Binary snapshots are exposed in Rust only; the bindings use JSON.
- UniFFI Python and Swift tests were not run in this pass.
- The disk was full (about 120 MB free) during the run, so the debug target was removed between builds.
