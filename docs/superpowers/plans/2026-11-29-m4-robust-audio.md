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

---

## M4 completion (1 Dec 2026)

Tasks 2, 3 and 6 finished, plus a second try at gating non-Morse keying. Tuning used the held-out synthetic set (`morse-heldout`) and synthetic channel sweeps; M1 and the real recordings were only checked.

### What changed

- **Task 2 (channeliser).** Per-channel drift tracking: an incremental frequency estimate on the 1 kHz baseband (0.5 s frames, peak within 3 Hz of the previous estimate, step ≤ 1 Hz per 0.128 s, continued at the recent rate through pauses, smoothed over 2 s). A channel is re-mixed along its track when the track moves ≥ 2 Hz and was seen in ≥ 25 % of frames. `decode_pcm_channels(pcm, cfg) -> Vec<ChannelResult>` (`Channel { id, freq_hz, snr_db, freq_range_hz }`); channels whose tracks converge on one drifting carrier are decoded once. Streaming re-centres its mixer on the carrier of the last second, at most once a second. Tests: two stations 125 Hz apart at 0 and −20 dB both exact; 2 Hz/s over 60 s at 12 dB 0 % CER (without tracking > 20 %); `TopN { n: 2 }` returns the two strongest.
- **Task 3 (soft detector).** `soft_detect` gives per-sample P(key down): noise from a running 20th percentile (Rayleigh), mark level from a running 85th percentile over about 4 dits (3 characters was too slow for 0.5 Hz QSB: 31 % vs 22 % CER at 12 dB), held through pauses; Rician/Rayleigh likelihood; peaks above 1.5× the mark level clipped. `detect_soft` thresholds at P = 0.5 with amplitude hysteresis (same event contract; `detect` itself is unchanged). The lattice takes per-event soft evidence and may read a short event as its opposite for `flip_base` (−3 nats) plus the evidence against the flip (`decode_lattice_soft`).
  - Adoption on held-out: **evidence flips adopted** (≥ 3 dB 4.66 → 4.53 %, 0 dB 34.00 → 31.86 %). **The soft detector as the default S2 was rejected** (≥ 3 dB 4.94 %, 0 dB 40.7 % with a 4-dit window; 4.93 / 39.2 % with 30 dits). It stays behind `DecoderConfig::soft`, and `soft_auto` (on) uses it only when the clip fades (mark-level spread ≥ 5 dB at mark/noise ≥ 4.5; held-out clips never pass), as a third candidate next to the global and adaptive thresholds, chosen by timing fit. Held-out is unchanged by `soft_auto`.
  - QSB 15 dB at 0.5 Hz: 0 % at 20 dB (the old adaptive threshold failed at 44 % even at 30 dB), 24–30 % at 12 dB. **Target (< 1 % at 12 dB) not met**: the troughs reach about −3 dB SNR for a quarter of the time. Impulses at 2/s: no extra characters (test).
- **Task 6 (streaming).** A full analysis of the history (speed, detector levels, duration model) runs every 2 s, while the model is cold, and at the end; each 50 ms hop re-reads only the tail since the last final plus 20 dits, from a cached envelope that recomputes only what new input can change. `merge_glitches` became O(n log n) and the adaptive detector walks its levels. A segment is final only when the beam's top hypotheses within 6 nats agree on it (cut back to a word break) and the speed held across two full analyses. A cold speed search checks the warm one for the first 20 s and every third full analysis (a 60 WPM noise reading no longer sticks). Before its first final (≤ 10 s) a lock moves to a carrier that became 3 dB stronger (the first carrier heard was often the QRM). `examples/stream_speed` measures speed; the bench clip got a 0.5 s lead (its first mark was cut).
- **M4 matrix.** `datasets/m4-matrix.json` (morse-synth now takes named `conditions`): 5/12/20/30 WPM × 12/6/0 dB × jitter 0/0.15 × QSB (14 dB, 0.3 Hz), QRM (three stations 100–250 Hz away, −3/−6/−10 dB), drift 1.5 Hz/s, impulses 2/s, mixed = 120 cases, 90 min. M1 cases generate unchanged. `tests/acceptance_m4.rs` runs 30 of them (12 and 20 WPM, jitter 0.15) in about 15 s.
- **Non-Morse gate (retry).** Among marks the soft detector is sure of, the share between the dit and dah classes (1.7–2.3 dit means) or beyond 4.2: not Morse at ≥ 0.25, or ≥ 0.12 with timing misfit ≥ 0.11 (Morse with 25 % jitter reached 0.18 and misfit 0.093 on held-out ≥ 3 dB). Streaming needs 40 sure marks for a verdict, keeps "not Morse" for the lock, and finalises nothing (not even by age) before two Morse verdicts or 24 s.

