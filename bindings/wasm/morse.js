// morse-rs WebAssembly wrapper (ES module, no dependencies).
//
//   import { MorseDecoder } from "./morse.js";
//   const md = await MorseDecoder.load();            // ./morse.wasm next to this file
//   md.decodePcm(float32, 8000).text;
//   const s = md.stream(48000, { beam: 16 });
//   s.push(chunk);  s.text;  s.flush();  s.close();
//
// Talks to the C-style exports of crates/morse-wasm (md_*); no wasm-bindgen.

const enc = new TextEncoder();
const dec = new TextDecoder();

async function wasmSource(src) {
  if (src instanceof WebAssembly.Module) return src;
  if (src instanceof ArrayBuffer || ArrayBuffer.isView(src)) return src;
  if (typeof Response !== "undefined" && src instanceof Response) return src.arrayBuffer();
  const base = globalThis.location?.href ?? import.meta.url;
  const url = src instanceof URL ? src : new URL(String(src ?? "./morse.wasm"), src ? base : import.meta.url);
  if (url.protocol === "file:") {
    const fs = await import("node:fs/promises");
    return fs.readFile(url);
  }
  const r = await fetch(url);
  if (!r.ok) throw new Error(`morse: cannot load ${url}: HTTP ${r.status}`);
  return r.arrayBuffer();
}

/** Error raised for invalid configs and arguments. */
export class MorseError extends Error {
  constructor(message) {
    super(message);
    this.name = "MorseError";
  }
}

export class MorseDecoder {
  /** @param {WebAssembly.Instance} instance */
  constructor(instance) {
    this.w = instance.exports;
    for (const k of ["md_new_cfg", "md_decode_cfg", "md_text", "md_alloc_bytes"]) {
      if (typeof this.w[k] !== "function") throw new MorseError(`morse.wasm is too old: no ${k} export`);
    }
    this._buf = 0; // f32 scratch buffer in wasm memory
    this._bufN = 0;
  }

  /** Load and instantiate morse.wasm (URL, path, bytes, Response or Module). */
  static async load(source) {
    const src = await wasmSource(source);
    const inst = src instanceof WebAssembly.Module ? await WebAssembly.instantiate(src, {}) : (await WebAssembly.instantiate(src, {})).instance;
    return new MorseDecoder(inst);
  }

  _str(ptr, len) {
    return dec.decode(new Uint8Array(this.w.memory.buffer, ptr, len));
  }

  _global(len) {
    return this._str(this.w.md_global_ptr(), len);
  }

  /** Copy samples into the scratch buffer; returns its pointer. */
  _put(samples) {
    const x = samples instanceof Float32Array ? samples : Float32Array.from(samples);
    if (x.length > this._bufN) {
      if (this._buf) this.w.md_free(this._buf, this._bufN);
      this._bufN = Math.max(x.length, 4096);
      this._buf = this.w.md_alloc(this._bufN);
    }
    new Float32Array(this.w.memory.buffer, this._buf, x.length).set(x);
    return [this._buf, x.length];
  }

  /** Run `f(ptr, len)` with the config JSON in wasm memory. */
  _withConfig(config, f) {
    if (config == null || Object.keys(config).length === 0) return f(0, 0);
    return this._withText(JSON.stringify(config), f);
  }

  /** Run `f(ptr, len)` with a string (UTF-8) in wasm memory. */
  _withText(s, f) {
    const b = enc.encode(s);
    const p = this.w.md_alloc_bytes(b.length);
    new Uint8Array(this.w.memory.buffer, p, b.length).set(b);
    try {
      return f(p, b.length);
    } finally {
      this.w.md_free_bytes(p, b.length);
    }
  }

  /** Library version, e.g. "0.1.0". */
  get version() {
    return this._global(this.w.md_version());
  }

  /** Default settings: stream keys, decoder keys under `decoder`. */
  defaultConfig() {
    return JSON.parse(this._global(this.w.md_default_config()));
  }

  /**
   * Batch-decode mono PCM.
   * @param {Float32Array|number[]} samples
   * @param {number} sampleRate
   * @param {object} [config] decoder settings (flat or under `decoder`)
   */
  decodePcm(samples, sampleRate, config) {
    const [ptr, n] = this._put(samples);
    const r = this._withConfig(config, (cp, cl) => this.w.md_decode_cfg(ptr, n, sampleRate >>> 0, cp, cl));
    if (r < 0) throw new MorseError(this._global(-r));
    return JSON.parse(this._global(r));
  }

  /**
   * Streaming decoder.
   * @param {number} sampleRate
   * @param {object} [config] settings; `pin_hz` fixes the carrier
   */
  stream(sampleRate, config, priors) {
    const h = priors == null
      ? this._withConfig(config, (cp, cl) => this.w.md_new_cfg(sampleRate >>> 0, cp, cl))
      : (this._need("md_new_priors"), this._withConfig(config, (cp, cl) => this._withText(JSON.stringify(priors), (pp, pl) => this.w.md_new_priors(sampleRate >>> 0, cp, cl, pp, pl))));
    if (!h) throw new MorseError(this._global(this.w.md_global_len()));
    return new MorseStream(this, h, sampleRate);
  }

