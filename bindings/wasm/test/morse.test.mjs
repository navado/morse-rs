// node --test bindings/wasm/test/morse.test.mjs
//
// MORSE_WASM: path of morse.wasm (default: bindings/wasm/morse.wasm, then the
// lite and release builds under target/wasm32-unknown-unknown/).
// MORSE_FIXTURES: directory from
// `cargo run -p morse-bind --features fixtures --example fixtures -- DIR`
// (default: generated with cargo into a temp directory).
import { test, before } from "node:test";
import assert from "node:assert/strict";
import { existsSync, mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { execFileSync } from "node:child_process";

import { MorseDecoder, MorseError } from "../morse.js";

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, "..", "..", "..");
const TEXT = "PARIS CQ DE W1ABC K";
// Same rule as morse-decoder/tests/stream_latency.rs and the C/Python tests.
const WARM_S = 3.0, MAX_LATENCY_S = 0.2, COLD_LATENCY_S = 3.0;

function wasmPath() {
  const c = [process.env.MORSE_WASM, join(here, "..", "morse.wasm"), join(root, "target/wasm32-unknown-unknown/lite/morse_wasm.wasm"), join(root, "target/wasm32-unknown-unknown/release/morse_wasm.wasm")];
  const p = c.find((p) => p && existsSync(p));
  if (!p) throw new Error("morse.wasm not found: run scripts/build-bindings.sh wasm");
  return p;
}

function fixturesDir() {
  const env = process.env.MORSE_FIXTURES;
  if (env && existsSync(join(env, "fixtures.json"))) return env;
  const out = mkdtempSync(join(tmpdir(), "morse-fx-"));
  execFileSync("cargo", ["run", "-q", "-p", "morse-bind", "--features", "fixtures", "--example", "fixtures", "--", out], { cwd: root, stdio: "inherit" });
  return out;
}

let md, fx, dir;
const samples = (f) => {
  const b = readFileSync(join(dir, f.f32));
  return new Float32Array(b.buffer.slice(b.byteOffset, b.byteOffset + b.byteLength));
};

before(async () => {
  dir = fixturesDir();
  fx = JSON.parse(readFileSync(join(dir, "fixtures.json"), "utf8"));
  md = await MorseDecoder.load(pathToFileURL(wasmPath()));
});

test("version and defaults", () => {
  assert.match(md.version, /^\d+\.\d+\.\d+/);
  const c = md.defaultConfig();
  assert.ok("decoder" in c && "beam" in c.decoder && "history_s" in c);
});

test("load from bytes and module", async () => {
  const bytes = readFileSync(wasmPath());
  assert.equal((await MorseDecoder.load(bytes)).version, md.version);
  assert.equal((await MorseDecoder.load(new WebAssembly.Module(bytes))).version, md.version);
});

test("decodePcm", () => {
  for (const f of fx) {
    const r = md.decodePcm(samples(f), f.sr);
    assert.equal(r.text, TEXT, f.name);
    assert.equal(r.status, "ok");
    assert.ok(Math.abs(r.wpm - f.wpm) < 2);
  }
  const f = fx[0];
  assert.equal(md.decodePcm(Array.from(samples(f)), f.sr, { beam: 8, decoder: { lm_weight: 0.5 } }).text, TEXT);
  assert.equal(md.decodePcm(new Float32Array(8000), 8000).status, "no_signal");
});

test("config errors throw", () => {
  assert.throws(() => md.decodePcm(new Float32Array(10), 8000, { bogus: 1 }), (e) => e instanceof MorseError && /bogus/.test(e.message));
  assert.throws(() => md.stream(8000, { beam: "wide" }), /invalid config/);
  assert.throws(() => md.stream(0), /sample rate/);
});

test("stream follows the event contract", () => {
  const f = fx[0];
  const x = samples(f);
  const s = md.stream(f.sr);
  const kinds = new Set();
  for (let i = 0; i < x.length; i += 1234) {
    for (const e of s.push(x.subarray(i, i + 1234))) kinds.add(e.kind);
    assert.equal(s.text, s.nativeText());
  }
  for (const e of s.flush()) kinds.add(e.kind);
  assert.equal(s.text, TEXT);
  assert.equal(s.finalText, TEXT);
  assert.equal(s.segments.size, 0);
  assert.ok(kinds.has("partial") && kinds.has("final") && kinds.has("meta"));
  assert.ok(["ok", "no_signal", "low_confidence"].includes(s.meta.status)); // after flush: reset
  s.close();
  assert.throws(() => s.push(x), /closed/);
});

