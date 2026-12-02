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

- **Tune on held-out synthetic data only.** This means `morse-heldout` on
  tuning seeds (1000–1999) with the `v1` texts, or a matrix seed other than
  the report seed. The M1 matrix, the report seeds and real recordings are
  the check, never the tuning set.
- **Report on fresh seeds, once.** Release numbers come from seeds
  9001–9010 with the `fresh` text set (sentences, ham lines and group
  streams written for the release review, in no corpus), run once at the
  end. The old single report seed 20261130 was used while the defaults
  were tuned; on it ≥ 3 dB CER was 4.48 %, against 4.92 % (4.65–5.29) on
  the fresh seeds. Its numbers in older plans are not a held-out check.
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
| `morse-heldout` (built in) | seeded synthetic grid (English, ham traffic, random groups; clean to 0 dB, jitter to 25 %, 12–45 WPM; 540 cases per seed); realistic channels and fists (132 per seed); a non-Morse set (one 60 s clip per kind and seed) | tuning (seeds 1000–1999, `v1`) and reporting (9001–9010, `fresh`) |

## Reproducing the reports

Times in the comments are wall-clock on an 8-core laptop (Apple M-series)
with the release build; the tools use every core.

```sh
# M1 / M2: generate and score (audio; add kind=video for the M6 video path)
target/release/morse-synth --matrix datasets/m1-matrix.json --out out/m1                            # 10 s
target/release/morse-eval --data out/m1 --decoder m2 --filter kind=audio --out out/m1-m2.md         # 5 s
target/release/morse-eval --data out/m1 --decoder m3-stream --filter kind=audio --out out/m1-stream.md  # 70 s
target/release/morse-eval --data out/m1 --decoder m2 --filter kind=video --out out/m1-video.md      # 5 s

# held-out synthetic set. Tuning: the default seeds 1000..1004 and v1 texts.
target/release/morse-heldout --out out/heldout.md --set all                      # 30 s
# Report (once, at the end): fresh seeds and texts; batch with the realistic
# and non-Morse sections, then stream. The README's "batch / stream" pairs
# are band >=3dB all and band 0dB all from these two reports.
target/release/morse-heldout --out out/report.md --set all --seeds 9001..9010 --texts fresh                 # 1 min
target/release/morse-heldout --out out/report-stream.md --set synth --stream --seeds 9001..9010 --texts fresh  # 5 min

# streaming speed per condition, CPU time on one core (load average printed)
cargo run --release -p morse-decoder --example stream_speed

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
target/release/morse-real --clips data/websdr --rbn data/rbn --out out/real.md   # see "Real radio" below
```

The acceptance tests run parts of these in `cargo test` (release mode
recommended): `crates/morse-decoder/tests/acceptance*.rs`, `taps.rs`,
`video.rs`, `packs.rs`, `stream_latency.rs`.

## Real radio: WebSDR and KiwiSDR

Real recordings are a check, never a tuning set. They live in `data/`
(git-ignored) and are never committed. The reference is the Reverse Beacon
Network (RBN): CW skimmers that log which call signs they heard, on which
frequency and at what speed. Every step below uses public receivers: keep
one connection at a time and short sessions.

### Recording from a WebSDR

`scripts/websdr-capture.mjs` drives a PA3FWM WebSDR page (for example
`http://websdr.ewi.utwente.nl:8901` or `http://sdr.websdrmaasbree.nl:8901`)
in headless Chromium. `web/websdr/tap.js` is injected before the page
loads. It taps the audio on its way to the speakers and leaves the output
silent. The script then tunes each frequency in turn and saves an 8 kHz
mono WAV plus a JSON sidecar per clip. No microphone or camera is used.

Prerequisites: Node 18 or later, and `playwright-core` with its Chromium
(`npm install --no-save playwright-core && npx playwright-core install
chromium`, or point `PLAYWRIGHT_CORE` at an existing copy of the package).

