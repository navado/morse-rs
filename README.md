# morse

Morse decoder for audio and video files and live streams. Rust core, design in
[`docs/design/morse-decoder-architecture.html`](docs/design/morse-decoder-architecture.html).

## Crates

| Crate | Purpose |
|---|---|
| `morse-core` | Shared types, ITU code table, text encoder, timing model |
| `morse-synth` | Synthetic audio (WAV) and video (Y4M) with exact ground truth |
| `morse-decoder` | Batch decoder (M2): WAV in, ITU Latin text out; `morse` CLI |
| `morse-eval` | CER/WER and speed per condition for any decoder |

## Commands

```sh
cargo test --workspace
cargo run --release -p morse-synth -- --matrix datasets/m1-matrix.json --out out/m1
cargo run --release -p morse-eval  -- --data out/m1 --decoder m2 --filter kind=audio --out out/m1-m2.md
cargo run --release -p morse-decoder --bin morse -- decode out/m1/a-w20-s6-j0-r0.wav --json
./scripts/bench.sh            # add --quick for a short run
```

Held-out real recordings go in `data/heldout/` (git-ignored) and are never used for tuning.
