# JVM: Kotlin and Java (`morse-rs` jar)

A JVM library over the UniFFI interface of `bindings/uniffi`: the Kotlin
code uniffi-bindgen generates from `libmorse_uniffi`, a small hand-written
facade that Java can call too, and the native library inside the jar.
Gradle build (Kotlin DSL) with the wrapper committed.

## Requirements

- JDK 17 or newer (the build and the tests use 21 in CI). The Gradle
  wrapper downloads Gradle 9.9.3 and the Kotlin compiler.
- cargo: the build compiles `morse-uniffi` (release profile) and its
  `uniffi-bindgen`.
- At run time: JNA (`net.java.dev.jna:jna`, 5.19.1 here) and the Kotlin
  standard library (`org.jetbrains.kotlin:kotlin-stdlib`, 2.4.21 here) on
  the class path. Gradle and Maven users get both from the dependency
  declarations; with the release jars, add them yourself.

## Build and test

```sh
cd bindings/jvm
./gradlew :morse-rs:jar        # morse-rs/build/libs/morse-rs-<ver>.jar
./gradlew :morse-rs:test       # JUnit 5, Kotlin and Java tests
# or, from the repository root, tests and both examples:
scripts/build-bindings.sh --test jvm
```

The `morse-rs` project runs `cargo build --release --locked -p morse-uniffi
--features cli --lib --bin uniffi-bindgen`, then `uniffi-bindgen generate
--library ... --language kotlin` into `morse-rs/build/generated/uniffi/`
(nothing generated is committed), and compiles that with the facade in
`morse-rs/src/main/kotlin/rs/morse/`.

Properties: `-Pmorse.target=<rust triple>` builds the native library for
another target (the generator still runs on the host; the toolchain needs
that target installed), `-Pmorse.cargo=<path>` picks the cargo executable.
`CARGO_TARGET_DIR` is honoured. The tests read the shared fixtures from
`$MORSE_FIXTURES`, else `target/binding-fixtures` (written by cargo when
missing).

## Kotlin

```kotlin
import rs.morse.MorseRs
import rs.morse.MorseStream
import rs.morse.StreamEvent

val r = MorseRs.decodeWav("clip.wav")                  // or decodePcm(floats, sampleRate, configJson)
println("${r.text} ${r.wpm} ${r.status}")

val wav = MorseRs.readWav("clip.wav")                  // mono floats + sample rate
MorseStream(wav.sampleRate, """{"beam":16}""").use { s ->
    val chunk = wav.sampleRate / 50                    // 20 ms
    for (i in wav.samples.indices step chunk) {
        for (e in s.push(wav.samples, i, minOf(chunk, wav.samples.size - i))) {
            if (e is StreamEvent.Final) print(e.text)
        }
    }
    s.flush()
    val snap = s.snapshot()                            // store; later MorseStream.resume(sr, null, snap)
}

MorseRs.loadPack(java.nio.file.Paths.get("packs/ru.mpk"))
MorseRs.decodePcm(samples, 8000, """{"packs":["en","ru"]}""")
```

## Java

```java
import rs.morse.*;

DecodeResult r = MorseRs.decodeWav("clip.wav");
System.out.println(r.getText() + " " + r.getWpm() + " " + r.getStatus());

Wav wav = MorseRs.readWav("clip.wav");
try (MorseStream s = new MorseStream(wav.getSampleRate())) {
    for (StreamEvent e : s.push(wav.getSamples())) {
        if (e instanceof StreamEvent.Final f) System.out.print(f.getText());
    }
    s.flush();
} catch (MorseException e) {
    System.err.println(e.getKind() + ": " + e.getMessage());   // CONFIG, IO or INTERNAL
}
```

## API

`rs.morse.MorseRs` (static from Java): `version()`, `defaultConfigJson()`,
`decodePcm(float[], int sampleRate[, configJson])`,
`decodePcmWithPriors(...)`, `decodeWav(path[, configJson])` (path as
`String` or `Path`), `priorsFromSnapshot(snapshot[, elapsedS[,
halfLifeS]])`, `loadPack(byte[] | Path)`, `loadedPacks()` and
`readWav(path)` (PCM 8/16/24/32-bit or float WAV to mono floats; channels
are averaged).

