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
The decoder only (no generator, eval, ffmpeg).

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
chunk sizes.

## Compatibility

The raw exports used by `tools/light` and `tools/band-live` (`md_new`,
`md_new_pinned`, `md_push`, `md_poll`, `md_flush`, `md_out_ptr`, `md_decode`,
`md_keying`, `md_global_ptr`, `md_scan_*`, `md_alloc`, `md_free`, `md_drop`)
are unchanged; the wrapper uses the additive `md_new_cfg`, `md_decode_cfg`,
`md_text`, `md_version`, `md_default_config`, `md_alloc_bytes`,
`md_free_bytes`, `md_global_len`.

## Tests

```sh
node --test bindings/wasm/test/morse.test.mjs   # MORSE_WASM, MORSE_FIXTURES optional
```

Batch, config errors, the event contract against the decoder's own text,
200 ms letter latency, and the legacy exports as the tools call them.
