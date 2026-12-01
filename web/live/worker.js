// Live worker: runs the WASM stream decoders (md_new / md_push / md_poll),
// keeps the 30 s window (audio samples; grey grid frames until the light is
// found, then only its brightness trace), asks for re-decodes of the window
// (lock, re-lock, carrier or speed change, light found, button) and lays the
// re-decoded span over the live text. Same rules as the Rust live session
// (crates/morse-decoder/src/live): text older than the window is final.
"use strict";
const WIN = 30, LOCK_DELAY = 3, MIN_GAP = 2, TONE = 700, CLOCK_TOL = 0.08, MAX_FILL = 12;
const FIND_EVERY = 2, FIND_MIN = 4, LEVEL_WIN = 10, LOST_AFTER = 30;
const td = new TextDecoder();
let W = null, sr = 8000, buf = 0, bufN = 0;
let A = null, V = null, ring = [], ringN = 0, commitT = -Infinity, finalAdd = "", hasFinal = false, partial = "", log = [], rdSeq = 0;
let video = null; // {w, h, mode:"grid"|"roi", frames:[{t,g}], trace:[{t,b}], roi, dark, levels, levelsT, synth, keyedT, nextFind, finding, dts:[]}
let lastSnap = 0;

const jsonAt = (ptr, len) => (len ? JSON.parse(td.decode(new Uint8Array(W.memory.buffer, ptr, len))) : []);
function put(x) {
  if (x.length > bufN) { if (buf) W.md_free(buf, bufN); bufN = Math.max(x.length, 8192); buf = W.md_alloc(bufN); }
  new Float32Array(W.memory.buffer, buf, x.length).set(x);
}
let rng = 0x2545f491 >>> 0;
function dither() { rng ^= rng << 13; rng >>>= 0; rng ^= rng >>> 17; rng ^= rng << 5; rng >>>= 0; return (rng / 4294967296 * 2 - 1) * 1e-3; }

