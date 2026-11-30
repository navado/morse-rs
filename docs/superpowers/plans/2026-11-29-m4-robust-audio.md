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

---

## Review of the lattice decoder (30 Nov 2026): results and changes

An independent review measured the M4 lattice on data it had not been tuned on. Its findings and what changed:

1. **Word-gap floor removed** (`lattice.rs`). Word gaps had to reach 0.85 of the estimate's word threshold. On real contest traffic, where word gaps are often 5–6 units, this merged call signs with neighbouring words. Without the floor: held-out synthetic CER at ≥ 3 dB 5.75 % vs 6.20 %, 0 dB WER 61.7 % vs 63.7 % (both a little better). We also tried a conditional floor at 0.4–0.55, applied only when the timing misfit is high; it changed nothing measurable. **The real data was in view when this was decided.** The justification is the held-out neutrality plus the structural argument (the floor ties word breaks to a threshold the duration model already replaces), but the real-data regression is what prompted the change. Regression test: `word_gaps_shorter_than_the_estimates_word_threshold_still_split_words`.
2. **Deterministic beam.** `keep_best` iterated a `HashMap` and then sorted with ties, so 40 decodes of the same noise gave 29 different texts. It now uses a `BTreeMap` and a stable sort, so ties are broken by the (context, group) key. Test: `decoding_the_same_noisy_input_twice_gives_the_same_text`; it fails with the old map.
3. **Real-data metric** (`rbn.rs`, `morse-real`). The headline is now *confirmed in passband ±5 min*. *Confirmed that day* is reported with its chance rate: a decoded call with one character changed is still spotted that day in about 16 % of trials, so that metric is loose. Tokens that would be call-shaped except for a `*` are counted separately as *tokens with unreadable chars*. Thresholds produce more of them (48 vs 29), and they used to vanish from the unconfirmed count. `morse-real` writes a `.json` summary next to the report.
4. **Prior mixed with uniform** (`DecoderConfig::prior_uniform = 0.1`, applied at run time, no retrain). Weight 1 without the mix raised random-group CER (held-out, ≥ 3 dB) from 6.2 % (no prior) to 9.6 %. With a 10 % uniform mix it is 6.05 %. English stays at 3.90 % (3.66 % unmixed, 6.30 % without prior) and ham at 4.03 % (3.96 %, 6.37 %). Mixes tried: 0.05, 0.1, 0.2, 0.35. 0.1 had the best CER at ≥ 3 dB, and 0.2 was slightly better at 0 dB. Real data: in passband 168 vs 167, neutral.
5. **Gating non-Morse input was tried and left out**; neither design met the acceptance (≈ 0 chars/min on the five non-Morse inputs, ≤ 0.1 pp CER change on held-out Morse at ≥ 3 dB):
   - A per-group noise arc inside the lattice (log-normal not-Morse durations against the normalised duration mixture, a cost per group, words with more than 1/3 noise groups dropped). Cost 0: random telegraph 4 and 45-baud OOK 47 chars/min, but CER at ≥ 3 dB went to 56 %. Cost 6: 207 and 325 chars/min with CER at 13.7 %. Cost 15: no effect on either. Per group there are too few events for the duration evidence to separate 45-baud OOK from jittery Morse.
   - A channel gate (duration LLR ≥ 0 and threshold `*` rate ≤ 0.10): random telegraph 0, 45-baud OOK 71 chars/min, but CER at ≥ 3 dB went from 4.66 % to 9.90 % and M1 from 28.1 % to 33.9 %. LLR ≥ 0 alone: random telegraph 0, 45-baud OOK unchanged, CER +0.35 pp, M1 +2.9 pp.
   - Status: non-Morse keyed signals still decode as text (random telegraph about 260, 45-baud OOK about 347 chars/min). Pure noise, steady and fading carriers give 0 in batch; a fading carrier gives about 9 chars/min in streaming. **Open item.**
6. **Held-out evaluation** (`morse-eval` crate: `heldout.rs`, binary `morse-heldout`). It uses its own texts (English, ham traffic, random 5-character groups; not from the M1 corpus and not used to train the prior) and its own seed. Cells: SNR clean/12/6/3/0 dB × jitter 0/0.15/0.25 × 12/20/30/45 WPM × 3 repeats = 540 cases. The binary also runs the non-Morse set (5 kinds × 5 clips × 60 s, chars/min in batch, all-channels and streaming modes) and takes about 20 s. **Tune on this set; M1 and real recordings are the check.** `morse-eval` gained `--no-lattice`.

### Before / after

| | thresholds | lattice before | lattice now |
|---|---|---|---|
| M1 mean CER (108 cases) | 31.67 % | 28.68 % | 28.11 % |
| Held-out CER, ≥ 3 dB | 8.77 % | 6.20 % | 4.66 % |
| Held-out CER, jitter 0.25, ≥ 3 dB | 22.47 % | 15.75 % | 11.68 % |
| Held-out CER / WER, 0 dB | 33.27 / 65.4 % | 36.74 / 63.7 % | 34.00 / 60.4 % |
| Held-out random groups, ≥ 3 dB | 9.17 % | 9.24 % | 6.05 % |
| Real: confirmed in passband | 147 | 146 | 168 |
| Real: confirmed that day / call tokens | 304 / 518 | 298 / 535 | 338 / 553 |
| Real: unconfirmed (per min) | 214 (6.6) | 237 (7.4) | 215 (6.7) |
| Real: chance rate of "that day" | 15.6 % | 15.2 % | 15.7 % |
| Real: tokens with unreadable chars | 48 | 24 | 29 |
| Non-Morse chars/min (noise, steady, fading, random telegraph, 45-baud OOK; batch) | 0, 0, 0, 210, 255 | 0, 0, 0, 262, 347 | 0, 0, 0, 260, 347 |

Reports: `out/m1-m4rev*.md`, `out/heldout-m4rev-{lat,thr}.md`, `out/real-m4rev-{thr,lat,lat-lm0}.md`. With lm_weight 0 the real numbers are 169 in passband and 213 unconfirmed.

### Open questions for the owner (targets unchanged)

- **Jitter target.** The reviewer argues that "under 1 % CER at jitter ≤ 25 %" cannot be met as the target is defined. Jitter is independent Gaussian noise proportional to element length, so at 25 % the dit and dah (and element and character gap) distributions overlap. That alone gives about 10 % character error, even for a perfect classifier without context. Held-out CER at jitter 0.25 and ≥ 6 dB is 5–11 % for English and ham, and 12–17 % for random groups. Should the target be restated, for example as jitter ≤ 15 %, or as a jitter model closer to real fists?
- **0 dB.** On the reviewer's held-out set the lattice was 3–11 pp worse than thresholds at 0 dB. On the new held-out set it is 0.7 pp worse in CER (34.0 vs 33.3 %) and 5 pp better in WER. Per-class spread (sigma) gave mixed results in the review and was not adopted. Left open.
