#!/bin/sh
# Build the WASM decoder into the live capture page (tools/live).
# Serve tools/live over http (not on 8081) and open index.html; headless
# test: node tools/live/test/live.test.mjs (fake microphone and camera).
set -e
cd "$(dirname "$0")/.."
cargo build --release --target wasm32-unknown-unknown -p morse-wasm
cp target/wasm32-unknown-unknown/release/morse_wasm.wasm tools/live/morse.wasm
ls -l tools/live/morse.wasm
