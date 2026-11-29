# morse

Morse decoder for audio and video files and live streams. Rust core, design in
[`docs/design/morse-decoder-architecture.html`](docs/design/morse-decoder-architecture.html).

## Crates

| Crate | Purpose |
|---|---|
| `morse-core` | Shared types, ITU code table, text encoder, timing model |
| `morse-synth` | Synthetic audio (WAV) and video (Y4M) with exact ground truth |
| `morse-eval` | CER/WER and speed per condition for any decoder |

## Commands

```sh
cargo test --workspace
cargo run --release -p morse-synth -- --matrix datasets/m1-matrix.json --out out/m1
cargo run --release -p morse-eval  -- --data out/m1 --decoder oracle --out out/m1-oracle.md
./scripts/bench.sh            # add --quick for a short run
```

Held-out real recordings go in `data/heldout/` (git-ignored) and are never used for tuning.