test("session snapshot, resume and priors", () => {
  const f = fx[0];
  const x = samples(f);
  const s = md.stream(f.sr);
  s.push(x);
  s.flush();
  const snap = s.snapshot();
  s.close();
  assert.equal(snap.version, 1);
  assert.ok(Math.abs(snap.channels[0].carrier_hz - 700) < 10, JSON.stringify(snap));
  assert.ok(snap.header.created_unix_ms > 0); // stamped with Date.now()
  assert.ok(snap.text_context.endsWith("W1ABC K"));
  const r = md.resume(f.sr, snap, { halfLifeS: 300 });
  r.push(x);
  r.flush();
  assert.equal(r.text, TEXT);
  assert.equal(r.snapshot({ textContext: false }).text_context, undefined);
  r.close();
  const m = md.stream(f.sr, {}, { wpm: f.wpm, carrier_hz: 700 });
  m.push(x);
  m.flush();
  assert.equal(m.text, TEXT);
  m.close();
  assert.equal(md.decodePcmWithPriors(x, f.sr, null, { carrier_hz: 700 }).text, TEXT);
  assert.throws(() => md.resume(f.sr, { version: 99, header: {} }), /newer/);
  assert.throws(() => md.stream(f.sr, {}, { speed: 3 }), /speed/);
});

test("pinned stream with options", () => {
  const f = fx[0];
  const s = md.stream(f.sr, { pin_hz: 700, history_s: 15 });
  s.push(samples(f));
  s.flush();
  assert.equal(s.text, TEXT);
  s.close();
});

for (const idx of [0, 1, 2]) {
  test(`stream latency within 200 ms (fixture ${idx})`, () => {
    const f = fx[idx];
    const x = samples(f);
    const letters = TEXT.replaceAll(" ", "");
    const first = new Array(letters.length).fill(null);
    const s = md.stream(f.sr);
    const chunk = f.sr / 100; // 10 ms
    for (let i = 0; i < x.length; i += chunk) {
      s.push(x.subarray(i, i + chunk));
      const t = Math.min(i + chunk, x.length) / f.sr;
      const shown = s.text.replaceAll(" ", ""); // JS side of the host contract
      for (let k = 0; k < letters.length; k++) {
        if (first[k] === null && shown.slice(0, k + 1) === letters.slice(0, k + 1)) first[k] = t;
      }
    }
    s.close();
    assert.ok(first.every((t) => t !== null), JSON.stringify(first));
    const lat = first.map((t, k) => [t - f.gap_ends[k], f.gap_ends[k]]);
    const warm = Math.max(...lat.filter(([, e]) => e >= WARM_S).map(([l]) => l));
    const cold = Math.max(...lat.filter(([, e]) => e < WARM_S).map(([l]) => l));
    console.log(`wasm ${f.name}: warm max ${(warm * 1e3).toFixed(0)} ms, cold max ${(cold * 1e3).toFixed(0)} ms`);
    assert.ok(warm <= MAX_LATENCY_S, JSON.stringify(lat));
    assert.ok(cold <= COLD_LATENCY_S, JSON.stringify(lat));
  });
}

