# WebAssembly: `morse.js`

A dependency-free ES module over the C-style exports of `crates/morse-wasm`
(no wasm-bindgen; the module has no imports). Types in `morse.d.ts`.

Full reference (`MorseDecoder`, `MorseStream`, errors, instance death
after a trap, the raw `md_*` exports, a complete example):
[docs/api/javascript.md](../../docs/api/javascript.md). Configuration keys,
results and events: [docs/api/json.md](../../docs/api/json.md).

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

## Quick start

```js
import { MorseDecoder } from "./morse.js";

const md = await MorseDecoder.load();                 // ./morse.wasm next to morse.js
// or MorseDecoder.load("/static/morse.wasm"), load(bytes), load(module)

const r = md.decodePcm(float32Samples, 8000, { beam: 16 });
console.log(r.text, r.wpm);
for (const ch of md.decodeChannels(float32Samples, 8000)) console.log(ch.freq_hz, ch.result.text);  // every station

const s = md.stream(48000);                           // { pin_hz: 700 } fixes the carrier
for (const ev of s.push(chunk)) { /* partial / revise / final / meta / code */ }
el.textContent = s.text;                              // final + provisional, in seg order
s.flush();
s.close();

md.loadPack(await (await fetch("packs/ru.mpk")).arrayBuffer());  // {id: "ru", ...}
md.loadedPacks();                                     // [{id: "en", ...}, {id: "ru", ...}]
md.decodePcm(x, 8000, { packs: ["en", "ru"] });
```

Language packs other than the built-in `en` are not inside `morse.wasm`
(it stays small): fetch the `.mpk` files you need and load them once.

## Raw exports

The web pages of this repository (`web/light`, `web/band-live`) call some
raw exports directly (`md_new`, `md_new_pinned`, `md_push`, `md_poll`,
`md_flush`, `md_out_ptr`, `md_decode`, `md_keying`, `md_global_ptr`,
`md_scan_*`, `md_alloc`, `md_free`, `md_drop`); their signatures are
stable (`md_abi_version()` is 1). They return null, -1 or a result with
an `"error"` field on bad input instead of trapping, and
`md_last_error()` gives the reason. Summary in
[docs/api/javascript.md](../../docs/api/javascript.md#raw-exports-md_);
signatures in `crates/morse-wasm/src/lib.rs`.

## Tests

```sh
node --test bindings/wasm/test/morse.test.mjs   # MORSE_WASM, MORSE_FIXTURES optional
```

Batch, config errors, the event contract against the decoder's own text,
200 ms letter latency, and the raw exports as the tools call them.