// ---------------- tracks (one per source) ----------------
function track(source, origin) {
  return { source, h: W.md_new(sr), origin, n: 0, live: new Map(), finals: [], ov: null, status: null, carrier: null, wpm: null,
           everLocked: false, pending: null, lastRd: -Infinity, rdAt: null, misfit: 0.1 };
}
const now = (tr) => tr.origin + tr.n / sr;
function pushTrack(tr, x) {
  if (!x.length) return;
  put(x); W.md_push(tr.h, buf, x.length); tr.n += x.length;
  const n = W.md_poll(tr.h); // fill the output before reading its pointer
  apply(tr, jsonAt(W.md_out_ptr(tr.h), n));
}
function flushTrack(tr) { const n = W.md_flush(tr.h); apply(tr, jsonAt(W.md_out_ptr(tr.h), n)); }
function apply(tr, evs) {
  const o = tr.origin;
  for (const e of evs) {
    if (e.kind === "partial") tr.live.set(e.seg, { text: e.text, start: o + e.start_s, end: o + e.end_s, rd: false });
    else if (e.kind === "revise") { if (!e.text) tr.live.delete(e.seg); else if (tr.live.has(e.seg)) tr.live.get(e.seg).text = e.text; }
    else if (e.kind === "final") {
      let tok = tr.live.get(e.seg);
      tr.live.delete(e.seg);
      if (tok) tok.text = e.text;
      else { const at = tr.finals.length ? tr.finals[tr.finals.length - 1].end : now(tr); tok = { text: e.text, start: at, end: at, rd: false }; }
      tr.finals.push(tok);
    } else if (e.kind === "meta") meta(tr, e);
  }
}
function meta(tr, e) {
  const wasOk = tr.status === "ok", t = now(tr);
  tr.status = e.status;
  if (e.carrier_hz != null) tr.carrier = e.carrier_hz;
  if (e.wpm != null) tr.wpm = e.wpm;
  if (e.status !== "ok") { if (e.status === "no_signal") tr.pending = null; return; }
  const sched = (r) => { if (!tr.pending) tr.pending = { at: t + LOCK_DELAY, reason: r }; };
  if (!wasOk) { sched(tr.everLocked ? "relock" : "lock"); tr.everLocked = true; return; }
  if (!tr.rdAt) return;
  if (e.carrier_hz != null && tr.rdAt.carrier != null && Math.abs(e.carrier_hz - tr.rdAt.carrier) > 20) sched("carrier");
  if (e.wpm != null && tr.rdAt.wpm != null && Math.abs(e.wpm / tr.rdAt.wpm - 1) > 0.2) sched("speed");
}
function due(tr) {
  const t = now(tr), p = tr.pending;
  if (!p || t < p.at || t < tr.lastRd + MIN_GAP || tr.status !== "ok") return null;
  tr.pending = null; fired(tr, t); return p.reason;
}
function fired(tr, t) { tr.lastRd = t; tr.rdAt = { carrier: tr.carrier, wpm: tr.wpm }; }
// live tokens in decoder order, the re-decoded span laid over them
function compose(tr) {
  let all = tr.finals.concat([...tr.live.values()]);
  if (tr.ov) {
    const ch = tr.ov.filter((t) => t.text !== " ");
    if (ch.length) {
      const a = ch[0].start - 1e-6, b = ch[ch.length - 1].end + 1e-6, mid = (t) => 0.5 * (t.start + t.end);
      all = all.filter((t) => mid(t) < a || mid(t) > b);
      let at = all.findIndex((t) => mid(t) > b); if (at < 0) at = all.length;
      all.splice(at, 0, ...tr.ov.filter((t) => mid(t) >= a && mid(t) <= b));
    }
  }
  return all;
}
function words(tr) {
  const dit = 1.2 / Math.max(5, tr.wpm || 20), out = [];
  let cur = null, prev = null;
  for (const t of compose(tr)) {
    if (t.text === " ") { if (cur) out.push(cur); cur = null; continue; }
    if (cur && prev && prev.rd !== t.rd && t.start - prev.end > 5 * dit) { out.push(cur); cur = null; }
    if (cur) { cur.text += t.text; cur.end = Math.max(cur.end, t.end); } else cur = { text: t.text, start: t.start, end: t.end, source: tr.source };
    prev = t;
  }
  if (cur) out.push(cur);
  return out;
}
function prune(tr, t) { tr.finals = tr.finals.filter((x) => x.end >= t); if (tr.ov) { tr.ov = tr.ov.filter((x) => x.end >= t); if (!tr.ov.length) tr.ov = null; } }
const textOf = (ws) => ws.map((w) => w.text).join(" ");

// ---------------- session text ----------------
function sessionNow() { return Math.max(A ? now(A) : -Infinity, video && video.last != null ? video.last : -Infinity); }
// the audio text; the light's text when the audio has none (the page
// shows the light's own line too; per-word fusion is in the Rust session)
function mainWords() {
  const wa = A ? words(A) : [], wv = V ? words(V) : [];
  return (wa.length ? wa : wv).filter((w) => w.end > commitT);
}
function commit(limit) {
  const ws = mainWords();
  let k = 0;
  while (k < ws.length && ws[k].end < limit) k++;
  if (k) {
    for (const w of ws.slice(0, k)) { finalAdd += (hasFinal ? " " : "") + w.text; hasFinal = true; }
    commitT = Math.max(commitT, ...ws.slice(0, k).map((w) => w.end));
    if (A) prune(A, commitT);
    if (V && !A) prune(V, commitT);
  }
  partial = (hasFinal && k < ws.length ? " " : "") + textOf(ws.slice(k));
}

