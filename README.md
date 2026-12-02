# morse-rs

A Morse code decoder in Rust for audio, video and live input. It reads a WAV
file, a video of a blinking light or a microphone, finds the signal, learns
its speed, and returns the text with timings. It runs as a library, a
command line tool, a WebAssembly module for the browser, and Python, C,
Swift, Kotlin and Java bindings. Everything runs offline.

**Coding agents:** read [AGENTS.md](AGENTS.md) first; it lists the docs to read for integrating morse-rs (per language) and for changing its implementation.

![The light-link camera page decoding a blinking phone torch](docs/media/light-camera.gif)

*The camera page decoding a blinking lamp in the browser (headless capture:
the camera is a synthetic canvas). More in [docs/web.md](docs/web.md).*

## Features

| Area | What it does |
|---|---|
| Tone audio (M2–M4) | Finds the carrier, mixes it to baseband and detects marks with a hysteresis or soft (probabilistic) detector. A per-clip duration model and a beam search with a character prior read the elements. It handles fading, nearby interference, drift, impulse noise and hand-keyed jitter. |
| Multi-channel (M4) | Decodes every station in the passband, only the strongest, or the top N (`decode_pcm_channels`; in the bindings `decode_channels`, `decodeChannels`, `decodePcmChannels`, `morse_decode_pcm_channels`). Each channel has its own drift tracking. Stations 125 Hz apart decode cleanly. |
| Streaming (M3, M4) | Push PCM in chunks of any size and get `partial` / `revise` / `final` / `meta` events. A letter shows within about 10 ms of its letter gap closing (target 200 ms). One core of an Apple M-series laptop decodes minute-long clips at about 150–300× real time, fading included, and 20 s clips at 70–140× (CPU time, `examples/stream_speed`; the lower ends are with the machine heavily loaded by other work). |
| Keyboard taps (M5) | Decodes Morse keyed as key clicks, such as a laptop keyboard recorded by a microphone. A classifier routes each clip to the tone or the tap front end. |
| Video and light (M6) | Y4M input, or mp4/mov/mkv through `ffmpeg`. Finds the blinking light by its keying pattern, follows it, and corrects auto-exposure. Both polarities work. The picture and the soundtrack are decoded separately and the better result wins. |
| Alphabets and language packs (M7) | 17 tables: ITU Latin and its national extensions, Cyrillic (ru/uk/bg), Greek, Hebrew, Arabic, Persian, Japanese Wabun, Korean SKATS, American (railroad) Morse with its own timing, and the Chinese telegraph code. 14 language packs (table + trigram model, 37–233 KB). The alphabet is chosen per segment, so mixed traffic works. |
| Code packs (M11) | Q codes, CW abbreviations and prosigns, call signs (with ITU prefix to country), contest exchanges with cut numbers, maritime, aviation, Z codes and Russian Щ-codes. Complete codes score higher in the beam and are listed with their meaning (`--explain`). |
| Session state (M10) | Snapshot a decoder's learned carrier, speed, levels and alphabet beliefs and resume later. The format is versioned (JSON or CBOR) and migrated; manual priors and staleness decay are included. |
| Live capture (M9) | Microphone (and camera) on one clock, a 30 s ring and a background re-decode of the window, with audio/light fusion. Available as `morse listen` and a browser page. |
| Bindings (M8) | C ABI (`libmorse` + `morse.h`), Python (`morse_rs`, abi3 wheel), WebAssembly (dependency-free ES module + `.d.ts`, 1.2 MB lite build), UniFFI (Swift and Kotlin), JVM (Kotlin and Java jar with the native library inside). |
| Neural detector (M12) | A 4,273-parameter dilated 1-D CNN gives P(key down) per 4 ms frame. It is trained in pure Rust on synthetic audio only and is on by default in batch decoding. |

## Accuracy

All numbers are character error rate (CER) on **synthetic** data with exact
ground truth. The design targets are under 1 % CER at SNR ≥ 6 dB (jitter
≤ 15 %, alphabet known) and under 5 % from 0 to 6 dB. SNR is measured in a
500 Hz bandwidth.

The held-out rows are the mean over ten seeds (9001–9010) with a text set
written for the release review; the range over the seeds is in brackets.
Neither the seeds nor the texts were used in tuning. The synthetic signals
depend on the `rand` version; these figures were measured with rand 0.10 on
2 Dec 2026. Details, the commands and every per-cell table are in
[docs/evaluation.md](docs/evaluation.md).

