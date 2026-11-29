#!/bin/sh
# Serve the light-rig recorder on http://localhost:8080 for a phone.
# Phone (Android, USB debugging on) + desktop Chrome: chrome://inspect ->
# Port forwarding -> 8080 -> 127.0.0.1:8080, then open http://localhost:8080
# on the phone (localhost counts as a secure page, so the camera works).
cd "$(dirname "$0")/../tools/rig" && exec python3 -m http.server 8080 --bind 127.0.0.1
