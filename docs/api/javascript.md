# JavaScript / WebAssembly API (`morse.js`)

A dependency-free ES module (`bindings/wasm/morse.js`, types in
`morse.d.ts`) over `morse.wasm`, which holds the decoder. It runs in
browsers (pages, workers, AudioWorklets) and in Node 18 and newer. The
module has no imports and needs no bundler. Results and events are plain
objects with the [JSON schemas](json.md).

## Setup

Build `morse.wasm` (a toolchain with the `wasm32-unknown-unknown` target):

```sh
cargo build --profile lite --target wasm32-unknown-unknown -p morse-wasm
cp target/wasm32-unknown-unknown/lite/morse_wasm.wasm bindings/wasm/morse.wasm
# or: scripts/build-bindings.sh wasm
```

Serve or ship `morse.js`, `morse.d.ts` and `morse.wasm` together, and the
`.mpk` packs you need. Build details:
[bindings/wasm/README.md](../../bindings/wasm/README.md).

```js
import { MorseDecoder, MorseError } from "./morse.js";
const md = await MorseDecoder.load();   // fetches ./morse.wasm next to morse.js
```

## Typical call sequence

1. `MorseDecoder.load()` once (per page, worker or Node process).
2. Optional: `md.loadPack(bytes)` for each extra alphabet.
3. Batch: `md.decodePcm(float32, sampleRate, config)`; several stations
   in one recording: `md.decodeChannels(float32, sampleRate)`.
4. Stream: `const s = md.stream(sampleRate, config)`; for each chunk
   `s.push(chunk)` returns that chunk's events; `s.text` is what to show;
   `s.flush()` at the end; `s.close()` (or `using s = ...`).
5. Session: `s.snapshot()` (an object), store it with `JSON.stringify`,
   later `md.resume(sampleRate, snapshot)`.

A complete Node script, run with Node on the freshly built `morse.wasm`
and the synthetic fixture `paris_20wpm_clean.f32` (raw float32, 8000 Hz):

```js
// Batch, streaming and session resume with morse.js (Node 18+).
//   node example.mjs path/to/morse.js clip.f32 8000 packs/ru.mpk
import { readFile } from "node:fs/promises";
import { pathToFileURL } from "node:url";
import { resolve } from "node:path";

const [modPath, f32Path, rate, packPath] = process.argv.slice(2);
const { MorseDecoder, MorseError } = await import(pathToFileURL(resolve(modPath)).href);

const md = await MorseDecoder.load();          // morse.wasm next to morse.js
console.log("morse", md.version);

const buf = await readFile(f32Path);           // raw little-endian float32
const x = new Float32Array(buf.buffer, buf.byteOffset, buf.byteLength / 4);
const sr = Number(rate);

// 1. batch
const r = md.decodePcm(x, sr, { beam: 16 });
console.log("batch:", r.text, r.wpm, r.status);

// 2. streaming: 20 ms chunks; the wrapper applies the host contract
const s = md.stream(sr);
const chunk = sr / 50;
let finals = "";
for (let i = 0; i < x.length; i += chunk) {
  for (const ev of s.push(x.subarray(i, i + chunk))) {
    if (ev.kind === "final") finals += ev.text;
  }
}
for (const ev of s.flush()) if (ev.kind === "final") finals += ev.text;
console.log("stream:", finals, "| text:", s.text);

// 3. session: snapshot (object), store as JSON, resume
const snap = JSON.stringify(s.snapshot({ textContext: false }));
s.close();
const s2 = md.resume(sr, snap, { halfLifeS: 600 });
s2.push(x);
s2.flush();
console.log("resumed:", s2.text);
s2.close();

// priors by hand and a language pack
md.loadPack(await readFile(packPath));
console.log(md.decodePcmWithPriors(x, sr, { packs: ["en", "ru"] }, { wpm: 20, carrier_hz: 700 }).text);

try {
  md.stream(sr, { bema: 8 });
} catch (e) {
  console.log("error:", e instanceof MorseError, e.message);
}
```

Output:

```text
morse 0.2.0
batch: PARIS CQ DE W1ABC K 19.912664 ok
stream: PARIS CQ DE W1ABC K | text: PARIS CQ DE W1ABC K
resumed: PARIS CQ DE W1ABC K
PARIS CQ DE W1ABC K
error: true unknown config key `bema`
```

