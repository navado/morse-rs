# Kotlin and Java on the JVM (`rs.morse`)

A jar with a hand-written facade (`rs.morse.MorseRs`, `rs.morse.MorseStream`)
over the UniFFI bindings, and the native library inside. The facade is
callable from Java (static methods, `int`/`long` instead of unsigned
types, `AutoCloseable`) and Kotlin. Kotlin on Android uses the generated
UniFFI API directly: see [swift.md](swift.md#kotlin-on-android).

## Setup

- JDK 17 or newer.
- Run-time dependencies: JNA (`net.java.dev.jna:jna`, 5.19.1 tested) and
  the Kotlin standard library (`org.jetbrains.kotlin:kotlin-stdlib`).
- The jar: the release asset `morse-rs-jvm-<version>.jar` (all five
  desktop platforms) or one per platform, or build it:

```sh
cd bindings/jvm
./gradlew :morse-rs:jar        # morse-rs/build/libs/morse-rs-<version>.jar (host native library inside)
```

```kotlin
// build.gradle.kts
dependencies {
    implementation(files("libs/morse-rs-0.1.0.jar"))
    implementation("net.java.dev.jna:jna:5.19.1")
    implementation("org.jetbrains.kotlin:kotlin-stdlib:2.4.21")
}
```

JNA extracts the native library from the jar on first use; no
`-Djna.library.path` is needed. Packaging and build details:
[bindings/jvm/README.md](../../bindings/jvm/README.md).

## Typical call sequence

1. Optional, once per process: `MorseRs.loadPack(Path.of("packs/ru.mpk"))`.
2. Batch: `MorseRs.decodeFile(path)` or `MorseRs.decodePcm(samples, sampleRate)`;
   several stations in one recording: `MorseRs.decodeChannels(samples, sampleRate)`.
3. Stream: `new MorseStream(sampleRate)` in try-with-resources (`use {}`
   in Kotlin); `push(chunk)` returns that chunk's events; `flush()` at
   the end; `text()` is what to show.
4. Session: `snapshot()` (JSON string), store it, later
   `MorseStream.resume(sampleRate, null, snapshot)`; or
   `MorseRs.priorsFromSnapshot(snapshot)` for `decodePcmWithPriors`.

### Java

Verified by compiling it with `javac` against the built jar and its
dependencies and running it on the synthetic fixture
`paris_20wpm_clean.wav` (arguments: the WAV file and `packs/ru.mpk`):

```java
package rs.morse.examples;

import java.nio.file.Path;
import java.util.List;
import rs.morse.*;

public final class ApiDoc {
    public static void main(String[] args) {
        String path = args[0];                                   // a WAV file
        try {
            // 1. batch
            DecodeResult r = MorseRs.decodeFile(path, "{\"beam\":16}");
            System.out.println("batch: " + r.getText() + " " + r.getWpm() + " WPM " + r.getStatus());

            // 2. streaming, 20 ms chunks
            Wav wav = MorseRs.readWav(path);
            float[] x = wav.getSamples();
            int sr = wav.getSampleRate();
            String snapshot;
            try (MorseStream s = new MorseStream(sr)) {
                StringBuilder fin = new StringBuilder();
                for (int i = 0; i < x.length; i += sr / 50) {
                    collect(s.push(x, i, Math.min(sr / 50, x.length - i)), fin);
                }
                collect(s.flush(), fin);
                System.out.println("stream: " + fin + " | text: " + s.text());
                // 3. session
                snapshot = s.snapshot(false);
            }
            try (MorseStream s2 = MorseStream.resume(sr, null, snapshot, 600.0)) {
                s2.push(x);
                s2.flush();
                System.out.println("resumed: " + s2.text());
            }
            String priors = MorseRs.priorsFromSnapshot(snapshot);
            System.out.println("with priors: " + MorseRs.decodePcmWithPriors(x, sr, null, priors).getText());

            PackInfo ru = MorseRs.loadPack(Path.of(args[1]));     // packs/ru.mpk
            System.out.println("pack " + ru.getId() + " " + ru.getTable());
            MorseRs.decodePcm(x, sr, "{\"bema\":8}");
        } catch (MorseException e) {
            System.out.println("error (" + e.getKind() + "): " + e.getMessage());
        }
    }

    static void collect(List<StreamEvent> events, StringBuilder fin) {
        for (StreamEvent e : events) {
            if (e instanceof StreamEvent.Final f) fin.append(f.getText());
        }
    }
}
```

Output:

```text
batch: PARIS CQ DE W1ABC K 19.912664 WPM ok
stream: PARIS CQ DE W1ABC K | text: PARIS CQ DE W1ABC K
resumed: PARIS CQ DE W1ABC K
with priors: PARIS CQ DE W1ABC K
pack ru cyrillic-ru
error (CONFIG): unknown config key `bema`
```

### Kotlin

Verified by building it inside the `examples:kotlin` Gradle project and
running it with the same arguments:

```kotlin
package rs.morse.examples

import java.nio.file.Paths
import rs.morse.MorseException
import rs.morse.MorseRs
import rs.morse.MorseStream
import rs.morse.StreamEvent

fun apiDoc(path: String, packPath: String) {
    // 1. batch
    val r = MorseRs.decodeFile(path, """{"beam":16}""")
    println("batch: ${r.text} ${r.wpm} WPM ${r.status}")

    // 2. streaming: 20 ms chunks; keep final text + provisional segments
    val wav = MorseRs.readWav(path)
    val sr = wav.sampleRate
    val finalText = StringBuilder()
    val provisional = sortedMapOf<Long, String>()
    fun apply(events: List<StreamEvent>) = events.forEach { e ->
        when (e) {
            is StreamEvent.Partial -> provisional[e.seg] = e.text
            is StreamEvent.Revise -> if (e.text.isEmpty()) provisional.remove(e.seg) else provisional[e.seg] = e.text
            is StreamEvent.Final -> { provisional.remove(e.seg); finalText.append(e.text) }
            is StreamEvent.Meta -> println("meta ${e.status} ${e.wpm} WPM ${e.carrierHz} Hz")
            is StreamEvent.Code -> println("code ${e.token.text}: ${e.token.meaning}")  // with "codes"
            is StreamEvent.Other -> {}                          // event kinds added later, as JSON
        }
    }
    val snapshot = MorseStream(sr).use { s ->
        for (i in wav.samples.indices step sr / 50) apply(s.push(wav.samples, i, minOf(sr / 50, wav.samples.size - i)))
        apply(s.flush())
        println("stream: $finalText | text: ${s.text()}")
        s.snapshot(textContext = false)                         // 3. session
    }
    MorseStream.resume(sr, null, snapshot).use { s2 ->
        s2.push(wav.samples)
        s2.flush()
        println("resumed: ${s2.text()}")
    }
    val priors = MorseRs.priorsFromSnapshot(snapshot)
    println("with priors: ${MorseRs.decodePcmWithPriors(wav.samples, sr, null, priors).text}")

    MorseRs.loadPack(Paths.get(packPath))
    println(MorseRs.loadedPacks().map { it.id })
    try {
        MorseRs.decodePcm(wav.samples, sr, """{"bema":8}""")
    } catch (e: MorseException) {
        println("error (${e.kind}): ${e.message}")
    }
}

fun main(args: Array<String>) = apiDoc(args[0], args[1])
```

Output:

```text
batch: PARIS CQ DE W1ABC K 19.912664 WPM ok
meta ok 20.689655 WPM 699.89874 Hz
meta no_signal null WPM null Hz
stream: PARIS CQ DE W1ABC K | text: PARIS CQ DE W1ABC K
resumed: PARIS CQ DE W1ABC K
with priors: PARIS CQ DE W1ABC K
[en, ru]
error (CONFIG): unknown config key `bema`
```

`bindings/jvm/examples/{java,kotlin}` hold runnable examples that print
every event (`./gradlew :examples:java:run --args="clip.wav"`).

## `object MorseRs` (static from Java)

Configurations and priors are JSON object strings
([configuration](json.md#configuration), [priors](json.md#priors));
`null` means defaults or no priors.

| Method | Description |
|---|---|
| `String version()` | Library version, e.g. `"0.1.0"`. |
| `String defaultConfigJson()` | The default configuration. |
| `DecodeResult decodePcm(float[] samples, int sampleRate[, String configJson])` | Batch-decodes mono samples (nominally -1..1) at `sampleRate` Hz (1000..384000): one carrier, the strongest keyed one. NaN and infinite samples count as 0. A `channels` setting other than `"all"` is a `CONFIG` error (use `decodeChannels`). |
| `List<ChannelDecode> decodeChannels(float[] samples, int sampleRate[, String configJson])` | Multi-channel batch decode: every carrier `channels` selects (`"all"` by default, `"strongest"`, `{"top_n":{"n":N,"min_snr_db":dB}}`), strongest first; empty when none is found. Tone input only, no priors. |
| `DecodeResult decodePcmWithPriors(float[] samples, int sampleRate[, String configJson[, String priorsJson]])` | Batch decode with [priors](json.md#priors) (`wpm`, `carrier_hz`, `alphabet`, `packs`, `codes`, `polarity`, `front_end`, `weight`; e.g. from `priorsFromSnapshot`). |
| `DecodeResult decodeFile(String path \| Path path[, String configJson])` | Batch-decodes a file read by the native library: WAV (integer or float, any channel count), or a `.y4m` video through the video front end. |
| `DecodeResult decodeWav(String path \| Path path[, String configJson])` | The same call as `decodeFile` (WAV or `.y4m`), under its older name. |
| `String priorsFromSnapshot(String snapshotJson[, Double elapsedS[, Double halfLifeS]])` | Priors (JSON) a snapshot gives `elapsedS` seconds after it was taken (`null`: by the wall clock), half-life `halfLifeS` (`null`: 600 s). |
| `PackInfo loadPack(byte[] bytes)`, `PackInfo loadPack(Path path)` | Loads a language pack (`.mpk`); name its id in `packs`. Loading the same pack again is free; packs stay loaded for the life of the process. |
| `List<PackInfo> loadedPacks()` | Every loaded pack, the built-in `en` first. |
| `Wav readWav(String path \| Path path)` | Reads a WAV file in Kotlin (PCM 8/16/24/32-bit, IEEE float 32/64-bit) to mono floats; channels are averaged. Errors are `MorseException` with kind `IO`. |

## `class MorseStream : AutoCloseable`

| Member | Description |
|---|---|
| `new MorseStream(int sampleRate[, String configJson])` | New decoder at `sampleRate` Hz. `configJson` may include `pin_hz` to fix the carrier. A stream follows one carrier: a `channels` setting other than `"all"` is a `CONFIG` error. |
| `static MorseStream withPriors(int sampleRate[, String configJson[, String priorsJson]])` | Starts from priors. |
| `static MorseStream resume(int sampleRate, String configJson, String snapshotJson[, Double halfLifeS])` | Continues a snapshot; beliefs fade with the time since it was taken (half-life `halfLifeS`, `null`: 600 s). |
| `List<StreamEvent> push(float[] samples)` | Feeds samples; returns the events since the last call. |
| `List<StreamEvent> push(float[] samples, int offset, int length)` | Feeds a slice (no copy of the rest); `IndexOutOfBoundsException` for a bad range. |
| `List<StreamEvent> flush()` | End of input: everything becomes final; the remaining events. Stream time continues. |
| `String text()` | Final text followed by the provisional segments. |
| `String snapshot([boolean textContext])` | [Snapshot](json.md#session-snapshot) JSON; `false` leaves the decoded characters out. |
| `int sampleRate()` | Hz. |
| `void close()` | Frees the native decoder; closing twice is allowed. Any later call throws `IllegalStateException`. An unclosed stream is freed when garbage-collected. |

Thread safety: calls on one stream are serialised by the native side, so
a stream may be shared between threads, but feed it from one audio thread
so that stream time is meaningful. `MorseRs` methods are thread-safe.

A call that hits a panic inside the native decoder throws
`MorseException` with kind `INTERNAL` and poisons the stream: every later
call on it throws `INTERNAL` too ("stream is unusable after an internal
error (panic); create a new one"). Close it and open a new one.

## Types

- `DecodeResult`: `getText()`, `getRaw()` (`List<String>`),
  `getCarrierHz()`, `getWpm()`, `getSnrDb()`, `getTimingMisfit()`
  (`Float`, `null` when unknown), `getStatus()` (`"ok"`, `"no_signal"`,
  `"low_confidence"`), `getJson()` (the full [result](json.md#decode-result)
  as JSON, with `segments`, `tokens` and `warnings`).
- `StreamEvent` (sealed class) with `getKind()` (`Kind.PARTIAL`, `REVISE`,
  `FINAL`, `META`, `CODE`, `OTHER`) for `switch`:
  `Partial(long seg, String text, String raw, double startS, double endS)`,
  `Revise(long seg, String text, String raw)`,
  `Final(long seg, String text, String raw)`,
  `Meta(String status, Float carrierHz, Float wpm, Float snrDb)`,
  `Code(TokenInfo token)` (a final word recognised by the code packs,
  with `codes`), and `Other(String json)` for event kinds added later.
  Host contract as in [json.md](json.md#host-contract-and-guarantees).
- `TokenInfo`: `getText()`, `getStartS()`, `getEndS()`, `getPack()`,
  `getKind()` (e.g. `"callsign"`), `getMeaning()`, `getValue()` (`null`
  when there is none).
- `ChannelDecode`: `getId()` (0 = strongest), `getFreqHz()`, `getSnrDb()`,
  `getFreqLoHz()`, `getFreqHiHz()` (the drift track's range),
  `getResult()` (a `DecodeResult`); see
  [multi-channel result](json.md#multi-channel-result).
- `PackInfo`: `getId()`, `getName()`, `getLang()`, `getTable()`.
- `Wav`: `getSamples()` (`float[]`), `getSampleRate()`, `getDurationS()`.

## Errors

- `MorseException` (unchecked) with `getKind()`:
  - `CONFIG`: invalid configuration, priors, snapshot, pack, or a sample
    rate outside 1000..384000 Hz;
  - `IO`: a file could not be read or is not a supported file;
  - `INTERNAL`: a panic inside the native decoder, caught; a stream
    that reported it is unusable.
- `IllegalArgumentException`: a negative sample rate.
- `IllegalStateException`: a call on a closed stream.

## Generated API

The generated UniFFI Kotlin is also on the class path, package
`uniffi.morse_uniffi`, with unsigned types (`UInt` sample rates, `ULong`
segment ids) and `MorseException.Config` / `.Io` / `.Internal`; it is the API described
in [swift.md](swift.md#kotlin-on-android). Java cannot call methods that
take unsigned types; use the facade.
