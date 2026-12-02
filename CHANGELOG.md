# Changelog

All notable changes to this project are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## [0.2.0] - 2026-12-02

### Bindings

- Multi-channel batch decode in every binding, on `decode_pcm_channels`:
  C `morse_decode_pcm_channels`, WASM `md_decode_channels`, JS
  `decodeChannels`, Python `decode_channels`, UniFFI `decode_pcm_channels`
  (Swift/Kotlin `decodePcmChannels`), JVM `MorseRs.decodeChannels`. Result:
  an array of `{id, freq_hz, snr_db, freq_range_hz, result}`, strongest
  first (docs/api/json.md).
- `channels` other than the default `"all"` is a configuration error in
  the single-result calls (`decode_pcm`, `decode_file`, `_with_priors`)
  and in stream constructors; it was accepted and ignored before. The
  message names the multi-channel call. `"all"` keeps working.
- UniFFI: every function and method that runs decoder code throws
  (`push`, `flush`, `text`, `snapshot`, `sampleRate`, `loadedPacks`, ...);
  a panic is `MorseError.Internal` instead of a `try!` crash in Swift.
- UniFFI and JVM streams are poisoned after a caught panic, as in C and
  Python: every later call fails with `Internal` / `INTERNAL`.
- Typed `code` stream events: UniFFI `StreamEvent.code(token:)` with a
  `TokenInfo` record, JVM `StreamEvent.Code` with `TokenInfo` and
  `Kind.CODE` (they arrived as `Other` JSON).
- `loadedPacks` for JS (`md.loadedPacks()`, WASM `md_loaded_packs`) and C
  (`morse_loaded_packs`).
- JVM `MorseRs.decodeFile` (WAV or `.y4m`); `decodeWav` stays as the same
  call. Every binding's file decode documents that it reads `.y4m` video
  too.
- `codes` listed among the priors keys in the JVM `decodePcmWithPriors`
  and UniFFI docs.

### Decoder

- `try_decode_pcm`, `StreamDecoder::try_new` and `StreamDecoder::try_pinned`
  check the sample rate and the configuration and return
  `DecodeError::Unsupported`. `decode_pcm`, `decode_pcm_with_priors` and
  `decode_pcm_channels` give an empty `no_signal` result (reason in
  `warnings`) or no channels for such input; `StreamDecoder::new` gives a
  decoder that emits nothing. No panics or unbounded work on bad input.

### Docs

- Stream docs and the playground say when text becomes final: not before
  the decoder trusts its lock (about 30 to 40 marks at a stable speed),
  then one word later.

### Tools

- `scripts/websdr-capture.mjs`: records clips from a public WebSDR from the
  command line (headless Chromium with `web/websdr/tap.js`). It tunes a list
  of frequencies in turn, prints one line per clip, and does not save clips
  without audio. `tap.js` sets the mode before the frequency, records
  the dial the page actually tuned plus the raw level (`in_peak`, `in_rms`),
  stops each clip at its planned length, and has `window.__takeClip()`.
- `scripts/kiwi-listen.sh`: pipes a KiwiSDR receiver (kiwiclient's
  `kiwirecorder.py`) into `morse stream -` live, and with `--record` keeps a
  WAV and JSON sidecar that `morse-real` can score.
- `morse-real --rbn` takes a directory of RBN days (`YYYYMMDD/YYYYMMDD.csv`)
  and picks each clip's day. Clips from a day without RBN data are skipped
  with a note naming the file to download, not scored against another day.
  LSB clips and negative (WebSDR CW) filters map tones to RF below the
  dial.
- `docs/evaluation.md`: new section "Real radio: WebSDR and KiwiSDR".
- `morse decode FILE.wav` reads WAV files with the stream reader, so a WAV
  saved from a pipe (placeholder sizes) decodes as a file.
- `morse decode --channels` text output lists only carriers that decoded
  to text; `--json` still lists every carrier found.

### Dependencies

- rand 0.10 / rand_distr 0.6; synthetic signals regenerated and all
  synthetic figures re-measured (docs/evaluation.md).

## [0.1.0] - 2026-12-02

First public release.

### Decoder

- Tone audio:
  - carrier search, complex baseband mixer, 3-stage filter, drift tracking;
  - hysteresis, soft (P(key down)) and neural mark detectors;
  - a per-clip duration model and a beam search with a character prior;
  - a non-Morse gate.
- Multi-channel decoding: all stations, the strongest, or the top N.
- Streaming decoder with `partial` / `revise` / `final` / `meta` / `code`
  events. Letters show about 10 ms after the letter gap (target 200 ms).
- Keyboard-tap front end, with automatic tone/taps routing.
- Video front end:
  - Y4M input, or other containers through ffmpeg in the CLI;
  - finds the light by its keying pattern and follows it;
  - exposure detrend, both polarities, frame-rate limit reported.
- Alphabets: 17 code tables, including Wabun, SKATS, American Morse and the
  Chinese telegraph code.
- Language packs: 14 packs with per-segment alphabet detection.
- Code packs: 8 packs (Q codes, abbreviations, call signs, contest,
  maritime, aviation, Z codes, Щ-codes) with token meanings.
