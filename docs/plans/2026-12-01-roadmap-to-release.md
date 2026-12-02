# Roadmap to the morse-rs open-source release


**Goal:** finish every planned milestone (M4 rest, M5–M12), test each on synthetic data, track progress in the design doc, have the result reviewed independently, fix the findings, and ship the repository as `morse-rs` under MIT with docs, screenshots, video examples and release binaries.

**Spec:** `docs/design/morse-decoder-architecture.html` (milestones, module contracts, packs, session state, live capture); `docs/plans/2026-11-29-m4-robust-audio.md` (M4 tasks 2, 3, 6).

## Global constraints

- Tune on synthetic and held-out data only (`morse-heldout`). M1 and real recordings (`data/`, git-ignored) are the check, never the tuning set.
- `datasets/corpus/en.txt` is never used to train a prior or language model.
- Every phase keeps `cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings` clean, and reports before/after on M1 (`morse-eval`) and held-out (`morse-heldout`) when decoder accuracy can change. No regression above 0.3 pp on held-out ≥ 3 dB CER without a written reason.
- WASM builds need a toolchain with the `wasm32-unknown-unknown` target (`scripts/build-wasm.sh`; `CARGO`, `RUSTUP_HOME` and `CARGO_HOME` select another one).
- Browser tests: headless playwright-core only, with fake media devices. Never open the real webcam or microphone.
- No secrets, no `data/` content in git.
- Each phase updates its milestone row and the "Plan & progress" section of the design doc and appends its results to this file.

## Decisions taken for this roadmap

- **Jitter target.** Acceptance is checked at jitter ≤ 15 % (as M4 Task 6 already states). At 25 % the result is reported, not gated: dit/dah overlap makes < 1 % unreachable by definition (see the M4 review).
- **0 dB target (< 5 %).** Reported per cell. If not met after the soft detector, the gap is written down, not hidden.
- **Hardware.** Real-device latency tests (phones, webcam) are out of scope for the first release; every binding and capture path gets a synthetic or loopback test instead, and the docs say so.
- **M12 neural stage** is a bounded experiment: a small model for P(key down) trained in Rust on generator output, A/B on held-out. Adopted only if it wins; otherwise recorded as "evaluated, not adopted".
- **Names.** Repository `morse-rs`. Crates keep their `morse-*` names. Licence MIT only.
- **Layout after packaging.** `crates/` libraries and CLIs; `bindings/` (python, wasm, uniffi/C header); `web/` (playground, light link, band view, rig, websdr tap); `scripts/`; `docs/`; `datasets/`.
- **GitHub.** The repository is prepared locally (history checked, CI and release workflows written). Creating the GitHub repository and pushing are separate steps (RELEASING.md).

## Phases

1. **M4 finish.**
   - Task 2 rest: per-channel drift tracking, batch `decode_pcm_channels`, tests for two stations 125 Hz apart and for 2 Hz/s drift.
   - Task 3: soft detector (`soft_detect`, P(key down), running-quantile levels, impulse clipping) feeding the lattice.
   - Task 6: tail-only streaming re-analysis (≥ 200× real time), a final only when the beam agrees through the look-ahead, `datasets/m4-matrix.json` (fading, QRM 100–300 Hz, drift, impulses), `tests/acceptance_m4.rs`.
   - Retry the non-Morse gate on top of the soft detector's evidence.
2. **M5 keyboard tap front end (S1k).**
   - Synth: key click sounds (press and release transients) from a timeline.
   - Decoder: spectral-flux onsets, press/release pairing, an envelope to S2, and a medium classifier (tone or taps) routing automatically.
   - Acceptance on synthetic taps.
3. **M6 video front end in Rust (S1v).**
   - Y4M ingest, ROI discovery by keying envelope, brightness trace, frame-rate limit reported, polarity both ways, soundtrack to the audio path.
   - Acceptance on the M1 video cases.
   - The web light link stays as the live demo.
