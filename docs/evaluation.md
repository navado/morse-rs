# Evaluation

Every accuracy number in this repository comes from synthetic audio and
video with exact ground truth, made by `morse-synth`, and is scored by
`morse-eval` (character and word error rate, CER/WER, per condition tag).
The tools are in `crates/morse-eval/src/bin/`. Reports are Markdown with a
JSON file of per-case results next to them, written under `out/`
(git-ignored).

Build the tools once:

```sh
cargo build --release -p morse-synth -p morse-eval -p morse-cli
```

## Rules

- **Tune on held-out synthetic data only.** This means `morse-heldout` with
  its tuning seeds, or a matrix seed other than the report seed. The M1
  matrix, the report seeds and real recordings are the check, never the
  tuning set.
- **Real recordings are never used for tuning.** They live in `data/`
  (git-ignored).
- **`datasets/corpus/en.txt` is the M1 test text.** It is never used to
  train a prior or language model. The built-in prior is trained on
  public-domain books plus generated ham traffic. The language packs use the
  first 90 % of each corpus, and the last 10 % is held out.
- **Report before and after for decoder changes.** Give M1 (`morse-eval`)
  and held-out (`morse-heldout`) numbers. A regression above 0.3 pp on
  held-out ≥ 3 dB CER needs a written reason.

## Datasets

| Matrix | Content | Used for |
|---|---|---|
| `datasets/m1-matrix.json` | 108 audio cases (5–60 WPM × clean/30/12/6/0/−6 dB × jitter 0/15/30 %) + 18 video cases | M1/M2 baseline, check set |
| `datasets/m4-matrix.json` | QSB, QRM 100–300 Hz away, drift, impulses, mixed; 5–30 WPM × 12/6/0 dB | M4 acceptance |
| `datasets/m5-matrix.json` | keyboard taps, 96 cases, 16 kHz, room reverb | M5 |
| `datasets/m6-matrix.json` | video, 160 cases (frame rates, exposure drift, polarity, distractors) | M6 |
| `datasets/m7-heldout.json` | held-out text runs per language (from the last 10 % of each corpus) | M7 |
| `morse-heldout` (built in) | seeded held-out synthetic set (texts, ham traffic, random groups; conditions to 0 dB, jitter to 25 %) plus a non-Morse noise set | tuning and regression |

## Reproducing the reports

Times in the comments are wall-clock on an 8-core laptop (Apple M-series)
with the release build; the tools use every core.

```sh
# M1 / M2: generate and score (audio; add kind=video for the M6 video path)
target/release/morse-synth --matrix datasets/m1-matrix.json --out out/m1                            # 10 s
target/release/morse-eval --data out/m1 --decoder m2 --filter kind=audio --out out/m1-m2.md         # 5 s
target/release/morse-eval --data out/m1 --decoder m3-stream --filter kind=audio --out out/m1-stream.md  # 70 s
target/release/morse-eval --data out/m1 --decoder m2 --filter kind=video --out out/m1-video.md      # 5 s

# held-out synthetic set: batch (plus the non-Morse noise set), then stream.
# The README's "batch / stream" pairs are band >=3dB all and band 0dB all
# from these two reports.
target/release/morse-heldout --out out/heldout.md --set all                      # 25 s
target/release/morse-heldout --out out/heldout-stream.md --set synth --stream    # 70 s

# M4 robust audio
target/release/morse-synth --matrix datasets/m4-matrix.json --out out/m4        # 5 s
target/release/morse-eval --data out/m4 --decoder m2 --out out/m4.md             # 10 s
target/release/morse-eval --data out/m4 --decoder m3-stream --out out/m4-stream.md

# M5 keyboard taps
target/release/morse-synth --matrix datasets/m5-matrix.json --out out/m5        # 5 s
target/release/morse-eval --data out/m5 --decoder m2 --out out/m5.md             # 30 s

# M6 video
target/release/morse-synth --matrix datasets/m6-matrix.json --out out/m6        # 1.5 min
target/release/morse-eval --data out/m6 --decoder m2 --out out/m6.md             # 1.5 min

# M7 languages. Needs the cleaned corpora in data/lm, which are not in git:
# run `bash scripts/fetch-corpora.sh` first (downloads and cleans them; see
# packs/SOURCES.md). Without them morse-langs stops and names the missing
# path. The held-out texts it draws are those in datasets/m7-heldout.json.
target/release/morse-langs --packs packs --corpora data/lm --out out/m7-langs.md   # 75 s

# M10 session state (over 3 min: about 4 min), M11 code packs
target/release/morse-session --out out/m10-session.md
target/release/morse-codes --out out/m11-codes.md

# real recordings against Reverse Beacon Network spots (your own data/)
target/release/morse-real --clips data/websdr --rbn data/rbn/20261129.csv --out out/real.md
```