// ---------------- re-decode requests (to the re-decode worker via the page) ----------------
function windowPcm(source) {
  if (source === "audio") {
    if (!A || !ringN) return null;
    const x = new Float32Array(ringN); let o = 0;
    for (const c of ring) { x.set(c.x, o); o += c.x.length; }
    return { x, t0: ring[0].t, hint: A.carrier || 0 };
  }
  if (!video || video.mode !== "roi") return null;
  const r = traceTone(video.trace, video.dark);
  return r ? { x: r.x, t0: r.t0, hint: TONE } : null;
}
function requestRedecode(source, reason) {
  const w = windowPcm(source);
  if (!w) return;
  postMessage({ type: "redecode", id: ++rdSeq, source, reason, x: w.x, sr, t0: w.t0, hint: w.hint }, [w.x.buffer]);
}
function onRedecoded(d) {
  const tr = d.source === "audio" ? A : V;
  const res = d.res || {};
  if (tr && res.ok) {
    tr.ov = res.tokens.map((t) => ({ text: t.text, start: t.start_s, end: t.end_s, rd: true }));
    tr.misfit = res.misfit;
  }
  log.push({ source: d.source, reason: d.reason, ok: !!res.ok, text: (res.tokens || []).map((t) => t.text).join(""), t0: d.t0, t1: d.t1 });
  if (log.length > 20) log.shift();
}

// ---------------- audio ----------------
function onAudio(t0, x) {
  if (!A) A = track("audio", t0);
  const gap = t0 - now(A);
  let skip = 0;
  if (gap > CLOCK_TOL) {
    const fill = Math.min(gap, MAX_FILL), n = Math.round(fill * sr);
    if (gap > MAX_FILL) A.origin += gap - fill;
    const z = new Float32Array(n); for (let i = 0; i < n; i++) z[i] = dither();
    ringPush(now(A), z); pushTrack(A, z);
  } else if (gap < -CLOCK_TOL) skip = Math.round(-gap * sr);
  else A.origin += 0.02 * gap;
  if (skip < x.length) { const y = skip ? x.subarray(skip) : x; ringPush(now(A), y); pushTrack(A, y); }
}
function ringPush(t, x) {
  ring.push({ t, x: new Float32Array(x) }); ringN += x.length;
  while (ring.length > 1 && ringN - ring[0].x.length >= WIN * sr) ringN -= ring.shift().x.length;
}

