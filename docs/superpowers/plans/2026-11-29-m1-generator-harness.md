# M1 Generator + Evaluation Harness Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Rust workspace that generates synthetic Morse audio and video with exact ground truth, and an evaluation harness that scores any decoder by CER/WER per condition, plus speed benchmarks.

**Architecture:** Three crates. `morse-core` holds shared types, the ITU code table and the timing model (used later by the decoder too). `morse-synth` turns text into a keying timeline, then into PCM (with channel impairments) or grayscale video frames, and writes WAV/Y4M plus a truth JSON. `morse-eval` computes metrics, runs a decoder over a generated dataset through a `Decoder` trait, and reports per condition tag.

**Tech Stack:** Rust 1.98 (stable, edition 2021), `hound` (WAV), `rand` + `rand_distr` (seeded RNG), `serde` + `serde_json`, `clap` (CLIs), `criterion` (benches), `anyhow`/`thiserror`.

**Spec:** `docs/design/morse-decoder-architecture.html` (sections 1, 2, 4, 8, 9).

## Global Constraints

- Core never performs network I/O.
- Units: 1 unit = dit; dah = 3u (configurable ratio), intra-char gap 1u, letter gap 3u, word gap 7u; `dit_s = 1.2 / wpm`.
- Speed range 5–60 WPM; Farnsworth effective speed must be ≤ character speed.
- SNR defined in a 500 Hz reference bandwidth; supported range −10 to +30 dB.
- Jitter 0–35 % per element (Gaussian, std as fraction of element length, clamped to ≥ 0.2 of nominal); dah ratio 2.2–4.0.
- Video fps 15/24/30/60; frame brightness = fraction of the frame interval the light is on (partial exposure).
- Every random process takes an explicit `seed: u64`; same seed → identical bytes.
- Audio output 8000 Hz mono by default; tone edges shaped with a 5 ms raised cosine (shortened to dit/4 if the dit is shorter than 20 ms).
- No panics on user input: invalid params return `Err`.

## Review Focus

- Lowercase or unsupported characters in input text → lowercase is uppercased; unsupported chars return `Err(UnsupportedChar(c))` unless `skip_unsupported` is set (test in Task 1).
- Extreme speeds 5 and 60 WPM → valid timelines, edge shaping never longer than half a dit (test in Task 3).
- Negative SNR (−10 dB) → noise power matches formula within 5 % (test in Task 3).
- Farnsworth faster than character speed → `Err(InvalidTiming)` (test in Task 2).
- Video fps too low for the dit → generation still succeeds and truth records `frames_per_dit < 2` warning (test in Task 4).

---

### Task 1: Workspace + `morse-core` code table

**Files:**
- Create: `Cargo.toml` (workspace, members `crates/*`), `crates/morse-core/{Cargo.toml,src/lib.rs,src/table.rs,src/types.rs}`, `.gitignore`
- Test: `crates/morse-core/tests/table.rs`

**Interfaces:**
- Produces: `enum Element { Dit, Dah, Gap1, Gap3, Gap7 }`; `fn itu_code(c: char) -> Option<&'static str>` (`.`/`-` pattern; letters, digits, `. , ? ' ! / ( ) & : ; = + - _ " $ @`); `struct Prosign(&'static str)` encoded via `<AR>` syntax in text; `fn encode(text: &str, opts: EncodeOpts) -> Result<Vec<Element>, CoreError>`; `EncodeOpts { skip_unsupported: bool }`; `CoreError::{UnsupportedChar(char), InvalidTiming(String), Empty}`.

- [ ] Test: `encode("PARIS")` = `.--. .- .-. .. ...` elements with Gap1 inside, Gap3 between letters, no trailing gap; `encode("A B")` contains one `Gap7`; `encode("<SK>")` = `...-.-` as one character; `encode("é")` → `Err(UnsupportedChar('é'))`; with `skip_unsupported` → empty-char removed; `encode("")` → `Err(Empty)`; lowercase equals uppercase.
- [ ] Run `cargo test -p morse-core` → FAIL.
- [ ] Implement table (static `match`) and `encode`; collapse runs of spaces to one `Gap7`.
- [ ] Run → PASS. Commit `feat(core): ITU table and text encoder`.

