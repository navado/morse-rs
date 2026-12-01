# M5 Keyboard Tap Front End (S1k): Results

Phase 2 of `2026-12-01-roadmap-to-release.md`. The design spec is the S1k stage in `docs/design/morse-decoder-architecture.html`.

## What was built

**Synth (`crates/morse-synth/src/taps.rs`)**
- `render_taps(spans, TapParams, ChannelParams, sr, lead)` turns a timeline into keyboard/straight-key audio.
- Each mark gets a press click at its start and a release click at its end.
- A click is 2–4 damped resonances (300 Hz to 0.42·sr, decay 1–4 ms) plus a short coloured noise burst.
- The press and release sounds each get their own colour per recording. Every event varies frequencies, decays and gains by 15 % (1 sd) and level by ±0.9 dB.
- Release level: −3 dB relative to the press.
- Mechanical bounce (p = 0.3): a second click 1–4 ms later at 0.2–0.5 of the level.
- Optional room tail: low-passed noise decaying 60 dB over RT60, at −12 dB of the click energy.
- White noise. **SNR = 20·log10(press click peak / noise std)**, full band. This is a harsh definition: a 12 dB click peaks at only 4 noise sigmas.

**Dataset**
- `Matrix` gains `audio` (default true) and `taps: Option<TapParams>`.
- Taps cases are `kind=taps` with ids `k-…`. A non-zero `reverb_rt60_s` is a maximum; each case draws its own value in 0..max from its seed.
- `CaseSpec` and `Truth` carry `taps`, which defaults to null for old files.
- M1 media regenerate byte-identical.
- `datasets/m5-matrix.json`: 5/10/15/20/25/30 WPM × clean/20/12/6 dB × jitter 0/0.15 × 2 repeats = 96 cases, 60 min, 16 kHz, RT60 up to 0.3 s.

**Decoder (`crates/morse-decoder/src/taps.rs`)**

*Onsets (`detect_onsets`, `detect_onsets_min`):*
- STFT with a 4 ms Hann window and 1 ms hop. The per-bin noise floor is the 30th percentile over time.
- The detection function is a whitened, half-wave-rectified spectral flux: each bin's rise over its mean in the 8 ms one window back.
- A first unweighted pass finds strong onsets (12 σ) and labels them. Each key sound's spectrum then gives matched bin weights, s/(1+s).
- The second pass takes the larger of the press-matched and release-matched flux, in robust (MAD) sigmas, and picks local maxima within ±12 ms.
- `strength` 1 = 8 σ. The decoder also considers candidates down to 0.6, about 5 σ.
- Per onset it records the spectral shape (6 log bands), its persistence (excess energy 12 ms later over the energy at the onset) and its peak-bin share.

*Labelling (`label_onsets`):* a Viterbi pass over the candidates. A path keeps each onset as press or release, or drops it. Its costs are:
- −log P(click | class strength) to keep an onset, and its complement to drop it;
- 6 nats for two presses or two releases in a row (a missed click);
- penalties for marks or gaps under half a unit, and for marks over 4.5 units;
- a two-class diagonal-Gaussian spectral and level term, capped at 2.4 nats.

The two-class model is seeded by two-means over the strong onsets. It is oriented by the longest silences, because word gaps run from release to press, and re-estimated up to 4 times.

*Pairing and output:*
- `pair_onsets` pairs each press with the next release. An orphan gets the lower-quartile mark length.
- `tap_marks` returns the key-down intervals.
- `tap_baseband` turns them into a 1 kHz synthetic baseband, and `decode_taps` reads it through the unchanged `decode_carrier` (S2, S3, lattice, prior). `carrier_hz` is None.

**Medium router**

`classify_medium(samples, sr) -> Medium { Tone, Taps }` with `medium_evidence` for diagnostics:
1. If the long-term spectrum (64 ms Welch) has a peak ≥ 15 dB above its level 150–300 Hz to either side, with a half-power width ≤ 50 Hz, the input is a tone. This check is fast and is all that runs on clean or strong tones.
2. Otherwise, the input is taps when ≥ 12 onsets at full strength are transient (persistence < 0.25) and broadband (peak-bin share < 0.6), and these are ≥ 40 % of the onsets.
3. Anything else goes to the tone path: noise, weak tones, drifting or fading tones.

The router is wired in at three places:
- `decode_pcm` routes automatically. The old body is now `decode_tone`, and `decode_pcm_as(pcm, cfg, MediumMode::{Auto,Tone,Taps})` forces a front end.
- `morse decode --medium auto|tone|taps`. With `--json`, the output carries `"medium"`.
- `morse-eval --decoder m2 --medium …` (`MediumDecoder`). Kind tags need nothing new: use `--filter kind=taps`.

