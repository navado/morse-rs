#!/bin/sh
# Serve the light-link pages (tools/light) and their relay on http://127.0.0.1:8081.
# For the phone: `tailscale serve --bg 8081`, then open the link (or QR code)
# shown on camera.html; it is https, so the phone's torch and camera work.
# On this computer open http://127.0.0.1:8081/camera.html.
# Build the decoder first: scripts/build-wasm.sh, then copy
# target/wasm32-unknown-unknown/release/morse_wasm.wasm to tools/light/morse.wasm.
exec python3 "$(dirname "$0")/light-serve.py" 8081