### Task 2: Timing model → keying timeline

**Files:** Create `crates/morse-core/src/timing.rs`; Test `crates/morse-core/tests/timing.rs`

**Interfaces:**
- Produces: `struct TimingParams { wpm: f32, farnsworth_wpm: Option<f32>, dah_ratio: f32, jitter: f32, seed: u64 }` (`Default`: 20, None, 3.0, 0.0, 0); `struct KeySpan { on: bool, start_s: f64, dur_s: f64 }`; `fn timeline(elements: &[Element], p: &TimingParams) -> Result<Vec<KeySpan>, CoreError>`; `fn dit_s(wpm: f32) -> f64`.

- [ ] Test: `dit_s(20.0) == 0.06`; "PARIS " at 20 WPM, no jitter → total duration 3.0 s ± 1e-9 (50 units incl. trailing word gap appended when text ends with space); Farnsworth 18 char / 10 effective → marks use 18 WPM dit, gaps stretched so "PARIS " lasts 6.0 s; `farnsworth_wpm = Some(25)` with `wpm = 20` → `Err(InvalidTiming)`; `wpm = 4` → `Err`; jitter 0.2 with seed 7 twice → identical; different seeds differ; every span `dur_s > 0`; spans contiguous (`start` = previous end).
- [ ] Run → FAIL. Implement (Farnsworth: standard ARRL formula, extra gap time distributed over Gap3 and Gap7 in 3:7 proportion). Run → PASS. Commit `feat(core): timing model and timeline`.

### Task 3: Audio synthesis with channel impairments

**Files:** Create `crates/morse-synth/{Cargo.toml,src/lib.rs,src/audio.rs,src/channel.rs}`; Test `crates/morse-synth/tests/audio.rs`

**Interfaces:**
- Consumes: `KeySpan`, `timeline`.
- Produces: `struct ToneParams { freq_hz: f32, amplitude: f32, rise_s: f32, drift_hz_per_s: f32 }`; `struct ChannelParams { snr_db: Option<f32>, fading_depth: f32, fading_hz: f32, qrm: Vec<QrmTone>, impulse_rate_hz: f32, seed: u64 }`; `struct QrmTone { freq_hz: f32, rel_db: f32, wpm: f32, text: String }`; `fn render_audio(spans: &[KeySpan], tone: &ToneParams, ch: &ChannelParams, sr: u32, lead_s: f32) -> Result<Vec<f32>, SynthError>`; `fn write_wav(path, &[f32], sr)`.

- [ ] Test: no noise, 700 Hz, PARIS 20 WPM → Goertzel power at 700 Hz ≫ 600 Hz; envelope (RMS over 5 ms) above 0.5·A exactly inside on-spans (± rise time); 60 WPM render has rise ≤ dit/4; 5 WPM renders; SNR −10 dB and +10 dB: measured noise variance on a silent render = `(A²/2)/10^(snr/10) · (sr/2)/500` within 5 %; same seed → identical samples; output length = lead + timeline + lead; samples clipped to [−1, 1].
- [ ] Run → FAIL. Implement: phase-accumulating oscillator (drift integrates frequency), raised-cosine edges, multiplicative fading `1 − depth·(0.5+0.5·sin)`, QRM tones keyed by their own timeline, impulses as decaying bursts, then AWGN. Run → PASS. Commit `feat(synth): audio rendering and channel model`.

### Task 4: Video synthesis

**Files:** Create `crates/morse-synth/src/video.rs`; Test `crates/morse-synth/tests/video.rs`

**Interfaces:**
- Produces: `struct VideoParams { fps: f32, width: u16, height: u16, roi: (u16,u16,u16,u16), on_level: u8, off_level: u8, background: u8, exposure_drift: f32, noise_std: f32, seed: u64 }`; `fn render_frames(spans, &VideoParams, lead_s) -> Vec<Vec<u8>>` (gray, row-major); `fn write_y4m(path, frames, &VideoParams)` (`C mono` header); `fn frames_per_dit(fps, wpm) -> f32`.