```sh
# survey: 12 s per frequency into a scratch folder, then decode each clip
node scripts/websdr-capture.mjs --url http://websdr.ewi.utwente.nl:8901 \
  --freqs 7000,7005,7010,7015,7020,7025,7030,7035 --seconds 12 --out /tmp/survey
for f in /tmp/survey/*.wav; do echo "$f"; target/release/morse decode --channels all "$f"; done

# where there is CW: 60 s clips into data/websdr (15 clips, about 16 min)
node scripts/websdr-capture.mjs --url http://websdr.ewi.utwente.nl:8901 \
  --freqs 7000,7002.5,7005,7007.5,7010,7012.5,7015,7017.5,7020,7022.5,7025,7027.5,7030,7032.5,7035 \
  --seconds 60
```

Options:

- `--mode usb|lsb|cw` (default `usb`).
- `--filter LO,HI`: audio passband in kHz relative to the dial. Defaults:
  `0.3,3` for USB, `-3,-0.3` for LSB, and `-0.95,-0.55` for CW (the WebSDR
  CW filter, which lies below the dial).
- `--out DIR` (default `data/websdr`).
- `--settle S`: pause after each retune, at least 1 s (default 3).
- `--max-minutes M`: refuse longer plans (default 30).
- `--headed`: show the browser window.

USB with steps of 2.5 kHz covers a CW segment without gaps (each clip sees
2.7 kHz). The console shows one line per clip on stderr, then a summary:

```text
websdr-capture: http://websdr.ewi.utwente.nl:8901, 15 × 60 s USB filter 0.3..3 kHz -> data/websdr
[1/15]     7000 kHz USB  60.1 s peak 0.3084 S-meter -91.0 dB  -> 20261202T105505Z-7000-usb.wav
[5/15]     7010 kHz USB  60.1 s peak 0.7681 S-meter -95.0 dB  -> 20261202T105920Z-7010-usb.wav
...
websdr-capture: 15 of 15 clips saved (15.0 min), 0 without audio, 0 not recorded; in data/websdr
```

`peak` is the raw tapped level (full scale 1.0) before the clip is
normalised. The S-meter value is the page's reading averaged over the clip,
in the page's dB scale. A clip with under 1 s of audio or a peak below
1e-4 is printed as `NO AUDIO, not saved`. The exit status is 1 when no clip
had audio, when the page refuses the session ("too busy") or when the audio
never starts.

The sidecar records `dial_khz` (the frequency the page actually tuned; in
narrow filters the page moves its dial so that the typed frequency is the
passband centre), `requested_khz`, `mode`, `filter_khz`, `start_utc`,
`seconds`, `sr`, `in_peak`, `in_rms` and `smeter_mean`. The audio tone maps
to RF as dial + tone on the upper sideband, and as dial − tone for LSB or a
negative filter. `web/websdr/drain.js` saves the same clips from a manual
browser-automation session.

### Cleaning

The script does not save clips without audio. A clip saved by hand with
`drain.js` while the page had no audio is a 44-byte WAV (header only) with
`"seconds": 0` in its JSON. Delete such a WAV together with its JSON:

```sh
find data/websdr data/kiwisdr -name '*.wav' -size -1k    # look first
```

`morse-real` skips clips under 5 s in any case.

### RBN reference data

RBN publishes each UTC day as a zip the next day:
`https://data.reversebeacon.net/rbn_history/YYYYMMDD.zip` (one CSV,
`YYYYMMDD.csv`, with a header row). Unzip it to `data/rbn/YYYYMMDD/`:

```sh
d=20261202
mkdir -p data/rbn/$d
curl -fo data/rbn/$d/rbn.zip https://data.reversebeacon.net/rbn_history/$d.zip
unzip -o data/rbn/$d/rbn.zip -d data/rbn/$d        # data/rbn/20261202/20261202.csv
```

### Scoring with morse-real

```sh
cargo build --release -p morse-eval --bin morse-real
target/release/morse-real --clips data/websdr --rbn data/rbn --out out/real.md
target/release/morse-real --clips data/kiwisdr --rbn data/rbn --out out/real-kiwi.md
```