4. **M7 alphabets and language packs.**
   - Table plugins: Latin extensions, Cyrillic, Greek, Hebrew, Arabic, Persian, Wabun (kana shifts), SKATS, American Morse timing variant, Chinese 4-digit codebook layer.
   - n-gram packs per language from openly licensed text (not `en.txt`), a pack file format, and segment-level alphabet detection for mixed traffic.
5. **M11 code packs.**
   - ham-q, ham-abbr, callsign, contest, maritime/aviation, Z codes, national packs.
   - Pack scores in the beam; token meanings in the output.
6. **M10 session state.**
   - Snapshot and resume, staleness decay, manual priors, a versioned format with migration tests.
7. **M8 host bindings.**
   - C ABI header, Python (PyO3 + maturin, wheel built and tested), WASM (lite build plus a JS wrapper, tested in Node), and UniFFI (Swift/Kotlin generated, tested through its Python or Kotlin-less test harness where possible).
8. **M9 live capture.**
   - Browser capture app (mic and camera, 30 s ring, background re-decode).
   - CLI `morse listen` from the microphone behind an optional `capture` feature (cpal), tested with a loopback or fake device.
9. **M12 neural experiment** (as decided above).
10. **Open-source packaging.**
    - Restructure into the layout above; MIT LICENSE; README with quick start; per-component READMEs; CONTRIBUTING.
    - CI (test, clippy, wasm, python); release workflow building CLI binaries for Linux, macOS and Windows; local build script.
    - Screenshots and short videos of the web tools (headless, fake media) and a synthetic decode video; history and licence audit.
11. **Independent review** of the whole repository and results; fix the findings; final tracker update.

> Note (release review): the "held-out" numbers in the phase results below
> were measured on one report seed (20261130) that was also used while
> tuning, so they are not a held-out check. Release numbers are on fresh
> seeds 9001–9010; see "Release review" at the end.

## Phase 4 (M7) results

Done; details in `2026-12-01-m7-alphabets.md`.

- **Tables**: 17 in `morse-core`, including Wabun shifts, SKATS composition, American Morse (own timing and decoder) and the Chinese telegraph codebook.
- **Packs**: 14 `MPK1` packs, 37–233 KB each.
- **Held-out CER, alphabet locked** (and with ITU Latin also active): 0.00 % at clean and 12 dB for every language.
- **Mixed traffic**: alphabet sequence right in 100 % of cases.
- **American Morse**: 0.16 % CER.
- **Default path unchanged**: held-out ≥ 3 dB 4.52 % batch, 4.55 % stream; M1 28.31 %.
- **Taps, both orientations**: m5 12 dB unchanged at 12.64 %; tuning seed 19.6 → 15.3 %.

## Phase 5 (M11) results

Done; details in `2026-12-01-m11-code-packs.md`.

- **Packs**: 8 built-in code packs (`MCP1`, 37 KB) from `packs/src/*.toml` via `build-codes`. They are ham-q, ham-abbr, callsign (310 ITU series plus 70 amateur prefixes), contest, maritime, aviation, z-codes (public subset) and ru-shch.
- **Decoder**: one token automaton scores complete codes in the beam (`codes`, `code_weight` 2). Results carry `DecodeResult.tokens` with meanings and call-sign countries, and streaming emits `code` events. Cut numbers stay as sent.
- **Code eval (report seed)**: ≥ 3 dB CER 0.68 → 0.61 %, call signs found 97.1 → 97.9 %. Held-out ham 3.73 → 3.32 %.
- **Off by default**: English CER at 0 dB rises 0.44 pp and random groups 0.12–0.18 pp (stream, and on the tuning seed). The default path is unchanged (4.52 / 4.55 %).
- **Real check**: 171 → 173 confirmed, 7.20 → 7.41 unconfirmed/min.


## Phase 6 (M10) results

Done; details in `2026-12-01-m10-session-state.md`.

