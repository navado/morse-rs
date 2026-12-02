#!/bin/sh
# Build the release artefacts for this machine into dist/ and print their
# SHA-256 checksums:
#
#   morse-rs-<ver>-<target>[-<variant>].tar.gz
#                                    the `morse` CLI with README, LICENSE,
#                                    THIRD_PARTY.md, LICENSE-packs and
#                                    SOURCES-packs.md (.zip on Windows)
#   morse-rs-c-<ver>-<target>.tar.gz libmorse (static + shared), include/morse.h,
#                                    examples/decode.c, README-c.md, licences
#   morse-rs-wasm-<ver>.tar.gz       morse.wasm (lite build), morse-full.wasm
#                                    (release build), morse.js, morse.d.ts,
#                                    package.json, README-wasm.md, licences
#   morse_rs-<ver>-cp39-abi3-*.whl   Python wheel (abi3, CPython >= 3.9)
#   morse-rs-jvm-<ver>-<target>.jar  JVM library (Kotlin/Java) with the native
#                                    library for <target>; needs JNA and the
#                                    Kotlin standard library on the class path
#   SHA256SUMS                       checksums of everything above
#
#   scripts/build-release.sh [cli] [c] [wasm] [python] [jvm]   (default: all;
#                                    jvm is skipped when no JDK is found)
#
# Environment:
#   CARGO        cargo to use (default `cargo`)
#   WASM_CARGO   cargo whose toolchain has wasm32-unknown-unknown (default $CARGO);
#                set RUSTUP_HOME / CARGO_HOME as that toolchain needs
#   PYTHON       Python with maturin (default python3)
#   JAVA_HOME    JDK 17 or newer for jvm (else java on PATH)
#   TARGET       Rust target triple for cli and c (default: the host)
#   FEATURES     extra cargo features for the CLI, e.g. `capture` (microphone;
#                on Linux the binary then needs libasound.so.2 at run time)
#   VARIANT      suffix for the CLI archive name, e.g. `capture`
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
[ -n "$WHAT" ] || WHAT="cli c wasm python jvm"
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
  N=morse-rs-$VER-$TARGET${VARIANT:+-$VARIANT}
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

build_jvm() {
  echo "== JVM library ($TARGET)"
  # (macOS has a /usr/bin/java stub that fails when no JDK is installed)
  if [ -z "$JAVA_HOME" ] && ! java -version >/dev/null 2>&1; then
    echo "no JDK found (set JAVA_HOME): JVM jar skipped"
    return 0
  fi
  T=""
  [ "$TARGET" != "$HOST" ] && T="-Pmorse.target=$TARGET"
  # shellcheck disable=SC2086
  bindings/jvm/gradlew -p bindings/jvm --console=plain --no-daemon -Pmorse.cargo="$CARGO" $T :morse-rs:jar
  cp "bindings/jvm/morse-rs/build/libs/morse-rs-$VER.jar" "$DIST/morse-rs-jvm-$VER-$TARGET.jar"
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
