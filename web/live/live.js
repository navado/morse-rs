// Page side of the live capture: microphone (and optional camera) capture
// with getUserMedia, audio downsampled to about 8 kHz and camera frames
// reduced to an 80x60 grey grid, both stamped on one clock
// (performance.now, seconds) and sent to the live worker. Re-decode and
// light-search requests are relayed to the re-decode worker.
(function () {
  "use strict";
  const $ = (id) => document.getElementById(id);
  const GW = 80, GH = 60;
  const MAX_FINAL = 20000; // letters of final text kept on the page
  // One capture session: workers, audio graph, tracks. Each Start makes a new
  // one; everything a session opened is closed by teardown(), whether Stop
  // was pressed or start() failed half-way.
  let cur = null, starting = false;
  const bad = (msg) => { const e = document.createElement("span"); e.className = "bad"; e.textContent = msg; $("stat").replaceChildren(e); };
  const st = (window.__live = { snaps: 0, redecodes: 0, found: 0, final: "", partial: "", log: [], last: null, errors: [] });
  const buttons = (on) => { $("start").disabled = on; $("stop").disabled = !on; $("redecode").disabled = !on; };

  async function start() {
    if (starting || (cur && cur.running)) return;
    starting = true;
    $("start").disabled = true;
    // a session still stopping: its workers and context go now
    if (cur) teardown(cur);
    const s = (cur = { live: null, red: null, ctx: null, sp: null, src: null, mic: null, cam: null, running: false, dead: false, final: "" });
    try {
      const wasm = await (await fetch("morse.wasm")).arrayBuffer();
      if (s.dead) return;
      s.live = new Worker("worker.js");
      s.red = new Worker("redecode.js");
      s.live.onmessage = (m) => {
        const d = m.data;
        if (s.dead) return;
        if (d.type === "snap") {
          s.final += d.finalAdd || "";
          if (s.final.length > MAX_FINAL) s.final = s.final.slice(-MAX_FINAL);
          render(d, s);
        } else if (d.type === "redecode") s.red.postMessage(d, [d.x.buffer]);
        else if (d.type === "find") s.red.postMessage(d, [d.frames.buffer]);
        else if (d.type === "stopped" && !s.running) teardown(s);
      };
      s.red.onmessage = (m) => {
        const d = m.data;
        if (s.dead) return;
        if (d.type === "redecoded") st.redecodes++;
        if (d.type === "found") st.found++;
        if (d.type !== "ready") s.live.postMessage(d);
      };
      s.live.onerror = s.red.onerror = (e) => { st.errors.push(String(e.message)); bad("worker error: " + e.message); };
      s.mic = await navigator.mediaDevices.getUserMedia({ audio: { echoCancellation: false, noiseSuppression: false, autoGainControl: false, channelCount: 1 } });
      if (s.dead) throw new Error("stopped");
      const ctx = (s.ctx = new AudioContext());
      if (ctx.state !== "running") { try { await ctx.resume(); } catch (e) {} }
      const k = Math.max(1, Math.round(ctx.sampleRate / 8000)), sr = ctx.sampleRate / k;
      s.live.postMessage({ type: "init", wasm: wasm.slice(0), sr });
      s.red.postMessage({ type: "init", wasm });
      s.src = ctx.createMediaStreamSource(s.mic);
      s.sp = ctx.createScriptProcessor(2048, 1, 1);
      let n = 0, t0 = null;
      s.sp.onaudioprocess = (e) => {
        if (!s.running) return;
        const x = e.inputBuffer.getChannelData(0), m = Math.floor(x.length / k), y = new Float32Array(m);
        for (let i = 0, j = 0; i < m; i++) { let q = 0; for (let r = 0; r < k; r++) q += x[j++]; y[i] = q / k; }
        // the sample count is the audio clock, anchored once to the page clock
        if (t0 === null) t0 = performance.now() / 1000 - x.length / ctx.sampleRate;
        s.live.postMessage({ type: "audio", t: t0 + n / sr, x: y }, [y.buffer]);
        n += m;
      };
      s.src.connect(s.sp);
      s.sp.connect(ctx.destination); // the processor writes nothing: silent
      if ($("cam").checked) await startCamera(s);
      if (s.dead) throw new Error("stopped");
      s.running = true;
      buttons(true);
      $("stat").textContent = `Listening at ${sr.toFixed(0)} Hz` + (s.cam ? " with the camera" : "") + ".";
    } catch (e) {
      teardown(s);
      $("start").disabled = false;
      throw e;
    } finally {
      starting = false;
    }
  }

  async function startCamera(s) {
    s.cam = await navigator.mediaDevices.getUserMedia({ video: { width: { ideal: 640 }, height: { ideal: 480 }, frameRate: { ideal: 30 } }, audio: false });
    if (s.dead) return;
    const vid = $("vid");
    vid.srcObject = s.cam;
    await vid.play();
    $("pv").style.display = "block";
    const g = document.createElement("canvas"); g.width = GW; g.height = GH;
    const gx = g.getContext("2d", { willReadFrequently: true });
    const rvfc = "requestVideoFrameCallback" in HTMLVideoElement.prototype;
    const onFrame = (_, md) => {
      if (s.dead || !s.cam) return;
      if (s.running) {
        const t = md && md.captureTime ? md.captureTime / 1000 : performance.now() / 1000;
        gx.drawImage(vid, 0, 0, GW, GH);
        const px = gx.getImageData(0, 0, GW, GH).data, grey = new Uint8Array(GW * GH);
        for (let i = 0; i < grey.length; i++) grey[i] = (px[4 * i] * 77 + px[4 * i + 1] * 150 + px[4 * i + 2] * 29) >> 8;
        s.live.postMessage({ type: "frame", t, g: grey, w: GW, h: GH }, [grey.buffer]);
      }
      next();
    };
    const next = () => (rvfc ? vid.requestVideoFrameCallback(onFrame) : requestAnimationFrame(() => onFrame(0, null)));
    next();
  }

  // Closes everything the session opened. Safe to call more than once and
  // on a half-started session.
  function teardown(s) {
    if (s.dead) return;
    s.dead = true; s.running = false;
    if (s.sp) s.sp.onaudioprocess = null;
    try { if (s.src) s.src.disconnect(); } catch (e) {}
    try { if (s.sp) s.sp.disconnect(); } catch (e) {}
    for (const m of [s.mic, s.cam]) if (m) m.getTracks().forEach((t) => t.stop());
    if (s.cam) { const v = $("vid"); if (v.srcObject === s.cam) v.srcObject = null; s.cam = null; }
    if (s.ctx && s.ctx.state !== "closed") s.ctx.close().catch(() => {});
    if (s.live) s.live.terminate();
    if (s.red) s.red.terminate();
    clearTimeout(s.killTimer);
  }

  function stop() {
    const s = cur;
    if (!s || !s.running) return;
    s.running = false;
    // input stops now; the worker flushes, posts the last snapshot and
    // "stopped", then the session is torn down (or after 2 s at the latest)
    for (const m of [s.mic, s.cam]) if (m) m.getTracks().forEach((t) => t.stop());
    try { s.src.disconnect(); s.sp.disconnect(); } catch (e) {}
    s.live.postMessage({ type: "stop" });
    s.killTimer = setTimeout(() => teardown(s), 2000);
    buttons(false);
  }

  function render(s, ses) {
    st.snaps++; st.final = ses.final; st.partial = s.partial; st.log = s.log; st.last = s;
    $("fin").textContent = ses.final; $("part").textContent = s.partial;
    $("text").scrollTop = $("text").scrollHeight;
    const a = s.audio || {}, v = s.video || {};
    $("aStat").textContent = a.status || "–";
    $("wpm").textContent = a.wpm ? a.wpm.toFixed(0) + " WPM" : "–";
    $("tone").textContent = a.carrier ? a.carrier.toFixed(0) + " Hz" : "–";
    $("vStat").textContent = s.light ? (v.status || "found") : ses.cam ? "searching" : "off";
    $("light").textContent = s.light ? "light: " + s.lightText : "";
    $("ringFill").style.width = Math.min(100, (s.ringS / 30) * 100) + "%";
    $("log").replaceChildren(...s.log.slice().reverse().map((r) => {
      const li = document.createElement("li");
      li.textContent = `${r.source} · ${r.reason} · ${r.ok ? r.text : "nothing confident"}`;
      return li;
    }));
    if (s.light) drawRoi(s.light);
  }
  function drawRoi(l) {
    const ov = $("ov"), c = ov.getContext("2d");
    ov.width = ov.clientWidth; ov.height = ov.clientHeight;
    const sx = ov.width / l.w, sy = ov.height / l.h;
    c.clearRect(0, 0, ov.width, ov.height);
    c.strokeStyle = "#3ddc84"; c.lineWidth = 2;
    c.strokeRect(l.roi[0] * sx, l.roi[1] * sy, l.roi[2] * sx, l.roi[3] * sy);
  }

  $("start").onclick = () => start().catch((e) => { st.errors.push(String(e.message)); bad("could not start: " + e.message); });
  $("stop").onclick = stop;
  $("redecode").onclick = () => cur && cur.running && cur.live.postMessage({ type: "request" });
})();