| Condition | Result | Target |
|---|---|---|
| Clean to 12 dB, 5–60 WPM, no jitter (M2 acceptance) | 0.00 % | < 1 % ✔ |
| ≥ 6 dB, jitter ≤ 15 %, no fading (M4 matrix) | 0.52 % | < 1 % ✔ |
| Held-out set, all conditions ≥ 3 dB (batch / stream) | 5.00 % (4.65–5.36) / 5.22 % (4.85–5.58) | – |
| Held-out set, 0 dB (batch / stream) | 24.4 % (22.4–25.9) / 32.0 % (30.5–33.7) | < 5 % ✘ |
| Held-out random 5-character groups, ≥ 3 dB (batch) | 7.10 % (6.72–7.66) | – |
| Fading (QSB 15 dB, 0.5 Hz) at 12 dB | 30 % | < 1 % ✘ |
| Rayleigh fading at 12 dB, Doppler spread 0.1 / 0.5 / 2 Hz | 5.9 % / 14.8 % / 52.7 % | < 1 % ✘ |
| Rician fading (K 6 dB, 1 Hz) at 6 dB | 10.3 % | < 1 % ✘ |
| Receiver CW filter 250 / 500 Hz at 6 dB; AGC pumping at 12 dB | 0.02 % / 0.00 %; 1.12 % | < 1 % ✔ / ✘ (AGC) |
| Bug key, heavy and light weighting, 10 % speed drift (12 dB) | 0.20 %, 0.00 %, 0.00 %, 0.00 % | < 1 % ✔ |
| Jitter 25 % (held-out set) | 13.0 % (12.1–14.1) | reported only: dit/dah overlap makes < 1 % unreachable |
| Non-Morse input (noise, carriers, random telegraph, 45-baud OOK, filtered noise): characters per minute, batch / stream | 15.5 / 4.3 (all from 45-baud OOK: 140 / 37) | 0 ✘ |
| Keyboard taps: clean and 20 dB / 14 dB / 12 dB | 0–0.5 % / 1.4 % / 5.1 % (4–24 % on other matrix seeds) | < 1 % ✘ at 12 dB |
| Video, m6 matrix (160 cases) | 0.17 % | < 1 % ✔ |
| Video, M1 cases | 28.8 % | all failures are below 1.5 frames per dit (flagged as over the frame-rate limit) |
| 14 languages, alphabet locked, clean, 12 and 6 dB | 0.00 % | < 1 % ✔ |
| Every pack active at once, ≥ 12 dB / 6 dB | 0–3.7 % / up to 2.2 % | – |
| American Morse | 0.16 % | < 1 % ✔ |
| Streaming latency after the letter gap | median −70 ms, worst +10 ms | ≤ 200 ms ✔ |

On real recordings there is no transcript. 32 one-minute clips from a
contest weekend on a public WebSDR were compared with the Reverse Beacon
Network (RBN) spots of that day (`morse-real`; a check only, never tuned
on):

- 185 of the 1734 RBN calls spotted in the clips' passbands within ±5 min
  were decoded (10.7 %; a loose figure, since the RBN list includes
  stations too weak to hear on this receiver);
- 260 call-shaped tokens we decoded (8.1 per minute) match no RBN spot that
  day: misreadings or merged exchanges;
- 366 of 626 call-shaped tokens (58.5 %) match a call RBN spotted that day
  on any frequency, where a random one-character change of a real call
  still matches 15.6 % of the time.

Real-device latency on
phones and webcams has not been measured; every capture path is tested with
synthetic or loopback input.

## Quick start

Every command below runs in order from a fresh clone.

### Install

From source (Rust 1.88 or newer):

```sh
git clone https://github.com/navado/morse-rs && cd morse-rs
cargo install --locked --path crates/morse-cli                     # the `morse` command
cargo install --locked --path crates/morse-cli --features capture  # with microphone input (Linux: libasound2-dev)
```

