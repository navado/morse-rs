# M4 Robust Audio Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Decode real HF CW: several stations per passband, fading, drift, QRM and 0 dB noise. The targets are the agreed accuracy envelope on synthetic data and a measured call-sign recall on real WebSDR recordings, checked against Reverse Beacon Network spots.

**Architecture:** Five changes to the stages below S1a.
1. A **channeliser**, which finds every steady carrier, tracks drift, and gives each carrier its own narrow filter.
2. A **soft detector**, with adaptive mark and space levels that follow fading, emitting a per-sample probability of key-down.
3. A **lattice decoder**, which keeps alternative element and character readings.
4. A **small prior**, made of character bigrams plus ham and contest patterns, that picks among those readings.
5. A **calibrated simulator**: real recordings set the synthetic channel parameters, so tuning on synthetic data transfers to real data.

**Tech Stack:** Rust, existing crates; no new runtime dependencies.

**Spec:** `docs/design/morse-decoder-architecture.html` (sections 4, 6, 7, 8). Data: synthetic plus WebSDR recordings (`data/websdr/`, owner instruction 29 Nov 2026: "calibrate on that"), RBN archive as the reference.

## Global Constraints

- Accuracy envelope (synthetic): under 1 % CER at SNR ≥ 6 dB, jitter ≤ 25 %, alphabet locked; under 5 % from 0 to 6 dB; best effort below.
- Channel mode: `all`, `strongest`, `top_n(N)` with a minimum SNR.
- Streaming latency stays within 200 ms of the letter gap; the batch and streaming paths share all stages.
- No network in the core: RBN data is used only by the evaluation tools.
- Real recordings are never used to tune thresholds directly. They calibrate the simulator; tuning happens on synthetic data; real data is the check.

## Real-data reference (no transcript available)

- Recordings: `tools/websdr/tap.js` captures 8 kHz WAV clips from the Maasbree WebSDR, with a JSON file holding dial frequency, mode, filter and UTC start.
- Reference: RBN daily archive `https://data.reversebeacon.net/rbn_history/YYYYMMDD.zip`, with columns call, freq, dx, time, mode, db, speed.
- A spot matches a decoded channel when `|RF − spot freq| ≤ 0.3 kHz` and the spot time is within ±5 min of the clip.
- Metrics:
  - **call-sign recall:** matched spots whose call appears in the channel text.
  - **false calls:** call-shaped tokens in our text that appear in no RBN spot that day.
  - **speed agreement:** our WPM against the RBN WPM.
- First capture: 29 Nov 2026 22:33–23:10 UTC, CQ WW DX CW, 40 m and 80 m, 32 × 60 s.

## Review Focus

- Two stations 100–150 Hz apart, the weaker 20 dB down: both decoded, no letters leaking between them (Task 2 test).
- QSB fading 15 dB at 0.5 Hz mid-word: no split marks or lost letters (Task 3 test).
- Drift of 2 Hz/s over a 60 s clip: the carrier stays tracked (Task 2 test).
- Static crashes (impulses) of 20 dB: no inserted dits (Task 3 test).
- Contest exchanges at 35–40 WPM ("5NN 14", "TU"): decoded, with cut numbers (N = 9, T = 0) left as sent (Task 5 test).

---

### Task 1: Real-data tooling and calibration report
**Files:** `tools/websdr/{tap.js,drain.js}`, `crates/morse-decoder/examples/survey.rs`, new `crates/morse-eval/src/rbn.rs` and `bin/morse-real.rs`
**Produces:**
- `fn load_rbn(zip_csv: &Path, filter: RbnFilter) -> Vec<Spot>`.
- `morse-real --clips data/websdr --rbn 20261129.zip --out real.md`, reporting call-sign recall, false calls and speed agreement per clip and channel.
- `examples/calibrate.rs`, which measures from real clips: distribution of WPM, peak-over-floor SNR, rise time, timing jitter (the residual of element durations about the 1/3/7 grid), QSB depth and rate, and spacing to the nearest neighbour.
- [ ] Tests: RBN CSV parsing on a 5-line fixture; the matcher pairs a spot at 7012.0 kHz with a channel at dial 7010 + 2000 Hz.
- [ ] Record the M3 decoder's baseline on the real set (recall, false calls). Write the calibration numbers to the design doc. Commit.

