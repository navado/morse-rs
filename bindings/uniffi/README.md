# Mobile: UniFFI (`morse-uniffi`)

Swift (iOS) and Kotlin (Android) bindings from a proc-macro UniFFI
interface (`src/lib.rs`, uniffi 0.33).

Interface: `version()`, `defaultConfigJson()`, `decodePcm(samples,
sampleRate, configJson)`, `decodeFile(path, configJson)` returning a
`DecodeResult` record, and a `StreamDecoder(sampleRate, configJson)` object
with `push(samples) -> [StreamEvent]`, `flush()`, `text()`. `StreamEvent` is
an enum (`partial`, `revise`, `final`, `meta`, `other`). Errors:
`MorseError.Config` / `MorseError.Io`. Configs are JSON strings (`nil` for
defaults), as in the other bindings.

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

Use the `lite` profile (`--profile lite`) for smaller libraries.

## Swift

```swift
let r = try decodePcm(samples: pcm, sampleRate: 16000, configJson: nil)
let d = try StreamDecoder(sampleRate: 48000, configJson: "{\"beam\":16}")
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
against the static library on macOS. Kotlin output is generated but not
compiled by the tests (they need no kotlinc). Not yet tested on real phones:
on-device latency has not been measured.