The acceptance tests run parts of these in `cargo test` (release mode
recommended): `crates/morse-decoder/tests/acceptance*.rs`, `taps.rs`,
`video.rs`, `packs.rs`, `stream_latency.rs`.

## Building packs and models

```sh
bash scripts/fetch-corpora.sh                    # downloads into data/lm (sources: packs/SOURCES.md)
cargo run --release -p morse-eval --bin build-pack -- --corpora data/lm --out packs
cargo run --release -p morse-eval --bin build-codes   # packs/src/*.toml -> crates/morse-decoder/assets/codes
cargo run --release -p morse-eval --bin build-prior -- --english BOOKS.txt   # public-domain books, never en.txt
cargo run --release -p morse-eval --bin train-neural  # the M12 net, from synthetic audio only (about 1 min)
```

## Results by milestone

Measured at the end of each milestone. Later milestones changed some of
these numbers; the latest are in the README.

| Milestone | Result | Target met? |
|---|---|---|
| M1 generator | oracle 0 % CER, silent decoder 100 %; 63.5 min of signal generated in 6 s | yes |
| M2 clean audio | 0.00 % clean to 12 dB, 5–60 WPM; 6 dB 0.85 % (0.00 % after M3); 0 dB 38 % | yes (clean); 0 dB no |
| M3 streaming | median −40 ms, worst +10 ms after the letter gap; same accuracy as batch | yes |
| M4 robust audio | ≥ 6 dB without QSB 0.66 %; jitter 15 % at ≥ 6 dB 0.00–0.67 %; M4 matrix batch 15.5 %, stream 15.1 %; QSB at 12 dB 24–30 %; 0 dB 32–34 % | partly (QSB, 0 dB not met) |
| M5 keyboard taps | clean and 20 dB 0–0.3 %, 14 dB 1.2 %, 12 dB 12.6 %, 6 dB undecodable | no at 12 dB |
| M6 video | m6 matrix 0.44 %; M1 video 27.6 % (31.5 % at 0.1.0; failures all below 1.5 frames per dit) | yes on m6 |
| M7 languages | 0.00 % at clean and 12 dB for all 14 packs with the alphabet locked; alphabet ID 100 %; mixed traffic 0.4 % / 0 %; American Morse 0.16 % | yes |
| M8 bindings | streaming latency ≤ 200 ms in C, Python, WASM and UniFFI (worst +10 ms) | yes (no on-device phone runs) |
| M9 live capture | ring bounded under 2 MB over a simulated hour; browser page tested headless with a fake mic and camera | yes (no real-hardware runs) |
| M10 session state | carrier and speed right sooner (0 dB: 0.80 → 0.30 s); a weaker station next to a stronger one: batch CER 106–136 % → 0–23 %; wrong priors outvoted in 1.2–2 s | yes |
| M11 code packs | ≥ 3 dB CER 0.68 → 0.61 %, call signs found 97.1 → 97.9 %; off by default (English at 0 dB +0.44 pp with them on) | yes |
| M12 neural | held-out ≥ 3 dB 4.52 → 4.48 %, 0 dB 31.9 → 22.7 %; M1 28.1 → 26.5 %; adopted for batch | yes (adopted) |

Unmet targets are not hidden. They are listed with their causes in the
"Problems and blockers" table of the
[design doc](design/morse-decoder-architecture.html):

- under 5 % at 0 dB;
- fading at 6–12 dB;
- keyboard taps at 12 dB;
- jitter 25 %;
- 45-baud OOK still decodes as text.