- Session state: snapshot and resume, manual priors, staleness decay, a
  versioned format with migration.
- Live session: audio and video, a 30 s ring, background re-decode, fusion.
- Input hygiene (release review):
  - NaN and infinite samples count as 0 everywhere (batch, stream, live,
    bindings);
  - one huge outlier is clipped against a running level instead of
    blanking the clip;
  - anti-phase stereo uses the stronger channel;
  - sample rates outside 1000-384000 Hz are refused;
  - Y4M frames over 8192 x 8192 are refused.
- Carrier choice: the strongest keyed peak wins over a stronger steady tone
  (hum, birdie), in batch and stream; a carrier above the searched band is
  no carrier.
- Batch decoding times each over on its own: overs at different speeds,
  or separated by long pauses, are split. The stream re-times a new over.
- Light keying (dahs of 2-2.5 dits) is Morse; the non-Morse gate follows
  the clip's fitted dit and dah. Band-filtered noise no longer passes as
  keyboard taps. The stream's non-Morse gate decides as batch does.
- `DecodeResult.warnings` (new field, absent when empty): keying faster
  than 60 WPM (with margin) or slower than 5 WPM is reported with status
  `low_confidence` instead of garbage text.
- Faster streaming: cached soft-detector thresholds, a tabulated balance
  point and an O(log n) timing fit (`examples/stream_speed` reports CPU
  time per condition).

### Tools and bindings

- `morse` CLI (`crates/morse-cli`): `decode`, `stream`, `encode`, `listen`
  (microphone with `--features capture`), `packs list`. `decode --freq HZ`
  pins a channel, `decode --channels all|N` prints one line per channel,
  `stream --freq HZ` locks on a given carrier.
- CLI pipes: `decode -` and `stream -` read stdin: WAV (also with the
  unknown sizes a pipe writer puts in the header), Y4M video, or headerless
  PCM with `--raw --rate N --format s16le|s32le|f32le|u8 --raw-channels N`.
  `stream` reads in chunks with bounded memory, prints each event as it is
  decoded, decodes Y4M through the live session, and finalises on end of
  input or the first Ctrl-C. `--medium light` asks for video. `morse
  encode` writes text as WAV, raw PCM or Y4M video of a flashing light to
  stdout, word by word (`--wpm`, `--farnsworth`, `--freq`, `--volume`,
  `--rate`, `--snr`, `--jitter`, `--table`, `--fps`, `--size`, `--pix`).
  A closed stdout (`| head`) ends every command quietly with status 0.
- Bindings:
  - C ABI (`libmorse`, `morse.h`), with `morse_pack_load`,
    `morse_pack_load_file` and `morse_abi_version`;
  - Python `morse_rs` (abi3 wheel): `MorseError` (a `ValueError`) for every
    failure, caught panics, a `dtype` argument for raw sample bytes,
    `load_pack` / `loaded_packs`, and `StreamDecoder.resume(sr, snapshot)`
    with the sample rate first, as in the other bindings;
  - WebAssembly ES module with TypeScript types; new exports
    `md_last_error`, `md_out_len`, `md_load_pack` and `md_abi_version`, and
    `loadPack` in `morse.js`;
  - UniFFI (Swift, Kotlin), with `load_pack` and `loaded_packs`.
  - JVM (`bindings/jvm`, Gradle): a Kotlin/Java jar over the UniFFI
    interface with the native library inside (loaded by JNA from the jar),
    a facade Java can call (`MorseRs`, `MorseStream`, `int` sample rates,
    `long` segment ids, `MorseException`), a WAV reader, Kotlin and Java
    examples, and JUnit tests on the shared fixtures, run in CI on Linux
    and macOS.
- All bindings accept sample rates 1000-384000 Hz and report others as
  errors, and can load language packs at run time.
- Build profiles: `lite` (WebAssembly only; panics abort) and `mobile`
  (small native libraries for phones; panics unwind so the bindings can
  catch them).
- Generator (`morse-synth`) and evaluation tools (`morse-eval`). The
  generator also simulates Watterson-like Rayleigh/Rician fading, a
  receiver CW filter, AGC pumping, and bug-key, weighted and drifting fists.
  `morse-heldout` takes seed ranges (`--seeds`) and text sets (`--texts
  v1|fresh`), reports the mean and range over seeds, and has realistic and
  band-filtered-noise sections.
- Web pages: playground, light link, live capture, WebSDR band view, light
  rig.

### Project

- MIT licence. Pack licences are in `packs/LICENSE` (some packs are
  CC BY-SA 4.0), and dependency licences in `THIRD_PARTY.md`.
- CI on Linux, macOS and Windows. A release workflow runs the CI checks,
  then builds the CLI, the C library, Python wheels and sdist, the wasm
  bundle, and JVM jars (one per platform and one with all five native
  libraries); it can be dry-run by hand without publishing.
- Linux CLI binaries come without microphone input (no ALSA needed) and as
  `-capture` variants that need `libasound.so.2`.
- The `morse` CLI binary is `MIT AND CC-BY-SA-4.0 AND Unicode-3.0`, since it
  bundles the packs. The wheel carries LICENSE and THIRD_PARTY.md.
- Repository URLs point at https://github.com/navado/morse-rs.
