#!/bin/sh
# Build the release artefacts for this machine into dist/ and print their
# SHA-256 checksums:
#
#   morse-rs-<ver>-<target>.tar.gz   the `morse` CLI (+ README, LICENSE, pack licences)
#                                    (.zip on Windows)
#   morse-rs-c-<ver>-<target>.tar.gz libmorse (static + shared) and include/morse.h
#   morse-rs-wasm-<ver>.tar.gz       morse.wasm (release), morse-lite.wasm, JS wrapper, d.ts
#   morse_rs-<ver>-*.whl             Python wheel (abi3, CPython >= 3.9)
#   SHA256SUMS
#
#   scripts/build-release.sh [cli] [c] [wasm] [python]   (default: all)
#
# Environment:
#   CARGO        cargo to use (default `cargo`)
#   WASM_CARGO   cargo whose toolchain has wasm32-unknown-unknown (default $CARGO);
#                set RUSTUP_HOME / CARGO_HOME as that toolchain needs
#   PYTHON       Python with maturin (default python3)
#   TARGET       Rust target triple for cli and c (default: the host)
#   FEATURES     extra cargo features for the CLI, e.g. `capture` (microphone)
set -e
cd "$(dirname "$0")/.."
ROOT=$(pwd)
CARGO=${CARGO:-cargo}
WASM_CARGO=${WASM_CARGO:-$CARGO}
PYTHON=${PYTHON:-python3}
HOST=$(rustc -vV 2>/dev/null | sed -n 's/^host: //p')
TARGET=${TARGET:-$HOST}
VER=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
DIST=$ROOT/dist
WHAT="$*"
[ -n "$WHAT" ] || WHAT="cli c wasm python"
mkdir -p "$DIST"

TFLAG=""
OUTDIR=target/release
if [ "$TARGET" != "$HOST" ]; then TFLAG="--target $TARGET"; OUTDIR=target/$TARGET/release; fi
case "$TARGET" in
  *windows*) EXE=.exe ;;
  *) EXE= ;;
esac

pack() { # pack NAME DIR : NAME.tar.gz (or .zip on Windows) of DIR's contents
  if [ -n "$EXE" ] && command -v 7z >/dev/null 2>&1; then
    (cd "$2/.." && 7z a -tzip -bd "$DIST/$1.zip" "$(basename "$2")" >/dev/null)
  elif [ -n "$EXE" ]; then
    (cd "$2/.." && zip -qr "$DIST/$1.zip" "$(basename "$2")")
  else
    tar -C "$2/.." -czf "$DIST/$1.tar.gz" "$(basename "$2")"
  fi
}

notices() { # notices DIR
  cp README.md LICENSE THIRD_PARTY.md "$1/"
}

build_cli() {
  echo "== CLI ($TARGET)"
  F=""
  [ -n "$FEATURES" ] && F="--features $FEATURES"
  # shellcheck disable=SC2086
  "$CARGO" build --release --locked -p morse-cli $TFLAG $F
  N=morse-rs-$VER-$TARGET
  S=$DIST/stage/$N
  rm -rf "$S" && mkdir -p "$S"
  cp "$OUTDIR/morse$EXE" "$S/"
  notices "$S"
  # the CLI bundles the language packs: their licences travel with it
  cp packs/LICENSE "$S/LICENSE-packs"
  cp packs/SOURCES.md "$S/SOURCES-packs.md"
  pack "$N" "$S"
  "$S/morse$EXE" --version
}

build_c() {
  echo "== C library ($TARGET)"
  # shellcheck disable=SC2086
  "$CARGO" build --release --locked -p morse-ffi $TFLAG
  N=morse-rs-c-$VER-$TARGET
  S=$DIST/stage/$N
  rm -rf "$S" && mkdir -p "$S/lib" "$S/include" "$S/examples"
  for f in libmorse.a libmorse.dylib libmorse.so morse.dll morse.dll.lib morse.lib; do
    [ -f "$OUTDIR/$f" ] && cp "$OUTDIR/$f" "$S/lib/"
  done
  cp bindings/c/include/morse.h "$S/include/"
  cp bindings/c/examples/decode.c "$S/examples/"
  cp bindings/c/README.md "$S/README-c.md"
  notices "$S"
  pack "$N" "$S"
}

build_wasm() {
  echo "== WebAssembly"
  "$WASM_CARGO" build --release --locked --target wasm32-unknown-unknown -p morse-wasm
  "$WASM_CARGO" build --profile lite --locked --target wasm32-unknown-unknown -p morse-wasm
  N=morse-rs-wasm-$VER
  S=$DIST/stage/$N
  rm -rf "$S" && mkdir -p "$S"
  cp target/wasm32-unknown-unknown/lite/morse_wasm.wasm "$S/morse.wasm"
  cp target/wasm32-unknown-unknown/release/morse_wasm.wasm "$S/morse-full.wasm"
  cp bindings/wasm/morse.js bindings/wasm/morse.d.ts bindings/wasm/package.json "$S/"
  cp bindings/wasm/README.md "$S/README-wasm.md"
  notices "$S"
  tar -C "$S/.." -czf "$DIST/$N.tar.gz" "$N"
}

build_python() {
  echo "== Python wheel"
  "$PYTHON" -m maturin build --release --locked -m bindings/python/Cargo.toml -i "$PYTHON" -o "$DIST"
}

for w in $WHAT; do "build_$w"; done
rm -rf "$DIST/stage"

cd "$DIST"
rm -f SHA256SUMS
if command -v sha256sum >/dev/null 2>&1; then SUM="sha256sum"; else SUM="shasum -a 256"; fi
for f in *; do
  [ "$f" = SHA256SUMS ] || $SUM "$f"
done > SHA256SUMS
echo "== dist/"
ls -l
cat SHA256SUMS