Or download a binary from the [releases page](https://github.com/navado/morse-rs/releases):
`morse-rs-<version>-<target>.tar.gz` (Linux and macOS, x86_64 and aarch64)
or `.zip` (Windows). Check it against `SHA256SUMS`. The archive holds `morse`,
this README and the licences. The Linux binaries have no microphone input
and need only glibc; the `morse-rs-<version>-<target>-capture.tar.gz`
variants add `morse listen` from the microphone and need the ALSA runtime
library `libasound.so.2` (package `libasound2` or `alsa-lib`). The macOS
and Windows binaries always include microphone input.

### Make test signals

The generator writes WAV files with a known text (from the clone):

```sh
cargo run --release -p morse-synth -- --text "CQ CQ DE DL1ABC DL1ABC K" --wav cq.wav --wpm 22 --snr 12
cargo run --release -p morse-synth -- --text "ПРИВЕТ МИР" --table cyrillic-ru --wav ru.wav --snr 12
cargo run --release -p morse-synth -- --text "QRZ? DE OK1RR 5NN 14 TU" --wav q.wav --wpm 22 --snr 12
cargo run --release -p morse-synth -- --text "TEST DE DL1ABC K" --wav next.wav --wpm 22 --snr 12 --seed 2
```

### Decode

```console
$ morse decode cq.wav
CQ CQ DE DL1ABC DL1ABC K

$ morse decode --json cq.wav            # carrier, speed, SNR, segments, raw elements
$ morse decode docs/media/video-demo.mp4   # a blinking light; needs ffmpeg on PATH (or MORSE_FFMPEG)
CQ TEST
$ morse decode --packs ru ru.wav
ПРИВЕТ МИР
$ morse decode --codes ham --explain q.wav
QRZ? DE OK1RR 5NN 14 TU
   0.50s  QRZ?       q-question   Who is calling me?
   3.89s  DE         procedure    From (this is)
   4.87s  OK1RR      callsign     Call sign: Czech Republic (prefix OK1)
   8.69s  5NN        report       Signal report 599 (cut numbers, as sent)
  10.43s  14         number       Contest number (serial or zone; cut digits read as digits)
  12.50s  TU         abbreviation Thank you
```

### Stream and listen

```console
$ morse stream cq.wav                   # one JSON event per line on stdout, final text on stderr
{"carrier_hz":701.1202392578125,"kind":"meta","snr_db":12.373626708984375,"status":"low_confidence","t":0.7,"wpm":7.5471696853637695}
...
{"end_s":1.0999999999999999,"kind":"partial","raw":"-.-.","seg":0,"start_s":0.503,"t":1.2,"text":"C"}
...
$ morse stream --snapshot station.json cq.wav       # save what it learned
$ morse stream --resume station.json next.wav       # start warm
$ morse listen --wav cq.wav --realtime  # a file through the live path, paced in real time
[    1.20] partial  C
...
[    3.78] redecode Audio Lock 0.00-3.76 s: CQ C
...
[   14.91] final    CQ CQ DE DL1ABC DL1ABC K
$ morse listen                          # the microphone (needs a `capture` build)
$ morse packs list                      # language and code packs
```

### Pipes

`morse encode` writes Morse audio or video to stdout; `-` makes `decode` and
`stream` read stdin (WAV, Y4M, or raw PCM with `--raw`):

```console
$ morse encode "CQ DE W1AW" | aplay                        # or: | play -t wav -, | ffplay -nodisp -
$ morse encode "TEST DE W1AW" | morse decode -
TEST DE W1AW
$ morse encode --video "SOS" | ffmpeg -i - sos.mp4         # a flashing light, Y4M
$ arecord -q -t raw -f S16_LE -r 8000 | morse stream --raw -
$ ffmpeg -f v4l2 -i /dev/video0 -pix_fmt gray -f yuv4mpegpipe - | morse stream -
```

Device examples for ALSA, PulseAudio/PipeWire, macOS and WSL are in
[docs/cli.md](docs/cli.md#pipes-and-devices).

Every subcommand and option is listed in [docs/cli.md](docs/cli.md).

### From Kotlin or Java

With a JDK 17 or newer (the Gradle wrapper fetches Gradle and Kotlin):

```sh
bindings/jvm/gradlew -p bindings/jvm :examples:java:run --args="cq.wav"     # or :examples:kotlin:run
```

It decodes the file in batch, then streams it in 20 ms chunks and prints
each event ([bindings/jvm](bindings/jvm/README.md)).

## Library use

**Rust** (`crates/morse-decoder`; runnable as `cargo run --release -p morse-decoder --example quickstart -- cq.wav`):

```rust
use std::path::Path;
use morse_decoder::{decode_file, read_wav, DecoderConfig, StreamConfig, StreamDecoder, StreamEvent};

let r = decode_file(Path::new("clip.wav"), &DecoderConfig::default())?;
println!("{} at {:?} WPM", r.text, r.wpm);

let pcm = read_wav(Path::new("clip.wav"))?;
let mut s = StreamDecoder::new(pcm.sr, StreamConfig::default());
for chunk in pcm.samples.chunks(160) {
    s.push(chunk);
    for ev in s.poll() {
        if let StreamEvent::Final { text, .. } = ev { print!("{text}"); }
    }
}
s.flush();
```

**Python** (`bindings/python`, `pip install` the wheel from the releases page or build with maturin):

```python
import morse_rs

r = morse_rs.decode_file("clip.wav")
print(r["text"], r["wpm"], r["status"])

d = morse_rs.StreamDecoder(48000)
for chunk in chunks:                 # numpy float32/int16 arrays or lists
    for ev in d.push(chunk):         # dicts: partial / revise / final / meta
        ...
    print(d.text)
d.flush()
```

**C** (`bindings/c`, `libmorse` + `include/morse.h`):

```c
#include "morse.h"

char *json = morse_decode_file("clip.wav", "{\"beam\":16}");
if (json) { puts(json); morse_string_free(json); } else fprintf(stderr, "%s\n", morse_last_error());

MorseStream *s = morse_stream_new(48000, NULL);
morse_stream_push(s, samples, n);
char *events = morse_stream_poll(s);   /* JSON array */
morse_string_free(events);
morse_stream_free(s);
```

**JavaScript / WebAssembly** (`bindings/wasm`, browser or Node ≥ 18):

```js
import { MorseDecoder } from "./morse.js";

const md = await MorseDecoder.load();              // ./morse.wasm next to morse.js
const r = md.decodePcm(float32Samples, 8000);
const s = md.stream(48000);
for (const ev of s.push(chunk)) { /* partial / revise / final / meta */ }
el.textContent = s.text;
```

**Kotlin / Java** (`bindings/jvm`, the release jar plus JNA and kotlin-stdlib, or `./gradlew :morse-rs:jar`):

```java
import rs.morse.*;

DecodeResult r = MorseRs.decodeFile("clip.wav");
System.out.println(r.getText() + " " + r.getWpm());

try (MorseStream s = new MorseStream(48000)) {
    for (StreamEvent e : s.push(samples)) {         // float[]
        if (e instanceof StreamEvent.Final f) System.out.print(f.getText());
    }
    s.flush();
}
```

Swift and Kotlin on phones: [bindings/uniffi](bindings/uniffi/README.md);
JVM details: [bindings/jvm](bindings/jvm/README.md). All bindings take the
same JSON configuration ([bindings/README.md](bindings/README.md)).

API reference for every interface (methods, parameters, call sequences,
JSON schemas): [docs/api/](docs/api/README.md).

## Web pages

| Page | |
|---|---|
| [Playground](web/playground/): key, paddle or type Morse into a simulated receiver | ![playground](docs/media/playground.webp) |
| [Light link](web/light/): webcam decoder for a blinking light, and a phone keyer | ![camera](docs/media/light-camera.webp) |
| [Live capture](web/live/): microphone and camera, 30 s window, background re-decode | ![live](docs/media/live.webp) |
| [Band view](web/band-live/): Chrome extension decoding every station on a WebSDR page | ![band view](docs/media/band-view.webp) |

Videos: [light link](docs/media/light-camera.mp4), [live capture](docs/media/live.mp4),
[band view](docs/media/band-view.mp4), [playground](docs/media/playground.mp4),
[light rig](docs/media/rig.mp4), [CLI decoding a synthetic light video](docs/media/video-demo.mp4).
To build and serve them, see [web/README.md](web/README.md).

## Repository layout

```
crates/     morse-core (tables, timing), morse-synth (generator), morse-decoder (library),
            morse-eval (metrics and evaluation tools), morse-wasm (wasm exports), morse-cli (`morse`)
bindings/   core (shared JSON layer), c, python, wasm (JS wrapper), uniffi, jvm (Gradle: Kotlin/Java)
web/        browser test setups and demos (playground, light, live, band-live, rig, websdr)
packs/      language packs (.mpk), code pack sources, corpus sources
datasets/   condition matrices and the synthetic test corpus
scripts/    build, release, media, corpus and serving scripts
docs/       architecture, CLI, evaluation, web, media, milestone plans
```

## Documentation

- [docs/README.md](docs/README.md): index
- [docs/api/](docs/api/README.md): API reference (Rust, C, Python, JavaScript, JVM, Swift, JSON)
- [docs/architecture.md](docs/architecture.md), with the full design in
  [docs/design/morse-decoder-architecture.html](docs/design/morse-decoder-architecture.html)
- [docs/cli.md](docs/cli.md), [docs/evaluation.md](docs/evaluation.md), [docs/web.md](docs/web.md)
- [CONTRIBUTING.md](CONTRIBUTING.md), [CHANGELOG.md](CHANGELOG.md), [SECURITY.md](SECURITY.md)

## Licence

The code is under the [MIT licence](LICENSE). Some data files are under other
licences:

- **Language packs.** `de`, `es` and `sv` are trained only on public-domain
  books and are MIT. The other eleven (`ar bg el fa he ja ko pl ru uk zh`) are
  trained in part on Wikipedia text and are distributed under **CC BY-SA 4.0**
  with attribution ([packs/LICENSE](packs/LICENSE),
  [packs/SOURCES.md](packs/SOURCES.md)). This also applies to the non-English
  held-out texts in `datasets/m7-heldout.json`.
- **Chinese telegraph code.** `zh.mpk` contains the mapping from the Unicode
  Unihan database (Unicode License v3).
- **CLI binary.** The library crates contain no packs. The `morse` CLI bundles
  all of them, so CLI binaries ship with `LICENSE-packs`.
- **Dependencies.** All third-party Rust dependencies are under permissive
  licences: [THIRD_PARTY.md](THIRD_PARTY.md).
