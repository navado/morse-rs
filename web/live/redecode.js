// Re-decode worker: batch decodes of the 30 s window (md_redecode) and the
// light search over the window's grey frames (md_video_find), off the live
// worker so live decoding never waits for them.
"use strict";
const td = new TextDecoder();
let W = null;
const out = (len) => JSON.parse(td.decode(new Uint8Array(W.memory.buffer, W.md_global_ptr(), len)));
onmessage = async (m) => {
  const d = m.data;
  if (d.type === "init") { W = (await WebAssembly.instantiate(d.wasm, {})).instance.exports; postMessage({ type: "ready" }); return; }
  if (!W) return;
  const t = performance.now();
  if (d.type === "redecode") {
    const n = d.x.length, p = W.md_alloc(Math.max(1, n));
    new Float32Array(W.memory.buffer, p, n).set(d.x);
    const res = out(W.md_redecode(p, n, d.sr, d.t0, d.hint || 0));
    W.md_free(p, Math.max(1, n));
    postMessage({ type: "redecoded", id: d.id, source: d.source, reason: d.reason, t0: d.t0, t1: d.t0 + n / d.sr, res, ms: performance.now() - t });
  } else if (d.type === "find") {
    const n = d.frames.length, p = W.md_alloc_u8(Math.max(1, n));
    new Uint8Array(W.memory.buffer, p, n).set(d.frames);
    const res = out(W.md_video_find(p, d.w, d.h, d.n, d.fps));
    W.md_free_u8(p, Math.max(1, n));
    postMessage({ type: "found", res, ms: performance.now() - t });
  }
};
