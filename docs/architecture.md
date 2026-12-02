# Architecture

A short overview. The full design document, with the problem analysis,
module contracts, the problems-and-fixes catalogue, decisions and the
milestone tracker, is
[design/morse-decoder-architecture.html](design/morse-decoder-architecture.html).
Open it in a browser; its "Try it" panel needs `morse.wasm` next to it, and
the same panel runs standalone as [web/playground](../web/playground/).

## Pipeline

The two media front ends reduce audio and video to the same thing: keying
envelopes. A keying envelope is a 1-D time series of how far the key looks
down, plus an SNR estimate. Every stage after that point works the same way
whatever the source was.

```
input (file or pushed PCM / frames)
  S0  ingest: WAV / Y4M, or ffmpeg for other containers (CLI only); NaN/inf -> 0,
      huge outliers clipped, anti-phase stereo -> stronger channel
  S1a audio front end: carrier search (strongest keyed peak), complex baseband mixer,
      3-stage filter, drift track
  S1k tap front end: spectral-flux onsets, press/release pairing -> synthetic envelope
  S1v video front end: ROI found by its keying envelope, follower, exposure detrend
      -> keying envelopes (one per channel) + SNR
  S2  mark/space detector: hysteresis, soft P(key down), or the M12 neural net
  S3  timing model: unit length, per-over duration model (a clip is split into
      overs at long pauses or speed changes), Farnsworth, WPM tracker
  S4  symbol decoder: lattice + beam search over element readings
  S5  alphabet and language: tables, language packs (trigram), code packs, per-segment alphabet
  S6  text: prosigns, segments, tokens with meanings
  -> DecodeResult { text, status, carrier_hz, wpm, snr_db, segments, tokens, warnings, ... }
```

Two feedback loops: S3 gives the unit length back to S2, and S5 gives a
language prior to S4.

## Crates

| Crate | Role | Notable modules |
|---|---|---|
| `morse-core` | Code tables (17), the text encoder, the timing model, shared types | `alphabet.rs` |
| `morse-synth` | Generator of audio (WAV), taps and video (Y4M) with ground truth; channel impairments (QSB, Watterson-like Rayleigh/Rician fading, QRM, drift, impulses, AWGN, receiver CW filter, AGC) and fists (bug key, weighting, speed drift) | `bin/morse-synth.rs` |
| `morse-decoder` | The decoder library: batch, streaming, channels, packs, session state, live session | `pipeline.rs`, `stream.rs`, `channels.rs`, `lattice.rs`, `detector.rs`, `neural.rs`, `taps.rs`, `video.rs`, `pack.rs`, `codes.rs`, `session.rs`, `live/` |
| `morse-eval` | CER/WER, evaluation binaries, pack/prior/net builders | `bin/*.rs` |
| `morse-wasm` | C-style WebAssembly exports (no wasm-bindgen, no imports) | `lib.rs` |
| `morse-cli` | The `morse` binary: media routing through ffmpeg, microphone via cpal (feature `capture`), bundled packs | `main.rs`, `media.rs`, `listen.rs` |
| `bindings/core` (`morse-bind`) | JSON configuration layer shared by every binding | |
| `bindings/c`, `bindings/python`, `bindings/uniffi` | C ABI, PyO3, UniFFI | |
| `bindings/jvm` (Gradle, not a crate) | Kotlin/Java jar over `morse-uniffi`: generated UniFFI Kotlin, a Java-friendly facade, the native library as a JNA resource | `morse-rs/src/main/kotlin/rs/morse/` |

The library crates do not depend on clap, cpal or ffmpeg. Those belong to
`morse-cli` only.

## Streaming

`StreamDecoder` keeps a bounded 30 s baseband history and re-analyses it
every 50 ms of audio. Re-reading is tail-only, from a cached envelope.
Characters are emitted as `partial`. Nothing becomes `final` until the
decoder trusts its lock: a stable speed and a "this is Morse" verdict,
about 30 to 40 marks of keying. After that a character becomes `final`
one word later, and only when the top beam hypotheses agree. Alphabet changes are
sent as `revise` with a segment id. A long silence or a carrier change
resets the timing model, so a new operator is learned fresh; a new over at
another speed after a pause is re-timed once it has 8 marks, after the text
before it is made final. A strong steady tone is not locked on while
acquiring, and a "not Morse" verdict carries over a silence reset on the
same carrier. Results do not depend on chunk sizes.
The event contract and every setting: [api/json.md](api/json.md#stream-events).

The live session (`morse_decoder::live`, M9) adds a few things on top:
audio and video frames on one clock, a 30 s ring, background re-decodes of
the window when the decoder locks or the light is found, and fusion of the
audio and light readings per word.

## Session state

`SessionState` (M10) is what the decoder has learned, not the audio:

- channel beliefs (carrier or ROI, polarity, SNR);
- detector levels;
- the timing model;
- alphabet and pack posteriors;
- optionally a few characters of text context.

It is versioned (JSON, or `MSES` + CBOR) with a migration chain. On resume,
its beliefs are softened by the time elapsed (half-life 600 s by default).

## Packs

- **Language packs** (`MPK1`, `packs/*.mpk`) hold a Morse table and a
  character trigram model. They are loaded at run time from bytes, or
  bundled into the CLI.
- **Code packs** (`MCP1`) are compiled from `packs/src/*.toml` into the
  decoder. One token automaton scores complete codes in the beam.

Formats and sources are described in `packs/SOURCES.md`, and licences in
`packs/LICENSE`.
