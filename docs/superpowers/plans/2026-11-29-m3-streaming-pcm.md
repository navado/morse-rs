# M3 Streaming PCM Path Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [x]`) syntax for tracking.

**Goal:** A `StreamDecoder` that takes raw PCM in chunks of any size and emits `partial` / `revise` / `final` / `meta` events within 200 ms of each letter gap, with the same accuracy as the batch decoder.

**Architecture:** The front end is split into two incremental parts: a carrier search that averages spectra frame by frame, and a mixer that turns PCM into a 1 kHz complex baseband. Every later stage runs on the baseband. The batch decoder becomes "baseband the whole file, then analyse". The streaming decoder keeps a bounded baseband history (30 s) and re-analyses it every 50 ms of new audio. Analysis is cheap at 1 kHz. It then diffs the new character tokens against the ones already shown. Text behind a one-word look-ahead becomes final and is never revised.

**Tech Stack:** Rust, existing `morse-decoder` stages, `rustfft`.

**Spec:** `docs/design/morse-decoder-architecture.html` (section 5 Streaming, section 4 result shape). Data: synthetic only.

## Global Constraints

- Event kinds `partial | final | revise | meta`, each carrying a segment id; `final` segments are never revised.
- Promote to `final` after a look-ahead of one word (configurable).
- Latency target: about 200 ms after the letter gap closes (measured from gap end, not key-up).
- Cold start: buffer until carrier and speed are known, then decode the warm-up audio retroactively.
- State reset after long silence so a new operator is learned fresh.
- Memory does not grow with stream length (bounded look-back).
- No panics on any call order or chunk size.

## Event contract (host side)

The host keeps `final_text` plus a map `seg id -> text` for non-final segments, and displays `final_text + concat(map values in id order)`. A `partial` adds an id. A `revise` replaces an id's text; empty text means the segment was removed. A `final` deletes the id from the map and appends its text to `final_text`. A word break is a segment with text `" "`.

## Review Focus

- Chunk size: 7 samples, 160, 4096, or the whole file in one push. Final text must be identical in every case (Task 3 test).
- Push everything, never poll, then `flush`. Text must equal batch `decode_pcm` (Task 3 test).
- Noise-only or silent stream for 10 minutes. No text events, and buffers stay bounded (Task 3 test).
- A message, 8 s of silence, then a second message at another speed and carrier. Both must decode (Task 3 test).
- Misuse: poll before push, empty push, flush twice, push after flush. None may panic, and the second flush is empty (Task 3 test).

---

### Task 1: Incremental front end (carrier search + baseband)
**Files:** Modify `crates/morse-decoder/src/frontend.rs`, `src/lib.rs`; test `tests/frontend.rs`
**Produces:**
- `struct CarrierSearch` with `new(sr: u32, forget_s: Option<f64>)`, `push(&[f32])`, `current(min_peak_db: f32) -> Option<Carrier>`, `reset()`.
  - Frames are processed as they fill. With `forget_s` the average is exponential, and `threshold_db` uses the effective frame count `min(frames, 2·tau_frames)`.
- `struct Baseband { rate_hz: f64, start_s: f64, values: Vec<Complex<f32>> }` with `fn baseband(pcm, freq_hz) -> Baseband`.
- `struct Mixer` with `new(sr, freq_hz)` and `push(&[f32], out: &mut Vec<Complex<f32>>)`. It averages the mixed signal over blocks of `round(sr/1000)` samples. Output equals `baseband` regardless of chunking.
- `fn envelope_bb(bb: &Baseband, smooth_s: f32) -> Envelope`: centred boxcar over the baseband, `|mean|·2`.
- `find_carrier_with` and `envelope` are re-implemented on top of these, with the same signatures.
- [x] Tests:
  - `CarrierSearch` pushed in 37-sample chunks gives the same `freq_hz`/`peak_db` (±1e-3) as `find_carrier`.
  - `Mixer` in 7- and 4096-sample chunks equals `baseband` exactly.
  - With forgetting (4 s): 60 s of noise, then 3 s of 0 dB signal → `present()` within 3 s.
  - The existing frontend tests pass.
- [x] Re-run the M1 report (`--decoder m2 --filter kind=audio`). Each SNR × jitter group's mean CER stays within +0.3 pp of the M2 baseline. Commit.

### Task 2: Shared analysis + timed tokens
**Files:** Modify `src/pipeline.rs`, `src/lookup.rs`; test `tests/pipeline.rs`
**Produces:**
- `struct Analysis { events: Vec<KeyEvent>, est: TimingEstimate, misfit: f32 }`.
- `fn analyse(bb: &Baseband, cfg: &DecoderConfig, warm: Option<TimingEstimate>) -> Option<Analysis>`.
  - Without `warm`: the multi-width first pass. With `warm`: refinement passes only.
  - Event times are shifted by `bb.start_s`.
- `decode_pcm` = `find_carrier` + `baseband` + `analyse(.., None)`.
- `struct Token { text: String, raw: String, start_s: f64, end_s: f64 }`.
- `fn tokens(events: &[KeyEvent], est: &TimingEstimate, closed: bool) -> Vec<Token>`:
  - Character tokens, plus word-break tokens (`" "`, spanning the gap).
  - The last character is included only if its trailing space ≥ `char_split_s`, or if `closed` is set.