### Before / after

| | 30 Nov (lattice now) | 1 Dec |
|---|---|---|
| M1 mean CER, batch (108 cases) | 28.11 % | 28.31 % |
| M1 mean CER, stream | 30.56 % | 27.64 % |
| M1 ≥ 6 dB, jitter ≤ 0.15 (batch) | 0.26 % | 0.56 % |
| Held-out CER ≥ 3 dB, batch / stream | 4.66 % / – | 4.52 % / 4.55 % |
| Held-out jitter 0.25, ≥ 3 dB | 11.68 % | 11.60 % |
| Held-out 0 dB CER (WER), batch | 34.00 % (60.4 %) | 31.94 % (58.1 %) |
| Held-out 0 dB, stream | – | 30.52 % |
| Held-out random groups ≥ 3 dB | 6.05 % | 6.13 % |
| Non-Morse chars/min batch: noise, steady, fading, random telegraph, 45-baud OOK | 0, 0, 0, 260, 347 | 0, 0, 0, 0, 135 |
| Same, streaming | 0, 0, 9.2, 247, 345 | 0, 0, 6.4, 60, 247 |
| Streaming speed (10 ms chunks) | 39× real time | 200–280× (shared machine, load 8–50) |
| Latency after the letter gap (test, max) | ≤ 200 ms | 10 ms (p50 −70 ms) |
| M4 matrix CER, batch / stream | – | 15.47 % / 15.08 % |
| M4 ≥ 6 dB, jitter ≤ 0.15: without QSB / QSB | – | 0.66 % / 27.9 % (stream 0.78 / 31.8 %) |
| M4 0 dB, 5–30 WPM: all / without QSB and mixed | – | 34.2 % / 7.3 % |
| Real: confirmed in passband | 168 | 171 |
| Real: unconfirmed (per min) | 215 (6.67) | 232 (7.20) |

Reports: `out/m4base/*` (before), `out/m4f/final-*` (after).

### Not met, and why

- **< 1 % at ≥ 6 dB, jitter ≤ 15 %**: met without fading (M4 0.66 %, held-out jitter 0.15 ≥ 3 dB 1.17 %, M1 0.56 %); not with 14–15 dB QSB (28 %). Deep fades at 6–12 dB put the troughs near or below 0 dB.
- **< 5 % at 0 dB, 5–30 WPM**: not met (held-out 31.9 %, M4 34 %; without fading M4 7.3 %).
- **QSB 15 dB at 0.5 Hz < 1 % at 12 dB**: 24–30 %; 0 % from 18–20 dB.
- **Non-Morse ≈ 0 chars/min**: met for random telegraph in batch; 45-baud OOK still 135 chars/min in batch (one of five clips reads as 2-bit "dits") and streaming leaks 60 / 247 chars/min. Held-out ≥ 3 dB changed by −0.01 pp (target ≤ 0.1 pp met). Tried and dropped: the verdict from 20 marks in streaming with no hold (172 / 278 chars/min); counting long marks as sure (0 dB CER +9 pp).
- **Streaming accuracy within 0.5 pp of batch on M1**: met (27.64 vs 28.31 %). The open "6 dB / jitter 15 % +1.3 pp" item: M1 6 dB is now 9.86 % stream vs 9.18 % batch (jitter 0.3 included); at jitter ≤ 0.15 stream is lower (0.40 vs 0.56 %).
- **Real data**: in-passband up 3, unconfirmed up 17 (6.67 → 7.20 per min). Toggling during the work pointed at `soft_auto` for the extra tokens (with it off then: 167 / 212). It is kept because synthetic QSB gains are large; real fades with AGC'd WebSDR audio are the open question.