### Task 2: Channeliser (S1a)
**Files:** `src/channels.rs`, `src/frontend.rs`
**Produces:**
- `struct Channel { id, freq_hz, snr_db }`.
- `fn find_channels(search: &CarrierSearch, mode: ChannelMode) -> Vec<Channel>`, using peak picking with a minimum spacing of 40 Hz and persistence across frames.
- `enum ChannelMode { All, Strongest, TopN { n, min_snr_db } }`.
- Per-channel narrow filtering: a two-stage cascaded boxcar (sidelobes about −26 dB) instead of a single boxcar, and an anti-alias stage before the 1 kHz decimation.
- Drift tracking by a phase-locked frequency estimate per channel.
- Batch: `decode_pcm_channels(pcm, cfg) -> Vec<ChannelResult>`. Streaming: segment ids carry the channel id.
- [ ] Tests:
  - Two synthetic stations 125 Hz apart (0 dB and −20 dB) both decode exactly.
  - Drift of 2 Hz/s stays below 1 % CER.
  - `TopN { n: 2 }` returns the two strongest.
- [ ] Re-run the M1 report (no regression) and the real report (recall up). Commit.

### Task 3: Soft detector with adaptive levels (S2)
**Files:** `src/detector.rs`
**Produces:** `fn soft_detect(env: &Envelope, est: Option<&TimingEstimate>) -> Vec<f32>`, giving the per-sample P(key down).
- Mark and noise levels are tracked with running quantiles over a window of about 3 characters, so QSB is followed.
- The likelihood uses a Rician model for marks and a Rayleigh model for spaces.
- Impulse rejection: brief peaks far above the mark level are clipped.
- `detect` becomes a threshold at P = 0.5 with hysteresis, keeping the event contract.
- [ ] Tests:
  - QSB of 15 dB at 0.5 Hz: CER under 1 % at 12 dB.
  - Impulse rate of 2 per second: no extra dits.
  - The existing detector tests still pass.
- [ ] Commit.

### Task 4: Lattice decoder (S3/S4)
**Files:** `src/lattice.rs`
**Produces:** `fn decode_lattice(p_on: &[f32], rate_hz, est: &TimingEstimate, prior: &Prior, beam: usize) -> Vec<Hyp>`.
- A Viterbi or beam search over element states.
- Duration models are log-normal around 1/3 units (marks) and 1/3/7 units (gaps), with the spread learned from the clip.
- Character hypotheses use the ITU table, with an N-best list per character position.
- Output `Hyp { text, score, alternatives }`. `DecodeResult` gains `alternatives` (top 3 per uncertain character).
- [ ] Tests:
  - Jitter 15 %: CER under 1 % on the M1 jitter cases.
  - At 0 dB, CER at 30 WPM falls from 37.7 % to under 15 %.
- [ ] Commit.

### Task 5: Prior: character bigrams plus ham/contest patterns (S6-lite)
**Files:** `src/prior.rs`, `assets/prior-en-ham.bin` (≤ 50 KB)
**Produces:** `struct Prior`, built from an English corpus plus a ham corpus.
- Ham corpus: QSO phrases, Q codes, prosigns, call-sign grammar `[A-Z0-9]{1,3}[0-9][A-Z]{1,4}`, contest exchanges `5NN`, `TU`, zones with cut numbers.
- `fn score(prev: &str, cand: &str) -> f32`. The prior's weight is configurable; 0 disables it.
- [ ] Tests:
  - "CQ TEST" chosen over "CQ TEDT" when the timing is ambiguous.
  - Cut numbers not "corrected" into digits.
- [ ] Commit.

### Task 6: Streaming with lattice, speed, acceptance
**Files:** `src/stream.rs`, `benches/decode.rs`, `tests/acceptance_m4.rs`
- Partials come from the best hypothesis; a final is emitted only when the beam agrees through the look-ahead.
- Analysis re-runs only the tail since `final_t` plus context, to fix the 34× real-time cost. Target: ≥ 200× real time on desktop.
- Acceptance (synthetic, M1 matrix plus a new `m4-matrix.json` with QSB, QRM at 100–300 Hz, drift and impulses):
  - Under 1 % CER at ≥ 6 dB with jitter ≤ 15 %.
  - Under 5 % at 0 dB for 5–30 WPM.
- Real-data check: call-sign recall above the M3 baseline, false calls per minute below it.
- Latency test still ≤ 200 ms.
- [ ] Commit and update the design doc.