// ---------------- video: light search, trace, tone ----------------
function levelsOf(v) {
  const n = v.length; if (n < 4) return null;
  const w = Float32Array.from(v).sort();
  let m = 0.5 * (w[0] + w[n - 1]), k = 0;
  for (let it = 0; it < 8; it++) {
    let k2 = 0, sl = 0, sh = 0;
    for (let i = 0; i < n; i++) { if (w[i] < m) { sl += w[i]; k2++; } else sh += w[i]; }
    if (k2 === 0 || k2 === n) { k = k2; break; }
    const m2 = 0.5 * (sl / k2 + sh / (n - k2)); k = k2; if (m2 === m) break; m = m2;
  }
  if (k === 0 || k === n) return { lo: w[0], hi: w[n - 1], noise: Infinity };
  const lo = w[k >> 1], hi = w[k + ((n - k) >> 1)], r = new Float32Array(n);
  for (let i = 0; i < n; i++) r[i] = i < k ? Math.abs(w[i] - lo) : Math.abs(w[i] - hi);
  r.sort();
  return { lo, hi, noise: r[Math.round(0.3 * (n - 1))] / 0.385 };
}
const keyed = (lv) => lv && lv.hi - lv.lo >= Math.max(2, 6 * lv.noise);
function amp(lv, b, dark) {
  if (!keyed(lv)) return 0;
  let a = Math.min(1, Math.max(0, (b - lv.lo) / (lv.hi - lv.lo)));
  if (dark) a = 1 - a;
  return a <= 0.15 ? 0 : a >= 0.85 ? 1 : (a - 0.15) / 0.7;
}
function synth(origin) { return { origin, next: 0, last: null, phase: 0 }; }
function synthPush(s, t, a) {
  if (!s.last) { s.last = { t, a }; return new Float32Array(0); }
  let { t: lt, a: la } = s.last;
  if (t <= lt) return new Float32Array(0);
  if (t - lt > 0.5) { const fillEnd = t - Math.min(t - lt, MAX_FILL); if (fillEnd > lt) s.origin += fillEnd - lt; lt = t - 0.5; la = 0; }
  const end = Math.max(0, Math.floor((t - s.origin) * sr)), n = Math.max(0, end - s.next), x = new Float32Array(n), w = 2 * Math.PI * TONE / sr, dt = t - lt;
  for (let i = 0; i < n; i++) {
    const ts = s.origin + (s.next + i) / sr, f = Math.min(1, Math.max(0, (ts - lt) / dt));
    x[i] = 0.5 * (ts < lt ? 0 : la + (a - la) * f) * Math.sin(s.phase) + dither();
    s.phase = (s.phase + w) % (2 * Math.PI);
  }
  s.next = Math.max(end, s.next); s.last = { t, a };
  return x;
}
function traceTone(trace, dark) {
  const lv = levelsOf(trace.map((p) => p.b));
  if (!keyed(lv) || !trace.length) return null;
  const s = synth(trace[0].t), parts = [];
  let n = 0;
  for (const p of trace) { const x = synthPush(s, p.t, amp(lv, p.b, dark)); parts.push(x); n += x.length; }
  const x = new Float32Array(n); let o = 0; for (const p of parts) { x.set(p, o); o += p.length; }
  return { x, t0: trace[0].t };
}
function roiMean(g, w, roi) {
  const [x0, y0, rw, rh] = roi; let s = 0, n = 0;
  for (let y = y0; y < Math.min(y0 + rh, video.h); y++) for (let x = x0; x < Math.min(x0 + rw, w); x++) { s += g[y * w + x]; n++; }
  return n ? s / n : 0;
}
function fps() { const d = video.dts.slice().sort((a, b) => a - b); return d.length ? 1 / Math.max(1e-3, d[d.length >> 1]) : 30; }
function onFrame(t, g, w, h) {
  if (!video || video.w !== w || video.h !== h) video = { w, h, mode: "grid", frames: [], trace: [], nextFind: -Infinity, finding: false, dts: [], last: null };
  if (video.last != null && t <= video.last) return;
  if (video.last != null) { video.dts.push(t - video.last); if (video.dts.length > 120) video.dts.shift(); }
  video.last = t;
  if (video.mode === "grid") {
    video.frames.push({ t, g });
    while (video.frames.length && video.frames[0].t < t - WIN) video.frames.shift();
    const span = t - video.frames[0].t;
    if (!video.finding && t >= video.nextFind && span >= FIND_MIN) {
      video.finding = true; video.nextFind = t + FIND_EVERY;
      const n = video.frames.length, all = new Uint8Array(n * w * h);
      video.frames.forEach((f, i) => all.set(f.g, i * w * h));
      postMessage({ type: "find", frames: all, w, h, n, fps: fps() }, [all.buffer]);
    }
    return;
  }
  const b = roiMean(g, w, video.roi);
  video.trace.push({ t, b });
  while (video.trace.length && video.trace[0].t < t - WIN) video.trace.shift();
  if (t - video.levelsT >= 0.5) { video.levels = levelsOf(video.trace.filter((p) => p.t >= t - LEVEL_WIN).map((p) => p.b)); video.levelsT = t; }
  if (keyed(video.levels)) video.keyedT = t;
  const x = synthPush(video.synth, t, amp(video.levels, b, video.dark));
  V.origin = video.synth.origin;
  pushTrack(V, x);
  if (t - video.keyedT > LOST_AFTER) { flushTrack(V); video.mode = "grid"; video.frames = []; video.trace = []; video.nextFind = t + FIND_EVERY; video.roi = null; }
}
function sameLight(a, b) {
  const inside = (r, q) => { const cx = q[0] + q[2] / 2, cy = q[1] + q[3] / 2; return cx >= r[0] && cx <= r[0] + r[2] && cy >= r[1] && cy <= r[1] + r[3]; };
  return a.dark === b.dark && inside(a.roi, b.roi) && inside(b.roi, a.roi);
}
function onFound(res) {
  video.finding = false;
  if (video.mode !== "grid") return;
  const found = res && res.status === "ok" && res.roi && res.polarity && String(res.text || "").trim() && video.frames.length ? { roi: res.roi, dark: res.polarity === "dark" } : null;
  // accept a light once two searches in a row agree on it (a short window
  // can read the light in the wrong polarity)
  const prev = video.candidate;
  video.candidate = found;
  if (!found || !prev || !sameLight(prev, found)) { if (found) video.nextFind = Math.min(video.nextFind, video.last + FIND_EVERY / 2); return; }
  video.candidate = null;
  video.roi = found.roi; video.dark = found.dark;
  video.trace = video.frames.map((f) => ({ t: f.t, b: roiMean(f.g, video.w, res.roi) }));
  video.frames = [];
  const tl = video.trace[video.trace.length - 1].t;
  video.levels = levelsOf(video.trace.filter((p) => p.t >= tl - LEVEL_WIN).map((p) => p.b)); video.levelsT = tl; video.keyedT = tl;
  video.synth = synth(video.trace[0].t);
  if (V) W.md_drop(V.h);
  const keep = V ? { finals: V.finals, ov: V.ov } : null;
  V = track("video", video.trace[0].t);
  if (keep) { V.finals = keep.finals; V.ov = keep.ov; }
  video.mode = "roi";
  const parts = video.trace.map((p) => synthPush(video.synth, p.t, amp(video.levels, p.b, video.dark)));
  const n = parts.reduce((s, p) => s + p.length, 0), x = new Float32Array(n); let o = 0; for (const p of parts) { x.set(p, o); o += p.length; }
  pushTrack(V, x);
  fired(V, tl);
  requestRedecode("video", "light");
}

