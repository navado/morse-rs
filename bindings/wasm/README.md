# WebAssembly: `morse.js`

A dependency-free ES module over the C-style exports of `crates/morse-wasm`
(no wasm-bindgen; the module has no imports). Types in `morse.d.ts`.

## Build

```sh
# needs a toolchain with the wasm32-unknown-unknown target
cargo build --profile lite --target wasm32-unknown-unknown -p morse-wasm
cp target/wasm32-unknown-unknown/lite/morse_wasm.wasm bindings/wasm/morse.wasm
# or: scripts/build-bindings.sh wasm
```

`lite` (workspace profile): opt-level z, fat LTO, panic abort, stripped.
The decoder only (no generator, eval, ffmpeg). `lite` is for WebAssembly
only (a wasm panic traps either way); native libraries use `mobile`.

## Use

```js
import { MorseDecoder } from "./morse.js";

const md = await MorseDecoder.load();                 // ./morse.wasm next to morse.js
// or MorseDecoder.load("/static/morse.wasm"), load(bytes), load(module)

const r = md.decodePcm(float32Samples, 8000, { beam: 16 });
console.log(r.text, r.wpm);

const s = md.stream(48000);                           // { pin_hz: 700 } fixes the carrier
for (const ev of s.push(chunk)) { /* partial / revise / final / meta */ }
el.textContent = s.text;                              // final + provisional, in seg order
s.flush();
s.close();
```

In an AudioWorklet or a page, feed mono Float32 chunks of any size; the
decoder works on a fixed grid of stream time, so results do not depend on
chunk sizes. Sample rates: 1000..=384000 Hz (whole numbers); out-of-range
rates and settings throw `MorseError`.

Language packs other than the built-in `en` are not inside `morse.wasm`
(it stays small): fetch the `.mpk` files you need (the repository's
`packs/`) and load them once.

```js
md.loadPack(await (await fetch("packs/ru.mpk")).arrayBuffer());  // {id: "ru", ...}
md.decodePcm(x, 8000, { packs: ["en", "ru"] });
```

`md.resume(sampleRate, snapshot, { config, elapsedS, halfLifeS })` takes
the sample rate first, as `md.stream(sampleRate)` does.

Errors: invalid input throws `MorseError`. A WebAssembly trap (a decoder
bug, or memory exhausted inside it) leaves the instance in an unknown
state: the wrapper marks it dead (`md.dead` says why) and every later call
throws; load a new `MorseDecoder`. A failed allocation for samples is not a
trap: it throws and the instance stays usable.

## Compatibility

The raw exports used by `web/light` and `web/band-live` (`md_new`,
`md_new_pinned`, `md_push`, `md_poll`, `md_flush`, `md_out_ptr`, `md_decode`,
`md_keying`, `md_global_ptr`, `md_scan_*`, `md_alloc`, `md_free`, `md_drop`)
keep their signatures; the wrapper uses the additive `md_new_cfg`,
`md_decode_cfg`, `md_text`, `md_version`, `md_default_config`,
`md_alloc_bytes`, `md_free_bytes`, `md_global_len`, `md_load_pack`.

On bad input the legacy exports no longer trap: `md_new`, `md_new_pinned`
and `md_scan_new` return 0 (null) for a sample rate outside 1000..=384000
Hz or a carrier outside (0, Nyquist); `md_decode`, `md_keying` and
`md_redecode` return their empty result with an `"error"` field;
`md_set_packs` returns -2 for invalid UTF-8 (and -1 for an unknown id, as
before) and keeps the active packs; `md_alloc` / `md_alloc_u8` return 0
when memory cannot grow. `md_last_error()` puts the reason in the global
output and returns its length (0: the last such call succeeded).
`md_out_len(h)` is the length of a handle's last output;
`md_abi_version()` the interface version (1).

## Tests

```sh
node --test bindings/wasm/test/morse.test.mjs   # MORSE_WASM, MORSE_FIXTURES optional
```

Batch, config errors, the event contract against the decoder's own text,
200 ms letter latency, and the legacy exports as the tools call them.