- [ ] Test: frame whose interval is half on → ROI mean ≈ midpoint of levels ± 2; pixels outside ROI equal background (noise 0); `frames_per_dit(30, 20) == 1.8`; y4m header begins `YUV4MPEG2 W160 H120 F30:1`; ffmpeg not required by tests.
- [ ] Run → FAIL. Implement (on-fraction per frame by integrating spans over `[k/fps, (k+1)/fps)`). Run → PASS. Commit `feat(synth): video rendering`.

### Task 5: Dataset generator CLI + truth files

**Files:** Create `crates/morse-synth/src/{dataset.rs,bin/morse-synth.rs}`, `datasets/m1-matrix.json`; Test `crates/morse-synth/tests/dataset.rs`

**Interfaces:**
- Produces: `struct CaseSpec { id: String, tags: Vec<String>, text: String, timing: TimingParams, tone: ToneParams, channel: ChannelParams, video: Option<VideoParams> }`; `struct Truth { id, tags, text, spans: Vec<KeySpan>, timing, sr, lead_s, warnings: Vec<String> }`; `fn expand_matrix(m: &Matrix) -> Vec<CaseSpec>` (cartesian product of listed wpm, snr, jitter, fps; text sampled from a corpus file with seed); `fn generate(case, out_dir) -> Result<Truth>` writing `<id>.wav`, optional `<id>.y4m`, `<id>.truth.json`. CLI: `morse-synth --matrix FILE --out DIR [--limit N]`.

- [ ] Test: matrix with 2 wpm × 2 snr → 4 cases with tags like `wpm=20`, `snr=10`; generate into tempdir writes the three files; truth JSON round-trips; video case at 30 fps / 20 WPM carries warning `frames_per_dit<2`.
- [ ] Implement; add `datasets/m1-matrix.json` covering WPM {5,12,20,30,45,60} × SNR {−6,0,6,12,30} × jitter {0,0.15,0.3} plus video fps {15,30,60}, and `datasets/corpus/en.txt` (public-domain sentences). Run → PASS. Commit `feat(synth): dataset generator CLI`.

### Task 6: Evaluation harness

**Files:** Create `crates/morse-eval/{Cargo.toml,src/lib.rs,src/metrics.rs,src/harness.rs,src/bin/morse-eval.rs}`; Test `crates/morse-eval/tests/{metrics.rs,harness.rs}`

**Interfaces:**
- Produces: `fn normalize(s: &str) -> String` (uppercase, collapse whitespace, trim); `fn cer(reference, hypothesis) -> f64` and `fn wer(...)` (Levenshtein / reference length); `trait Decoder { fn name(&self) -> &str; fn decode_file(&self, media: &Path) -> anyhow::Result<String>; }`; `struct OracleDecoder` (reads `<id>.truth.json`); `struct CaseResult { id, tags, cer, wer, seconds, rtf }`; `fn run(dataset_dir, &dyn Decoder) -> Vec<CaseResult>`; `fn report(results) -> Report` grouping by each tag key (mean CER, p90 CER, count) with JSON and Markdown output. CLI: `morse-eval --data DIR --decoder oracle --out report.md`.

- [ ] Test: `cer("PARIS","PARIS")==0`; `cer("PARIS","PARS")==0.2`; `cer("AB","")==1.0`; `wer("CQ DE K","CQ K")≈1/3`; normalize("  cq  de ") == "CQ DE"; oracle on a generated 4-case dataset → all CER 0, report groups `wpm` with 2 rows; RTF = decode seconds / audio seconds > 0.
- [ ] Implement. Run → PASS. Commit `feat(eval): metrics, harness and report`.

### Task 7: Benchmarks

**Files:** Create `crates/morse-synth/benches/synth.rs`, `crates/morse-eval/benches/metrics.rs`, `scripts/bench.sh`

**Interfaces:** Produces criterion groups `render_audio_60s` and `cer_1k_chars`; `scripts/bench.sh` runs `cargo bench` and stores `target/criterion` summary.

- [ ] Add benches; run `cargo bench --no-run` (compiles) then `cargo bench -- --quick`; record numbers in the design doc's progress section. Commit `chore: benchmarks`.