`rs.morse.MorseStream` (`AutoCloseable`): `new MorseStream(sampleRate[,
configJson])`, `MorseStream.withPriors(...)`, `MorseStream.resume(sampleRate,
configJson, snapshot[, halfLifeS])`; `push(float[])`, `push(float[], offset,
length)`, `flush()`, `text()`, `snapshot([textContext])`, `sampleRate()`,
`close()`. Calls after `close()` throw `IllegalStateException`; an unclosed
stream is freed by the garbage collector.

`StreamEvent` is a sealed class (`Partial`, `Revise`, `Final`, `Meta`,
`Other`) with a `kind` enum for `switch`; segment ids are `long`. The host
contract is the same as in the other bindings (see the KDoc of
`StreamEvent`).

Sample rates and lengths are `int` and segment ids `long`: the generated
UniFFI Kotlin uses `UInt`/`ULong`, whose methods Java cannot call. A
negative sample rate raises `IllegalArgumentException`; rates outside
1000..384000 Hz, invalid configs, snapshots and packs raise
`MorseException` (unchecked) with kind `CONFIG`, unreadable files kind
`IO`, and a caught panic in the native code kind `INTERNAL`. NaN and
infinite samples count as 0. The generated API is also on the class path
(package `uniffi.morse_uniffi`) for Kotlin code that wants it.

## Examples

```sh
cd bindings/jvm
./gradlew :examples:kotlin:run --args="/path/to/clip.wav"
./gradlew :examples:java:run --args="/path/to/clip.wav '{\"beam\":16}'"
```

Both decode the file in batch, then stream it in 20 ms chunks and print
each `partial` / `revise` / `final` / `meta` event with its stream time,
then the stream text (the same steps as `bindings/c/examples/decode.c`).
Relative paths are taken from the directory `gradlew` was started in.
`./gradlew :examples:java:installDist` writes a start script to
`examples/java/build/install/java/bin/`.

## How the native library is packaged

The jar holds the library under JNA's resource prefix for the platform it
was built on, for example `darwin-aarch64/libmorse_uniffi.dylib`,
`darwin-x86-64/libmorse_uniffi.dylib`, `linux-x86-64/libmorse_uniffi.so`,
`linux-aarch64/libmorse_uniffi.so` or `win32-x86-64/morse_uniffi.dll`. The
generated code loads `morse_uniffi` through JNA, which looks on
`jna.library.path` and the system paths first and then extracts the copy
from the class path into a temporary file. No `-Djna.library.path` is
needed. To use another copy, set
`-Duniffi.component.morse_uniffi.libraryOverride=/path/to/lib`.

Releases attach one jar per platform (`morse-rs-jvm-<ver>-<target>.jar`)
and `morse-rs-jvm-<ver>.jar` with the libraries of all five platforms
(Linux x86_64 and aarch64, macOS x86_64 and arm64, Windows x86_64). Linux
libraries are built on Ubuntu 22.04 (glibc 2.35).

The jar carries `META-INF/LICENSE` and `META-INF/THIRD_PARTY.md`. JNA is
dual-licensed Apache-2.0 / LGPL-2.1-or-later, the Kotlin standard library
is Apache-2.0; neither is bundled in the jar.

## Android

The generated Kotlin is the same code Android apps use with JNA's Android
AAR (`net.java.dev.jna:jna:<ver>@aar`) and `libmorse_uniffi.so` per ABI in
`jniLibs/` (see `bindings/uniffi/README.md`). This build does not produce
an AAR or Android libraries. The facade uses only `java.nio` (Android API
26 and later) but has not been tried on Android.

## Not done

- No Maven Central (or other registry) publishing yet: the jars are
  release assets. Publishing would need a group id under a verified
  namespace, signing and a POM listing JNA and kotlin-stdlib.
- CI runs the tests on Linux x86_64 and macOS arm64. The other jars
  (Linux aarch64, macOS x86_64, Windows x86_64) are only built, in the
  release workflow; the Windows build of the Gradle project is not tested.