Iambic keying with a sidetone is a tone and takes the tone path, as the spec says. **Streaming: batch only.** `StreamDecoder` reads tone input. Taps streaming would need the onset model in a ring buffer and was left out to keep this phase additive while `stream.rs` is being reworked.

## Results

### m5 matrix, `morse-eval --decoder m2` (automatic routing)

96 cases; mean CER per cell:

| SNR (click peak / noise sd) | jitter 0 | jitter 0.15 | all |
|---|---|---|---|
| clean | 0.00 % | 0.00 % | 0.00 % |
| 20 dB | 0.00 % | 0.00 % | 0.00 % |
| 12 dB | 44.62 % | 34.21 % | 39.41 % |
| 6 dB | 100 % | 100 % | 100 % |

- Forced `--medium taps`: the same numbers, except at 6 dB (94.2 % / 90.2 %). At 6 dB the router sends the input to the tone path, which outputs nothing.
- Per WPM (all SNRs): 28–42 %, with no WPM trend. The errors come from SNR alone.
- RTF: 0.001.

**Knee** (not in the committed matrix; the same matrix at 16 and 14 dB, 48 cases):

| SNR | mean CER |
|---|---|
| 16 dB | 3.21 % |
| 14 dB | 14.46 % |

### Classifier

- All 108 M1 tone cases classify as tone (`classifier_m1_tone_and_m5_taps`).
- All 540 held-out cases and all 25 non-Morse clips (noise, steady, fading, rttyish, fsk45) classify as tone (checked with a scratch run).
- Tones with 2 Hz/s drift, fading and static crashes (1–4/s, at 12 dB, 0 dB and clean) classify as tone (`tone_with_drift_and_static_crashes_stays_tone`).
- All taps cases at clean, 20 dB and 12 dB classify as taps. At 6 dB the clicks are below the detector's floor and the router picks tone.

### Tone path unchanged

- `morse-synth --matrix datasets/m1-matrix.json` followed by `morse-eval --decoder m2 --filter kind=audio`: 108 cases, mean CER 28.11 %, the same as before the change. Every hypothesis is identical.
- RTF went from 0.00056 to 0.00058, the cost of the spectral check.
- The held-out numbers cannot change, because every held-out clip routes to `decode_tone`, which is the old `decode_pcm` body.

### Tests

- `crates/morse-synth/tests/taps.rs` (4 tests): click placement, SNR definition, determinism, parameter checks, the matrix kind.
- `crates/morse-decoder/tests/taps.rs` (9 tests), covering:
  - onsets at clean and 20 dB (≥ 98 % found, ≤ 2 false);
  - no onsets in noise or silence;
  - pairing with spurious onsets, and with a missed release;
  - marks within 4 ms of the timeline;
  - routing and forcing;
  - drift and crash robustness;
  - the classifier over M1 and m5;
  - **acceptance**: the m5 matrix at clean and 20 dB (48 cases), gated at a mean CER < 0.5 % and < 5 % per case. The measured value is 0.00 %.
- `cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings` are clean.

## Not met / open

- **< 1 % CER at ≥ 12 dB is not met.** The decoder meets it at ≥ 20 dB (0.00 %). It reaches 3.2 % at 16 dB and 39 % at 12 dB.
  - At 12 dB a release click peaks at about 2.8 noise sigmas. The onset detector is close to the energy-detector bound: with oracle press/release labels on its own candidates, the 12 dB CER is still 12–19 %. Detection, not only labelling, limits this cell.
  - What remains is labelling: a missed weak release lets the Viterbi slip phase, swapping marks and spaces locally, because a slip costs less than an explicit miss.
  - Next steps:
    - a frame-level press/release HMM with the S3 duration model, instead of labelling candidates;
    - a coherent (template) matched filter per key sound;
    - a guided search for missed clicks once slips are suppressed.
  - The 12 dB gate is not in the acceptance test; the cell is reported here.
- The SNR definition (click peak over full-band noise sd) is stricter than the tone path's 500 Hz reference. The two scales are not comparable.
- 6 dB taps are not decodable and route to the tone path.
- Real keyboard recordings are not tested; there is no data. The release-click "inaudible" fallback (single-click mode) and per-key fingerprints for other typing are not implemented.
- Streaming taps are not implemented (batch only, above).
- The WASM build was not rebuilt in this phase. `morse-wasm` calls `decode_pcm` and so gets the router.

## Round 2: segmental search, templates, SNR scales

