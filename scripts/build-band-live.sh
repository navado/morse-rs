#!/bin/sh
# Build the WASM decoder into the WebSDR band-view extension (tools/band-live).
# Then in Chrome: chrome://extensions -> Developer mode -> Load unpacked -> tools/band-live
set -e
cd "$(dirname "$0")/.."
cargo build --release --target wasm32-unknown-unknown -p morse-wasm
cp target/wasm32-unknown-unknown/release/morse_wasm.wasm tools/band-live/morse.wasm
ls -l tools/band-live/morse.wasm