// ---------------- loop ----------------
function step() {
  for (const tr of [A, V]) { if (!tr) continue; const r = due(tr); if (r) requestRedecode(tr.source, r); }
  commit(sessionNow() - WIN);
  if (V && A) prune(V, sessionNow() - WIN); // the light line shows its own window
  const t = sessionNow();
  if (t - lastSnap >= 0.2) snap();
}
function snap() {
  lastSnap = sessionNow();
  const m = (tr) => tr && { status: tr.status, wpm: tr.wpm, carrier: tr.carrier };
  postMessage({
    // final text only as what was added since the last snapshot: the page
    // keeps the text, so a long session does not re-send all of it 5x a second
    type: "snap", t: lastSnap, finalAdd, partial, audio: m(A), video: m(V),
    ringS: ringN / sr, frames: video ? video.frames.length : 0, trace: video ? video.trace.length : 0,
    light: video && video.mode === "roi" ? { roi: video.roi, dark: video.dark, w: video.w, h: video.h } : null,
    fps: video ? fps() : null,
    lightText: V ? textOf(words(V)) : "", audioText: A ? textOf(words(A)) : "", log,
  });
  finalAdd = "";
}
onmessage = async (m) => {
  const d = m.data;
  if (d.type === "init") { W = (await WebAssembly.instantiate(d.wasm, {})).instance.exports; sr = d.sr || 8000; postMessage({ type: "ready" }); return; }
  if (!W) return;
  if (d.type === "audio") { onAudio(d.t, d.x); step(); }
  else if (d.type === "frame") { onFrame(d.t, d.g, d.w, d.h); step(); }
  else if (d.type === "redecoded") { onRedecoded(d); step(); snap(); }
  else if (d.type === "found") { onFound(d.res); step(); }
  else if (d.type === "request") { const t = sessionNow(); for (const tr of [A, V]) if (tr) { fired(tr, t); requestRedecode(tr.source, "request"); } }
  else if (d.type === "stop") {
    for (const tr of [A, V]) if (tr) flushTrack(tr);
    commit(Infinity); snap();
    postMessage({ type: "stopped" });
  }
};