// The raw exports used by web/light (camera.html, send.html) and
// web/band-live (band.js) keep their signatures and behaviour.
test("legacy exports used by web/light and web/band-live", async () => {
  const W = (await WebAssembly.instantiate(readFileSync(wasmPath()), {})).instance.exports;
  const td = new TextDecoder();
  // length first: the call fills the buffer, then its pointer is read
  const json = (n, ptr) => JSON.parse(td.decode(new Uint8Array(W.memory.buffer, ptr(), n)));
  const f = fx[0];
  const x = samples(f);
  const p = W.md_alloc(x.length);
  new Float32Array(W.memory.buffer, p, x.length).set(x);
  // camera.html: batch decode through the global output
  assert.equal(json(W.md_decode(p, x.length, f.sr), () => W.md_global_ptr()).text, TEXT);
  // send.html: keying spans
  const k = json(W.md_keying(p, x.length, f.sr), () => W.md_global_ptr());
  assert.equal(k.text, TEXT);
  assert.ok(k.spans.length > 20);
  // camera.html: stream with md_new/md_push/md_poll/md_flush/md_out_ptr
  for (const make of [() => W.md_new(f.sr), () => W.md_new_pinned(f.sr, 700, 0.05, 0)]) {
    const h = make();
    let fin = "";
    for (let i = 0; i < x.length; i += 800) {
      W.md_push(h, p + 4 * i, Math.min(800, x.length - i));
      for (const e of json(W.md_poll(h), () => W.md_out_ptr(h))) if (e.kind === "final") fin += e.text;
    }
    for (const e of json(W.md_flush(h), () => W.md_out_ptr(h))) if (e.kind === "final") fin += e.text;
    assert.equal(fin, TEXT);
    W.md_drop(h);
  }
  // band.js: scanner
  const sc = W.md_scan_new(f.sr, 8);
  W.md_scan_push(sc, p, x.length);
  const peaks = json(W.md_scan_peaks(sc, 6, 40), () => W.md_scan_out_ptr(sc));
  assert.ok(Math.abs(peaks[0].freq_hz - 700) < 10, JSON.stringify(peaks));
  W.md_scan_drop(sc);
  W.md_free(p, x.length);
});

// Clean 700 Hz keying of Russian text (ITU Cyrillic codes), 20 WPM.
const RU_TEXT = "МЫ ВЫШЛИ ИЗ ДОМА РАНО УТРОМ И ПОШЛИ К РЕКЕ";
const RU_CODES = { А: ".-", В: ".--", Д: "-..", Е: ".", З: "--..", И: "..", К: "-.-", Л: ".-..", М: "--", Н: "-.", О: "---", П: ".--.", Р: ".-.", Т: "-", У: "..-", Ш: "----", Ы: "-.--" };
function renderRu(sr = 8000, wpm = 20) {
  const u = Math.round((1.2 / wpm) * sr);
  const key = [...new Array(sr / 2).fill(0)];
  for (const w of RU_TEXT.split(" ")) {
    for (const ch of w) {
      for (const el of RU_CODES[ch]) key.push(...new Array(el === "." ? u : 3 * u).fill(1), ...new Array(u).fill(0));
      key.push(...new Array(2 * u).fill(0));
    }
    key.push(...new Array(4 * u).fill(0));
  }
  key.push(...new Array(sr / 2).fill(0));
  return Float32Array.from(key, (k, i) => 0.5 * k * Math.sin((2 * Math.PI * 700 * i) / sr));
}

test("loadPack: decode Russian after loading ru", () => {
  const ru = readFileSync(join(root, "packs", "ru.mpk"));
  const info = md.loadPack(ru);
  assert.equal(info.id, "ru");
  assert.equal(info.lang, "ru");
  assert.deepEqual(md.loadPack(new Uint8Array(ru)), info); // again: same pack, no new memory
  assert.equal(md.decodePcm(renderRu(), 8000, { packs: ["ru"] }).text, RU_TEXT);
  assert.throws(() => md.loadPack(new Uint8Array(37)), (e) => e instanceof MorseError && /invalid pack/.test(e.message));
  assert.throws(() => md.loadPack("ru.mpk"), MorseError);
});

test("loadedPacks lists the built-in en first, then loaded packs", () => {
  md.loadPack(readFileSync(join(root, "packs", "ru.mpk")));
  const packs = md.loadedPacks();
  assert.equal(packs[0].id, "en");
  assert.ok(packs.some((p) => p.id === "ru" && p.table === "cyrillic-ru"));
});

test("decodeChannels; channels elsewhere throws", () => {
  const f = fx[0];
  const x = samples(f);
  const all = md.decodeChannels(x, f.sr);
  assert.ok(all.length >= 1);
  assert.ok(Math.abs(all[0].freq_hz - 700) < 10, JSON.stringify(all[0]));
  assert.equal(all[0].id, 0);
  assert.equal(all[0].freq_range_hz.length, 2);
  assert.equal(all[0].result.text, TEXT);
  assert.equal(md.decodeChannels(x, f.sr, { channels: "strongest" }).length, 1);
  assert.deepEqual(md.decodeChannels(new Float32Array(0), 8000), []);
  assert.throws(() => md.decodeChannels(x, 100), /sample rate/);
  assert.throws(() => md.decodePcm(x, f.sr, { channels: "strongest" }), (e) => e instanceof MorseError && /decodeChannels/.test(e.message));
  assert.throws(() => md.stream(f.sr, { channels: { top_n: { n: 2, min_snr_db: 6 } } }), /stream/);
  assert.equal(md.decodePcm(x, f.sr, { channels: "all" }).text, TEXT);
});

