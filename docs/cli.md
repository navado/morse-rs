# `morse` command line

The `morse` binary is built from `crates/morse-cli`:

```sh
cargo install --locked --path crates/morse-cli                    # or: cargo build --release -p morse-cli
cargo install --locked --path crates/morse-cli --features capture  # adds microphone input to `morse listen`
```

It bundles every language pack in `packs/` (licences: `packs/LICENSE`). For
.mp4/.mov/.mkv input it runs `ffmpeg` as a separate program. It looks for
`ffmpeg` on `PATH`, or uses `MORSE_FFMPEG` if set; `MORSE_FFMPEG_TIMEOUT_S`
limits how long it may run. WAV and Y4M input need nothing else.

The examples below are real output on synthetic test files made with
`morse-synth`:

```sh
cargo run --release -p morse-synth -- --text "CQ CQ DE DL1ABC DL1ABC K" --wav cq.wav --wpm 22 --snr 6 --jitter 0.1
cargo run --release -p morse-synth -- --text "ПРИВЕТ МИР" --table cyrillic-ru --wav ru.wav --snr 12
cargo run --release -p morse-synth -- --text "QRZ? DE OK1RR 5NN 14 TU" --wav q.wav --snr 10
```

## `morse decode`

Batch decoding of a whole file.

```console
$ morse decode cq.wav
CQ CQ DE DL1ABC DL1ABC K
$ morse decode docs/media/video-demo.mp4      # picture and soundtrack both decoded
CQ TEST
$ morse decode --packs ru ru.wav
ПРИВЕТ МИР
$ morse decode --codes ham --explain q.wav
QRZ? DE OK1RR 5NN 14 TU
   0.50s  QRZ?       q-question   Who is calling me?
   4.22s  DE         procedure    From (this is)
   5.30s  OK1RR      callsign     Call sign: Czech Republic (prefix OK1)
   9.50s  5NN        report       Signal report 599 (cut numbers, as sent)
  11.42s  14         number       Contest number (serial or zone; cut digits read as digits)
  13.70s  TU         abbreviation Thank you
$ morse decode --channels all band.wav        # every station, one line each
   699.9 Hz   28.9 dB  CQ DE DL1ABC K
  1099.9 Hz   21.2 dB  TEST SM5XYZ
$ morse decode --freq 1100 band.wav           # one pinned channel
TEST SM5XYZ
```

When several carriers are present, the strongest keyed one is decoded: a
stronger steady tone (mains hum, a birdie) is passed over. Keying outside
5-60 WPM gives no text, status `low_confidence` and a `warning:` line on
stderr.

