// morse-rs WebAssembly wrapper (ES module, no dependencies).
//
//   import { MorseDecoder } from "./morse.js";
//   const md = await MorseDecoder.load();            // ./morse.wasm next to this file
//   md.decodePcm(float32, 8000).text;
//   const s = md.stream(48000, { beam: 16 });
//   s.push(chunk);  s.text;  s.flush();  s.close();
//   md.loadPack(await (await fetch("packs/ru.mpk")).arrayBuffer());  // then { packs: ["en", "ru"] }
//   md.decodeChannels(float32, 8000);                // every carrier: [{freq_hz, snr_db, result}]
//
// Talks to the C-style exports of crates/morse-wasm (md_*); no wasm-bindgen.
// A WebAssembly trap (a bug in the decoder, or memory exhausted inside it)
// leaves the instance in an unknown state: the wrapper then marks it dead
// and every later call throws a MorseError; load a new MorseDecoder.

/** Supported sample rates, Hz. */
export const MIN_SAMPLE_RATE = 1000;
export const MAX_SAMPLE_RATE = 384000;
/** Largest number of samples passed in one call (1 GiB of float32). */
const MAX_SAMPLES = 2 ** 28;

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
    /** Raw exports (no trap handling). */
    this.raw = instance.exports;
    for (const k of ["md_new_cfg", "md_decode_cfg", "md_text", "md_alloc_bytes"]) {
      if (typeof this.raw[k] !== "function") throw new MorseError(`morse.wasm is too old: no ${k} export`);
    }
    /** Why the instance died (a trap), or null while it is usable. */
    this.dead = null;
    // Exports wrapped so that a trap marks the instance dead.
    this.w = {};
    for (const [k, v] of Object.entries(this.raw)) {
      this.w[k] = typeof v === "function" ? (...a) => this._call(k, v, a) : v;
    }
    this._buf = 0; // f32 scratch buffer in wasm memory
    this._bufN = 0;
  }

  _call(name, f, args) {
    if (this.dead) throw new MorseError(`morse.wasm instance is unusable after an earlier trap (${this.dead}); load a new MorseDecoder`);
    try {
      return f(...args);
    } catch (e) {
      if (e instanceof WebAssembly.RuntimeError) {
        this.dead = `${name}: ${e.message}`;
        throw new MorseError(`morse.wasm trapped in ${name} (${e.message}); this instance is now unusable, load a new MorseDecoder`);
      }
      throw e;
    }
  }

  /** A sample rate checked for the native side (whole Hz, supported range). */
  _rate(sr) {
    if (!Number.isInteger(sr) || sr < MIN_SAMPLE_RATE || sr > MAX_SAMPLE_RATE) {
      throw new MorseError(`sample rate ${sr} Hz is out of range (${MIN_SAMPLE_RATE}..=${MAX_SAMPLE_RATE} Hz, whole numbers)`);
    }
    return sr;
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
    if (samples == null || typeof samples !== "object" || typeof samples.length !== "number") {
      throw new MorseError("samples must be a Float32Array or an array of numbers");
    }
    if (samples.length > MAX_SAMPLES) throw new MorseError(`${samples.length} samples in one call is too many (at most ${MAX_SAMPLES}); pass shorter chunks`);
    const x = samples instanceof Float32Array ? samples : Float32Array.from(samples);
    if (x.length > this._bufN) {
      // allocate first: on failure the old buffer stays valid
      const n = Math.max(x.length, 4096);
      const p = this.w.md_alloc(n);
      if (!p) throw new MorseError(`cannot allocate ${n} samples in wasm memory`);
      if (this._buf) this.w.md_free(this._buf, this._bufN);
      this._buf = p;
      this._bufN = n;
    }
    new Float32Array(this.w.memory.buffer, this._buf, x.length).set(x);
    return [this._buf, x.length];
  }

  /** Copy bytes into wasm memory, run `f(ptr, len)`, free them. */
  _withBytes(b, f) {
    const p = this.w.md_alloc_bytes(b.length);
    if (!p && b.length) throw new MorseError(`cannot allocate ${b.length} bytes in wasm memory`);
    new Uint8Array(this.w.memory.buffer, p, b.length).set(b);
    try {
      return f(p, b.length);
    } finally {
      if (!this.dead) this.w.md_free_bytes(p, b.length);
    }
  }

  /** Run `f(ptr, len)` with the config JSON in wasm memory. */
  _withConfig(config, f) {
    if (config == null || Object.keys(config).length === 0) return f(0, 0);
    return this._withText(this._json("config", config), f);
  }

  /** Run `f(ptr, len)` with a string (UTF-8) in wasm memory. */
  _withText(s, f) {
    return this._withBytes(enc.encode(s), f);
  }

  /** JSON of a config, priors or snapshot object (NaN and Infinity rejected). */
  _json(what, v) {
    let s;
    try {
      s = JSON.stringify(v, (k, x) => {
        if (typeof x === "number" && !Number.isFinite(x)) throw new MorseError(`${what}: \`${k}\` must be a finite number, not ${x}`);
        return x;
      });
    } catch (e) {
      throw e instanceof MorseError ? e : new MorseError(`${what} is not serialisable: ${e.message}`);
    }
    return s;
  }

  /**
   * Load a language pack (`.mpk` bytes, e.g. fetched from the repository's
   * `packs/`; only `en` is built in). Returns `{id, name, lang, table}`;
   * name the id in a config's `packs`. Loading the same pack again is free.
   * @param {ArrayBuffer|ArrayBufferView} bytes
   */
  loadPack(bytes) {
    this._need("md_load_pack");
    const b = bytes instanceof Uint8Array ? bytes : ArrayBuffer.isView(bytes) ? new Uint8Array(bytes.buffer, bytes.byteOffset, bytes.byteLength) : bytes instanceof ArrayBuffer ? new Uint8Array(bytes) : null;
    if (!b) throw new MorseError("loadPack needs an ArrayBuffer or a typed array");
    const r = this._withBytes(b, (p, n) => this.w.md_load_pack(p, n));
    if (r < 0) throw new MorseError(this._global(-r));
    return JSON.parse(this._global(r));
  }

  /** Every loaded language pack, the built-in `en` first: `[{id, name, lang, table}]`. */
  loadedPacks() {
    this._need("md_loaded_packs");
    return JSON.parse(this._global(this.w.md_loaded_packs()));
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
   * Batch-decode mono PCM: one carrier, the strongest keyed one. A
   * `channels` setting other than the default `"all"` throws; use
   * `decodeChannels`.
   * @param {Float32Array|number[]} samples
   * @param {number} sampleRate
   * @param {object} [config] decoder settings (flat or under `decoder`)
   */
  decodePcm(samples, sampleRate, config) {
    const [ptr, n] = this._put(samples);
    const sr = this._rate(sampleRate);
    const r = this._withConfig(config, (cp, cl) => this.w.md_decode_cfg(ptr, n, sr, cp, cl));
    if (r < 0) throw new MorseError(this._global(-r));
    return JSON.parse(this._global(r));
  }

  /**
   * Multi-channel batch decode: every carrier the config's `channels`
   * selects (`"all"`, the default; `"strongest"`; `{top_n: {n, min_snr_db}}`),
   * each decoded on its own. Returns `[{id, freq_hz, snr_db, freq_range_hz,
   * result}]`, strongest first; `result` is as from `decodePcm`.
   * @param {Float32Array|number[]} samples
   * @param {number} sampleRate
   * @param {object} [config]
   */
  decodeChannels(samples, sampleRate, config) {
    this._need("md_decode_channels");
    const [ptr, n] = this._put(samples);
    const sr = this._rate(sampleRate);
    const r = this._withConfig(config, (cp, cl) => this.w.md_decode_channels(ptr, n, sr, cp, cl));
    if (r < 0) throw new MorseError(this._global(-r));
    return JSON.parse(this._global(r));
  }

  /**
   * Streaming decoder (one carrier: a `channels` setting other than the
   * default throws).
   * @param {number} sampleRate
   * @param {object} [config] settings; `pin_hz` fixes the carrier
   */
  stream(sampleRate, config, priors) {
    const sr = this._rate(sampleRate);
    const h = priors == null
      ? this._withConfig(config, (cp, cl) => this.w.md_new_cfg(sr, cp, cl))
      : (this._need("md_new_priors"), this._withConfig(config, (cp, cl) => this._withText(this._json("priors", priors), (pp, pl) => this.w.md_new_priors(sr, cp, cl, pp, pl))));
    if (!h) throw new MorseError(this._global(this.w.md_global_len()));
    return new MorseStream(this, h, sr);
  }

  _need(k) {
    if (typeof this.raw[k] !== "function") throw new MorseError(`morse.wasm is too old: no ${k} export`);
  }

  /**
   * Batch-decode with manual priors (`{wpm, carrier_hz, alphabet, packs,
   * codes, polarity, front_end, weight}`).
   */
  decodePcmWithPriors(samples, sampleRate, config, priors) {
    this._need("md_decode_priors");
    const sr = this._rate(sampleRate);
    const [ptr, n] = this._put(samples);
    const r = this._withConfig(config, (cp, cl) => this._withText(this._json("priors", priors ?? {}), (pp, pl) => this.w.md_decode_priors(ptr, n, sr, cp, cl, pp, pl)));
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
    const sr = this._rate(sampleRate);
    if (typeof snapshot === "number") throw new MorseError("resume(sampleRate, snapshot): the sample rate comes first");
    let snap = snapshot;
    if (typeof snapshot === "string") {
      try {
        snap = JSON.parse(snapshot);
      } catch (e) {
        throw new MorseError(`snapshot is not valid JSON: ${e.message}`);
      }
    }
    const created = snap?.header?.created_unix_ms;
    const el = elapsedS ?? (created ? Math.max(0, (Date.now() - created) / 1000) : -1);
    const h = this._withConfig(config, (cp, cl) => this._withText(this._json("snapshot", snap), (sp, sl) => this.w.md_resume(sr, cp, cl, sp, sl, el, halfLifeS ?? 0)));
    if (!h) throw new MorseError(this._global(this.w.md_global_len()));
    return new MorseStream(this, h, sr);
  }
}

const registry = typeof FinalizationRegistry !== "undefined"
  ? new FinalizationRegistry(({ md, h }) => {
      if (!md.dead) md.raw.md_drop(h);
    })
  : null;

export class MorseStream {
  constructor(md, h, sampleRate) {
    this.md = md;
    this.h = h;
    this.sampleRate = sampleRate;
    this.finalText = "";
    /** Provisional segments, seg -> text (host contract). */
    this.segments = new Map();
    registry?.register(this, { md, h }, this);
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
      const h = this.h;
      this.h = 0;
      if (!this.md.dead) this.md.w.md_drop(h);
    }
  }

  [Symbol.dispose]() {
    this.close();
  }
}

export default MorseDecoder;
