# M2 Clean Audio Decoder Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [x]`) syntax for tracking.

**Goal:** First real batch decoder: WAV in, ITU Latin text out, single carrier, scored on the M1 synthetic dataset.

**Architecture:** New crate `morse-decoder` with one module per pipeline stage (S0 ingest, S1a carrier + envelope, S2 detector, S3 timing, S4 lookup). Each stage is a pure function over the types in the design doc, so M3 can wrap them in streaming state. `morse-eval` gains a `m2` decoder.

**Tech Stack:** Rust, `rustfft` 6, `hound`; reuses `morse-core` tables.

**Spec:** `docs/design/morse-decoder-architecture.html` (sections 3, 4, 6, 8). Data: synthetic only (owner decision 29 Nov 2026).

## Global Constraints

- Stage contracts as in the spec: `Envelope` → `KeyEvent[]` → `Element[]` → text.
- Carrier search 150 Hz .. 0.45·sr. Speed range 5–60 WPM.
- Unknown code patterns decode to `*` (not in the ITU table), raw pattern kept.
- `status = "no_signal"` when the carrier peak is < 6 dB above the spectral floor.
- No panics on any input; empty or silent files return `no_signal`.
- Acceptance: CER < 1 % on M1 audio cases with SNR ≥ 12 dB (or clean) and jitter 0, all speeds 5–60 WPM. Other conditions are measured and recorded as the baseline for M4.

## Review Focus

- Silent or pure-noise file → `no_signal`, empty text (Task 5 test).
- Stereo or 44.1 kHz WAV → mixed to mono, decoded the same (Task 1 test, Task 5 test).
- Text made only of dits or only of dahs ("EEEE", "TTTT", "MOM") → speed still estimated from gaps (Task 4 test).
- Very short message (one character) → decoded (Task 5 test).
- Key-down at file start or end (no lead silence) → first and last marks kept (Task 3 test).

---

### Task 1: Crate, types, S0 ingest
**Files:** `crates/morse-decoder/{Cargo.toml,src/lib.rs,src/types.rs,src/ingest.rs}`, test `tests/ingest.rs`
**Produces:** `struct Pcm { sr: u32, samples: Vec<f32> }`; `fn read_wav(path) -> Result<Pcm, DecodeError>` (int or float, any channels, mixed to mono); `struct DecodeResult { text, raw: Vec<String>, carrier_hz: Option<f32>, wpm: Option<f32>, snr_db: Option<f32>, status: Status }`; `enum Status { Ok, NoSignal, LowConfidence }`; `struct DecoderConfig` (defaults).
- [x] Tests: 16-bit mono and stereo WAV written with hound read back within 1/32767; stereo = channel mean; missing file → `Err`.

### Task 2: S1a carrier search and envelope
**Files:** `src/frontend.rs`, test `tests/frontend.rs`
**Produces:** `fn find_carrier(pcm: &Pcm) -> Option<Carrier { freq_hz, peak_db_over_floor }>` (mean STFT power, 512-point Hann, hop 256, parabolic peak refine); `struct Envelope { rate_hz: f32, values: Vec<f32> }`; `fn envelope(pcm, freq_hz, smooth_s: f32) -> Envelope` (complex mix-down, boxcar of `smooth_s`, magnitude, decimated to 1 kHz).
- [x] Tests: synthetic 700 Hz and 1234 Hz tones found within 3 Hz (clean and SNR 0 dB); noise only → peak < 6 dB; envelope high during marks, low during gaps.

### Task 3: S2 mark/space detector
**Files:** `src/detector.rs`, test `tests/detector.rs`
**Produces:** `struct KeyEvent { on: bool, start_s: f64, dur_s: f64 }`; `fn detect(env: &Envelope) -> Vec<KeyEvent>` (floor = p20, peak = p95, hysteresis at 50 % / 35 %); `fn merge_glitches(events, min_s) -> Vec<KeyEvent>`.
- [x] Tests: square envelope → exact run lengths (±1 sample); mark touching the start/end kept; glitch shorter than `min_s` merged into neighbours.

### Task 4: S3 timing model
**Files:** `src/timing.rs`, test `tests/timing_est.rs`
**Produces:** `struct TimingEstimate { dit_s, wpm, mark_split_s, char_gap_s, word_gap_s }`; `fn estimate(events) -> Option<TimingEstimate>` (log-domain k-means: 2 clusters on marks, 3 on spaces, single-cluster fallbacks using the shortest space cluster as the unit); `fn classify(events, &TimingEstimate) -> Vec<Element>`.
- [x] Tests: from `morse_core::timeline` spans for "PARIS PARIS" at 5/20/60 WPM → wpm within 5 %, classify == `encode` output; "EEEE EEEE" and "TTTT" estimate speed within 10 %; Farnsworth 18/10 classified correctly.

### Task 5: S4 lookup, pipeline, CLI
**Files:** `src/lookup.rs`, `src/pipeline.rs`, `src/bin/morse.rs`, test `tests/pipeline.rs`
**Produces:** `fn elements_to_text(&[Element]) -> (String, Vec<String>)` (reverse ITU + prosigns as `<SK>`); `fn decode_pcm(&Pcm, &DecoderConfig) -> DecodeResult`; `fn decode_file(path, &DecoderConfig) -> Result<DecodeResult, DecodeError>`; CLI `morse decode FILE [--json]`. Two passes: envelope at 5 ms smoothing → timing estimate → re-envelope at `dit/3` → detect → glitch merge at `0.3·dit` → classify → lookup.
- [x] Tests: render via `morse-synth` "CQ DE W1ABC K" at 12/20/45 WPM clean → exact text; 44.1 kHz render decodes; silent → `NoSignal`; single "E" decodes.

### Task 6: Evaluation integration + baseline
**Files:** `crates/morse-eval/src/bin/morse-eval.rs` (add `m2`), `crates/morse-decoder/tests/acceptance.rs`
- [x] Acceptance test generates the M1 clean/≥12 dB/jitter-0 cases in a tempdir and asserts mean CER < 1 %. Run the full M1 report and record per-condition baseline in the design doc.

### Task 7: Decode speed benchmark
**Files:** `crates/morse-decoder/benches/decode.rs`, `scripts/bench.sh`
- [x] Criterion bench `decode_60s_20wpm_snr6`; record RTF in the design doc.

## Outcome (29 Nov 2026)

- Acceptance met: 0.00 % CER on clean / 30 / 12 dB without jitter, 5-60 WPM (M1 set) and the 36-case acceptance test.
- Deviations from plan: first pass tries four smoothing widths and keeps the best timing fit; up to four refinement passes; carrier threshold scales with frame count (2 dB floor) instead of a fixed 6 dB; results above a timing misfit of 0.14 return `low_confidence` with empty text.
- Baseline for M4: 6 dB 0.85 %, 0 dB 38 % (fails at 45-60 WPM), jitter 0.3 about 30 %.
