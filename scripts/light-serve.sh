#!/bin/sh
# Serve the light-link pages (tools/light) on http://127.0.0.1:8081.
# Phone (Android, USB debugging on) + desktop Chrome: chrome://inspect ->
# Port forwarding -> 8081 -> 127.0.0.1:8081, then on the phone open
# http://127.0.0.1:8081/send.html (127.0.0.1 counts as a secure page, so the
# torch works). On the computer open http://127.0.0.1:8081/camera.html.
# Build the decoder first: scripts/build-wasm.sh, then copy
# target/wasm32-unknown-unknown/release/morse_wasm.wasm to tools/light/morse.wasm.
cd "$(dirname "$0")/../tools/light" && exec python3 -m http.server 8081 --bind 127.0.0.1