test("ranges are checked before the native call", () => {
  for (const sr of [0, -1, 1, 999, 384001, 4e9, NaN, 44100.7]) {
    assert.throws(() => md.stream(sr), (e) => e instanceof MorseError && /sample rate/.test(e.message), String(sr));
    assert.throws(() => md.decodePcm(new Float32Array(10), sr), MorseError);
  }
  assert.throws(() => md.stream(8000, { analysis_hop_s: 0 }), /out of range/);
  assert.throws(() => md.stream(8000, { history_s: 1e300 }), /out of range/);
  assert.throws(() => md.stream(8000, { pin_hz: 1e9 }), /pin_hz/);
  assert.throws(() => md.stream(8000, { pin_hz: -700 }), /pin_hz/);
  assert.throws(() => md.decodePcm(new Float32Array(10), 8000, { lm_weight: NaN }), /finite/);
  assert.throws(() => md.resume({ version: 1 }, 8000), /sample rate/);
});

test("a failed allocation leaves the decoder usable; a trap kills it", async () => {
  const m = await MorseDecoder.load(pathToFileURL(wasmPath()));
  const f = fx[0];
  const x = samples(f);
  assert.equal(m.decodePcm(x, f.sr).text, TEXT);
  const s = m.stream(f.sr);
  s.push(x.subarray(0, 8000));
  const buf = m._buf;
  assert.throws(() => m.decodePcm({ length: 2 ** 29 }, 8000), /too many/);
  assert.equal(m.raw.md_alloc(2 ** 30), 0); // 4 GiB: null, no trap
  assert.equal(m._buf, buf);
  assert.equal(m.decodePcm(x, f.sr).text, TEXT);
  for (let i = 8000; i < x.length; i += 800) s.push(x.subarray(i, i + 800));
  s.flush();
  assert.equal(s.text, TEXT);
  // a trap (here: an out-of-bounds read) marks the instance dead
  assert.throws(() => m.w.md_push(s.h, 0xfffffff0, 1000), (e) => e instanceof MorseError && /trapped/.test(e.message));
  assert.ok(m.dead);
  assert.throws(() => m.decodePcm(x, f.sr), /unusable/);
  s.close(); // no call into the dead instance
});

test("legacy exports report errors instead of trapping", async () => {
  const W = (await WebAssembly.instantiate(readFileSync(wasmPath()), {})).instance.exports;
  const td = new TextDecoder();
  const glob = (n) => td.decode(new Uint8Array(W.memory.buffer, W.md_global_ptr(), n));
  const err = () => glob(W.md_last_error());
  assert.equal(W.md_new(0), 0);
  assert.match(err(), /sample rate/);
  assert.equal(W.md_new_pinned(8000, 1e9, 0, 0), 0);
  assert.match(err(), /freq_hz/);
  assert.equal(W.md_new_pinned(8000, 700, 1e-30, 0), 0);
  assert.match(err(), /analysis_hop_s/);
  const p = W.md_alloc(8000);
  const r = JSON.parse(glob(W.md_decode(p, 8000, 0)));
  assert.equal(r.status, "no_signal");
  assert.match(r.error, /sample rate/);
  assert.equal(JSON.parse(glob(W.md_redecode(p, 8000, 0, 0, 0))).ok, false);
  const h = W.md_new(8000);
  assert.ok(h);
  assert.equal(W.md_last_error(), 0);
  W.md_push(h, p, 8000);
  const n = W.md_poll(h);
  assert.equal(W.md_out_len(h), n);
  W.md_drop(h);
  W.md_free(p, 8000);
  const b = W.md_alloc_u8(4);
  new Uint8Array(W.memory.buffer, b, 4).set([0xff, 0xfe, 0x41, 0x42]);
  assert.equal(W.md_set_packs(b, 4), -2);
  assert.match(err(), /UTF-8/);
  W.md_free_u8(b, 4);
  assert.equal(W.md_pack_load(W.md_alloc_u8(37), 37), -1);
  assert.match(err(), /invalid pack/);
  assert.equal(W.md_alloc(2 ** 30), 0);
  assert.equal(W.md_abi_version(), 1);
});
