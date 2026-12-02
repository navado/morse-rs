# Python API (`morse_rs`)

A PyO3 extension with a small pure-Python layer: one abi3 wheel for
CPython 3.9 and newer. numpy is optional. Results and events are plain
`dict`s with the [JSON schemas](json.md); type hints are in
`morse_rs/__init__.pyi` (they need no numpy).

## Setup

```sh
pip install morse_rs-<version>-cp39-abi3-<platform>.whl     # from the releases page
# or build it:
pip install maturin
maturin build --release -m bindings/python/Cargo.toml -o target/wheels
pip install target/wheels/morse_rs-*.whl
```

```python
import morse_rs
print(morse_rs.__version__)          # "0.2.0"
```

Build and test details: [bindings/python/README.md](../../bindings/python/README.md).

## Typical call sequence

1. Optional, once per process: `morse_rs.load_pack("packs/ru.mpk")`.
2. Batch: `decode_file(path)` or `decode_pcm(samples, sr)`; several
   stations in one recording: `decode_channels(samples, sr)`.
3. Stream: `d = StreamDecoder(sr)`, then `d.push(chunk)` for each chunk
   (returns that chunk's events), `d.flush()` at the end; `d.text` is what
   to show.
4. Session: `snap = d.snapshot()` (a dict), store it as JSON, later
   `StreamDecoder.resume(sr, snap)`; or `priors_from_snapshot(snap)` for
   a batch decode.

A complete script, run with the wheel built from this repository on the
synthetic fixture `paris_20wpm_clean.wav` (a 16-bit mono WAV at 8000 Hz)
from the repository root:

```python
"""Batch, streaming and session resume with morse_rs.

    python example.py clip.wav        # a 16-bit mono WAV
"""
import sys
import wave

import morse_rs

path = sys.argv[1]

# 1. batch
r = morse_rs.decode_file(path, beam=16)
print("batch:", r["text"], r["wpm"], r["status"])

# read the samples for streaming (16-bit mono WAV -> raw int16 bytes)
with wave.open(path, "rb") as w:
    sr = w.getframerate()
    pcm = w.readframes(w.getnframes())

# 2. streaming: push 20 ms chunks, apply the events
d = morse_rs.StreamDecoder(sr)
final_text, provisional = "", {}
chunk = sr // 50 * 2  # bytes per 20 ms of int16
for i in range(0, len(pcm), chunk):
    for ev in d.push(pcm[i : i + chunk], dtype="i16"):
        if ev["kind"] == "partial":
            provisional[ev["seg"]] = ev["text"]
        elif ev["kind"] == "revise":
            if ev["text"]:
                provisional[ev["seg"]] = ev["text"]
            else:
                provisional.pop(ev["seg"], None)
        elif ev["kind"] == "final":
            provisional.pop(ev["seg"], None)
            final_text += ev["text"]
for ev in d.flush():
    if ev["kind"] == "final":
        final_text += ev["text"]
print("stream:", final_text, "| text:", d.text)
assert d.text == final_text

# 3. session: snapshot (a dict), store as JSON, resume
snap = d.snapshot(text_context=False)
d2 = morse_rs.StreamDecoder.resume(sr, snap, half_life_s=600)
d2.push(pcm, dtype="i16")
d2.flush()
print("resumed:", d2.text)

# priors for a batch decode of the same station
p = morse_rs.priors_from_snapshot(snap)
print("priors:", p)
print("batch with priors:", morse_rs.decode_pcm(pcm, sr, p, dtype="i16")["text"])

# manual priors and a language pack
morse_rs.load_pack("packs/ru.mpk")
print([p["id"] for p in morse_rs.loaded_packs()])
print(morse_rs.decode_pcm(pcm, sr, morse_rs.Priors(wpm=20, carrier_hz=700), dtype="i16", packs=["en", "ru"])["text"])

try:
    morse_rs.decode_pcm(pcm, sr, dtype="i16", bema=8)
except morse_rs.MorseError as e:
    print("error:", e)
```

Output:

```text
batch: PARIS CQ DE W1ABC K 19.912664 ok
stream: PARIS CQ DE W1ABC K | text: PARIS CQ DE W1ABC K
resumed: PARIS CQ DE W1ABC K
priors: {'wpm': 19.912664, 'carrier_hz': 699.89874, 'alphabet': None, 'packs': [], 'codes': [], 'polarity': None, 'front_end': 'tone', 'weight': 0.99837244}
batch with priors: PARIS CQ DE W1ABC K
['en', 'ru']
PARIS CQ DE W1ABC K
error: unknown config key `bema`
```

With numpy, `decode_pcm(np_array, sr)` and `d.push(np_chunk)` take
float or integer arrays directly (no `dtype`).

## Samples

Every function that takes samples (`samples` / `chunk`) accepts:

| Type | Interpretation |
|---|---|
| numpy array, 1-D | float arrays as is (converted to float32); integer arrays scaled by their type's range (`int16` divided by 32768). A 2-D array is an error: mix to mono first. |
| `array.array("f")`, list, any iterable of numbers | float samples. |
| `bytes`, `bytearray`, `memoryview` | raw little-endian samples; `dtype="f32"` (float32) or `dtype="i16"` (int16) is required. A `memoryview` with format `"f"` or `"h"` needs no `dtype`. |

`dtype` with an array or list is an error. NaN and infinite samples count
as 0. Sample rates: whole numbers of Hz, 1000 to 384000.

## Configuration as keyword arguments

`**config` keyword arguments are the [configuration](json.md#configuration):
flat decoder keys (`beam=16`, `lm_weight=0.5`, `packs=["en","ru"]`,
`codes=["ham"]`), stream keys (`history_s=10`), `decoder={...}`, and
`pin_hz=700` for a stream. They are serialised to JSON; NaN or infinity
raise `MorseError`. `default_config()` returns every key with its default.
`channels=` applies to `decode_channels` only; `decode_pcm`, `decode_file`
and `StreamDecoder` raise `MorseError` for any value other than the
default `"all"`.

## Functions

### `decode_pcm(samples, sr, priors=None, *, dtype=None, **config) -> dict`

Batch-decodes mono samples at `sr` Hz.

- `samples`: see [Samples](#samples). `sr`: int, Hz.
- `priors`: `Priors` or a dict ([priors](json.md#priors)), e.g. from
  `priors_from_snapshot`; `None`: no priors.
- `dtype`: `"f32"` or `"i16"` for raw bytes.
- Returns the [decode result](json.md#decode-result): `text`, `raw`,
  `carrier_hz`, `wpm`, `snr_db`, `timing_misfit`, `status`, plus
  `segments`, `tokens`, `warnings` when not empty. One carrier, the
  strongest keyed one.
- Raises `MorseError` for invalid arguments, configuration or priors.
- Releases the GIL while decoding.

### `decode_channels(samples, sr, *, dtype=None, **config) -> list[dict]`

Multi-channel batch decode: every carrier that `channels` selects
(`"all"` by default, `"strongest"`, `{"top_n": {"n": 3, "min_snr_db": 6}}`),
each decoded on its own. Returns a list, strongest first, of `{"id",
"freq_hz", "snr_db", "freq_range_hz", "result"}`
([multi-channel result](json.md#multi-channel-result)), where `result` is
as from `decode_pcm`; `[]` when no carrier is found. Tone input only, no
priors. Releases the GIL.

```python
for ch in morse_rs.decode_channels(samples, 8000, channels={"top_n": {"n": 3, "min_snr_db": 6}}):
    print(f'{ch["freq_hz"]:.0f} Hz: {ch["result"]["text"]}')
```

### `decode_file(path, **config) -> dict`

Batch-decodes a WAV file (integer or float, any channel count, mixed to
mono) or a `.y4m` video (the name covers both). `path`: `str` or `os.PathLike`. Same result as
`decode_pcm`. Raises `OSError` when the file cannot be read and
`MorseError` when it is not a supported file or the configuration is
invalid. Releases the GIL.

### `default_config() -> dict`

The default configuration: stream keys, decoder keys under `"decoder"`.

### `load_pack(pack) -> dict`

Loads a language pack: `.mpk` bytes (`bytes`, `bytearray`, `memoryview`)
or a path (`str`, `os.PathLike`). Returns [pack info](json.md#pack-info)
`{"id", "name", "lang", "table"}`; name the id in `packs=[...]`. Loading
the same pack again is free; packs stay loaded for the life of the
process. Raises `OSError` for an unreadable path and `MorseError` for an
invalid pack.

### `loaded_packs() -> list[dict]`

Every loaded pack, the built-in `en` first.

### `priors_from_snapshot(snapshot, elapsed_s=None, half_life_s=None) -> dict`

The priors a snapshot gives `elapsed_s` seconds after it was taken
(`None`: from the wall clock and the snapshot's `created_unix_ms`), with
half-life `half_life_s` (`None`: 600 s). `snapshot`: dict, JSON `str` or
UTF-8 `bytes`. Pass the result as `priors` to `decode_pcm`.

### `class Priors(dict)`

`Priors(wpm=None, carrier_hz=None, alphabet=None, packs=None, codes=None,
polarity=None, front_end=None, weight=None)`: a dict of the keys that are
not `None`. A plain dict works as well. Keys and ranges:
[json.md](json.md#priors).

### `class StreamDecoder`

| Member | Description |
|---|---|
| `StreamDecoder(sr, priors=None, **config)` | New decoder for mono audio at `sr` Hz. `priors`: start from priors. `pin_hz=` fixes the carrier. A stream follows one carrier: `channels=` other than `"all"` raises `MorseError`. |
| `StreamDecoder.resume(sr, snapshot, half_life_s=None, **config)` (classmethod) | New decoder continuing a snapshot (dict, JSON `str` or `bytes`). Beliefs fade with the time since it was taken, half-life `half_life_s` seconds (`None`: 600). The sample rate comes first; passing the snapshot first raises `TypeError`. A snapshot from a newer library raises `MorseError`. |
| `push(samples, *, dtype=None) -> list[dict]` | Feeds samples (any chunk size) and returns the [events](json.md#stream-events) produced since the last call: `partial`, `revise`, `final`, `meta`, `code`. Releases the GIL while decoding. |
| `flush() -> list[dict]` | End of input: everything becomes final; returns the remaining events. The model resets; stream time continues and the decoder can be fed again. |
| `text` (property) | Final text followed by the provisional segments: what a host following the event contract shows. |
| `snapshot(text_context=True) -> dict` | What the decoder has learned ([snapshot](json.md#session-snapshot)); `text_context=False` leaves the decoded characters out. Store it with `json.dumps`. |
| `sr` | The sample rate, Hz. |

Host contract: keep the final text and a dict `seg -> text` of
provisional segments; `partial` adds, `revise` replaces (empty text:
delete), `final` deletes and appends. Final text never changes.

### `MorseError`

A subclass of `ValueError`. Raised for invalid arguments, configuration,
priors, snapshots and packs, sample rates outside 1000..384000 Hz, and
internal decoder errors (a caught Rust panic, message `internal error
(panic): ...`). After a panic inside a stream call, that stream raises
`MorseError` on every later call; create a new one.

### Thread safety

All functions release the GIL while decoding, so several threads can
decode in parallel. A `StreamDecoder` must be used by one thread at a
time: a call while another thread is inside a call on the same decoder
raises `RuntimeError` (already borrowed).

## Native module

`morse_rs._native` is the extension module: `decode_pcm(bytes, sr,
config_json, priors_json, dtype)`, `Stream`, ... with JSON strings in and
out (stub: `_native.pyi`). Use the `morse_rs` functions above; the native
layer is an implementation detail.