`--json` prints the whole result. The fields are `text`, `status` (`ok`,
`low_confidence`, `no_signal`), `carrier_hz`, `wpm`, `snr_db`,
`timing_misfit`, `raw` (element groups), `segments` (alphabet per segment),
`tokens` (with `--codes`), `warnings` (when there are any), and for video `video` (light position, polarity,
fps, `max_wpm`) and `tracks` (each track's own result):

```console
$ morse decode --json cq.wav
{
  "carrier_hz": 700.0140991210938,
  "medium": "tone",
  "raw": ["-.-.", "--.-", " ", ...],
  "snr_db": 15.299057006835938,
  "source": "audio",
  "status": "ok",
  "text": "CQ CQ DE DL1ABC DL1ABC K",
  ...
}
```

```text
Decode a file and print the text: .wav (audio), .y4m (video), or .mp4/.mov/.mkv/... through ffmpeg (video and soundtrack both decoded, the better-scored one printed)

Usage: morse decode [OPTIONS] <FILE>

Arguments:
  <FILE>  

Options:
      --json
          Print the full result as JSON (video input: with the light's position, polarity and frame-rate limit)
      --medium <MEDIUM>
          Keying medium: `auto` classifies (tone or keyboard taps), `tone` or `taps` forces a front end [default: auto]
      --packs <PACKS>
          Language packs to read with, comma-separated (e.g. `ru,el`; see `morse packs list`). The built-in `en` (ITU Latin, ham English) is added unless `--no-latin`; each segment takes the best alphabet
      --pack-file <PACK_FILE>
          Extra pack files (.mpk) to load
      --no-latin
          Do not add the built-in `en` to `--packs`
      --switch-penalty <SWITCH_PENALTY>
          Cost of an alphabet switch at a word gap, nats
      --codes <CODES>
          Code packs, comma-separated (e.g. `ham-q,contest`; `ham` = ham-q, ham-abbr, callsign, contest; `none` = off): complete codes score higher and are listed with their meaning (`--explain`, `--json`)
      --code-file <CODE_FILE>
          Extra code pack files (.mcp) to load
      --code-weight <CODE_WEIGHT>
          Bonus per complete code token in the beam search, nats
      --american
          Read American (railroad) Morse timing and codes (tone .wav input)
      --explain
          After the text, list the recognised code tokens with their meaning (needs code packs: `--codes`)
      --freq <FREQ>
          Decode the carrier at this frequency, Hz, instead of searching (a pinned channel; .wav input)
      --channels <CHANNELS>
          Decode several channels and print one line per channel (frequency, level, text): `all`, or the strongest N (.wav input)
  -h, --help
          Print help
```

## `morse stream`

Runs a WAV file through the streaming decoder, as fast as possible. Each
event is printed as one JSON line on stdout, and the final text goes to
stderr. Event kinds:

- `partial`: a new character, with its times;
- `revise`: a shown character changed;
- `final`: a character will not change any more;
- `meta`: carrier, speed, SNR and status;
- `code`: a recognised code word.

```console
$ morse stream cq.wav
{"carrier_hz":702.4739990234375,"kind":"meta","snr_db":7.698660373687744,"status":"low_confidence","t":0.66,"wpm":15.189873695373535}
...
{"end_s":1.1199999999999999,"kind":"partial","raw":"-.-.","seg":0,"start_s":0.5,"t":1.26,"text":"C"}
{"end_s":1.96,"kind":"partial","raw":"--.-","seg":1,"start_s":1.297,"t":2.06,"text":"Q"}
...
{"kind":"final","raw":"-.-.","seg":0,"t":14.867,"text":"C"}
CQ CQ DE DL1ABC DL1ABC K                      (stderr)

$ morse stream --snapshot station.json cq.wav  # save the learned state (no audio)
$ morse stream --resume station.json next.wav  # resume it; --half-life ages it
$ morse stream --wpm 25 --carrier 650 next.wav # manual priors
$ morse stream --freq 1100 band.wav            # lock on one carrier, no search
```

```text
Feed a WAV file through the streaming decoder and print each event as a JSON line (as fast as possible, not paced to real time). Tone input only: keyboard taps are decoded in batch (`decode`)

Usage: morse stream [OPTIONS] <FILE>

Arguments:
  <FILE>  

Options:
      --chunk-ms <CHUNK_MS>
          Chunk size pushed between polls, milliseconds [default: 20]
      --packs <PACKS>
          Language packs to read with, comma-separated (e.g. `ru,el`; see `morse packs list`). The built-in `en` (ITU Latin, ham English) is added unless `--no-latin`; each segment takes the best alphabet
      --pack-file <PACK_FILE>
          Extra pack files (.mpk) to load
      --no-latin
          Do not add the built-in `en` to `--packs`
      --switch-penalty <SWITCH_PENALTY>
          Cost of an alphabet switch at a word gap, nats
      --codes <CODES>
          Code packs, comma-separated (e.g. `ham-q,contest`; `ham` = ham-q, ham-abbr, callsign, contest; `none` = off): complete codes score higher and are listed with their meaning (`--explain`, `--json`)
      --code-file <CODE_FILE>
          Extra code pack files (.mcp) to load
      --code-weight <CODE_WEIGHT>
          Bonus per complete code token in the beam search, nats
      --snapshot <SNAPSHOT>
          Write the decoder's learned state (carrier, speed, levels, alphabets; no audio) to this JSON file at the end
      --no-text-context
          Leave the last decoded characters out of `--snapshot`
      --resume <RESUME>
          Start from a snapshot (JSON, or the binary form) instead of cold
      --half-life <HALF_LIFE>
          Half-life of the snapshot's beliefs, seconds (default 600)
      --wpm <WPM>
          Manual prior: speed, WPM (overrides the snapshot's)
      --carrier <CARRIER>
          Manual prior: carrier frequency, Hz (overrides the snapshot's)
      --alphabet <ALPHABET>
          Manual prior: alphabet (pack id, table id or script, e.g. `cyrillic`)
      --freq <FREQ>
          Lock on the carrier at this frequency, Hz, instead of searching
  -h, --help
          Print help
```

## `morse listen`

Live decoding with a rolling window and a background re-decode of that
window. Without `--wav` it reads the default microphone, which needs a build
with `--features capture`. Press Enter to re-decode the window now; Ctrl-D
stops.

```console
$ morse listen --wav cq.wav --realtime --speed 8
...
[   12.86] partial  CQ CQ DE DL1ABC DL1AB
[   13.60] partial  CQ CQ DE DL1ABC DL1ABC
[   14.50] partial  CQ CQ DE DL1ABC DL1ABC K
[   14.87] final    CQ CQ DE DL1ABC DL1ABC K
text: CQ CQ DE DL1ABC DL1ABC K
$ morse listen --json --seconds 60          # microphone, one JSON event per line
```

```text
Live decoding with a rolling window and background re-decode: the default microphone (builds with `--features capture`), or a WAV file through the same live path. Prints partial and final text (or every session event as a JSON line with --json). Enter re-decodes the window; Ctrl-D stops

Usage: morse listen [OPTIONS]

Options:
      --wav <WAV>
          Read this WAV file instead of the microphone
      --realtime
          Pace the file in real time (see --speed)
      --speed <SPEED>
          With --realtime: play the file at this multiple of real time [default: 1]
      --chunk-ms <CHUNK_MS>
          File chunk size, milliseconds [default: 20]
      --json
          One JSON object per event, then {"kind":"done","text":...}
      --no-redecode
          Live decoder only (no window re-decode)
      --window <WINDOW>
          Rolling window, seconds; older text is final [default: 30]
      --seconds <SECONDS>
          Stop after this many seconds of audio
      --packs <PACKS>
          Language packs to read with, comma-separated (e.g. `ru,el`; see `morse packs list`). The built-in `en` (ITU Latin, ham English) is added unless `--no-latin`; each segment takes the best alphabet
      --pack-file <PACK_FILE>
          Extra pack files (.mpk) to load
      --no-latin
          Do not add the built-in `en` to `--packs`
      --switch-penalty <SWITCH_PENALTY>
          Cost of an alphabet switch at a word gap, nats
      --codes <CODES>
          Code packs, comma-separated (e.g. `ham-q,contest`; `ham` = ham-q, ham-abbr, callsign, contest; `none` = off): complete codes score higher and are listed with their meaning (`--explain`, `--json`)
      --code-file <CODE_FILE>
          Extra code pack files (.mcp) to load
      --code-weight <CODE_WEIGHT>
          Bonus per complete code token in the beam search, nats
  -h, --help
          Print help
```

## `morse packs list`

```console
$ morse packs list
id   table        kind          bytes  name
en   itu          plain      built-in  English / ITU Latin (built in)
ar   arabic       plain         72556  Arabic
bg   cyrillic-bg  plain         63023  Bulgarian (Cyrillic)
de   latin-de     plain         53888  German (Latin + Ä Ö Ü ß)
el   greek        plain         49380  Greek
es   latin-es     plain         36959  Spanish (Latin + Ñ)
fa   persian      plain         66403  Persian
he   hebrew       plain         57819  Hebrew
ja   wabun        wabun        233264  Japanese (Wabun kana)
ko   skats        skats         70444  Korean (SKATS)
pl   latin-pl     plain         73833  Polish (Latin + Polish letters)
ru   cyrillic-ru  plain         66920  Russian (Cyrillic)
sv   latin-sv     plain         54252  Swedish (Latin + Å Ä Ö)
uk   cyrillic-uk  plain         71645  Ukrainian (Cyrillic)
zh   ctc          codebook      47623  Chinese telegraph code (4-digit groups)

code packs (--codes):
id        alphabet     tokens patterns    bytes  name
ham-q     itu              90        0     4549  Amateur Q codes
ham-abbr  itu              99        0     3686  CW abbreviations and prosigns
callsign  itu               0 5+380pfx     8494  Call signs and ITU prefixes
contest   itu             121        6     6855  Contest exchanges
maritime  itu              71        1     4365  Maritime signals and Q codes
aviation  itu              40        0     2346  Aviation Q codes
z-codes   itu              10        0      829  Z codes (public subset)
ru-shch   cyrillic-ru      90        0     5417  Russian Щ-codes (Cyrillic Q codes)
```

Extra packs can be loaded from files with `--pack-file x.mpk` and
`--code-file y.mcp`. Packs are built by `morse-eval`'s `build-pack` and
`build-codes` tools ([evaluation.md](evaluation.md)).

## Other binaries

- `morse-synth` (crate `morse-synth`) generates test audio and video with
  ground truth, from a matrix or from one `--text`.
- `morse-eval`, `morse-heldout`, `morse-langs`, `morse-codes`,
  `morse-session`, `morse-real`, `build-pack`, `build-codes`, `build-prior`
  and `train-neural` (crate `morse-eval`) are the evaluation and build tools.
  See [evaluation.md](evaluation.md).

```text
Generate a synthetic Morse dataset (WAV/Y4M + truth JSON) from a condition matrix, or one WAV from `--text`.

morse-synth --matrix datasets/m1-matrix.json --out out/m1 morse-synth --text "ПРИВЕТ МИР" --table cyrillic-ru --wav ru.wav [--wpm 20] [--snr 12] morse-synth --text "<DO> カナ <SN>" --table wabun --wav ja.wav morse-synth --text "AMERICAN MORSE" --table american --wav am.wav

Usage: morse-synth [OPTIONS]

Options:
      --matrix <MATRIX>
          Matrix JSON file (its optional "table" sets the code table)

      --out <OUT>
          Output directory (created if missing)

      --limit <LIMIT>
          Generate only the first N cases

      --text <TEXT>
          One text to render instead of a matrix

      --table <TABLE>
          Code table of `--text` (see morse_core::TABLES; `american` uses American Morse timing)

      --wav <WAV>
          WAV file for `--text`

      --wpm <WPM>
          [default: 20]

      --snr <SNR>
          SNR in dB (default: no noise)

      --jitter <JITTER>
          [default: 0]

      --seed <SEED>
          [default: 1]

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```