- **What it adds**: a versioned `SessionState` (JSON, or binary `MSES`+CBOR) with a migration chain and v1 fixtures; snapshot, resume and manual `Priors`; staleness decay with a configurable half-life (default 600 s); all bindings and the CLI (`morse stream --snapshot/--resume/--wpm/--carrier`).
- **Benefit, 16 cases per cell**:
  - Carrier and speed are right sooner (12 dB: 0.36 → 0.16 s; 0 dB: 0.80 → 0.30 s).
  - The first character shows no sooner: the cold decoder already re-decodes its 10 s buffer.
  - A station 3 dB weaker than its neighbour is kept: batch CER 106–136 % → 0–23 %, stream → 9–18 %.
- **Wrong priors** are outvoted in about 1.2–2 s (speed ×2 or ×0.5, carrier +300 Hz). A 2 h old snapshot is ignored.
- **Default path unchanged**: M1 28.31 % batch and 27.64 % stream with identical hypotheses; held-out reports byte-identical.

## Phase 9 (M12) results

Done; details in `2026-12-01-m12-neural.md`.

- **Step 0 fixes.**
  - Batch decoding lost an over after about 4 s of exact digital silence. The drift tracker accepted all-zero frames as a carrier and walked off.
  - The stream decoder emitted a spurious `E` (or split a `T`) when a silence reset fired at the next over's first mark.
  - Effect: M1 batch 28.31 → 28.10 % (clean 5 WPM cases); held-out unchanged (4.52 / 4.55 %).
- **Net.** A dilated 1-D CNN gives P(key down) per 4 ms frame: 4,273 parameters, a 17 KB `MNN1` asset. It is trained in pure Rust on morse-synth output only (`train-neural`, deterministic, 52 s).
- **In the decoder.** Its LLR is the lattice's soft evidence. Its events are a detector candidate when the clip is noisy for the net, inside the net's training range, and not fading.
- **Adopted as the batch default** (`neural`). The decision rule is met.
  - Held-out ≥ 3 dB 4.52 → 4.48 %; 0 dB 31.94 → 22.66 % (WER 58.1 → 61.1 %: text with errors where there was none).
  - Jitter 0.25: 11.60 → 11.57 %.
  - M4 15.47 → 15.02 %, QSB 46.6 % unchanged.
  - M1 28.10 → 26.53 %.
  - Non-Morse chars/min unchanged.
- **Not covered.** Streaming does not use the net yet: held-out stream is unchanged at 4.55 / 30.52 %, and the live session's background re-decode does use it. Tap and video front ends are also off.
- **WASM** 1.37 → 1.41 MB. The tools' `morse.wasm` copies were refreshed; they are git-ignored. The bindings/wasm Node tests and the web/live browser test pass.

## Phase 10 (open-source packaging) results

Done. The repository is ready to push as `morse-rs` (MIT). Creating the GitHub repository and pushing are separate steps (RELEASING.md).

- **Layout.**
  - `crates/` now also holds `morse-cli`, the `morse` binary. It took the ffmpeg media routing, cpal capture (feature `capture`), the bundled packs (`build.rs`) and the CLI tests with it. The decoder library no longer depends on clap, anyhow or cpal, and the M9 capture-crate cycle is gone.
  - The web setups moved from `tools/` to `web/`: light, live, band-live, rig and websdr, plus `web/playground`, the design doc's Try-it panel as a standalone page. `web/band-live/mock-websdr.html` is a synthetic four-station band.
  - `scripts/build-wasm.sh` builds the wasm and copies it to every page; `CARGO`, `RUSTUP_HOME` and `CARGO_HOME` select another toolchain.
