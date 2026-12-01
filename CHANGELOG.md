# Changelog

All notable changes to this project are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## [0.1.0] - unreleased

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

### Tools and bindings

- `morse` CLI (`crates/morse-cli`): `decode`, `stream`, `listen` (microphone
  with `--features capture`), `packs list`.
- Bindings:
  - C ABI (`libmorse`, `morse.h`);
  - Python `morse_rs` (abi3 wheel);
  - WebAssembly ES module with TypeScript types;
  - UniFFI (Swift, Kotlin).
- Generator (`morse-synth`) and evaluation tools (`morse-eval`).
- Web pages: playground, light link, live capture, WebSDR band view, light
  rig.

### Project

- MIT licence. Pack licences are in `packs/LICENSE` (some packs are
  CC BY-SA 4.0), and dependency licences in `THIRD_PARTY.md`.
- CI on Linux, macOS and Windows. A release workflow builds the CLI, the C
  library, Python wheels and the wasm bundle.
