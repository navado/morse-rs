# Host bindings

One Rust API, five wrappers. All of them take the configuration as a JSON
object merged over the defaults (see `bindings/core/src/lib.rs`), so a new
decoder setting reaches every host without an interface change.

| Directory | Crate | Host | Artifacts |
|-----------|-------|------|-----------|
| `core/`   | `morse-bind` | shared glue: config JSON, batch/stream helpers, test fixtures | rlib |
| `c/`      | `morse-ffi`  | C / C++ / any FFI (server, CLI) | `libmorse.{a,so,dylib}`, `include/morse.h` |
| `python/` | `morse-py`   | Python ≥ 3.9 (PyO3, maturin), package `morse_rs` | abi3 wheel |
| `wasm/`   | (`crates/morse-wasm`) | browser, Node (ES module + d.ts) | `morse.wasm`, `morse.js` |
| `uniffi/` | `morse-uniffi` | Swift (iOS), Kotlin (Android) via UniFFI | `libmorse_uniffi.{a,so,dylib}` + generated sources |
| `jvm/`    | (Gradle, over `morse-uniffi`) | Kotlin and Java on the JVM (JNA) | `morse-rs-<ver>.jar` with the native library inside |

Build everything, and with `--test` run each binding's tests:

```sh
scripts/build-bindings.sh --test            # or: ... --test c python wasm uniffi jvm
```

## Configuration keys

`default_config()` (every binding has one) returns the defaults:

```json
{"decoder": {"min_peak_db": 2.0, "beam": 32, "lm_weight": 1.0, "channels": "all", ...},
 "history_s": 30.0, "analysis_hop_s": 0.05, ...}
```

Pass any of these back, flat (`{"beam": 16}`) or nested
(`{"decoder": {"beam": 16}}`). Stream decoders also take `pin_hz` (fix the
carrier, as in a band view). Unknown keys are errors, and so are
out-of-range values: every numeric setting has a range
(`DecoderConfig::validate`, `StreamConfig::validate`), sample rates must be
1000..=384000 Hz, and `pin_hz` / a prior `carrier_hz` must lie between 0
and the Nyquist frequency. Batch decoding ignores the stream-only keys.

## Language packs

Only `en` (ITU Latin with the English + ham prior) is built into the
bindings; the CLI also bundles the files of `packs/`. To keep the libraries
and `morse.wasm` small, hosts load the `.mpk` files they need (from
`packs/`, shipped as app resources or fetched): C `morse_pack_load` /
`morse_pack_load_file`, Python `morse_rs.load_pack(bytes | path)`, UniFFI
`loadPack(bytes)`, JVM `MorseRs.loadPack(bytes | path)`, JS
`md.loadPack(bytes)`. Then name the id in `packs` (`{"packs": ["en",
"ru"]}`). Loading the same pack again is free.

## Argument order

The sample rate comes first everywhere: `stream(sr, ...)`,
`resume(sr, snapshot, ...)` (C `morse_stream_resume(sample_rate, config,
snapshot, half_life)`, UniFFI `StreamDecoder.resume(sampleRate, configJson,
snapshotJson, halfLifeS)`, JVM `MorseStream.resume(sampleRate, configJson,
snapshot)`, Python `StreamDecoder.resume(sr, snapshot)`, JS
`md.resume(sampleRate, snapshot)`).

## Panics

The C, Python and UniFFI layers (and the JVM one over UniFFI) catch panics
and report them as errors (a C or Python stream that panicked is
poisoned). That needs unwinding: build
native libraries with `release` or `mobile`, never `lite` (WebAssembly
only, panics abort). In WebAssembly a panic is a trap; `morse.js` then
marks the instance dead and throws on every later call.

## Tests

Every binding runs the same synthetic fixtures (`cargo run -p morse-bind
--features fixtures --example fixtures -- DIR`, "PARIS CQ DE W1ABC K" at 20
and 40 WPM clean and 20 WPM at 12 dB) and the same streaming latency rule as
`crates/morse-decoder/tests/stream_latency.rs`: once the decoder is warm
(letter gap after 3 s), each letter must be shown within 200 ms of its
letter gap closing.

Not yet tested on real phones: on-device latency has not been measured. The
UniFFI layer is exercised through its generated Python bindings, a Swift
program on macOS, and the JVM project (`jvm/`), which compiles the
generated Kotlin and runs JUnit tests on Linux and macOS in CI.
