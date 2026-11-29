#!/usr/bin/env bash
# Run all criterion benchmarks and print a one-line summary per benchmark.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo bench --workspace --bench synth --bench metrics --bench decode -- "$@" 2>&1 | tee target/bench.log | grep -E "^[a-z_0-9]+ +time:|^[a-z_0-9]+$|time:" || true
