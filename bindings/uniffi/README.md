# Mobile: UniFFI (`morse-uniffi`)

Swift (iOS) and Kotlin (Android) bindings from a proc-macro UniFFI
interface (`src/lib.rs`, uniffi 0.33).

Interface:

- `version()`, `defaultConfigJson()`;
- `decodePcm(samples, sampleRate, configJson)`, `decodeFile(path,
  configJson)` and `decodePcmWithPriors(samples, sampleRate, configJson,
  priorsJson)`, returning a `DecodeResult` record (`json` holds the full
  result, including `segments` and `tokens`);
- `loadPack(bytes) -> PackInfo` (`id`, `name`, `lang`, `table`) and
  `loadedPacks()`: language packs other than the built-in `en` are not in
  the library; ship the `.mpk` files you need (the repository's `packs/`)
  as app resources, load them once, then name their ids in `"packs"`;
- `priorsFromSnapshot(snapshotJson, elapsedS, halfLifeS)`: priors (JSON) a
  snapshot gives, for a batch decode;
- a `StreamDecoder` object: constructors `StreamDecoder(sampleRate,
  configJson)`, `StreamDecoder.withPriors(sampleRate, configJson,
  priorsJson)` and `StreamDecoder.resume(sampleRate, configJson,
  snapshotJson, halfLifeS)`; methods `push(samples) -> [StreamEvent]`,
  `flush()`, `text()`, `snapshot(textContext)` (versioned JSON, no audio)
  and `sampleRate()`.

`StreamEvent` is an enum (`partial`, `revise`, `final`, `meta`, `other`).
Errors: `MorseError.Config` (invalid config, priors, snapshot, pack, or a
sample rate outside 1000..=384000 Hz) / `MorseError.Io`. Configs are JSON
strings (`nil` for defaults), as in the other bindings; every numeric
setting is range-checked. A panic inside the decoder reaches Swift and
Kotlin as UniFFI's internal error instead of aborting the app.

## Generate

```sh
cargo build --release -p morse-uniffi
cargo run --release -p morse-uniffi --features cli --bin uniffi-bindgen -- \
  generate --library target/release/libmorse_uniffi.dylib --language swift \
  --out-dir bindings/uniffi/out/swift        # also: kotlin, python
# or: scripts/build-bindings.sh uniffi
```

`bindings/uniffi/out/` is gitignored.

- iOS: build `libmorse_uniffi.a` for `aarch64-apple-ios` and
  `aarch64-apple-ios-sim`, wrap with `xcodebuild -create-xcframework`, add
  `morse_uniffi.swift` and the `morse_uniffiFFI` header + modulemap.
- Android: build `libmorse_uniffi.so` per ABI (e.g. with `cargo ndk -t
  arm64-v8a -t armeabi-v7a`), put them in `jniLibs/`, add
  `uniffi/morse_uniffi/morse_uniffi.kt` and the JNA dependency.

Use the `mobile` profile (`--profile mobile`) for smaller libraries. Not
`lite`: that profile aborts on panic (it is meant for WebAssembly), so a
decoder bug would kill the app instead of raising an error.

## Swift

```swift
let r = try decodePcm(samples: pcm, sampleRate: 16000, configJson: nil)
let d = try StreamDecoder(sampleRate: 48000, configJson: "{\"beam\":16}")
let snap = d.snapshot(textContext: false)          // store, then later:
let d2 = try StreamDecoder.resume(sampleRate: 48000, configJson: nil, snapshotJson: snap, halfLifeS: nil)
for e in d.push(samples: chunk) {
    if case let .final(_, text, _) = e { label.text! += text }
}
```

## Kotlin

```kotlin
val d = StreamDecoder(48000u, null)
d.push(chunk).forEach { if (it is StreamEvent.Final) out.append(it.text) }
```

## Tests

`pytest bindings/uniffi/tests` (with `MORSE_UNIFFI_PY` pointing at the
generated Python module plus the cdylib) exercises the same scaffolding the
phones use: records, enums, errors, the stream object and the 200 ms
letter latency. `tests/swift/main.swift` is a Swift smoke test compiled
against the static library on macOS. The generated Kotlin is compiled and
tested on the JVM by `bindings/jvm` (Gradle, JUnit; see its README). Not
yet tested on real phones: on-device latency has not been measured.
