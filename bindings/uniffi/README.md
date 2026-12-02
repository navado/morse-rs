# Mobile: UniFFI (`morse-uniffi`)

Swift (iOS) and Kotlin (Android) bindings from a proc-macro UniFFI
interface (`src/lib.rs`, uniffi 0.33).

Full reference (every function and type with its Swift and Kotlin
names, errors, threads, a complete Swift example):
[docs/api/swift.md](../../docs/api/swift.md). Configuration keys, results
and events: [docs/api/json.md](../../docs/api/json.md). On the JVM
(desktop Kotlin and Java) use the facade in `bindings/jvm`
([docs/api/jvm.md](../../docs/api/jvm.md)).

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
decoder bug would kill the app instead of raising an error. With
unwinding, a panic is thrown as `MorseError.Internal` and the stream that
hit it is poisoned (create a new one).

## Swift

```swift
let r = try decodePcm(samples: pcm, sampleRate: 16000, configJson: nil)
let d = try StreamDecoder(sampleRate: 48000, configJson: "{\"beam\":16}")
let snap = try d.snapshot(textContext: false)      // store, then later:
let d2 = try StreamDecoder.resume(sampleRate: 48000, configJson: nil, snapshotJson: snap, halfLifeS: nil)
for e in try d.push(samples: chunk) {                // every call that runs the decoder throws
    if case let .final(_, text, _) = e { label.text! += text }
}
for ch in try decodePcmChannels(samples: pcm, sampleRate: 16000, configJson: nil) {
    print(ch.freqHz, ch.result.text)                 // every station in the recording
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
