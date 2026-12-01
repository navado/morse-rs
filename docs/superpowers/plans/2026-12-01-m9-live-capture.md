# M9 live capture: results

Phase 8 of `2026-12-01-roadmap-to-release.md`. A source-agnostic live session in Rust (30 s window, shared clock, background re-decode, audio/video fusion), `morse listen` (microphone behind the `capture` feature, or a WAV file through the same path), and a browser capture page. The decoder's accuracy is unchanged: no pipeline stage was modified, so M1 and held-out numbers are the same as before this phase.

## What was built

| Part | Where |
|---|---|
| Live session: `LiveSession`, `LiveConfig`, `LiveEvent`, `LiveText`, `LiveStats` | `crates/morse-decoder/src/live/mod.rs` |
| Sample ring, resampler to 8 kHz, light levels, tone synthesiser, dither | `live/buffers.rs` |
| One source: stream decoder, live tokens on the shared clock, re-decode overlay, triggers | `live/track.rs` |
| Window re-decode with token times (`redecode_window`), envelope alignment (`align_envelopes`) | `live/redecode.rs` |
| Video input: grey grid until the light is found, then the brightness trace | `live/video.rs` |
| Audio/video fusion per word cluster (`fuse`) | `live/fusion.rs` |
| `morse listen` (cpal microphone under `--features capture`; `--wav`, `--realtime`, `--speed`, `--json`, `--no-redecode`, `--window`, `--seconds`, `--packs`) | `src/cli/listen.rs`, `src/bin/morse.rs`, `Cargo.toml` (optional `cpal = "0.16"`) |
| WASM exports `md_redecode` (timed tokens of a window) and `md_video_find` (light search over grey frames) | `crates/morse-wasm/src/lib.rs` |
| Browser page: mic and optional camera, 30 s ring, re-decode button, automatic re-decode | `tools/live/{index.html, live.js, worker.js, redecode.js}`, `scripts/build-live.sh` |
| Tests | `live/*` unit tests, `tests/live.rs`, `tests/cli_listen.rs`, `tools/live/test/live.test.mjs` |

The session is a module of `morse-decoder` rather than its own crate. The `morse` binary lives in `morse-decoder`, and a separate capture crate would need `morse-decoder → morse-capture → morse-decoder`. Cargo rejects that cycle even for optional dependencies. The module has no platform dependencies. Only the CLI's microphone adapter uses cpal, behind the feature. The module builds for wasm32; there `background` defaults to false because wasm32 has no threads.

### Session

- **Input.** `push_audio(t0, samples, sr)` takes mono audio at any rate (resampled to 8 kHz: two one-pole low-passes, then linear interpolation). `push_frame(t, luma, w, h)` takes grey frames. Both are timestamped on one shared clock: seconds, any origin, the capture time of the first sample or of the frame.
- **Clock.** The audio sample count is the audio clock. A timestamp within ±80 ms of it counts as jitter, and the origin slews 2 % of the residual per chunk, which follows device clock drift. A later timestamp is a dropout. It is filled with dithered silence up to 12 s; beyond that the clock jumps and the ring restarts. An earlier timestamp means repeated input, and those samples are dropped. Each is reported as a `gap` event. Video frames that are not newer than the previous one are dropped. A frame stall over 0.5 s becomes silence in the light's tone.
- **Window.** The audio ring holds 30 s × 8 kHz f32, about 0.96 MB. The video window holds an 80-cell-wide grey grid of 30 s of frames (4.8 KB per frame at 80×60) until the light is found. After that it holds only the light's brightness trace, about 900 points.
- **Live decoding.** Audio goes to a `StreamDecoder`. The light goes to a second `StreamDecoder` through a 700 Hz tone synthesised from its brightness, as the web light link does. Levels come from two-means over the last 10 s, with a dead band of 0.15 at each end, and the amplitude is interpolated between frame times.
- **Light search.** Every 2 s of video, once 4 s are buffered, the grid frames of the window go through `decode_frames` (the M6 front end) in the background. A light is accepted only when two searches in a row agree on its box and polarity, because a short window can read the light inverted (word gaps as marks). This happened in the browser test before the rule was added. Once accepted, the trace is computed retroactively over the buffered frames and fed to the live decoder, and the grid frames are dropped. If there is no keying for 30 s, the light is lost and the search starts again.
- **Re-decode triggers.**
  - `lock`: 3 s after a source first reports `ok`.
  - `relock`: the same, after the source lost the signal.
  - `carrier`: the carrier moves more than 20 Hz from the value at the last re-decode.
  - `speed`: the speed changes by more than 20 %.
  - `light`: the light was found.
  - `request`: the host asked (button, or Enter in the CLI).

  Automatic triggers are at least 2 s apart. A trigger still waiting at end of input fires then, so the window gets its whole-window read. Re-decodes run in a background thread (`background: true`, the default) in FIFO order. `sync()` and `finish()` wait for them, and `background: false` runs them inline, deterministically.
