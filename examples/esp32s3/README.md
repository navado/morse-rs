# morse-rs on ESP32-S3

Firmware that runs the morse-rs decoders on the chip and reports speed and
memory. It runs three parts in order:

1. **Audio**: an embedded 25 s clip (8 kHz, 20 WPM, 12 dB SNR, rendered by
   `morse-synth` at build time) goes to the stream decoder in 20 ms chunks,
   with and without the neural stage.
2. **Video benchmark**: 160x120 grey frames of a keyed light are drawn on the
   chip and fed to the live session, at 15 fps / 8 WPM and 25 fps / 15 WPM.
   No camera is needed.
3. **Camera** (`--features camera`): the board camera's grey 160x120 frames
   go to the live session and the decoded text is logged as it changes.

Needs an ESP32-S3 with 8 MB PSRAM (N8R8 / N16R8 modules, Seeed XIAO ESP32S3
Sense, ESP32-S3-EYE). The audio decoder uses about 1 MB. The live video
session uses about 2 MB: 32-cell grid, 15 s window, 4 kHz tone. A light
blinking at 0.6 x fps WPM or slower can be read (15 WPM at 25 fps).

Video assumes a fixed camera: the light is found once and then read from the
same spot. Camera shake and several lights at once are not handled here.

## Build and flash

One-time setup (Espressif Rust toolchain and tools):

```sh
cargo install espup ldproxy espflash
espup install --targets esp32s3
. ~/export-esp.sh          # every new shell
```

ESP-IDF needs `cmake`, `ninja` and Python 3. The first build downloads
ESP-IDF (about 2 GB) and the `espressif/esp32-camera` component. Build from
this directory with the default target directory: ESP-IDF finds
`sdkconfig.defaults` and the component settings through it.

```sh
cd examples/esp32s3
cargo run --release                       # benchmarks only
cargo run --release --features camera     # then live camera, XIAO ESP32S3 Sense pins
cargo run --release --features s3eye      # then live camera, ESP32-S3-EYE pins
```

For another camera board, edit `PINS` in `src/camera.rs`.

## Output

- `audio, history 10 s: 25.0 s in … s = …x real time, worst 20 ms chunk … ms, peak heap ~… KB`
  and the decoded text. Above 1x real time it keeps up with live audio. The
  worst chunk is the longest pause a live input buffer must cover.
- `video 15 fps, 8 WPM: … decoder busy …% of real time, mean … ms/frame (budget …), worst frame … ms, peak heap ~… KB`
  and the decoded text. Below 100 % busy it keeps up with the camera. The
  worst frame is a light search. In camera mode that search runs in a
  background thread, so frames keep flowing while it works.
- Camera mode logs `light at [x, y, w, h] (Bright|Dark)` when it finds the
  light, `text: …` as the text changes, and the frame rate every 10 s.

Espressif's QEMU (9.0) does not emulate the S3's PSRAM, so the firmware
cannot be checked in the emulator.
