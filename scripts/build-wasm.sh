#!/bin/sh
# Build the decoder for WebAssembly (C ABI, no wasm-bindgen) and copy it to
# every page that loads it: web/light, web/live, web/band-live,
# web/playground and the Try-it panel of docs/design (morse.wasm next to
# each page; git-ignored).
#
#   scripts/build-wasm.sh          release build -> web/*/morse.wasm, docs/design/morse.wasm
#   scripts/build-wasm.sh --lite   also the size-optimised lite build ->
#                                  bindings/wasm/morse.wasm
#
# Needs a Rust toolchain with the wasm32-unknown-unknown target
# (`rustup target add wasm32-unknown-unknown`). To use another cargo (e.g. a
# separate rustup install when the system cargo has no wasm32 target), set
# CARGO, plus RUSTUP_HOME / CARGO_HOME as that install needs:
#   RUSTUP_HOME=/path/rustup CARGO_HOME=/path/cargo CARGO=/path/cargo/bin/cargo scripts/build-wasm.sh
set -e
cd "$(dirname "$0")/.."
CARGO=${CARGO:-cargo}
T=wasm32-unknown-unknown
LITE=0
for a in "$@"; do
  case "$a" in
    --lite) LITE=1 ;;
    *) echo "unknown argument: $a" >&2; exit 2 ;;
  esac
done

"$CARGO" build --release --target $T -p morse-wasm
W=target/$T/release/morse_wasm.wasm
for d in web/light web/live web/band-live web/playground docs/design; do
  cp "$W" "$d/morse.wasm"
done
echo "release: $(wc -c < "$W" | tr -d ' ') bytes -> web/{light,live,band-live,playground}/morse.wasm, docs/design/morse.wasm"

if [ $LITE = 1 ]; then
  "$CARGO" build --profile lite --target $T -p morse-wasm
  cp target/$T/lite/morse_wasm.wasm bindings/wasm/morse.wasm
  echo "lite: $(wc -c < bindings/wasm/morse.wasm | tr -d ' ') bytes -> bindings/wasm/morse.wasm"
fi