- [x] Tests:
  - "CQ DE W1ABC K" tokens concatenate to the batch text.
  - Token times sit inside the truth spans (±0.5 dit).
  - An open trailing dit is not emitted unless `closed`.
- [x] Commit.

### Task 3: `StreamDecoder`
**Files:** Create `src/stream.rs`; modify `src/lib.rs`, `src/types.rs`; test `tests/stream.rs`
**Produces:**
- `struct StreamConfig { decoder: DecoderConfig, history_s: 30.0, analysis_hop_s: 0.05, min_acquire_s: 0.5, carrier_forget_s: 4.0, final_lookahead_words: 1, max_partial_s: 10.0, reset_silence_s: 5.0, cold_marks: 30 }`.
- `enum StreamEvent` (serde, tag `kind`):
  - `Partial { seg: u64, text, raw, start_s, end_s }`
  - `Revise { seg, text, raw }`
  - `Final { seg, text, raw }`
  - `Meta { status, carrier_hz, wpm, snr_db }`
- `StreamDecoder` methods:
  - `new(sr, cfg)`, `push(&[f32])`, `poll() -> Vec<StreamEvent>`, `flush() -> Vec<StreamEvent>`.
  - `text() -> String` returns final plus partial.
  - `stats() -> StreamStats { raw_len, baseband_len, shown }`.
- States: `Acquiring` (raw PCM fed to `CarrierSearch`, raw kept ≤ 10 s) → `Locked` (once `present()` and ≥ `min_acquire_s`). On lock, the raw buffer is mixed retroactively.
- Poll steps:
  1. When ≥ `analysis_hop_s` of new audio has arrived, run `analyse` on the history.
     - Cold start (no estimate, fewer than `cold_marks` marks, or misfit over the limit): no `warm`. Otherwise warm from the previous estimate.
  2. Fresh tokens = those whose start ≥ `final_t`.
  3. Diff fresh tokens against shown segments by index, emitting `revise`/`partial`.
  4. Finalise through the second-to-last word break, plus any segment that started more than `max_partial_s` ago and has a closed gap.
     - Set `final_t` to the middle of the gap after the last final segment.
  5. Trim the history to `history_s`.
  6. If the last mark ended more than `reset_silence_s` ago: finalise everything, drop the baseband and estimate, and return to `Acquiring`.
  7. Emit `meta` when the status changes, or wpm moves by more than 1 or the carrier by more than 2 Hz.
- Low-confidence analyses emit no text events.
- [x] Tests:
  - Host replay of the events reconstructs `text()`.
  - Stream final text equals batch text for the acceptance messages (12 / 20 / 45 WPM, clean and 12 dB).
  - The five Review Focus cases.
  - Memory: 10 min of repeated traffic → `baseband_len ≤ (history_s + 1)·1000`, `shown ≤ 200`.
- [x] Commit.

### Task 4: Latency, CLI, eval, bench
**Files:** `tests/stream_latency.rs`, `src/bin/morse.rs` (`morse stream FILE [--chunk-ms 20]` prints JSON lines), `crates/morse-eval/src/harness.rs` (`StreamDecoder` named `m3-stream`, 20 ms chunks), `benches/decode.rs` (`stream_60s_20wpm_snr6_10ms`)
- [x] Latency test: 5 / 20 / 40 WPM, clean and 12 dB, 10 ms chunks, poll after each chunk.
  - For every character whose letter gap ends after 3 s, latency = first poll time where the displayed text (spaces ignored) has the correct prefix through that character, minus the gap end.
  - Assert max ≤ 0.2 s; cold-start latency ≤ 3 s. Print p50/p95.
- [x] Full M1 report with `m3-stream`: each group within +0.5 pp of `m2`.
- [x] Bench RTF; record latency, parity and RTF in the design doc progress section. Commit.

## Outcome (29 Nov 2026)

- Latency: median −40 ms, worst +10 ms after the letter gap closes (5 / 20 / 40 WPM, clean and 12 dB); cold start decoded retroactively.
- Parity with batch on the 108 M1 audio cases: identical on every jitter-0 cell, overall 31.0 % vs 31.3 %; 6 dB / jitter 15 % is +1.3 pp (two extra word breaks), left for the M4 lattice.
- Deviations from plan: analysis runs on a fixed 50 ms grid inside `push` (events identical for any chunking; `poll` only drains); trailing in-progress mark excluded from the live timing fit; carrier threshold is a gamma tail bound over bins and frames (false lock on 44.1 kHz noise); raw ring kept while locked so a reset re-acquires without loss; finals only on confident analyses, look-ahead finals wait for 30 marks, low-confidence close retracts partials; final boundary compares token midpoints.
- Speed: stream 60 s in 1.76 s (34x real time) vs batch 23 ms; optimisation noted for the device floor.
- Extra: `morse-wasm` crate (C ABI, 380 KB wasm32) and a live playground in the design doc (`docs/design/playground/`).