  _need(k) {
    if (typeof this.w[k] !== "function") throw new MorseError(`morse.wasm is too old: no ${k} export`);
  }

  /**
   * Batch-decode with manual priors (`{wpm, carrier_hz, alphabet, packs,
   * polarity, front_end, weight}`).
   */
  decodePcmWithPriors(samples, sampleRate, config, priors) {
    this._need("md_decode_priors");
    const [ptr, n] = this._put(samples);
    const r = this._withConfig(config, (cp, cl) => this._withText(JSON.stringify(priors ?? {}), (pp, pl) => this.w.md_decode_priors(ptr, n, sampleRate >>> 0, cp, cl, pp, pl)));
    if (r < 0) throw new MorseError(this._global(-r));
    return JSON.parse(this._global(r));
  }

  /**
   * A stream decoder resuming a snapshot (object or JSON from
   * `MorseStream.snapshot()`). The page has a clock and WebAssembly has
   * none: the time since the snapshot comes from its `created_unix_ms` and
   * `Date.now()` unless `elapsedS` is given. `halfLifeS` (default 600 s)
   * sets how fast its beliefs fade.
   */
  resume(sampleRate, snapshot, { config, elapsedS, halfLifeS } = {}) {
    this._need("md_resume");
    const snap = typeof snapshot === "string" ? JSON.parse(snapshot) : snapshot;
    const created = snap?.header?.created_unix_ms;
    const el = elapsedS ?? (created ? Math.max(0, (Date.now() - created) / 1000) : -1);
    const h = this._withConfig(config, (cp, cl) => this._withText(JSON.stringify(snap), (sp, sl) => this.w.md_resume(sampleRate >>> 0, cp, cl, sp, sl, el, halfLifeS ?? 0)));
    if (!h) throw new MorseError(this._global(this.w.md_global_len()));
    return new MorseStream(this, h, sampleRate);
  }
}

const registry = typeof FinalizationRegistry !== "undefined" ? new FinalizationRegistry(({ w, h }) => w.md_drop(h)) : null;

export class MorseStream {
  constructor(md, h, sampleRate) {
    this.md = md;
    this.h = h;
    this.sampleRate = sampleRate;
    this.finalText = "";
    /** Provisional segments, seg -> text (host contract). */
    this.segments = new Map();
    registry?.register(this, { w: md.w, h }, this);
  }

  _live() {
    if (!this.h) throw new MorseError("stream is closed");
    return this.h;
  }

  _events(len) {
    const ev = JSON.parse(this.md._str(this.md.w.md_out_ptr(this.h), len));
    for (const e of ev) {
      if (e.kind === "partial") this.segments.set(e.seg, e.text);
      else if (e.kind === "revise") e.text ? this.segments.set(e.seg, e.text) : this.segments.delete(e.seg);
      else if (e.kind === "final") {
        this.segments.delete(e.seg);
        this.finalText += e.text;
      } else if (e.kind === "meta") this.meta = e;
    }
    return ev;
  }

  /** Feed samples; returns the events produced since the last call. */
  push(samples) {
    const h = this._live();
    const [ptr, n] = this.md._put(samples);
    this.md.w.md_push(h, ptr, n);
    return this._events(this.md.w.md_poll(h));
  }

  /** End of input: finalise everything (stream time continues). */
  flush() {
    return this._events(this.md.w.md_flush(this._live()));
  }

  /** Final text followed by the provisional segments in seg order. */
  get text() {
    return this.finalText + [...this.segments.entries()].sort((a, b) => a[0] - b[0]).map((e) => e[1]).join("");
  }

  /** The same text as computed inside the decoder (for checks). */
  nativeText() {
    const h = this._live();
    const n = this.md.w.md_text(h); // fills the output before its pointer is read
    return this.md._str(this.md.w.md_out_ptr(h), n);
  }

  /**
   * What the decoder has learned (carrier, speed, levels, alphabets), as a
   * versioned object; no audio. `textContext: false` leaves the decoded
   * characters out.
   */
  snapshot({ textContext = true } = {}) {
    this.md._need("md_snapshot");
    const h = this._live();
    const n = this.md.w.md_snapshot(h, textContext ? 1 : 0, Date.now());
    return JSON.parse(this.md._str(this.md.w.md_out_ptr(h), n));
  }

  /** Release the decoder (also done by GC, eventually). */
  close() {
    if (this.h) {
      registry?.unregister(this);
      this.md.w.md_drop(this.h);
      this.h = 0;
    }
  }

  [Symbol.dispose]() {
    this.close();
  }
}

export default MorseDecoder;
