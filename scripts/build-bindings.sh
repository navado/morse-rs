#!/bin/sh
# Build (and with --test, test) the host bindings.
#
#   scripts/build-bindings.sh [--test] [c] [python] [wasm] [uniffi]   (default: all)
#
# Needs: cargo; cc (C test); for python a Python with `maturin` (and pytest,
# numpy for --test), taken from $PYTHON or `python3`; for wasm a cargo whose
# toolchain has wasm32-unknown-unknown ($WASM_CARGO, else $CARGO, else `cargo`) and node
# for --test; cbindgen on PATH to regenerate bindings/c/include/morse.h
# (otherwise the committed header is kept).
#
# Outputs:
#   target/release/libmorse.{a,dylib,so} + bindings/c/include/morse.h
#   target/wheels/morse_rs-*.whl
#   bindings/wasm/morse.wasm (lite profile) and target/.../release/morse_wasm.wasm
#   bindings/uniffi/out/{python,swift,kotlin}/ (gitignored)
set -e
cd "$(dirname "$0")/.."
ROOT=$(pwd)

TEST=0
TARGETS=""
for a in "$@"; do
  case "$a" in
    --test) TEST=1 ;;
    c|python|wasm|uniffi) TARGETS="$TARGETS $a" ;;
    *) echo "unknown argument: $a" >&2; exit 2 ;;
  esac
done
[ -n "$TARGETS" ] || TARGETS="c python wasm uniffi"
PYTHON=${PYTHON:-python3}
WASM_CARGO=${WASM_CARGO:-${CARGO:-cargo}}

case "$(uname)" in Darwin) DYLIB=dylib ;; *) DYLIB=so ;; esac

FIX="$ROOT/target/binding-fixtures"
fixtures() {
  [ -f "$FIX/fixtures.json" ] || cargo run -q -p morse-bind --features fixtures --example fixtures -- "$FIX"
  export MORSE_FIXTURES="$FIX"
}

size() { wc -c < "$1" | tr -d ' '; }

build_c() {
  echo "== C ABI (morse-ffi)"
  if command -v cbindgen >/dev/null 2>&1; then
    cbindgen --config bindings/c/cbindgen.toml --crate morse-ffi --output bindings/c/include/morse.h bindings/c
  else
    echo "cbindgen not found: keeping bindings/c/include/morse.h"
  fi
  cargo build --release -p morse-ffi
  ls -l target/release/libmorse.a "target/release/libmorse.$DYLIB"
  if [ $TEST = 1 ]; then cargo test --release -p morse-ffi -- --nocapture; fi
}

build_python() {
  echo "== Python (morse_rs)"
  "$PYTHON" -m maturin build --release -m bindings/python/Cargo.toml -i "$PYTHON" -o target/wheels
  if [ $TEST = 1 ]; then
    fixtures
    WHEEL=$(ls -t target/wheels/morse_rs-*.whl | head -1)
    "$PYTHON" -m pip install -q --force-reinstall --no-deps "$WHEEL"
    "$PYTHON" -m pytest -q -s -p no:cacheprovider bindings/python/tests
  fi
}

build_wasm() {
  echo "== WASM (morse-wasm, release and lite)"
  "$WASM_CARGO" build --release --target wasm32-unknown-unknown -p morse-wasm
  "$WASM_CARGO" build --profile lite --target wasm32-unknown-unknown -p morse-wasm
  W=target/wasm32-unknown-unknown
  cp "$W/lite/morse_wasm.wasm" bindings/wasm/morse.wasm
  for p in release lite; do
    echo "$p: $(size $W/$p/morse_wasm.wasm) bytes, gzip -9 $(gzip -9c $W/$p/morse_wasm.wasm | wc -c | tr -d ' ') bytes"
  done
  if [ $TEST = 1 ]; then
    fixtures
    node --test bindings/wasm/test/morse.test.mjs
  fi
}

build_uniffi() {
  echo "== UniFFI (morse-uniffi: Swift, Kotlin, Python)"
  cargo build --release -p morse-uniffi
  cargo build --release -p morse-uniffi --features cli --bin uniffi-bindgen
  LIB="target/release/libmorse_uniffi.$DYLIB"
  for lang in swift kotlin python; do
    target/release/uniffi-bindgen generate --library "$LIB" --language $lang --no-format --out-dir bindings/uniffi/out/$lang
  done
  cp "$LIB" bindings/uniffi/out/python/
  ls -l "$LIB" target/release/libmorse_uniffi.a
  if [ $TEST = 1 ]; then
    fixtures
    MORSE_UNIFFI_PY="$ROOT/bindings/uniffi/out/python" "$PYTHON" -m pytest -q -s -p no:cacheprovider bindings/uniffi/tests
    # The smoke test links the static library with the macOS toolchain (a
    # Linux swiftc needs other link flags and Foundation), so macOS only.
    if [ "$(uname)" != Darwin ]; then
      echo "not macOS: Swift smoke test skipped"
    elif command -v swiftc >/dev/null 2>&1; then
      O=bindings/uniffi/out
      mkdir -p $O/swift-smoke
      swiftc -O -module-name SmokeApp -Xcc -fmodule-map-file=$O/swift/morse_uniffiFFI.modulemap -I $O/swift \
        $O/swift/morse_uniffi.swift bindings/uniffi/tests/swift/main.swift target/release/libmorse_uniffi.a -o $O/swift-smoke/smoke
      $O/swift-smoke/smoke "$FIX/paris_20wpm_clean.f32" 8000
    else
      echo "swiftc not found: Swift smoke test skipped"
    fi
  fi
}

for t in $TARGETS; do "build_$t"; done