`--rbn` takes one CSV or a directory. A directory is searched for
`YYYYMMDD/YYYYMMDD.csv` (or `YYYYMMDD.csv`) by each clip's UTC date. Clips
from a day without RBN data, for example today's, are skipped with a
note on stderr that gives the URL to download. If no clip can be scored,
`morse-real` exits with status 1 and says why. Each clip is decoded with
`--channels all`. Each decoded channel's tone is mapped to RF, and the
call-shaped tokens (`DL1ABC`, `YT7X`, `9A5W`, `DL1ABC/P`) are compared with
the spots. The summary (stdout and the top of `out/real.md`) has these
lines:

| line | meaning |
|---|---|
| confirmed in passband ±5 min | the headline: RBN calls spotted inside the clip's RF passband within ±5 min (`--slack-min`) of the clip that appear as a token in our text. The percentage is of all such spots. |
| found anywhere in the text (spaces removed) | the same spots matched with the text's spaces removed. This catches calls split by a wrong word gap. |
| call-shaped tokens | distinct call-shaped tokens we decoded, summed over clips. |
| confirmed that day (any frequency) | our tokens that RBN spotted anywhere that day. This is looser, so read it next to the chance rate. |
| chance rate | how often one of our tokens with one character changed is still spotted that day. If "confirmed that day" is not far above it, the matches say little. |
| unconfirmed | tokens RBN never spotted that day, per minute of audio. Most are misreads. Some are real stations that no skimmer heard. |
| tokens with unreadable chars | tokens that would be call-shaped but hold `*` (an unreadable character). They are counted, not matched. |
| speed abs(ours − RBN), median | the WPM difference to the nearest spot within 0.3 kHz, over channels with text. |

Below the summary, one row per clip lists the channels, the RBN calls in
the passband, the calls we found, our calls not in RBN that day, and each
channel's text with its RF frequency. `out/real.json` holds the totals.

On the clips of 29 November 2026 (Maasbree WebSDR, 40 m and 80 m CW
segments, 32.2 min of audio, RBN file of that day), the summary reads:
confirmed in passband 185 of 1734 RBN calls (10.7 %); found anywhere in the
text 236; call-shaped tokens 626; confirmed that day 366 (58.5 %) against a
chance rate of 15.6 %; unconfirmed 260 (8.07 per min); tokens with
unreadable characters 48; speed difference median 2.3 WPM over 282
channels.

### Quick checks on one clip

```sh
target/release/morse decode --channels all data/websdr/20261202T110542Z-7025-usb.wav
target/release/morse stream data/websdr/20261202T110542Z-7025-usb.wav   # JSON events, text on stderr
```

`decode --channels all` prints one line per station: tone, SNR and text.
For example (40 m, 7025 kHz USB, 2 December 2026, shortened):

```text
  1056.9 Hz   29.3 dB  C IOA I E= EE APSEC V NM MTUEST O ETE HAF ...
  1989.5 Hz   23.8 dB  ... /P K M0BKV MMMBKV GM DAMIAN 5NNBK GE BRUNO 5NN 73 T U ...
  2989.5 Hz   12.9 dB  B ES ALDS ST T TTUEE TU XSQSOTADS ...
```

A station's RF frequency is `dial_khz` + tone/1000 on USB; the second
line above is at 7026.99 kHz.

### KiwiSDR pipe

