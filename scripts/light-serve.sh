#!/bin/sh
# Serve the light-link pages (web/light) and their relay on
# http://127.0.0.1:${1:-8081}.
# For a phone: `tailscale serve --bg 8081` (or any https reverse proxy), then
# open the link (or QR code) shown on camera.html; it is https, so the
# phone's torch and camera work. On this computer open
# http://127.0.0.1:8081/camera.html.
# Build the decoder first: scripts/build-wasm.sh
exec python3 "$(dirname "$0")/light-serve.py" "${1:-8081}"
