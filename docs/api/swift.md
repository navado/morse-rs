# Swift and Kotlin (Android): UniFFI (`morse_uniffi`)

`bindings/uniffi` (crate `morse-uniffi`) defines the interface once in
Rust with UniFFI proc macros; `uniffi-bindgen` generates Swift, Kotlin and
Python sources from the built library. This page gives the Swift names
and, at the end, the Kotlin ones. Desktop Kotlin and Java should use the
JVM facade over the same library ([jvm.md](jvm.md)).

Configurations and priors are JSON strings (`nil` / `null` for defaults)
with the [shared schemas](json.md); results and events are typed records,
and the full result JSON is kept in `json`.

## Setup

```sh
cargo build --release -p morse-uniffi            # or --profile mobile; never lite
cargo run --release -p morse-uniffi --features cli --bin uniffi-bindgen -- \
  generate --library target/release/libmorse_uniffi.dylib --language swift \
  --out-dir out/swift                             # morse_uniffi.swift, morse_uniffiFFI.h, .modulemap
```

- iOS: build `libmorse_uniffi.a` for `aarch64-apple-ios` and
  `aarch64-apple-ios-sim`, wrap them with `xcodebuild -create-xcframework`,
  and add `morse_uniffi.swift` plus the `morse_uniffiFFI` header and
  modulemap to the app.
- macOS command line (as verified here):
  `swiftc -Xcc -fmodule-map-file=out/swift/morse_uniffiFFI.modulemap -I out/swift out/swift/morse_uniffi.swift main.swift target/release/libmorse_uniffi.a -o app`.
- The `mobile` profile gives smaller libraries. Not `lite`: it aborts on
  panic, so a decoder bug would kill the app instead of throwing.

