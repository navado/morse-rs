# Web test setups

Browser pages and tools built on the WebAssembly build of the decoder
(`crates/morse-wasm`). They are test and demo setups, not part of the
library: everything runs locally in the browser, and nothing is uploaded.

Build the decoder once (copies `morse.wasm` into every page that needs it):

```sh
rustup target add wasm32-unknown-unknown
scripts/build-wasm.sh
```

Pages that use the camera or microphone need a secure context: `localhost`
/ `127.0.0.1` over plain http works on the same computer; a phone needs https
(for example `tailscale serve`, or any reverse proxy with a certificate).

| Directory | What it is | How to run |
|---|---|---|
| [`playground/`](playground/) | The "Try it" panel of the design doc as a standalone page: straight key, iambic paddles, typed text or a WAV file go through a simulated receiver (tone + noise at a chosen SNR) into the streaming decoder. | `python3 -m http.server 8082 -d web/playground`, open http://127.0.0.1:8082/ |
| [`light/`](light/) | Light link: `send.html` keys Morse with the screen or the phone torch, `camera.html` decodes a blinking light from the webcam (finds the lamp, tracks it, decodes live). `scripts/light-serve.py` serves the pages plus a small relay so the receiver can drive and measure the sender. | `scripts/light-serve.sh` (port 8081) or `python3 scripts/light-serve.py 8083`, open `/camera.html`. See [the light link relay](#light-link-relay). |
| [`live/`](live/) | Live capture: microphone (and optionally the camera) into a live session with a 30 s ring and background re-decode in Web Workers. `test/live.test.mjs` runs it headless with a synthetic microphone and camera. | `python3 -m http.server 8084 -d web/live`, open http://127.0.0.1:8084/ |
| [`band-live/`](band-live/) | Chrome extension (Manifest V3) that adds a band view to WebSDR pages: every CW carrier in the passband gets its own pinned stream decoder. See its README. | `chrome://extensions` → Developer mode → Load unpacked → `web/band-live` |
| [`rig/`](rig/) | Light-rig recorder for a phone: keys Morse with the screen or torch, films the reflection, saves WebM clips with a timing log (real-world test data for the video decoder). | `scripts/rig-serve.sh` (port 8080 on 127.0.0.1, for USB port forwarding) |
| [`websdr/`](websdr/) | Capture scripts for public WebSDR receivers: `tap.js` is injected before the page loads and records 8 kHz WAV clips with a JSON sidecar (dial frequency, mode, filter, start time); `drain.js` saves them from a manual browser-automation session. Clips go to `data/websdr/` (git-ignored) and are scored against RBN spots with `morse-real`. | `node scripts/websdr-capture.mjs --url URL --freqs 7010,7012.5 --seconds 60` (headless Chromium via playwright-core). See [docs/evaluation.md](../docs/evaluation.md#real-radio-websdr-and-kiwisdr) |

## Light link relay

Unlike the other pages, the light link sends data off the page: the relay
(`scripts/light-serve.py`) passes messages between `camera.html` and
`send.html`. No audio or video goes through it, but these do:

- the plan of every run: the message text (or a WAV's decoded text) and its
  key timing;
- the time of every switch of the lamp;
- the phone's browser user agent (first 120 characters);
- the decoded result summaries the receiver sends back.

All of it goes through the relay on this computer. With `tailscale serve`
it also crosses the tailnet to and from the phone (encrypted by Tailscale).
The relay keeps messages in memory only and writes nothing to disk. Anyone
who has the session link can join the session: the id is 16 random letters.

The relay answers only to `127.0.0.1:<port>`, `localhost:<port>` and the
machine's Tailscale name (add others, comma-separated, in
`LIGHT_ALLOWED_HOSTS`), refuses requests whose `Origin` is another site,
lists no directories, and limits sessions (32), listeners per session (8) and
listeners in all (64).

On the phone, `send.html` ignores the receiver's commands (except Stop) until
**Arm** is tapped; only a tap opens the camera for the torch. Remote flashes
and gaps must be at least 30 ms. Screen flashes the receiver asks for are
kept under 3 a second (photosensitivity) unless Screen was selected when Arm
was tapped. A Morse message at 12 WPM flashes the screen about 5 times a
second, so arm the screen only when nobody nearby is sensitive to flashing
light. The torch has no rate limit, and the calibration pattern stays under it.

## Headless tests

The automated browser test uses `playwright-core` with Chromium and fake
media devices; it never opens a real camera or microphone, and picks a free
port in 8085–8089 (`LIVE_TEST_PORT` to choose):

```sh
npm install --no-save playwright-core && npx playwright-core install chromium
scripts/build-wasm.sh
node web/live/test/live.test.mjs      # PLAYWRIGHT_CORE=/path/to/playwright-core to override
```

The wasm binding itself (ES module wrapper, `bindings/wasm`) is tested in
Node: `scripts/build-bindings.sh --test wasm`.

## Third-party code

`light/qrcode.js` is the QR code generator by Kazuhiko Arase (MIT licence,
header kept in the file). Everything else here is part of morse-rs (MIT).