In a browser, take the samples from an `AudioWorklet` (128-sample
Float32Array blocks at the context's `sampleRate`) or from
`AudioBuffer.getChannelData(0)` after `decodeAudioData`, and fetch packs
with `md.loadPack(await (await fetch("packs/ru.mpk")).arrayBuffer())`.

## `class MorseDecoder`

One loaded `morse.wasm` instance. Everything it creates (streams, loaded
packs) belongs to that instance.

| Member | Description |
|---|---|
| `static load(source?) -> Promise<MorseDecoder>` | Loads and instantiates `morse.wasm`. `source`: URL or path (`string`, `URL`; relative to the page in a browser), `ArrayBuffer` or typed array of the bytes, a `Response`, or a compiled `WebAssembly.Module`. Default: `morse.wasm` next to `morse.js` (in Node read from disk for `file:` URLs). Rejects when the file cannot be fetched or is from an incompatible build. |
| `version: string` | Library version, e.g. `"0.2.0"`. |
| `defaultConfig() -> object` | The default [configuration](json.md#configuration). |
| `decodePcm(samples, sampleRate, config?) -> DecodeResult` | Batch-decodes mono samples. `samples`: `Float32Array` (copied) or an array-like of numbers, at most 2^28 per call. `sampleRate`: whole Hz, 1000..384000. `config`: configuration object (flat or under `decoder`). Returns the [decode result](json.md#decode-result) of one carrier, the strongest keyed one; a `channels` setting other than `"all"` throws (use `decodeChannels`). Throws `MorseError` for invalid input. Synchronous: a long clip blocks the thread, so decode in a worker on a page. |
| `decodeChannels(samples, sampleRate, config?) -> ChannelDecode[]` | Multi-channel batch decode: every carrier `config.channels` selects (`"all"` by default, `"strongest"`, `{top_n: {n, min_snr_db}}`), strongest first, as `[{id, freq_hz, snr_db, freq_range_hz, result}]` ([multi-channel result](json.md#multi-channel-result)); `[]` when none is found. Tone input only, no priors. |
| `decodePcmWithPriors(samples, sampleRate, config?, priors?) -> DecodeResult` | Batch decode with [priors](json.md#priors) (`{wpm, carrier_hz, alphabet, packs, codes, polarity, front_end, weight}`). |
| `stream(sampleRate, config?, priors?) -> MorseStream` | New streaming decoder. `config.pin_hz` (0 < f < sampleRate / 2) fixes the carrier. A stream follows one carrier: a `channels` setting other than `"all"` throws. |
| `resume(sampleRate, snapshot, { config, elapsedS, halfLifeS }?) -> MorseStream` | New stream continuing a snapshot (object or JSON string). WebAssembly has no clock: unless `elapsedS` is given, the time since the snapshot comes from its `created_unix_ms` and `Date.now()`. `halfLifeS` (default 600 s) sets how fast the beliefs fade. A snapshot from a newer library throws `MorseError`. |
| `loadPack(bytes) -> PackInfo` | Loads a language pack (`.mpk` bytes: `ArrayBuffer`, `Uint8Array` or any typed array). Returns `{id, name, lang, table}`; name the id in `packs`. Loading the same pack again is free. Packs stay loaded for the life of the instance. |
| `loadedPacks() -> PackInfo[]` | Every pack loaded in this instance, the built-in `en` first. |
| `dead: string \| null` | `null` while usable; after a WebAssembly trap, why it died. |
| `raw`, `w` | The raw `md_*` exports, and the same wrapped so that a trap marks the instance dead (see below). |

Configurations, priors and snapshots are serialised with `JSON.stringify`;
`NaN` and `Infinity` in them throw `MorseError`.

## `class MorseStream`

| Member | Description |
|---|---|
| `push(samples) -> StreamEvent[]` | Feeds mono samples (any chunk size) at the stream's rate and returns the [events](json.md#stream-events) produced since the last call: `partial`, `revise`, `final`, `meta`, and `code` with code packs. |
| `flush() -> StreamEvent[]` | End of input: everything becomes final; returns the remaining events. The model resets; stream time continues and the stream can be fed again. |
| `text: string` | Final text followed by the provisional segments in `seg` order (kept by the wrapper from the events it returned). |
| `finalText: string` | Text of all final segments. |
| `segments: Map<number, string>` | Provisional segments, `seg -> text`. |
| `meta` | The last `meta` event, or `undefined`. |
| `sampleRate: number` | Hz. |
| `nativeText() -> string` | The same text computed inside the decoder (for checks). |
| `snapshot({ textContext = true }?) -> object` | What the decoder has learned ([snapshot](json.md#session-snapshot)), stamped with `Date.now()`; `textContext: false` leaves the decoded characters out. |
| `close()`, `[Symbol.dispose]()` | Frees the decoder in wasm memory. Calls after `close()` throw `MorseError("stream is closed")`. An unclosed stream is freed by a `FinalizationRegistry` when it is garbage-collected, eventually; close streams you are done with. |

The wrapper applies the host contract for you (`text`, `finalText`,
`segments`). If you keep your own display, apply the events as in
[json.md](json.md#host-contract-and-guarantees).

## `class MorseError extends Error`

Thrown for invalid samples, sample rates, configurations, priors,
snapshots and packs, for calls on a closed stream, and for calls on a dead
instance.

## Instance death after a trap

A panic inside WebAssembly is a trap (`WebAssembly.RuntimeError`), and
memory exhausted inside the decoder traps too. The instance is then in an
unknown state: the wrapper sets `md.dead` and throws `MorseError` from the
trapping call and from every later call on that instance and its streams.
Recover by loading a new `MorseDecoder` (and loading packs again). A
failed allocation for the samples themselves is reported as a
`MorseError` without killing the instance.

## Threads and memory

An instance is single-threaded; use one per worker. Each stream holds
about 30 s of baseband history (`history_s`). Memory grows as needed and
is not returned to the browser while the instance lives.

## Raw exports (`md_*`)

`morse.wasm` exports a C-style API that `morse.js` wraps; the web pages
of this repository also call some of them directly. They use
`md_alloc`/`md_free` buffers in wasm memory and return lengths of JSON
written to an output buffer (`md_out_ptr(handle)` or `md_global_ptr()`).
Main groups: stream handles (`md_new`, `md_new_cfg`, `md_new_pinned`,
`md_new_priors`, `md_resume`, `md_push`, `md_poll`, `md_flush`,
`md_text`, `md_snapshot`, `md_drop`), batch (`md_decode`,
`md_decode_cfg`, `md_decode_priors`, `md_decode_channels`), packs
(`md_load_pack`, `md_pack_load`, `md_set_packs`, `md_loaded_packs`), a band scanner (`md_scan_new`,
`md_scan_push`, `md_scan_peaks`, `md_scan_drop`), and tools
(`md_keying`, `md_redecode`, `md_video_find`). Errors: constructors
return 0, length-returning calls return a negative length or a result
with an `"error"` field, and `md_last_error()` writes the reason to the
global output. `md_abi_version()` is 1. Prefer `morse.js`; the
signatures are documented in `crates/morse-wasm/src/lib.rs`.