The coordinator asked for 12 dB under 5 %. The changes below were tuned only on a separate seed of the taps matrix: seed 777, clean/20/16/12/9 dB, one repeat. `m5-matrix.json` is the check.

### What changed (`crates/morse-decoder/src/taps.rs`)

**1. Segmental search instead of greedy pairing (`segment_dp`).**
- A dynamic program runs over low-threshold candidates (1.5 σ local maxima) for the whole clip and picks an alternating press, release, press, … sequence.
- Score per event: the matched level `a·(z − b)`, with clicks far above the noise rescaled to 20 σ and capped at 30, plus a class log-likelihood ratio. The ratio comes from a Gaussian over ln(z_release / z_press), weighted by how clear the click is and clamped at ±3.
- Score per interval: a duration cost. Marks are 1 or 3 units and gaps 1, 3 or 7 units, log-normal with σ = 0.15. A gap over 7 units is a pause and costs at most 4.
- No click has to pass a detection threshold first. A weak release is taken where the timing needs it, and a missed click no longer swaps marks and gaps for the rest of the clip.
- The unit is searched over 0.5–2× the first estimate, and the class model is tried both ways round. The best total score wins.
- Two rounds then re-learn the templates, the class model and the unit from the decoded marks.

**2. Detection.**
- Each round uses a time-frequency template matched filter per key sound (`Flux::template`): s/(1+s) weights per bin and per frame offset, from −4 to +6 ms, learned from that clip's decoded clicks.
- An *adaptive threshold from the clip's own distribution* (rank-based evidence) was tried and dropped. It broke the clean and 20 dB cells, where nearly all candidates are clicks or their tails.
- A *coherent waveform template* was not tried. The click phases vary from event to event.

**3. Single-click fallback: not built.** It is not decodable from press times alone. A press-to-press interval is the mark plus the gap after it, and that sum is ambiguous:
- dit + character gap = dah + element gap = 4 units, so N (−·) and EE give the same press intervals;
- dah + character gap = 6 units and dit + word gap = 8 units sit beside other combinations in the same way.

The lattice prior could pick among the readings, but only with a language model and at a high CER. The synthetic set never has silent releases, so nothing could be measured.

**4. SNR on two scales.**
- The matrix value stays **click peak over full-band noise std**.
- `morse_synth::taps_snr_ref_db(snr, sr)` converts it to the tone path's definition: peak power A²/2 over the noise in 500 Hz. That adds 9.0 dB at 16 kHz and 6.0 dB at 8 kHz.
- So m5's 12 dB is **21 dB on the tone scale**. A click is much shorter than a dit, so equal SNR does not mean equal decodability.

### Results on the check set (`m5-matrix.json`, 96 cases, automatic routing)

| SNR peak (tone scale) | jitter 0 | jitter 0.15 | all | round 1 |
|---|---|---|---|---|
| clean | 0.00 % | 0.00 % | 0.00 % | 0.00 % |
| 20 dB (29) | 0.00 % | 0.29 % | 0.15 % | 0.00 % |
| 12 dB (21) | 5.76 % | 19.53 % | **12.64 %** | 39.41 % |
| 6 dB (15) | 100 % | 100 % | 100 % | 100 % |

- Knee check (seed of `m5-knee`, same decoder): 16 dB 0.31 %, 14 dB 1.18 %. Round 1 gave 3.21 % and 14.46 %.
- Tuning seed: 12 dB 6.8 %, 9 dB 35.6 %.
- RTF: 0.003–0.008.
- M1 tone: 108 cases, 28.11 %, every hypothesis identical to before.
- Tests:
  - new `m5_12db_regression`, gated at a mean < 18 %;
  - acceptance at clean and 20 dB is still gated at < 0.5 % and passes at 0.07 % mean.
  - `cargo test --workspace` and clippy are clean.

### Still not met

- **12 dB is at 12.6 %, not < 5 %.**
  - Jitter 0 is at 5.8 %.
  - Three clips cause most of the 12 dB error: two at 5 WPM with jitter 0.15 (84 % and 64 % CER) and one at 30 WPM with jitter 0.15 (50 %). Without them the cell is about 5 %.
- **Cause: press and release that sound alike.** In these clips the class model cannot tell press from release (both means of ln ratio ≈ 0). Morse timing is symmetric except for the 7-unit word gap, so the inverted reading scores almost as well as the right one. The search then reads gaps as marks.
- **Tried and failed:** flipping the reading when most of the longest intervals are marks (`orient_marks`). The inverted search fills the word gaps with noise events, so the test never fires.
- **What would fix it:** a word-level check, for example decoding both orientations and keeping the one the lattice prior scores higher.
- 6 dB (15 dB on the tone scale) is still below the detection floor.
