// MAIN world, after load. Adds a "Morse band view" panel to WebSDR pages: it
// taps the audio the page plays (see hook.js), finds every CW carrier in the
// passband and runs one pinned stream decoder per carrier in a Web Worker.
(() => {
  if (!/websdr/i.test(document.title) || window.__morseBand) return;
  window.__morseBand = true;
  // The decoder comes from the extension through bridge.js; a test page can
  // set window.__morseBase to serve it itself.
  function wasmBytes() {
    if (window.__morseBase) return fetch(window.__morseBase + "morse.wasm").then((r) => { if (!r.ok) throw new Error("morse.wasm: HTTP " + r.status); return r.arrayBuffer(); });
    return new Promise((ok, fail) => {
      const id = Math.random().toString(36).slice(2);
      const tm = setTimeout(() => { removeEventListener("message", on); fail(new Error("the extension did not hand over the decoder")); }, 10000);
      const on = (e) => {
        if (e.source !== window || !e.data || e.data.morseBandWasm !== id) return;
        removeEventListener("message", on); clearTimeout(tm);
        if (e.data.buf instanceof ArrayBuffer) ok(e.data.buf); else fail(new Error(e.data.error || "no decoder"));
      };
      addEventListener("message", on);
      window.postMessage({ morseBandWant: id }, "*");
    });
  }

  // ---------- worker (stringified; runs the WASM decoders) ----------
  function workerMain() {
    const CFG = { minDb: 8, spacing: 40, maxCh: 10, match: 20, retireS: 30, hopS: 0.2, ringS: 6, scanEveryS: 1, snapEveryS: 0.25 };
    const td = new TextDecoder();
    let W = null, sr = 8000, buf = 0, bufN = 0, scan = 0, chans = [], nextId = 1, ring = [], ringN = 0, t = 0, nextScan = 1, nextSnap = 0, busyS = 0;
    const json = (ptr, len) => (len ? JSON.parse(td.decode(new Uint8Array(W.memory.buffer, ptr, len))) : []);
    const ensure = (n) => { if (n > bufN) { if (buf) W.md_free(buf, bufN); buf = W.md_alloc(n); bufN = n; } };
    const put = (x) => { ensure(x.length); new Float32Array(W.memory.buffer, buf, x.length).set(x); };
    function apply(c, evs) {
      for (const e of evs) {
        if (e.kind === "partial" || e.kind === "revise") { if (e.text) c.shown.set(e.seg, e.text); else c.shown.delete(e.seg); c.lastText = t; }
        else if (e.kind === "final") { c.shown.delete(e.seg); c.fin = (c.fin + e.text).slice(-400); c.lastText = t; }
        else if (e.kind === "meta") { c.wpm = e.wpm; c.status = e.status; }
      }
    }
    function feed(c, x) { put(x); W.md_push(c.h, buf, x.length); const n = W.md_poll(c.h); apply(c, json(W.md_out_ptr(c.h), n)); }
    function drop(c) { W.md_drop(c.h); }
    function resetAll() {
      chans.forEach(drop); chans = []; ring = []; ringN = 0;
      if (scan) W.md_scan_drop(scan);
      scan = W.md_scan_new(sr, 8);
      nextScan = t + CFG.scanEveryS;
    }
    function rescan() {
      const n = W.md_scan_peaks(scan, CFG.minDb, CFG.spacing); // fill the buffer before reading its pointer
      const peaks = json(W.md_scan_out_ptr(scan), n).slice(0, 16);
      for (const p of peaks) {
        let c = chans.find((c) => Math.abs(c.f - p.freq_hz) < CFG.match);
        if (c) { c.db = p.peak_db; c.seen = t; continue; }
        if (chans.length >= CFG.maxCh) {
          const idle = chans.filter((c) => t - c.seen > 5 && t - (c.lastText ?? c.born) > 10).sort((a, b) => a.seen - b.seen)[0];
          if (!idle) continue;
          drop(idle); chans = chans.filter((c) => c !== idle);
        }
        c = { id: nextId++, f: p.freq_hz, db: p.peak_db, seen: t, born: t, h: W.md_new_pinned(sr, p.freq_hz, CFG.hopS, 0), fin: "", shown: new Map(), wpm: null, status: null, lastText: null };
        chans.push(c);
        for (const r of ring) feed(c, r); // the last seconds, so the first letters are not lost
      }
      chans = chans.filter((c) => {
        const stale = t - c.seen > CFG.retireS && t - (c.lastText ?? c.born) > CFG.retireS;
        if (stale) drop(c);
        return !stale;
      });
    }
    function snap() {
      postMessage({
        type: "snap", t, load: busyS / Math.max(t, 1e-9),
        chans: chans.map((c) => ({ id: c.id, f: c.f, db: c.db, wpm: c.wpm, status: c.status, fin: c.fin, part: [...c.shown.values()].join(""), age: c.lastText == null ? null : t - c.lastText })),
      });
    }
    onmessage = async (m) => {
      const d = m.data;
      if (d.type === "init") {
        W = (await WebAssembly.instantiate(d.wasm, {})).instance.exports;
        sr = d.sr; resetAll(); postMessage({ type: "ready" });
      } else if (d.type === "reset" && W) {
        resetAll();
      } else if (d.type === "audio" && W) {
        const t0 = performance.now(), x = d.x;
        ring.push(x); ringN += x.length;
        while (ringN - ring[0].length > CFG.ringS * sr) ringN -= ring.shift().length;
        put(x); W.md_scan_push(scan, buf, x.length);
        for (const c of chans) feed(c, x);
        t += x.length / sr;
        if (t >= nextScan) { rescan(); nextScan = t + CFG.scanEveryS; }
        busyS += (performance.now() - t0) / 1000;
        if (t >= nextSnap) { snap(); nextSnap = t + CFG.snapEveryS; }
      }
    };
  }

  // ---------- panel ----------
  const host = document.createElement("div");
  host.style.cssText = "position:fixed;left:8px;right:8px;bottom:8px;z-index:2147483647";
  const root = host.attachShadow({ mode: "open" });
  root.innerHTML = `<style>
    :host{all:initial}
    .p{font:13px/1.35 ui-monospace,Menlo,Consolas,monospace;background:#101418f0;color:#d8dee4;border:1px solid #2c3640;border-radius:8px;box-shadow:0 6px 24px #0008;overflow:hidden}
    .h{display:flex;gap:8px;align-items:center;padding:6px 10px;background:#18202a;border-bottom:1px solid #2c3640;font-family:system-ui,sans-serif}
    .h b{font-weight:600;color:#fff}
    .h .s{color:#8b98a5;font-size:12px;flex:1;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
    button,label{font:12px system-ui,sans-serif;color:#d8dee4;background:#24303c;border:1px solid #3a4856;border-radius:5px;padding:3px 9px;cursor:pointer}
    button:hover{background:#2e3c4a} button.on{background:#1f6f43;border-color:#2f9a60;color:#fff}
    label{display:flex;gap:4px;align-items:center} label input{margin:0}
    .rows{max-height:38vh;overflow-y:auto}
    .r{display:grid;grid-template-columns:86px 120px 1fr;gap:10px;padding:3px 10px;border-bottom:1px solid #1c242d;align-items:center}
    .r.q{opacity:.45}
    .rf{color:#7cc4ff;text-align:right}
    .m{color:#8b98a5;font-size:12px}
    .tx{display:flex;justify-content:flex-end;overflow:hidden;white-space:pre}
    .fin{color:#e8edf2} .part{color:#f2c46d}
    .r.live .rf::before{content:"● ";color:#3ddc84}
    .e{padding:10px;color:#8b98a5;font-family:system-ui,sans-serif}
    .min .rows{display:none}
  </style>
  <div class="p"><div class="h"><b>Morse band view</b><span class="s">Decodes every CW station in the passband. Nothing leaves this browser.</span>
    <label title="Also show channels that have produced no word yet"><input type="checkbox" id="all">all</label>
    <button id="wide" title="USB, 0.3–3.0 kHz: the whole passband">Wide USB</button>
    <button id="go">Start</button><button id="min" title="Collapse">–</button></div>
    <div class="rows" id="rows"><div class="e">Press Start. Use USB or LSB with a wide filter so several stations are in the audio.</div></div></div>`;
  document.documentElement.appendChild(host);
  const $ = (id) => root.getElementById(id);
  const status = root.querySelector(".s");
  let worker = null, sp = null, srcs = [], dial = null, last = null, starting = false;

  $("min").onclick = () => root.querySelector(".p").classList.toggle("min");
  $("wide").onclick = () => { try { window.setmf("USB", 0.3, 3.0); } catch (e) { status.textContent = "This WebSDR has no setmf(); choose USB and widen the filter by hand."; } };
  $("all").onchange = () => last && render(last);
  // starting: a second click while start() awaits must not start a second
  // worker and processor
  $("go").onclick = () => {
    if (starting) return;
    if (worker) return stop();
    starting = true;
    start().catch((e) => { stop(); status.textContent = "Could not start: " + e.message; }).finally(() => { starting = false; });
  };

  const dialNow = () => ({ f: +window.freq, m: String(window.mode || "").toUpperCase() });
  const rfOf = (tone, d) => (d.m === "USB" ? d.f + tone / 1000 : d.m === "LSB" ? d.f - tone / 1000 : null);
  const worded = (s) => /[A-Z0-9/?]{3,}/.test(s);

  async function start() {
    srcs = (window.__morseSources || []).filter((n) => n.context && n.context.state !== "closed");
    if (!srcs.length) throw new Error("no audio found yet. Reload the page with the extension enabled, start the WebSDR audio, then press Start.");
    const ctx = srcs[0].context;
    if (ctx.state !== "running") { try { await ctx.resume(); } catch (e) {} }
    const k = Math.max(1, Math.round(ctx.sampleRate / 8000)), sr = ctx.sampleRate / k;
    const wasm = await wasmBytes();
    worker = new Worker(URL.createObjectURL(new Blob(["(" + workerMain.toString() + ")()"], { type: "text/javascript" })));
    worker.onmessage = (m) => { if (m.data.type === "snap") { last = m.data; render(m.data); } };
    worker.postMessage({ type: "init", wasm, sr }, [wasm]);
    sp = ctx.createScriptProcessor(4096, 1, 1);
    sp.onaudioprocess = (e) => {
      // average k input samples per output sample (the WebSDR audio is already low-passed)
      const x = e.inputBuffer.getChannelData(0), n = Math.floor(x.length / k), y = new Float32Array(n);
      for (let i = 0, j = 0; i < n; i++) { let s = 0; for (let q = 0; q < k; q++) s += x[j++]; y[i] = s / k; }
      const d = dialNow();
      if (dial && (d.f !== dial.f || d.m !== dial.m)) worker.postMessage({ type: "reset" }); // retuned: every tone moved
      dial = d;
      worker.postMessage({ type: "audio", x: y }, [y.buffer]);
    };
    srcs.forEach((s) => s.connect(sp));
    sp.connect(ctx.destination); // output stays silent; the page's own audio path is unchanged
    $("go").textContent = "Stop"; $("go").classList.add("on");
    status.textContent = `Listening at ${sr} Hz…` + (ctx.state !== "running" ? " (audio is paused: click the WebSDR page)" : "");
  }
  function stop() {
    if (sp) { srcs.forEach((s) => { try { s.disconnect(sp); } catch (e) {} }); try { sp.disconnect(); } catch (e) {} sp = null; }
    if (worker) { worker.terminate(); worker = null; }
    $("go").textContent = "Start"; $("go").classList.remove("on");
  }

  function render(s) {
    const d = dial || dialNow(), all = $("all").checked;
    const rows = s.chans.map((c) => ({ ...c, text: c.fin + c.part })).filter((c) => all || worded(c.text)).sort((a, b) => (rfOf(a.f, d) ?? a.f) - (rfOf(b.f, d) ?? b.f));
    status.textContent = `${s.chans.length} carriers, ${rows.length} with text · decoding at ${(1 / Math.max(s.load, 1e-6)).toFixed(0)}× real time · dial ${d.f} kHz ${d.m}`;
    const box = $("rows");
    if (!rows.length) { box.innerHTML = '<div class="e">Listening… no decodable station yet.</div>'; return; }
    box.replaceChildren(...rows.map((c) => {
      const r = document.createElement("div");
      r.className = "r" + (worded(c.text) ? "" : " q") + (c.age != null && c.age < 1.5 ? " live" : "");
      const rf = rfOf(c.f, d);
      const a = document.createElement("span"); a.className = "rf"; a.textContent = rf != null ? rf.toFixed(2) : c.f.toFixed(0) + " Hz";
      a.title = `audio tone ${c.f.toFixed(0)} Hz`;
      const m = document.createElement("span"); m.className = "m"; m.textContent = `${c.wpm ? c.wpm.toFixed(0) + " wpm" : "– wpm"} · ${c.db.toFixed(0)} dB`;
      const tx = document.createElement("span"); tx.className = "tx";
      const f = document.createElement("span"); f.className = "fin"; f.textContent = c.fin.slice(-160);
      const p = document.createElement("span"); p.className = "part"; p.textContent = c.part;
      tx.append(f, p);
      r.append(a, m, tx);
      return r;
    }));
  }
})();
