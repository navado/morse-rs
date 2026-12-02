# Notes for coding agents

Read only the part that matches your task.

## Integrating morse-rs into another project

1. `README.md`: what it decodes, accuracy limits, quick start.
2. `bindings/README.md`: which binding to pick. Then the one for your
   language:
   - Rust: depend on `crates/morse-decoder` (`decode_pcm`, `StreamDecoder`); see
     the library section of `README.md` and `docs/architecture.md`.
   - C / C++: `bindings/c/README.md` (`include/morse.h`, `libmorse`).
   - Python: `bindings/python/README.md` (`morse_rs`).
   - Browser / Node: `bindings/wasm/README.md` (ES module, `morse.d.ts`).
   - Kotlin / Java: `bindings/jvm/README.md` (`rs.morse.MorseRs`).
   - Swift / Kotlin (Android): `bindings/uniffi/README.md`.
3. Command line and pipes: `docs/cli.md`.
4. Streaming contract (`partial` / `revise` / `final` / `meta` events, chunk
   sizes, latency) and session snapshots: `docs/architecture.md`, sections
   Streaming and Session state.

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
