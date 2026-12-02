# Contributing to morse-rs

Thanks for helping. Bug reports with a recording, or a `morse-synth` command
that reproduces the problem, are the most useful thing you can send.

## Build and test

```sh
cargo build --workspace
cargo test --workspace --release --exclude morse-py   # release: the acceptance tests decode minutes of audio
cargo fmt --all                                       # rustfmt.toml: max_width 180
cargo clippy --workspace --all-targets -- -D warnings
```

The bindings and web pages have their own tests:

```sh
rustup target add wasm32-unknown-unknown
scripts/build-wasm.sh --lite                 # web/*/morse.wasm and bindings/wasm/morse.wasm
scripts/build-bindings.sh --test             # C, Python (maturin, pytest, numpy), wasm (node), UniFFI, JVM (JDK 17+)
node web/live/test/live.test.mjs             # headless page test (playwright-core + Chromium)
python3 scripts/third-party.py --check       # after changing dependencies
```

Some things are optional, and their tests skip or stay off without them:

- `ffmpeg`: the mp4 tests skip cleanly;
- `cc`: the C ABI tests are Unix only;
- the CLI's microphone input is behind `--features capture` (on Linux it
  needs `libasound2-dev`).

The Python extension (`morse-py`) has no Rust tests; it is tested with
pytest on a built wheel.

CI (`.github/workflows/ci.yml`) runs all of the above on Linux, macOS and
Windows. Please keep `cargo fmt --check` and clippy clean.

## Releases

[RELEASING.md](RELEASING.md) has the steps: `scripts/set-owner.sh
<github-user>` fills in the `OWNER` placeholder in the repository URLs, the
Release workflow can be dry-run by hand without publishing, and it explains
why `morse-cli` is not published to crates.io (`publish = false`) and why
its licence is `MIT AND CC-BY-SA-4.0 AND Unicode-3.0`.

## Accuracy changes

The decoder is tuned on synthetic data with exact ground truth. The rules
keep the reported numbers honest:

- **Tune on held-out synthetic data only.** Use `morse-heldout` with its
  tuning seeds (`--seeds` within 1000..1999, the default `v1` texts), or a
  matrix seed other than the report seed. Never tune on the M1 matrix, on
  the report seeds (9001..9010) or the `fresh` text set, or on real
  recordings. The old report seed 20261130 was used in tuning; it is not a
  held-out check. Real recordings (`data/`, git-ignored) are a check, never
  a tuning set.
- **`datasets/corpus/en.txt` is test text.** Do not use it to train a prior,
  a language model or the neural detector.
- **Report before and after.** For any change that can affect accuracy, give
  the M1 (`morse-eval`) and held-out (`morse-heldout`, tuning seeds)
  numbers in the pull request. A regression above 0.3 pp on held-out ≥ 3 dB CER needs a written
  reason.
- **A `rand` upgrade changes every synthetic signal.** Seeded signals are
  reproducible only within one `rand` / `rand_distr` version (the published
  figures use rand 0.10). After an upgrade, measure every synthetic figure
  again without retuning, and update the docs.
- **Report targets you do not meet.** Write the numbers down rather than
  dropping the condition.

How to run each report: [docs/evaluation.md](docs/evaluation.md).

## Packs and data

- **New language packs.** They must come from openly licensed text. List
  the sources in `packs/SOURCES.md` and the licence in `packs/LICENSE`.
  Public-domain sources are preferred, since share-alike text makes the
  pack share-alike.
- **Code packs.** They are TOML in `packs/src/`, built with
  `cargo run --release -p morse-eval --bin build-codes`. Write meanings in
  your own words.
- **No personal data.** Do not commit recordings, `data/` content or
  personal data.

## Web pages and media

Browser tests must use headless Chromium with fake media
(`--use-fake-device-for-media-stream`, plus a `getUserMedia` override). Never
open a real camera or microphone in an automated test.
`scripts/capture-media.mjs` shows the pattern.

## Licence

By contributing you agree that your contribution is licensed under the MIT
licence of this repository.