- **Licence.**
  - LICENSE (MIT) and workspace metadata. The repository URL keeps a placeholder owner until `scripts/set-owner.sh` fills it in.
  - `packs/LICENSE`:
    - de, es and sv are trained on public-domain books only: MIT;
    - ar, bg, el, fa, he, ja, ko, pl, ru, uk and zh are trained in part on Wikipedia, so they are CC BY-SA 4.0 with attribution, as are the non-English texts in `datasets/m7-heldout.json`;
    - zh carries the Unicode License v3 notice (Unihan).
  - `THIRD_PARTY.md` is generated by `scripts/third-party.py` and checked in CI. All dependencies are permissive; the only MPL-2.0 crate is uniffi, used by the UniFFI binding only.
- **Hygiene.**
  - `rustfmt.toml` (max_width 180), with the whole tree formatted once in its own commit.
  - Machine paths removed from the tree.
  - MSRV corrected to 1.88 (the 1.80 claim was false; checked with `cargo +1.88 check`).
- **Docs.**
  - README with features, an accuracy table including unmet targets, quick start and library examples.
  - `docs/` gains README, architecture, cli (from `--help`, real output), evaluation and web.
  - CONTRIBUTING, CHANGELOG and SECURITY.
- **Media.** `docs/media` (2.8 MB) holds webp screenshots and mp4 clips of the playground, light camera, live capture, band view and rig, plus a README GIF. They are made by `scripts/capture-media.mjs` (headless, canvas lamp and keyed oscillator; no real devices; ports 8082–8089) and encoded by `scripts/encode-media.sh`.
- **Binaries.**
  - `scripts/build-release.sh` writes to dist/ on macOS arm64:
    - CLI tar.gz, 2.1 MB;
    - C library tar.gz, 8.2 MB;
    - wasm bundle, 1.0 MB (lite 1.17 MB raw, full 1.6 MB);
    - abi3 wheel, 1.1 MB;
    - SHA256SUMS.
  - The CLI runs from the unpacked archive and decodes the demo mp4 (`CQ TEST`).
- **CI.**
  - `ci.yml`:
    - fmt; clippy -D warnings, also with `capture`; the licence check;
    - MSRV 1.88;
    - tests on Linux, macOS and Windows;
    - wasm with the Node binding tests and the headless live page;
    - Python wheel with pytest on three OSes;
    - C ABI and UniFFI tests.
  - `release.yml` runs on tags v*. It builds the CLI and C library for x86_64/aarch64 Linux and macOS and x86_64 Windows, plus maturin wheels, an sdist, the wasm bundle, checksums and the GitHub release.
  - Hardening:
    - every action is pinned to a commit SHA;
    - each job has `contents: read`, and only the upload job has write;
    - dependabot covers actions and cargo.
  - Checked with actionlint and shellcheck.
- **Verification.**
  - `cargo fmt --check`: clean.
  - clippy: clean.
  - `cargo test --workspace --release`: 232 passed.
  - `scripts/build-bindings.sh --test`: passes.
  - `web/live` headless test: passes.
