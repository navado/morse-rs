# Notes for coding agents

Read only the part that matches your task.

## Integrating morse-rs into another project

1. `README.md`: what it decodes, accuracy limits, quick start.
2. `docs/api/README.md`: which interface to pick, shared concepts, call
   sequences. Then the page for your language:
   - Rust (`crates/morse-decoder`): `docs/api/rust.md`.
   - C / C++ (`include/morse.h`, `libmorse`): `docs/api/c.md`.
   - Python (`morse_rs`): `docs/api/python.md`.
   - Browser / Node (`morse.js`): `docs/api/javascript.md`.
   - Kotlin / Java (`rs.morse.MorseRs`): `docs/api/jvm.md`.
   - Swift / Kotlin (Android), UniFFI: `docs/api/swift.md`.
   - Config keys, results, events, snapshots: `docs/api/json.md`.
   Build and packaging: `bindings/<lang>/README.md`.
3. Command line and pipes: `docs/cli.md`.

## Changing the implementation

1. `docs/architecture.md`: pipeline stages, crates and where each stage lives.
2. `CONTRIBUTING.md`: build and test commands, and the rules for accuracy
   changes (measure on tuning seeds 1000–1999, report on fresh seeds
   9001–9010, never tune on report seeds or real recordings).
3. `docs/evaluation.md`: datasets, matrices and how to run `morse-eval`.
4. `docs/design/morse-decoder-architecture.html`: the full design record and
   milestone results; `docs/plans/` has the plan behind each milestone.
5. Real-radio checks (WebSDR/KiwiSDR capture, RBN scoring with
   `morse-real`): `docs/evaluation.md`, section "Real radio: WebSDR and
   KiwiSDR".

Before committing: `cargo fmt --all --check`,
`cargo clippy --workspace --all-targets --locked -- -D warnings`,
`cargo test --workspace --release --locked --exclude morse-py`, and
`scripts/build-bindings.sh --test` if you touched `bindings/`.