- **Re-decode.** `redecode_window` is the batch pipeline (`analyse` with an open end, `read_tokens`) over the ring, using the live carrier as a hint. It returns tokens with times on the shared clock. A character cut by the window start is dropped. The window has no confident result when the timing misfit is over `max_misfit` or the non-Morse gate trips.
- **Merge.** Each source keeps its live tokens on the shared clock (finals, then the shown segments, in the decoder's order) and the latest re-decode. Inside the span from the first re-decoded character's start to the last one's end, only the re-decode counts. Outside that span the live tokens stay, and later live revisions show there. At a seam between live and re-decoded tokens, a gap of more than 5 dits is a word break.
- **Final text.** Words that ended more than 30 s before the newest input are final: emitted once as `final` and never revised. The rest is the `partial` text. Tokens older than the committed point are pruned, so memory does not grow with session length. The session does not keep final text; the host appends it, as `LiveText` does.

### Audio/video fusion: what was done

The two sources are decoded separately, as the design doc says. After a re-decode succeeds while both exist, the two windows are aligned. Their keying envelopes (1 kHz envelope of each tone, averaged to 10 ms, normalised) are cross-correlated over lags of ±1 s, with parabolic refinement. If the peak correlation is at least 0.6, the sources carry the same keying, and the lag (video time = audio time + lag) is kept and reported as `aligned`.

Once aligned, the light's words are moved onto the audio clock and **the better-scored stream is picked per segment**. Evidence is not combined inside the lattice. A segment is a cluster of words whose time spans overlap across the two sources. A cluster with words from one source only takes them; that covers an audio dropout, a lost light, or one source being silent. A cluster with words from both takes, in this order:

1. the source with no dropout inside the cluster (its input was missing there, so the word is cut);
2. the source with more decoded characters (minus unknown `*`);
3. the lower timing misfit of its last re-decode;
4. audio.

Without alignment, two different messages are not mixed: the source with more text is shown. Combining evidence below the word level would need one lattice over two envelopes. That was left out: picking per word keeps every word explainable by one stream and already recovers dropouts.

## Results

| Check | Result |
|---|---|
| Audio at 20 WPM and 15 dB, 20 ms chunks with ±10 ms timestamp jitter, inline and background | Final text equals the plain `StreamDecoder`'s (`CQ CQ DE W1ABC W1ABC PSE K`); a `lock` re-decode ran; jitter caused no gap |
| 48 kHz input, 20 ms chunks | Resampled; decodes exactly |
| Two overs with a 4 s pause, 2 s of the pause never delivered, shared-clock origin 5000 s, ±8 ms jitter | One `gap` event of 2.00 s; the first marks of both overs land within 30 ms of their true shared-clock times; text exact |
| Repeated chunks (host re-sends 50 ms) | Dropped (negative `gap`), text exact |
| 10 s window over about 40 s of text | Finals arrive while it runs. A requested re-decode reads only the last 10 s, and the final text is never revised. The ring holds at most 10 s |
| One simulated hour (40 messages, 0.1 s chunks) | Ring at its 30 s capacity (240 000 samples). Buffers under 2 MB (asserted) and under 200 held tokens (asserted). All 40 messages final |
| Video, 160×120 at 30 fps, light at (70, 50) 20×20, 12 WPM, ±4 ms frame jitter | Light found (box covers the lamp). Grid frames dropped after the find, trace only. `light` re-decode ran; text exact |
| Fusion: audio 14 WPM at 12 dB with 2.5 s missing inside `CQ CQ`, video intact with timestamps 120 ms late | Audio alone loses the word. Lag found within 30 ms of 120 ms; fused text exact (`CQ CQ DE W1ABC W1ABC K`) |
| `morse listen --wav --realtime --speed 25 --json` vs `morse stream` | Same final text, with `--no-redecode` and with re-decode. `lock` re-decode event, `partial` events, and the `final` events add up to the `done` text |
| Browser, headless Chromium, fake microphone (650 Hz oscillator keyed by schedule plus noise) | Live text appears while the message is sent. The automatic `lock` re-decode arrives. `Re-decode last 30 s` gives a `request` re-decode of the message. Text exact after Stop. Ring at most 30 s |
| Browser with fake camera too (canvas lamp keyed by the same schedule, 50 ms late) | Light found after two agreeing searches. Light text within 2 edits of the message (headless frame timing is uneven); main text exact. Grid frames 0 after the find |

The Rust live tests take about 20 s in the dev profile (the hour runs at about 200× real time with a 0.1 s hop). The browser test takes about 45 s, because it runs in real time.

## Tests

- `live::buffers`: ring bounds; resampler rate and gain at 48 and 44.1 kHz; levels gate; synthesiser bridging a stall and moving the origin after a long one.
- `live::track`: a re-decode replaces only its span; later live revisions show only outside it; pruning; a seam gap splits words.
- `live::fusion`: gaps filled from the other source, the better word picked, a word cut by a dropout loses.
- `live::video`: grid averaging and ROI mean.
- `tests/live.rs`: the session cases in the table above, plus `redecode_window` against `decode_pcm`.
- `tests/cli_listen.rs`: listen vs stream, the text output format, and (without the feature) the error asking for `--features capture` or `--wav`.
- `tools/live/test/live.test.mjs`: the two browser scenarios.

The microphone was never opened. `--features capture` is built and clippy-checked on macOS; only the `--wav` path runs in tests. The browser test replaces `getUserMedia` before the page loads and also passes `--use-fake-device-for-media-stream --use-fake-ui-for-media-stream`.

## Not done / limits

- **Hardware.** Real microphone and camera runs are out of scope for this roadmap, as decided. The cpal adapter is built but has not been run against a device here. Ctrl-C ends `morse listen` without finalising; Ctrl-D (end of stdin) or `--seconds` finalises.
- **Browser fusion.** The page decodes audio and light side by side, shows the light's text on its own line, and uses the light's text as the main text only when the audio has none. Per-word fusion is in the Rust session only. A wasm export of `LiveSession` (inline mode) would bring it to the browser.
- **Moving light.** The live trace keeps the box found by the search. It does not follow motion, unlike the batch front end and `camera.html`. A light that moves away stops keying, is lost after 30 s, and is searched again.
- **Re-anchoring.** After a dropout longer than 12 s, the audio ring restarts, so the minutes before it are not re-decoded again (they were already decoded live).
- **Found on the way, not fixed (decoder, outside this phase).**
  - The batch decoder reads nothing after a pause of about 4 s or more of exact digital silence (`CQ DE W1ABC` + 4 s of zeros + `TEST K` gives only the first over). Any noise floor fixes it. The session dithers its dropout fill (about −54 dB) for this reason.
  - At a silence reset, the `StreamDecoder` can finalise a spurious `E` from the onset of the next over (`CQ DE W1ABC E TEST K`). In the session, the re-decode that fires at the end of input removes it.
- **Merge with main.** Main was merged into this branch, with conflicts only in `.gitignore` and `Cargo.lock`. Main's `md_alloc_u8` / `md_free_u8` replace this branch's identical ones, and `md_redecode` / `md_video_find` use main's pack-aware `decoder_config()`. `morse listen` takes the same `--packs` options as `stream`.

## Reproduce

```sh
cargo test -p morse-decoder --test live --test cli_listen
cargo clippy --workspace --all-targets --features morse-decoder/capture -- -D warnings
scripts/build-live.sh          # wasm32 toolchain; copies tools/live/morse.wasm
node tools/live/test/live.test.mjs   # PLAYWRIGHT_CORE=/path/to/playwright-core; ports 8082-8089
morse listen --wav file.wav --realtime --json
cargo run -p morse-decoder --features capture --bin morse -- listen   # real microphone
```