Language packs are not in the library: ship the `.mpk` files you need
(the repository's `packs/`) as app resources and `loadPack` them once.
Build details: [bindings/uniffi/README.md](../../bindings/uniffi/README.md).

## Typical call sequence

1. Optional, once per process: `try loadPack(bytes: data)`.
2. Batch: `try decodePcm(samples:sampleRate:configJson:)`; several
   stations in one recording: `try decodePcmChannels(...)`.
3. Stream: `let d = try StreamDecoder(sampleRate:configJson:)`; for each
   chunk `try d.push(samples:)` returns that chunk's events; `try
   d.flush()` at the end; `try d.text()` is what to show.
4. Session: `try d.snapshot(textContext:)` (JSON string), store it, later
   `try StreamDecoder.resume(sampleRate:configJson:snapshotJson:halfLifeS:)`,
   or `try priorsFromSnapshot(...)` for `decodePcmWithPriors`.

A complete program, compiled with `swiftc` on macOS against the generated
bindings and the static library, and run on the synthetic fixture
`paris_20wpm_clean.f32` (raw float32, 8000 Hz):

```swift
import Foundation

// usage: example clip.f32 8000 packs/ru.mpk
let args = CommandLine.arguments
let data = try Data(contentsOf: URL(fileURLWithPath: args[1]))
let samples: [Float] = data.withUnsafeBytes { Array($0.bindMemory(to: Float.self)) }
let sr = UInt32(args[2])!

// 1. batch
let r = try decodePcm(samples: samples, sampleRate: sr, configJson: "{\"beam\":16}")
print("batch: \(r.text) \(r.wpm ?? 0) WPM \(r.status)")

// 2. streaming: 20 ms chunks; final text + provisional segments
let d = try StreamDecoder(sampleRate: sr, configJson: nil)
var finalText = ""
var provisional: [UInt64: String] = [:]
func apply(_ events: [StreamEvent]) {
    for e in events {
        switch e {
        case let .partial(seg, text, _, _, _): provisional[seg] = text
        case let .revise(seg, text, _): provisional[seg] = text.isEmpty ? nil : text
        case let .final(seg, text, _): provisional[seg] = nil; finalText += text
        case let .meta(status, carrierHz, wpm, _): print("meta \(status) \(wpm ?? 0) WPM \(carrierHz ?? 0) Hz")
        case let .code(token): print("code \(token.text): \(token.meaning)")  // with "codes"
        case .other: break  // event kinds added later, as JSON
        }
    }
}
let step = Int(sr) / 50
for i in stride(from: 0, to: samples.count, by: step) {
    apply(try d.push(samples: Array(samples[i..<min(i + step, samples.count)])))
}
apply(try d.flush())
print("stream: \(finalText) | text: \(try d.text())")

// 3. session
let snap = try d.snapshot(textContext: false)
let d2 = try StreamDecoder.resume(sampleRate: sr, configJson: nil, snapshotJson: snap, halfLifeS: nil)
_ = try d2.push(samples: samples)
_ = try d2.flush()
print("resumed: \(try d2.text())")
let priors = try priorsFromSnapshot(snapshotJson: snap, elapsedS: nil, halfLifeS: nil)
print("with priors: \(try decodePcmWithPriors(samples: samples, sampleRate: sr, configJson: nil, priorsJson: priors).text)")

let pack = try loadPack(bytes: try Data(contentsOf: URL(fileURLWithPath: args[3])))
print("pack \(pack.id) \(pack.table), loaded: \(try loadedPacks().map { $0.id })")

do {
    _ = try StreamDecoder(sampleRate: sr, configJson: "{\"bema\":8}")
} catch MorseError.Config(let msg) {
    print("config error: \(msg)")
}
```

Output (the second `meta` is the reset at `flush`):

```text
batch: PARIS CQ DE W1ABC K 19.912664 WPM ok
meta ok 20.689655 WPM 699.89874 Hz
meta no_signal 0.0 WPM 0.0 Hz
stream: PARIS CQ DE W1ABC K | text: PARIS CQ DE W1ABC K
resumed: PARIS CQ DE W1ABC K
with priors: PARIS CQ DE W1ABC K
pack ru cyrillic-ru, loaded: ["en", "ru"]
config error: unknown config key `bema`
```

On iOS, take samples from `AVAudioEngine` (an input-node tap gives
`AVAudioPCMBuffer`s; pass `Array(UnsafeBufferPointer(start:
buffer.floatChannelData![0], count: Int(buffer.frameLength)))` and the
format's `sampleRate`), and call `push` off the main thread.

## Functions

| Swift | Description |
|---|---|
| `version() -> String` | Library version, e.g. `"0.2.0"`. |
| `defaultConfigJson() -> String` | The default [configuration](json.md#configuration). |
| `decodePcm(samples: [Float], sampleRate: UInt32, configJson: String?) throws -> DecodeResult` | Batch-decodes mono samples (nominally -1..1) at `sampleRate` Hz (1000..384000): one carrier, the strongest keyed one. A `channels` setting other than `"all"` throws `Config` (use `decodePcmChannels`). |
| `decodePcmChannels(samples: [Float], sampleRate: UInt32, configJson: String?) throws -> [ChannelDecode]` | Multi-channel batch decode: every carrier `channels` selects (`"all"` by default, `"strongest"`, `{"top_n":{"n":N,"min_snr_db":dB}}`), strongest first; `[]` when none is found. Tone input only, no priors. |
| `decodePcmWithPriors(samples: [Float], sampleRate: UInt32, configJson: String?, priorsJson: String?) throws -> DecodeResult` | Batch decode with [priors](json.md#priors). |
| `decodeFile(path: String, configJson: String?) throws -> DecodeResult` | Batch-decodes a file read by the library: WAV audio, or a `.y4m` video through the video front end. |
| `priorsFromSnapshot(snapshotJson: String, elapsedS: Double?, halfLifeS: Double?) throws -> String` | Priors (JSON) a snapshot gives `elapsedS` seconds after it was taken (`nil`: by the wall clock), half-life `halfLifeS` (`nil`: 600 s). |
| `loadPack(bytes: Data) throws -> PackInfo` | Loads a language pack (`.mpk`); name its id in `packs`. Loading the same pack again is free; packs stay loaded for the life of the process. |
| `loadedPacks() throws -> [PackInfo]` | Every loaded pack, the built-in `en` first. |

Every function except `version()` and `defaultConfigJson()` throws.

## `class StreamDecoder`

| Swift | Description |
|---|---|
| `init(sampleRate: UInt32, configJson: String?) throws` | New decoder. `configJson` may include `pin_hz` to fix the carrier. A stream follows one carrier: a `channels` setting other than `"all"` throws `Config`. |
| `static func withPriors(sampleRate: UInt32, configJson: String?, priorsJson: String?) throws -> StreamDecoder` | Starts from priors. |
| `static func resume(sampleRate: UInt32, configJson: String?, snapshotJson: String, halfLifeS: Double?) throws -> StreamDecoder` | Continues a snapshot; beliefs fade with the time since it was taken (half-life `halfLifeS`, `nil`: 600 s). A snapshot from a newer library throws. |
| `push(samples: [Float]) throws -> [StreamEvent]` | Feeds samples (any chunk size); returns the events since the last call. |
| `flush() throws -> [StreamEvent]` | End of input: everything becomes final; the remaining events. Stream time continues. |
| `text() throws -> String` | Final text followed by the provisional segments. |
| `snapshot(textContext: Bool) throws -> String` | [Snapshot](json.md#session-snapshot) JSON; `false` leaves the decoded characters out. |
| `sampleRate() throws -> UInt32` | Hz. |

The methods throw only `MorseError.Internal` (see [Errors](#errors)).

The object is freed when its last reference goes away. It is thread-safe
(calls lock a mutex and run one at a time); feed it from one audio thread
so that stream time is meaningful.

## Types

- `struct DecodeResult`: `text: String`, `raw: [String]`, `carrierHz:
  Float?`, `wpm: Float?`, `snrDb: Float?`, `timingMisfit: Float?`,
  `status: String` (`"ok"`, `"no_signal"`, `"low_confidence"`), `json:
  String` (the full [result](json.md#decode-result), with `segments`,
  `tokens`, `warnings`).
- `enum StreamEvent`: `.partial(seg: UInt64, text: String, raw: String,
  startS: Double, endS: Double)`, `.revise(seg:text:raw:)`,
  `.final(seg:text:raw:)`, `.meta(status: String, carrierHz: Float?, wpm:
  Float?, snrDb: Float?)`, `.code(token: TokenInfo)` (a final word
  recognised by the code packs, with `codes`), and `.other(json: String)`
  for event kinds added later. Host contract as in
  [json.md](json.md#host-contract-and-guarantees).
- `struct TokenInfo`: `text`, `startS`, `endS`, `pack`, `kind`,
  `meaning`, `value: String?` ([token](json.md#decode-result)).
- `struct ChannelDecode`: `id: UInt32` (0 = strongest), `freqHz`,
  `snrDb`, `freqLoHz`, `freqHiHz` (the drift track's range), `result:
  DecodeResult` ([multi-channel result](json.md#multi-channel-result)).
- `struct PackInfo`: `id`, `name`, `lang`, `table`.

## Errors

- `MorseError.Config(msg:)`: invalid configuration, priors, snapshot or
  pack, or a sample rate outside 1000..384000 Hz.
- `MorseError.Io(msg:)`: `decodeFile` could not read the file, or it is
  not a supported file.
- `MorseError.Internal(msg:)`: a panic inside the decoder, caught on
  the Rust side (`internal error (panic): ...`); it never aborts the app.
  A stream whose call panicked is poisoned: every later call on it throws
  `Internal` ("stream is unusable after an internal error (panic); create
  a new one").

## Kotlin on Android

The same interface, generated with `--language kotlin` into package
`uniffi.morse_uniffi` (`uniffi/morse_uniffi/morse_uniffi.kt`). Add JNA's
Android AAR (`net.java.dev.jna:jna:<version>@aar`) and put
`libmorse_uniffi.so` for each ABI into `jniLibs/` (for example with
`cargo ndk -t arm64-v8a -t armeabi-v7a build --profile mobile -p morse-uniffi`).

| Kotlin | Notes |
|---|---|
| `decodePcm(samples: List<Float>, sampleRate: UInt, configJson: String?): DecodeResult` | Sample rates are `UInt` (`8000u`). |
| `decodePcmChannels(samples, sampleRate, configJson): List<ChannelDecode>` | As in Swift. |
| `decodePcmWithPriors(samples, sampleRate, configJson, priorsJson)`, `decodeFile(path, configJson)`, `priorsFromSnapshot(snapshotJson, elapsedS, halfLifeS)`, `loadPack(bytes: ByteArray)`, `loadedPacks()`, `version()`, `defaultConfigJson()` | As in Swift. |
| `StreamDecoder(sampleRate: UInt, configJson: String?)`, `StreamDecoder.withPriors(...)`, `StreamDecoder.resume(...)` | Constructors. The object is `AutoCloseable`: `use { }` or `close()` frees it at once. |
| `push(samples: List<Float>): List<StreamEvent>`, `flush()`, `text()`, `snapshot(textContext)`, `sampleRate()` | As in Swift. |
| `sealed class StreamEvent`: `Partial(seg: ULong, text, raw, startS, endS)`, `Revise`, `Final`, `Meta`, `Code(token: TokenInfo)`, `Other(json)` | |
| `MorseException.Config(msg)`, `MorseException.Io(msg)`, `MorseException.Internal(msg)` | `Config` and `Io` for invalid input; `Internal` for a caught panic (the stream is then poisoned, as in Swift). The functions are annotated `@Throws(MorseException::class)`. |

```kotlin
import uniffi.morse_uniffi.*

val d = StreamDecoder(48000u, null)
d.push(chunk).forEach { if (it is StreamEvent.Final) out.append(it.text) }
d.flush()
val snap = d.snapshot(true)
d.close()
```

The JVM project (`bindings/jvm`) compiles and tests this generated Kotlin
on the desktop; it has not been run on a device.