- **Privacy.** The tree has no personal paths, hosts, IPs or e-mails. History was rewritten on 2 Dec 2026 (`git filter-repo --replace-text`) to remove the absolute home paths from old versions of the WebSDR drain script and the live page test; commit hashes before that date changed and the ones quoted here are the new ones. History still has:
  - `ts.net` (generic, no machine name) in an old light-link commit;
  - the author e-mail in all commits (kept by the owner's choice).

## Release review (1 Dec 2026)

Four independent reviews, all fixed before 0.1.0 except where noted. The
web, release and FFI fixes are in the commits from `7671de9` to `ca3861b`;
the decoder and evaluation fixes from `856e400` on.

**Web (12 findings, fixed).** Light relay: Host allowlist, Origin check on
GETs, session and listener caps; `send.html` remote commands need Arm and
cannot open the remote camera, flash limits; camera and rig pages escape
error text and bound text, runs and edges; live page tears down every
session; band view scoped to WebSDR addresses with no URL in the DOM;
system fonts instead of Google Fonts; media capture ports configurable.

**Release (20 findings, fixed).** Release workflow gated on CI and never
publishing from a manual run; Linux CLI without ALSA plus `-capture`
variants; CLI licence covering the bundled packs; wheel licence files and
metadata; `scripts/set-owner.sh`; `.gitattributes`; MSRV checked; quiet
exit on a closed pipe; actions pinned, least privilege, dependabot;
README quick start that runs from a fresh clone.

**FFI (15 findings, fixed).** Rates, configs, `pin_hz` and priors
validated in every binding (1000–384000 Hz); panics caught and streams
poisoned (C, Python, UniFFI), no wasm traps on bad input; `load_pack` in
all bindings; Python `MorseError`, `dtype`, `resume(sr, snapshot)`; C ABI
version and `@rpath`; wasm `md_last_error`, `md_out_len`, `md_load_pack`,
`md_abi_version`; the `mobile` profile.

**Decoder and evaluation (14 findings).**

| # | Finding | Status |
|---|---|---|
| 1 | Held-out "report seed" was used in tuning | fixed: `--seeds`, `--texts fresh`, mean and range; report on 9001–9010 only, once |
| 2 | README quoted only the loose real metric | fixed: all three RBN measures with the chance rate |
| 3 | One speed per batch clip | fixed: per-over timing (pauses, speed changes); stream re-times too (a slower over after 8 marks) |
| 4 | NaN / inf / one huge spike killed decoding | fixed: zeroed at every entry, causal outlier clipper |
| 5 | Strongest steady tone won the carrier | fixed: strongest keyed peak, batch and stream; CLI `--freq`, `--channels` |
| 6 | 200–280× streaming claim | fixed: per-condition CPU numbers; fading 64× → 270×, 20 s clips 35–140× → 120–140× |
| 7 | Light keying rejected as non-Morse | fixed: band follows the fitted dit/dah; dah ratio 2.0 decodes too |
| 8 | Filtered noise routed to taps | fixed: clicks must reach 16 noise sigmas; m5 unchanged |
| 9 | Y4M huge sizes, `decode_frames` width 0 panicked | fixed: 8192×8192 cap, checked sizes, short frames skipped |
| 10 | `LiveSession::push_audio(sr = 1)` hung | fixed: rate checked in live, WAV reading and CLI |
| 11 | Stream text where batch is silent | fixed: band-edge leakage is no carrier; non-Morse verdict kept across resets (rttyish 83 → 0 chars/min). Left: 45-baud OOK 37, fading carrier 1.5 chars/min |
| 12 | Garbage above 60 WPM | fixed: `warnings` field, status `low_confidence`, no stream text. Left: the live window re-decode can still show text |
| 13 | Anti-phase stereo cancelled | fixed: stronger channel when the mix cancels |
| 14 | Simulator: sinusoidal QSB, white noise, i.i.d. jitter | fixed: Watterson-like fading, CW filter, AGC, bug / weighting / drift fists, in a realistic held-out section |

Fresh seeds 9001–9010, before → after the decoder fixes: ≥ 3 dB batch
4.92 → 4.92 %, stream 5.13 → 5.18 %; 0 dB 23.79 → 23.79 % / 31.68 → 31.71 %;
jitter 0.25 12.72 → 12.72 %; random groups 7.04 → 7.04 %; realistic set
8.34 → 7.87 % (light sending 5.0 → 0 %); non-Morse mean 18.3 / 35.9 → 15.5 /
4.3 chars/min. M1 26.53 % (stream 27.59 → 27.80 %), M4 15.02 %, M5 28.20 %
unchanged. Full tables in `docs/evaluation.md`.

**Left to the owner.** Create the GitHub repository and fill in the owner
(`scripts/set-owner.sh`, RELEASING.md); decide whether to rewrite history
(it still holds a home path and the author e-mail, see Phase 10); run on
real phones and webcams; hand-label a few real clips for a true CER;
unmet targets stay listed (0 dB, fast fading, taps at 12 dB, 45-baud OOK).
