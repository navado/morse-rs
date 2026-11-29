#!/bin/sh
# Build the decoder for WebAssembly (C ABI, no wasm-bindgen).
# Needs a rustup toolchain with the wasm32-unknown-unknown target.
set -e
cargo build --release --target wasm32-unknown-unknown -p morse-wasm
ls -l target/wasm32-unknown-unknown/release/morse_wasm.wasm
