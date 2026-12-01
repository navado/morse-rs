// Page side of the live capture: microphone (and optional camera) capture
// with getUserMedia, audio downsampled to about 8 kHz and camera frames
// reduced to an 80x60 grey grid, both stamped on one clock
// (performance.now, seconds) and sent to the live worker. Re-decode and
// light-search requests are relayed to the re-decode worker.
(function () {
  "use strict";
  const $ = (id) => document.getElementById(id);
  const GW = 80, GH = 60;
  let live = null, red = null, ctx = null, sp = null, src = null, mic = null, cam = null, last = null, running = false;
  const bad = (msg) => { const e = document.createElement("span"); e.className = "bad"; e.textContent = msg; $("stat").replaceChildren(e); };
  const st = (window.__live = { snaps: 0, redecodes: 0, found: 0, final: "", partial: "", log: [], last: null, errors: [] });

  async function start() {
    $("start").disabled = true;
    const wasm = await (await fetch("morse.wasm")).arrayBuffer();
    live = new Worker("worker.js");
    red = new Worker("redecode.js");
    live.onmessage = (m) => {
      const d = m.data;
      if (d.type === "snap") { last = d; render(d); }
      else if (d.type === "redecode") red.postMessage(d, [d.x.buffer]);
      else if (d.type === "find") red.postMessage(d, [d.frames.buffer]);
    };
    red.onmessage = (m) => {
      const d = m.data;
      if (d.type === "redecoded") st.redecodes++;
      if (d.type === "found") st.found++;
      if (d.type !== "ready") live.postMessage(d);
    };
    live.onerror = red.onerror = (e) => { st.errors.push(String(e.message)); bad("worker error: " + e.message); };
    mic = await navigator.mediaDevices.getUserMedia({ audio: { echoCancellation: false, noiseSuppression: false, autoGainControl: false, channelCount: 1 } });
    ctx = new AudioContext();
    if (ctx.state !== "running") { try { await ctx.resume(); } catch (e) {} }
    const k = Math.max(1, Math.round(ctx.sampleRate / 8000)), sr = ctx.sampleRate / k;
    live.postMessage({ type: "init", wasm: wasm.slice(0), sr });
    red.postMessage({ type: "init", wasm });
    src = ctx.createMediaStreamSource(mic);
    sp = ctx.createScriptProcessor(2048, 1, 1);
    let n = 0, t0 = null;
    sp.onaudioprocess = (e) => {
      const x = e.inputBuffer.getChannelData(0), m = Math.floor(x.length / k), y = new Float32Array(m);
      for (let i = 0, j = 0; i < m; i++) { let s = 0; for (let q = 0; q < k; q++) s += x[j++]; y[i] = s / k; }
      // the sample count is the audio clock, anchored once to the page clock
      if (t0 === null) t0 = performance.now() / 1000 - x.length / ctx.sampleRate;
      live.postMessage({ type: "audio", t: t0 + n / sr, x: y }, [y.buffer]);
      n += m;
    };
    src.connect(sp);
    sp.connect(ctx.destination); // the processor writes nothing: silent
    if ($("cam").checked) await startCamera();
    running = true;
    $("stop").disabled = false; $("redecode").disabled = false;
    $("stat").textContent = `Listening at ${sr.toFixed(0)} Hz` + (cam ? " with the camera" : "") + ".";
  }

  async function startCamera() {
    cam = await navigator.mediaDevices.getUserMedia({ video: { width: { ideal: 640 }, height: { ideal: 480 }, frameRate: { ideal: 30 } }, audio: false });
    const vid = $("vid");
    vid.srcObject = cam;
    await vid.play();
    $("pv").style.display = "block";
    const g = document.createElement("canvas"); g.width = GW; g.height = GH;
    const gx = g.getContext("2d", { willReadFrequently: true });
    const rvfc = "requestVideoFrameCallback" in HTMLVideoElement.prototype;
    const onFrame = (_, md) => {
      if (!cam) return;
      const t = md && md.captureTime ? md.captureTime / 1000 : performance.now() / 1000;
      gx.drawImage(vid, 0, 0, GW, GH);
      const px = gx.getImageData(0, 0, GW, GH).data, grey = new Uint8Array(GW * GH);
      for (let i = 0; i < grey.length; i++) grey[i] = (px[4 * i] * 77 + px[4 * i + 1] * 150 + px[4 * i + 2] * 29) >> 8;
      live.postMessage({ type: "frame", t, g: grey, w: GW, h: GH }, [grey.buffer]);
      next();
    };
    const next = () => (rvfc ? vid.requestVideoFrameCallback(onFrame) : requestAnimationFrame(() => onFrame(0, null)));
    next();
  }

  function stop() {
    if (!running) return;
    running = false;
    try { src.disconnect(); sp.disconnect(); } catch (e) {}
    mic.getTracks().forEach((t) => t.stop());
    if (cam) { cam.getTracks().forEach((t) => t.stop()); cam = null; }
    live.postMessage({ type: "stop" });
    $("stop").disabled = true; $("redecode").disabled = true; $("start").disabled = false;
    setTimeout(() => { if (ctx) ctx.close(); }, 100);
  }

  function render(s) {
    st.snaps++; st.final = s.final; st.partial = s.partial; st.log = s.log; st.last = s;
    $("fin").textContent = s.final; $("part").textContent = s.partial;
    $("text").scrollTop = $("text").scrollHeight;
    const a = s.audio || {}, v = s.video || {};
    $("aStat").textContent = a.status || "–";
    $("wpm").textContent = a.wpm ? a.wpm.toFixed(0) + " WPM" : "–";
    $("tone").textContent = a.carrier ? a.carrier.toFixed(0) + " Hz" : "–";
    $("vStat").textContent = s.light ? (v.status || "found") : cam ? "searching" : "off";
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

  $("start").onclick = () => start().catch((e) => { st.errors.push(String(e.message)); bad("could not start: " + e.message); $("start").disabled = false; });
  $("stop").onclick = stop;
  $("redecode").onclick = () => live && live.postMessage({ type: "request" });
})();
