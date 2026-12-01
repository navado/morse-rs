# Web pages

The browser pages in [`web/`](../web/) use the WebAssembly build of the
decoder. Build it with `scripts/build-wasm.sh` (rustup target
`wasm32-unknown-unknown`). How to serve each page is in
[web/README.md](../web/README.md). Everything runs in the browser, and no
audio or video leaves it. The light link's relay is the one exception for
data other than media; see below.

## Playground

`web/playground/`: a simulated receiver. Key with the mouse or Space, use
iambic paddles, type text, or load a WAV file. The tone gets noise at the
SNR you pick, and the streaming decoder shows partial (underlined) and final
text with the received envelope.

![Playground](media/playground.webp)

[Video (16 s)](media/playground.mp4)

## Light link

`web/light/`:

- `send.html` turns a phone's screen or torch into a keyer;
- `camera.html` decodes the light from a webcam. It finds the light by its
  keying pattern (green box), follows it, corrects automatic exposure, and
  shows the frame-rate ceiling (the highest speed the camera can resolve).

`scripts/light-serve.py` serves both pages with a small relay, so the
receiver can drive and time the sender.

What the relay carries: no audio or video, but the plan of every run (the
message text and its key timing), the timing of every switch, the phone's
browser user agent (first 120 characters) and the decoded result summaries.
They go from page to page through the relay on this computer, and with
`tailscale serve` they also cross the tailnet to and from the phone
(encrypted by Tailscale). The relay keeps them in memory only. Anyone who
knows the session id (16 random letters in the link) can join the session.

The relay answers only to its own names (`127.0.0.1:<port>`,
`localhost:<port>`, the Tailscale name, and any listed in
`LIGHT_ALLOWED_HOSTS`), refuses requests whose `Origin` is another site, and
limits sessions and listeners.

`send.html` does nothing on the receiver's commands until **Arm** is tapped
on the phone, and only that tap opens the camera for the torch. Remote
flashes and gaps are at least 30 ms. For photosensitivity, screen flashes
the receiver asks for are kept under 3 a second unless Screen was selected
when Arm was tapped: Morse at usual speeds flashes the whole screen 5 to 10
times a second, so only arm the screen when nobody nearby is sensitive to
flashing light. (The calibration pattern stays under that limit.)

![Camera page](media/light-camera.webp)

[Video (24 s)](media/light-camera.mp4) · [GIF](media/light-camera.gif)

## Live capture

`web/live/`: the microphone, and optionally the camera, go into a live
session in Web Workers. It keeps a 30 s ring and re-decodes the window in
the background when the decoder locks or the light is found. Yellow text can
still change; white text is final.

![Live capture](media/live.webp)

[Video (20 s)](media/live.mp4)

## Band view

`web/band-live/`: a Chrome extension for WebSDR pages. Every CW carrier in
the passband gets its own pinned stream decoder. Rows are sorted by RF
frequency. The screenshot shows the extension's scripts on
`web/band-live/mock-websdr.html`, a local page that plays four synthetic
stations through Web Audio the way a WebSDR does.

![Band view](media/band-view.webp)

[Video (26 s)](media/band-view.mp4)

## Light rig

`web/rig/`: a phone page that keys a lamp (screen or torch), films its
reflection and saves WebM clips with an exact timing log. It records
real-world test data for the video decoder.

![Light rig](media/rig.webp)

[Video (8 s)](media/rig.mp4)

## How the screenshots and videos were made

```sh
scripts/build-wasm.sh
node scripts/capture-media.mjs /tmp/raw   # headless Chromium, ports 8082-8089 (CAPTURE_STATIC_PORT, CAPTURE_RELAY_PORT)
scripts/encode-media.sh /tmp/raw          # webp + mp4 + GIF into docs/media
```

`capture-media.mjs` replaces `getUserMedia` and `enumerateDevices` before
any page script runs:

- the camera is a canvas with a phone whose torch blinks Morse;
- the microphone is a WebAudio oscillator keyed with the same schedule.

No real camera or microphone is opened. Chromium also runs with
`--use-fake-device-for-media-stream --use-fake-ui-for-media-stream`.
`docs/media/video-demo.mp4` is a synthetic light video made by `morse-synth`
(`morse decode docs/media/video-demo.mp4` prints `CQ TEST`).