KiwiSDR receivers stream audio to `kiwirecorder.py` from
[kiwiclient](https://github.com/jks-prv/kiwiclient), which is not part of
this repository. With `--nc --nc-wav` it writes a WAV stream (about 12 kHz,
16-bit mono) to stdout, and `morse stream -` decodes it live.
`scripts/kiwi-listen.sh` wraps this:

```sh
git clone --depth 1 https://github.com/jks-prv/kiwiclient /path/to/kiwiclient   # needs python3 + numpy
export KIWICLIENT=/path/to/kiwiclient
scripts/kiwi-listen.sh --host HOST --port 8073 --freq 7018 --seconds 90                         # live only
scripts/kiwi-listen.sh --host HOST --port 8073 --freq 7018 --seconds 90 --record data/kiwisdr  # and keep it
```

Options: `--mode usb|lsb|cw` (default `usb`; filters 300–2700, −2700 to
−300, and 300–700 Hz), and `--seconds` (1–1800, default 120). Arguments
after `--` go to `morse stream`. The decoder is `MORSE` if set, else
`morse` on PATH, else `target/release/morse`. JSON events go to stdout,
and the decoded text to stderr. With `--record` the stream is also written
to `DIR/YYYYMMDDTHHMMSSZ-FREQ-mode.wav`. When the stream ends, the WAV
header gets its real sizes and a JSON sidecar is written (`dial_khz`,
`mode`, `filter_khz`, `start_utc`, `seconds`, `sr`), so `morse-real` can
score the clip. `start_utc` is when the connection opened, a few seconds
before the audio. A clip without audio is deleted. The same pipe by hand:

```sh
python3 kiwirecorder.py -s HOST -p 8073 -f 7018 -m usb -L 300 -H 2700 \
  --nc --nc-wav --tlimit 90 | target/release/morse stream -
```

Find receivers with free slots on the public list (rx.kiwisdr.com) or
receiverbook.de. Each receiver's `http://HOST:PORT/status` shows `users`
and `users_max`. The bundled libsamplerate in kiwiclient does not load on
arm64 macOS, and kiwirecorder then stops at import. The wrapper hides that
module, because native-rate output needs no resampling. By hand, delete
kiwiclient's `samplerate/` directory or build it as its README describes.
A WAV saved straight from the stream keeps the placeholder sizes in its
header; `morse decode` and `morse stream` read such a file to its end, and
`--record` writes the real sizes for other tools.

## Building packs and models

```sh
bash scripts/fetch-corpora.sh                    # downloads into data/lm (sources: packs/SOURCES.md)
cargo run --release -p morse-eval --bin build-pack -- --corpora data/lm --out packs
cargo run --release -p morse-eval --bin build-codes   # packs/src/*.toml -> crates/morse-decoder/assets/codes
cargo run --release -p morse-eval --bin build-prior -- --english BOOKS.txt   # public-domain books, never en.txt
cargo run --release -p morse-eval --bin train-neural  # the M12 net, from synthetic audio only (about 1 min)
```

## Simulated conditions

`morse-synth` (and the `ChannelParams` / `Fist` types) produce:

- additive white noise at a given SNR in 500 Hz; sinusoidal QSB; keyed QRM
  tones; carrier drift; impulse noise (static crashes);
- flat fading with a Gaussian Doppler spectrum, as one path of the
  Watterson HF model (`flat_fading`): Rayleigh, or Rician with a K factor;
- a receiver CW filter (`rx_filter_hz`, 4-pole band-pass) and receiver AGC
  (`agc`, fast attack, slow release: the noise floor rises in the gaps);
- fists (`apply_fist`): a bug key (regular machine dits, long and variable
  hand-made dahs), weighting (marks longer or shorter, spaces the other
  way), and correlated speed drift (Ornstein-Uhlenbeck on the log speed).

The non-Morse set of `morse-heldout` has white noise, a steady carrier, a
fading carrier, random telegraph keying, 45-baud on/off keying, and noise
through receiver filters: brick-wall 400–900 Hz (−60 dB stop band),
575–825 Hz (−40 dB), 300–2700 Hz SSB (−60 dB) and a 4-pole 500 Hz band-pass.

## Release review report (fresh seeds 9001–9010)

Run once after the release-review fixes, with the binaries before the
fixes (commit 1618c17) and after them. CER mean over the ten seeds, range
in brackets.

| Group | Before | After |
|---|---|---|
| ≥ 3 dB, batch | 4.92 % (4.65–5.29) | 4.92 % (4.65–5.29) |
| ≥ 3 dB, stream | 5.13 % (4.93–5.47) | 5.18 % (4.93–5.54) |
| 0 dB, batch | 23.79 % (21.73–26.26) | 23.79 % (21.73–26.26) |
| 0 dB, stream | 31.68 % (30.63–32.67) | 31.71 % (30.63–32.67) |
| jitter 0.25, ≥ 3 dB, batch / stream | 12.72 % / 13.34 % | 12.72 % / 13.48 % |
| random groups, ≥ 3 dB, batch / stream | 7.04 % / 7.58 % | 7.04 % / 7.73 % |

Realistic conditions (batch, 12 cases per seed, 12–35 WPM):

| Condition | Before | After |
|---|---|---|
| Rayleigh, Doppler 0.1 Hz, 12 dB | 5.93 % (4.45–7.30) | 5.75 % (4.45–7.02) |
| Rayleigh, Doppler 0.5 Hz, 12 dB | 14.79 % (8.37–19.20) | 14.79 % |
| Rayleigh, Doppler 2 Hz, 12 dB | 54.54 % (46.18–66.03) | 54.54 % |
| Rician K 6 dB, 1 Hz, 6 dB | 9.93 % (6.93–12.22) | 9.93 % |
| CW filter 250 Hz / 500 Hz, 6 dB | 0.00 % / 0.06 % | 0.00 % / 0.06 % |
| AGC pumping (500 Hz filter), 12 dB | 1.45 % (0.23–2.14) | 1.45 % |
| bug key, 12 dB | 0.08 % | 0.08 % |
| heavy weighting (+0.35 dit) | 0.00 % | 0.00 % |
| light sending (dah 2.3 dits, −0.1 dit) | 5.00 % (0–16.7) | 0.00 % |
| speed drift 10 %, 8 s | 0.00 % | 0.00 % |
| all realistic | 8.34 % | 7.87 % |

Non-Morse input, characters per minute (batch / stream; any output is
false):

| Input | Before | After |
|---|---|---|
| random telegraph | 0.0 / 83.2 | 0.0 / 0.0 |
| fading carrier | 0.0 / 4.6 | 0.0 / 1.5 |
| 45-baud OOK | 139.6 / 234.9 | 139.6 / 37.4 |
| noise 400–900 Hz, −60 dB | 24.7 / 0.0 | 0.0 / 0.0 |
| other kinds | 0 / 0 | 0 / 0 |
| mean over the 9 kinds | 18.3 / 35.9 | 15.5 / 4.3 |

Check sets (tuning-free but looked at before): M1 batch 26.53 % before and
after, stream 27.59 → 27.80 %; M4 batch 15.02 %, stream 15.08 → 15.10 %;
M5 taps 28.20 % (12 dB 12.64 %) unchanged.

Streaming speed, `examples/stream_speed`, 10 ms chunks, one core of an
Apple M-series laptop, CPU time (load average 42–115 from other work; wall
time agreed within 1 %):

| Condition | Before | After |
|---|---|---|
| clean, 2 min | 199× | 271× |
| 12 dB | 189× | 298× |
| 3 dB | 293× | 293× |
| QSB 15 dB 0.5 Hz, 12 dB | 66× | 272× |
| Rayleigh 0.5 Hz, 12 dB | 64× | 268× |
| QRM 150 Hz away, 6 dB | 292× | 266× |
| clean, six 20 s clips | 137× | 143× |
| QSB, six 20 s clips | 35× | 118× |

Short clips are slower because the first 30 marks re-run a cold speed
search every 50 ms. The 200–280× figure quoted before held for long clean
clips only.

Real recordings (`morse-real`, check only): RBN calls decoded in passband
171 → 185 of 1734; unconfirmed call-shaped tokens 238 (7.4/min) → 260
(8.1/min); confirmed that day 354 of 592 (59.8 %) → 366 of 626 (58.5 %),
chance rate of that match 15.6 %.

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
| M12 neural | held-out (old report seed, used in tuning) ≥ 3 dB 4.52 → 4.48 %, 0 dB 31.9 → 22.7 %; M1 28.1 → 26.5 %; adopted for batch | yes (adopted) |

Unmet targets are not hidden. They are listed with their causes in the
"Problems and blockers" table of the
[design doc](design/morse-decoder-architecture.html):

- under 5 % at 0 dB;
- fading at 6–12 dB;
- keyboard taps at 12 dB;
- jitter 25 %;
- fast Rayleigh fading (Doppler 0.5–2 Hz);
- 45-baud OOK still decodes as text (stream 37 characters per minute);
- a fading carrier gives the stream 1.5 characters per minute;
- a stream re-times a slower over only after 8 of its marks, so the first
  letters may still be read at the old speed;
- above 60 WPM, the live session's window re-decode can still show text.
