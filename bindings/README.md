# Host bindings

One Rust API, five wrappers. All of them take the configuration as a JSON
object merged over the defaults (see `bindings/core/src/lib.rs`), so a new
decoder setting reaches every host without an interface change.

API reference for each binding (functions, parameters, call sequences,
errors, complete examples) and the shared JSON schemas: [docs/api/](../docs/api/README.md).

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

`default_config()` (every binding has one) returns the defaults. Pass any
key back, flat (`{"beam": 16}`) or nested (`{"decoder": {"beam": 16}}`);
stream decoders also take `pin_hz`. Unknown keys and out-of-range values
are errors. `channels` (`"all"`, `"strongest"`, `{"top_n": ...}`) applies
to the multi-channel decode only (C `morse_decode_pcm_channels`, Python
`decode_channels`, JS `decodeChannels`, UniFFI `decodePcmChannels`, JVM
`MorseRs.decodeChannels`), which returns one result per carrier; the
single-result calls and streams read one carrier and reject any value
other than the default `"all"`. Every key with its type, default and range:
[docs/api/json.md](../docs/api/json.md#configuration).

## Language packs

Only `en` (ITU Latin with the English + ham prior) is built into the
bindings; the CLI also bundles the files of `packs/`. To keep the libraries
and `morse.wasm` small, hosts load the `.mpk` files they need (from
`packs/`, shipped as app resources or fetched): C `morse_pack_load` /
`morse_pack_load_file`, Python `morse_rs.load_pack(bytes | path)`, UniFFI
`loadPack(bytes)`, JVM `MorseRs.loadPack(bytes | path)`, JS
`md.loadPack(bytes)`. Then name the id in `packs` (`{"packs": ["en",
"ru"]}`). Loading the same pack again is free. `loaded_packs` (C
`morse_loaded_packs`, JS `md.loadedPacks()`, UniFFI `loadedPacks()`, JVM
`MorseRs.loadedPacks()`) lists what is loaded.

## Argument order

The sample rate comes first everywhere: `stream(sr, ...)`,
`resume(sr, snapshot, ...)` (C `morse_stream_resume(sample_rate, config,
snapshot, half_life)`, UniFFI `StreamDecoder.resume(sampleRate, configJson,
snapshotJson, halfLifeS)`, JVM `MorseStream.resume(sampleRate, configJson,
snapshot)`, Python `StreamDecoder.resume(sr, snapshot)`, JS
`md.resume(sampleRate, snapshot)`).

## Panics

The C, Python and UniFFI layers (and the JVM one over UniFFI) catch panics
and report them as internal errors; a stream whose call panicked is
poisoned (every later call fails). Every UniFFI function that runs
decoder code throws, so a panic never stops a Swift or Kotlin app. That
needs unwinding: build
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
