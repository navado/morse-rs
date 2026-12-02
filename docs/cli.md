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

Usage: morse decode [OPTIONS] [FILE]

Arguments:
  [FILE]  Input file, or `-` for stdin

Options:
      --input <INPUT>
          Input file, or `-` for stdin (instead of the positional FILE)
      --raw
          Input is headerless PCM (see --rate, --format, --raw-channels), as `arecord -t raw`, `parec`, `sox -t raw` or `ffmpeg -f s16le` write it. Without it the input must be WAV or Y4M
      --rate <RATE>
          With --raw: sample rate, Hz [default: 8000]
      --format <FORMAT>
          With --raw: sample format [default: s16le] [possible values: s16le, s32le, f32le, u8]
      --raw-channels <RAW_CHANNELS>
          With --raw: interleaved channels (mixed to mono) [default: 1]
      --json
          Print the full result as JSON (video input: with the light's position, polarity and frame-rate limit)
      --medium <MEDIUM>
          Keying medium: `auto` classifies (tone or keyboard taps), `tone` or `taps` forces an audio front end, `light` reads only video [default: auto] [possible values: auto, tone, taps, light]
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
          Print help (see more with '--help')
```

## `morse stream`

Runs audio through the streaming decoder, as fast as the input comes. Each
event is printed as one JSON line on stdout as soon as it is decoded (stdout
is flushed per line, so this works live at the end of a pipe), and the final
text goes to stderr. The input is a WAV file, headerless PCM with `--raw`, or
`-` for stdin (see [Pipes and devices](#pipes-and-devices)); it is read in
chunks, so memory stays bounded on endless input. Event kinds:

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

Y4M video (a file or stdin) goes through the live session of `morse listen`
instead, inline: the light is searched for once 4 s of video are in, every
2 s, then followed. Its events are the live session's (`partial` with the whole text
still in the 30 s window, `final`, `meta`, `light`, `light_lost`,
`redecode`, `gap`), one JSON line each:

```console
$ morse encode --video "CQ DE W1AW" | morse stream -
{"kind":"light","t":5.016666666666667,"roi":[64,44,32,32],"polarity":"bright"}
{"kind":"redecode","t":5.016666666666667,"source":"video","reason":"light","start_s":0.016666666666666666,"end_s":5.016666666666667,"ok":true,"text":"CQ"}
...
{"kind":"final","t":11.783333333333333,"text":"CQ DE W1AW"}
CQ DE W1AW                                     (stderr)
```

`--freq`, `--snapshot` and the session priors apply to audio only.

```text
Feed audio or video through the streaming decoder and print each event as a JSON line as soon as it is decoded (as fast as the input comes, not paced to real time). Tone input only: keyboard taps are decoded in batch (`decode`)

Usage: morse stream [OPTIONS] [FILE]

Arguments:
  [FILE]  Input file (.wav, .y4m, or raw with --raw), or `-` for stdin

Options:
      --input <INPUT>
          Input file, or `-` for stdin (instead of the positional FILE)
      --raw
          Input is headerless PCM (see --rate, --format, --raw-channels), as `arecord -t raw`, `parec`, `sox -t raw` or `ffmpeg -f s16le` write it. Without it the input must be WAV or Y4M
      --rate <RATE>
          With --raw: sample rate, Hz [default: 8000]
      --format <FORMAT>
          With --raw: sample format [default: s16le] [possible values: s16le, s32le, f32le, u8]
      --raw-channels <RAW_CHANNELS>
          With --raw: interleaved channels (mixed to mono) [default: 1]
      --medium <MEDIUM>
          Keying medium: `auto`, `tone` (audio) or `light` (video) [default: auto] [possible values: auto, tone, taps, light]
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
          Print help (see more with '--help')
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

## `morse encode`

Renders text as Morse and writes it to stdout: WAV audio (default), headerless
PCM (`--raw`), or Y4M video of a flashing light (`--video`). Each word is
written as soon as it is rendered, so a player at the end of the pipe starts
at once. Without TEXT arguments it reads stdin and sends each line as it
arrives. It refuses to write to a terminal unless `--force` is given.

```console
$ morse encode "CQ DE W1AW" | aplay                       # Linux, ALSA
$ morse encode "CQ DE W1AW" | play -t wav -               # SoX
$ morse encode "CQ DE W1AW" | ffplay -nodisp -autoexit -
$ morse encode --wpm 25 --freq 600 "CQ DE W1AW <SK>" > cq.wav
$ morse encode --wpm 18 --farnsworth 10 "PARIS PARIS" > slow.wav
$ morse encode --snr 6 --jitter 0.1 "TEST" | morse decode -   # a noisy, hand-keyed test signal
$ morse encode --table cyrillic-ru "ПРИВЕТ МИР" | morse decode --packs ru -
$ morse encode --raw --format f32le --rate 48000 "CQ" | pacat --raw --format float32le --rate 48000 --channels 1
$ morse encode --video "SOS" | ffmpeg -i - -c:v libx264 -pix_fmt yuv420p sos.mp4
$ morse encode --video --size 320x240 --fps 25 "SOS" | ffplay -
$ tail -f messages.txt | morse encode | aplay              # each new line is sent when written
```

- WAV with text arguments has exact sizes in its header. WAV of text from
  stdin has unknown sizes (0xFFFFFFFF, as `ffmpeg` and `arecord` write to a
  pipe); when stdout is redirected to a file (`> out.wav`) the header is
  fixed at the end.
- `--format s16le|s32le|f32le|u8` sets the sample format of the WAV or raw
  output; output is mono at `--rate` (default 8000 Hz).
- `--table` (alias `--alphabet`) selects a code table: `itu` (default),
  `american` (railroad timing), or a national table (`latin-de`,
  `cyrillic-ru`, `greek`, `hebrew`, `arabic`, `wabun`, `skats`, ...; the
  `TABLES` list in `morse-core`). Characters without a code are skipped with
  a warning.
- Video is 4:2:0 (`C420jpeg`, grey picture with neutral chroma) by default,
  or `--pix mono`. The light is a square in the middle of the frame. The
  default speed for video is 12 WPM: decoding needs at least 2 frames per
  dit (`1.2 * fps / wpm`), and a warning is printed below that.
- `--snr` adds white noise (dB in 500 Hz) and `--jitter` timing jitter, for
  test signals; `--seed` makes them repeatable.

```text
Text to Morse audio (WAV, or headerless PCM with --raw) or video (--video: Y4M of a flashing light) on stdout, written as it is rendered: `morse encode "CQ DE W1AW" | aplay`, `... | ffplay -`

Usage: morse encode [OPTIONS] [TEXT]...

Arguments:
  [TEXT]...  Text to send (words joined by spaces; `<SK>`, `<AR>`... are prosigns). Without it, stdin is read and sent line by line

Options:
      --wpm <WPM>                Speed, WPM (default 20; 12 with --video, which needs 2 frames per dit)
      --farnsworth <FARNSWORTH>  Farnsworth: overall speed, WPM, below --wpm (characters keep --wpm, the gaps are stretched)
      --freq <FREQ>              Tone frequency, Hz [default: 700]
      --volume <VOLUME>          Tone amplitude, 0..1 [default: 0.5]
      --rate <RATE>              Sample rate, Hz [default: 8000]
      --snr <SNR>                Add white noise at this SNR, dB in 500 Hz (test signals; audio only)
      --jitter <JITTER>          Timing jitter, fraction of a dit (hand keying; test signals) [default: 0]
      --seed <SEED>              Seed of the noise and the jitter [default: 1]
      --table <TABLE>            Code table: `itu` (default), `american`, or a national table such as `cyrillic-ru`, `greek`, `latin-de`, `wabun`, `skats` (see `morse_core::TABLES`)
      --lead <LEAD>              Silence before and after the message, seconds [default: 0.5]
      --raw                      Headerless PCM (see --format) instead of WAV
      --format <FORMAT>          Sample format of the WAV or raw output [default: s16le] [possible values: s16le, s32le, f32le, u8]
      --video                    Y4M video of a flashing light instead of audio
      --fps <FPS>                Video frame rate [default: 30]
      --size <SIZE>              Video frame size, WxH [default: 160x120]
      --pix <PIX>                Video pixel format [default: 420] [possible values: 420, mono]
      --force                    Write even when stdout is a terminal
  -h, --help                     Print help (see more with '--help')
```

## Pipes and devices

`decode` and `stream` read stdin when the input is `-` (or `--input -`):

- WAV, recognised by its `RIFF`/`RF64` header: 8/16/24/32-bit integer or
  32/64-bit float, any channel count (mixed to mono). A data chunk whose
  size is 0, 0xFFFFFFFF or near the maximum (a WAV written to a pipe) is
  read to the end of input. `.wav` files go through the same reader, so a
  WAV saved from a pipe decodes as a file too.
- Y4M video, recognised by `YUV4MPEG2`: 4:2:0, 4:2:2, 4:4:4, 4:1:1 or mono,
  8-bit (only the luma plane is used).
- Headerless PCM with `--raw`: `--rate N` (default 8000), `--format
  s16le|s32le|f32le|u8` (default s16le), `--raw-channels N` (default 1).
  `--raw` also reads a file of raw samples.

Anything else is an error naming the formats, with exit status 1. `decode -`
reads to the end of input and decodes in one batch, as for a file; `stream -`
decodes as the input arrives. `--medium light` asks for video, `tone` and
`taps` for audio (`taps` in `decode` only); a mismatch is an error.

When stdout is closed early (`| head`), the command exits quietly with
status 0. In `stream`, the first Ctrl-C (SIGINT) stops reading, flushes the
decoder and prints the final text; a second one exits at once. In a
pipeline the program upstream usually exits on the same Ctrl-C, and the end
of its output finalises `stream` in the same way.

The examples below open real devices; the CLI itself never does (except
`morse listen` in a `capture` build).

Linux, ALSA:

```sh
arecord -q -t raw -f S16_LE -r 8000 -c 1 | morse stream --raw -          # sound card input
arecord -q -f S16_LE -r 8000 -d 30 | morse decode -                      # 30 s as WAV, then decode
morse encode "CQ DE W1AW" | aplay -q                                     # play
```

PulseAudio, or PipeWire with its PulseAudio server:

```sh
parec --raw --format=s16le --rate=8000 --channels=1 | morse stream --raw -
parec --raw --format=s16le --rate=8000 --channels=1 -d alsa_output.pci-0000_00_1f.3.analog-stereo.monitor | morse stream --raw -   # what the speakers play (`pactl list short sources`)
morse encode --raw "CQ" | pacat --raw --format=s16le --rate=8000 --channels=1
```

PipeWire native tools write and read files (`pw-record` stops on Ctrl-C):

```sh
pw-record --rate 8000 --channels 1 rec.wav && morse decode rec.wav
morse encode "CQ DE W1AW" > cq.wav && pw-play cq.wav
```

macOS (SoX from Homebrew, or ffmpeg with AVFoundation):

```sh
rec -q -t raw -b 16 -e signed -r 8000 -c 1 - | morse stream --raw -    # sox -d does the same
morse encode "CQ DE W1AW" | play -q -t wav -
ffmpeg -f avfoundation -list_devices true -i ""                       # list devices
ffmpeg -v error -f avfoundation -i ":0" -ac 1 -ar 8000 -f s16le - | morse stream --raw -
ffmpeg -v error -f avfoundation -framerate 30 -i "0" -pix_fmt gray -f yuv4mpegpipe - | morse stream -   # camera
```

WSL: WSLg (Windows 11) runs a PulseAudio server, so `parec` and `pacat`
above work as on Linux (package `pulseaudio-utils`). Without WSLg, run the
Windows `ffmpeg.exe` from WSL and pipe its output in:

```sh
ffmpeg.exe -list_devices true -f dshow -i dummy
ffmpeg.exe -v error -f dshow -i audio="Microphone (USB Audio)" -ac 1 -ar 8000 -f s16le - | morse stream --raw -
morse encode "CQ" | ffplay.exe -nodisp -autoexit -
```

Webcams (V4L2) and video files through ffmpeg:

```sh
ffmpeg -v error -f v4l2 -framerate 30 -video_size 640x480 -i /dev/video0 -pix_fmt gray -f yuv4mpegpipe - | morse stream -
ffmpeg -v error -i light.mp4 -pix_fmt gray -f yuv4mpegpipe - | morse decode -
ffmpeg -v error -i radio.mp3 -ac 1 -ar 8000 -f wav - | morse decode -
```

A grey (`-pix_fmt gray`) Y4M stream is the smallest; 4:2:0 also works. For a
camera, a frame rate of at least 2 frames per dit is needed (`1.2 * fps /
WPM >= 2`, so 18 WPM at 30 fps).

Keying a transmitter, a serial port or a GPIO pin is out of scope: `morse
encode` writes audio and video only.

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
