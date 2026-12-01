(function () {
  "use strict";
  var $ = function (id) { return document.getElementById(id); };
  var SR = 8000, TONE = 700, AMP = 0.5, CHUNK_S = 0.02, SCOPE_S = 8, SCOPE_BIN = 0.01;
  var ITU = { A:".-",B:"-...",C:"-.-.",D:"-..",E:".",F:"..-.",G:"--.",H:"....",I:"..",J:".---",K:"-.-",L:".-..",M:"--",N:"-.",O:"---",P:".--.",Q:"--.-",R:".-.",S:"...",T:"-",U:"..-",V:"...-",W:".--",X:"-..-",Y:"-.--",Z:"--..",
    "0":"-----","1":".----","2":"..---","3":"...--","4":"....-","5":".....","6":"-....","7":"--...","8":"---..","9":"----.",
    ".":".-.-.-",",":"--..--","?":"..--..","'":".----.","!":"-.-.--","/":"-..-.","(":"-.--.",")":"-.--.-","&":".-...",":":"---...",";":"-.-.-.","=":"-...-","+":".-.-.","-":"-....-","_":"..--.-","\"":".-..-.","$":"...-..-","@":".--.-." };
  var PROSIGN = { AR:".-.-.",AS:".-...",BK:"-...-.-",BT:"-...-",CT:"-.-.-",KA:"-.-.-",HH:"........",KN:"-.--.",SK:"...-.-",VA:"...-.-",SN:"...-.",VE:"...-.",SOS:"...---..." };

  // ---------- wasm decoder ----------
  var W = null, H = 0, BUF = 0, BUFN = 0, dec = new TextDecoder();
  function showErr(msg) { var e = $("pErr"); e.hidden = false; e.textContent = msg; }
  function loadWasm() {
    return fetch("morse.wasm").then(function (r) {
      if (!r.ok) throw new Error("HTTP " + r.status);
      return r.arrayBuffer();
    }).then(function (b) { return WebAssembly.instantiate(b, {}); }).then(function (m) { W = m.instance.exports; });
  }
  function jsonAt(ptr, len) { return len ? JSON.parse(dec.decode(new Uint8Array(W.memory.buffer, ptr, len))) : []; }
  function ensureBuf(n) {
    if (n <= BUFN) return;
    if (BUF) W.md_free(BUF, BUFN);
    BUFN = Math.max(n, 4096); BUF = W.md_alloc(BUFN);
  }
  function pushSamples(h, samples) {
    ensureBuf(samples.length);
    new Float32Array(W.memory.buffer, BUF, samples.length).set(samples);
    W.md_push(h, BUF, samples.length);
  }
  function pollEvents(h) { var n = W.md_poll(h); return jsonAt(W.md_out_ptr(h), n); }
  function flushEvents(h) { var n = W.md_flush(h); return jsonAt(W.md_out_ptr(h), n); }

  // ---------- state ----------
  var mode = "key", running = false, perf0 = 0, genT = 0, sampleIdx = 0, phase = 0, env = 0;
  var trans = [];            // pending key transitions [{t, on, src}], sorted by t
  var keyOn = false;         // key state at genT
  var ctx = null, osc = null, gain = null, playT = 0, ctxOff = 0;
  var finalText = "", shown = {}, evCount = 0, logLines = [];
  var scope = new Float32Array(Math.round(SCOPE_S / SCOPE_BIN)), scopeKey = new Uint8Array(scope.length), scopePos = 0, binI = 0, binQ = 0, binN = 0, binKey = 0;
  var noiseSigma = 0, timer = 0;

  function now() { return (performance.now() - perf0) / 1000; }
  function snrDb() { return +$("pSnr").value; }
  function wpm() { return +$("pWpm").value; }
  function dit() { return 1.2 / wpm(); }
  function updNoise() {
    var s = snrDb();
    noiseSigma = s > 30 ? 0 : Math.sqrt((AMP * AMP / 2) / Math.pow(10, s / 10) * (SR / 2) / 500);
    $("pSnrV").textContent = s > 30 ? "clean" : s + " dB";
  }

  // ---------- key transitions ----------
  function addTrans(t, on, src) {
    var i = trans.length;
    while (i > 0 && trans[i - 1].t > t) i--;
    trans.splice(i, 0, { t: t, on: on, src: src });
    if (src !== "key" && ctx) sidetone(on, t - ctxOff); // scheduled ahead on the audio clock
  }
  function sidetone(on, atCtx) {
    if (!gain || $("pMon").value !== "tone") return;
    var t = Math.max(ctx.currentTime, atCtx);
    gain.gain.setTargetAtTime(on ? 0.18 : 0, t, 0.0015);
  }
  function straight(on) {
    if (!running) return;
    $("pKey").classList.toggle("down", on);
    addTrans(Math.max(now(), genT), on, "key");
    sidetone(on, 0);
  }

  // iambic keyer, mode B, decided on the generator clock
  var pad = { dot: false, dash: false, dotMem: false, dashMem: false, busyTill: 0, last: null, active: false };
  function paddle(which, down) {
    if (!running) return;
    $(which === "dot" ? "pDit" : "pDah").classList.toggle("down", down);
    pad[which] = down;
    if (down && pad.active) pad[which + "Mem"] = true;
  }
  function keyerStep(t) {
    if (t < pad.busyTill) return;
    var next = null;
    var dot = pad.dot || pad.dotMem, dash = pad.dash || pad.dashMem;
    if (pad.last === ".") next = dash ? "-" : (pad.dot ? "." : null);
    else if (pad.last === "-") next = dot ? "." : (pad.dash ? "-" : null);
    else next = pad.dot ? "." : (pad.dash ? "-" : null);
    pad.dotMem = pad.dashMem = false;
    if (!next) { pad.active = false; pad.last = null; return; }
    var u = dit(), len = next === "." ? u : 3 * u, start = Math.max(t, pad.busyTill);
    addTrans(start, true, "keyer"); addTrans(start + len, false, "keyer");
    pad.busyTill = start + len + u; pad.last = next; pad.active = true;
  }

  // typed text -> transitions
  function gauss() { var u = 1 - Math.random(), v = Math.random(); return Math.sqrt(-2 * Math.log(u)) * Math.cos(2 * Math.PI * v); }
  function sendText(text) {
    var jit = +$("pJit").value / 100, u = dit(), t = Math.max(now(), genT, lastScheduled()) + 0.15;
    var j = function (x) { return x * Math.max(0.2, 1 + jit * gauss()); };
    var words = text.toUpperCase().trim().split(/\s+/), first = true;
    words.forEach(function (w) {
      if (!first) t += j(4 * u); // 3 already added after the last letter
      first = false;
      var groups = [];
      w.replace(/<([A-Z]+)>|(.)/g, function (_, ps, ch) {
        var c = ps ? PROSIGN[ps] : ITU[ch];
        if (c) groups.push(c);
        return "";
      });
      groups.forEach(function (code) {
        code.split("").forEach(function (s, i) {
          var len = j((s === "." ? 1 : 3) * u);
          addTrans(t, true, "text"); addTrans(t + len, false, "text");
          t += len + (i < code.length - 1 ? j(u) : 0);
        });
        t += j(3 * u);
      });
    });
  }
  function lastScheduled() { return trans.length ? trans[trans.length - 1].t : 0; }

  // ---------- generator ----------
  function generate(until) {
    var n = Math.floor(until * SR) - sampleIdx;
    if (n <= 0) return null;
    if (n > SR * 2) { sampleIdx += n - SR * 2; n = SR * 2; } // tab was asleep: skip ahead
    var out = new Float32Array(n), rise = 1 / (0.005 * SR), w = 2 * Math.PI * TONE / SR;
    for (var i = 0; i < n; i++) {
      var t = (sampleIdx + i) / SR;
      while (trans.length && trans[0].t <= t) {
        keyOn = trans.shift().on;
      }
      if (mode === "paddle" && (i & 7) === 0) keyerStep(t);
      env += keyOn ? Math.min(rise, 1 - env) : -Math.min(rise, env);
      var shaped = 0.5 - 0.5 * Math.cos(Math.PI * env);
      var x = AMP * shaped * Math.sin(phase);
      phase += w; if (phase > 2 * Math.PI) phase -= 2 * Math.PI;
      if (noiseSigma > 0) x += noiseSigma * gauss();
      out[i] = x;
      // scope: envelope of the received signal, 10 ms bins
      // scope: tone amplitude in 10 ms bins (mix to DC and average, as the decoder does)
      var ph = 2 * Math.PI * TONE * (sampleIdx + i) / SR;
      binI += x * Math.cos(ph); binQ += x * Math.sin(ph); binKey |= keyOn ? 1 : 0;
      if (++binN >= SCOPE_BIN * SR) {
        scope[scopePos] = 2 * Math.sqrt(binI * binI + binQ * binQ) / binN; scopeKey[scopePos] = binKey; scopePos = (scopePos + 1) % scope.length;
        binI = 0; binQ = 0; binN = 0; binKey = 0;
      }
    }
    sampleIdx += n; genT = sampleIdx / SR;
    return out;
  }

  function playRx(samples) {
    if (!ctx || $("pMon").value !== "rx") { playT = 0; return; }
    var b = ctx.createBuffer(1, samples.length, SR);
    b.copyToChannel(samples, 0);
    var s = ctx.createBufferSource(); s.buffer = b; s.connect(ctx.destination);
    if (playT < ctx.currentTime + 0.05) playT = ctx.currentTime + 0.12;
    s.start(playT); playT += samples.length / SR;
  }

  function tick() {
    var samples = generate(now());
    if (samples) {
      pushSamples(H, samples);
      playRx(samples);
      handle(pollEvents(H));
    }
    drawScope();
  }

  // ---------- events -> display ----------
  function handle(evs) {
    if (!evs.length) return;
    evs.forEach(function (e) {
      evCount++;
      var line = "t=" + genT.toFixed(2) + " " + e.kind;
      if (e.kind === "partial") { shown[e.seg] = e.text; line += " #" + e.seg + " " + JSON.stringify(e.text) + " " + e.raw; }
      else if (e.kind === "revise") { if (e.text) shown[e.seg] = e.text; else delete shown[e.seg]; line += " #" + e.seg + " -> " + JSON.stringify(e.text) + (e.raw ? " " + e.raw : ""); }
      else if (e.kind === "final") { delete shown[e.seg]; if (finalText || e.text !== " ") finalText += e.text; line += " #" + e.seg + " " + JSON.stringify(e.text); }
      else if (e.kind === "meta") { meta(e); line += " " + e.status + (e.wpm ? " " + e.wpm.toFixed(1) + " WPM" : "") + (e.carrier_hz ? " " + e.carrier_hz.toFixed(0) + " Hz" : ""); }
      logLines.push(line);
    });
    if (logLines.length > 300) logLines = logLines.slice(-300);
    var keys = Object.keys(shown).map(Number).sort(function (a, b) { return a - b; });
    $("pFinal").textContent = finalText;
    $("pPartial").textContent = keys.map(function (k) { return shown[k]; }).join("");
    $("pEvN").textContent = evCount;
    var log = $("pLog"); log.textContent = logLines.join("\n"); log.scrollTop = log.scrollHeight;
    var tr = document.querySelector("#play .transcript"); tr.scrollTop = tr.scrollHeight;
  }
  function meta(e) {
    var st = $("pStatus");
    st.textContent = e.status.replace("_", " ");
    st.className = "st " + (e.status === "ok" ? "done" : e.status === "low_confidence" ? "run" : "plan");
    $("pCar").textContent = e.carrier_hz ? e.carrier_hz.toFixed(1) + " Hz" : "–";
    $("pSpd").textContent = e.wpm ? e.wpm.toFixed(1) + " WPM" : "–";
    $("pPk").textContent = e.snr_db != null ? e.snr_db.toFixed(1) + " dB" : "–";
  }

  function css(name) { return getComputedStyle(document.documentElement).getPropertyValue(name).trim() || "#888"; }
  function drawScope() {
    var c = $("pScope"), dpr = window.devicePixelRatio || 1, w = c.clientWidth, h = c.clientHeight;
    if (c.width !== Math.round(w * dpr)) { c.width = Math.round(w * dpr); c.height = Math.round(h * dpr); }
    var g = c.getContext("2d"); g.setTransform(dpr, 0, 0, dpr, 0, 0); g.clearRect(0, 0, w, h);
    var n = scope.length, peak = AMP * 1.6 + 1e-6, sig = css("--accent"), key = css("--signal");
    g.fillStyle = key;
    for (var i = 0; i < n; i++) {
      var k = (scopePos + i) % n;
      if (scopeKey[k]) g.fillRect(i * w / n, h - 4, w / n + 0.5, 3);
    }
    g.strokeStyle = sig; g.lineWidth = 1.25; g.beginPath();
    for (var j = 0; j < n; j++) {
      var v = scope[(scopePos + j) % n] / peak, x = j * w / n, y = (h - 8) - v * (h - 14);
      if (j) g.lineTo(x, y); else g.moveTo(x, y);
    }
    g.stroke();
  }

  // ---------- controls ----------
  function setMode(m) {
    mode = m;
    document.querySelectorAll("#play .seg button").forEach(function (b) { b.setAttribute("aria-selected", String(b.dataset.mode === m)); });
    document.querySelectorAll("#play .pane").forEach(function (p) { p.hidden = p.dataset.pane !== m; });
  }
  function clearOut() {
    finalText = ""; shown = {}; evCount = 0; logLines = [];
    handle([]); $("pFinal").textContent = ""; $("pPartial").textContent = ""; $("pLog").textContent = ""; $("pEvN").textContent = "0";
  }
  function start() {
    if (!W) return;
    try {
      ctx = new (window.AudioContext || window.webkitAudioContext)();
      osc = ctx.createOscillator(); gain = ctx.createGain(); gain.gain.value = 0;
      osc.frequency.value = TONE; osc.connect(gain); gain.connect(ctx.destination); osc.start();
    } catch (err) { ctx = null; }
    H = W.md_new(SR);
    perf0 = performance.now(); sampleIdx = 0; genT = 0; trans = []; keyOn = false; env = 0;
    ctxOff = ctx ? -ctx.currentTime : 0;
    running = true; timer = setInterval(tick, CHUNK_S * 1000);
    $("pPower").textContent = "Stop receiver"; $("pPower").classList.remove("primary");
    ["pFlush", "pReset", "pSend"].forEach(function (id) { $(id).disabled = false; });
    meta({ status: "no_signal" }); $("pStatus").textContent = "listening";
  }
  function stop() {
    running = false; clearInterval(timer);
    if (H) { handle(flushEvents(H)); W.md_drop(H); H = 0; }
    if (ctx) { ctx.close(); ctx = null; gain = null; }
    $("pPower").textContent = "Start receiver"; $("pPower").classList.add("primary");
    ["pFlush", "pSend"].forEach(function (id) { $(id).disabled = true; });
    $("pStatus").textContent = "off"; $("pStatus").className = "st plan";
  }

  function bind() {
    document.querySelectorAll("#play .seg button").forEach(function (b) { b.addEventListener("click", function () { setMode(b.dataset.mode); }); });
    $("pPower").addEventListener("click", function () { running ? stop() : start(); });
    $("pFlush").addEventListener("click", function () { if (H) handle(flushEvents(H)); });
    $("pReset").addEventListener("click", clearOut);
    $("pSend").addEventListener("click", function () { sendText($("pText").value); });
    $("pText").addEventListener("keydown", function (e) { if (e.key === "Enter" && running) sendText($("pText").value); });
    $("pSnr").addEventListener("input", updNoise);
    $("pWpm").addEventListener("input", function () { $("pWpmV").textContent = wpm() + " WPM"; });
    $("pJit").addEventListener("input", function () { $("pJitV").textContent = $("pJit").value + " %"; });
    $("pMon").addEventListener("change", function () { if (gain) gain.gain.setTargetAtTime(0, ctx.currentTime, 0.002); });
    var pointer = function (el, down, up) {
      el.addEventListener("pointerdown", function (e) { e.preventDefault(); el.setPointerCapture(e.pointerId); down(); });
      el.addEventListener("pointerup", up); el.addEventListener("pointercancel", up); el.addEventListener("lostpointercapture", up);
    };
    pointer($("pKey"), function () { straight(true); }, function () { straight(false); });
    pointer($("pDit"), function () { paddle("dot", true); }, function () { paddle("dot", false); });
    pointer($("pDah"), function () { paddle("dash", true); }, function () { paddle("dash", false); });
    var held = {};
    function keyHandler(down) {
      return function (e) {
        var t = e.target;
        if (t && (t.tagName === "INPUT" || t.tagName === "SELECT" || t.tagName === "TEXTAREA")) return;
        var a = document.activeElement;
        if (!running || (a && a !== document.body && !$("play").contains(a))) return;
        var k = e.code;
        var map = mode === "key" ? { Space: "key" } : mode === "paddle" ? { KeyZ: "dot", BracketLeft: "dot", KeyX: "dash", BracketRight: "dash" } : {};
        var act = map[k];
        if (!act) return;
        e.preventDefault();
        if (down && held[k]) return;
        held[k] = down;
        if (act === "key") straight(down); else paddle(act, down);
      };
    }
    document.addEventListener("keydown", keyHandler(true));
    document.addEventListener("keyup", keyHandler(false));
    $("pFile").addEventListener("change", function () { if (this.files[0]) decodeFile(this.files[0]); });
    window.addEventListener("resize", drawScope);
  }

  // ---------- WAV file ----------
  function decodeFile(f) {
    var out = $("pFileOut"); out.hidden = false; out.textContent = "Decoding " + f.name + " …";
    f.arrayBuffer().then(function (buf) {
      var AC = window.OfflineAudioContext || window.webkitOfflineAudioContext;
      return new AC(1, 1, 44100).decodeAudioData(buf);
    }).then(function (ab) {
      var n = ab.length, mono = new Float32Array(n);
      for (var c = 0; c < ab.numberOfChannels; c++) { var d = ab.getChannelData(c); for (var i = 0; i < n; i++) mono[i] += d[i] / ab.numberOfChannels; }
      var t0 = performance.now();
      ensureBuf(n); new Float32Array(W.memory.buffer, BUF, n).set(mono);
      var r = jsonAt(W.md_global_ptr(), W.md_decode(BUF, n, ab.sampleRate));
      var tb = performance.now() - t0;
      var h = W.md_new(ab.sampleRate), step = Math.round(ab.sampleRate * 0.02), fin = "";
      t0 = performance.now();
      for (var k = 0; k < n; k += step) {
        pushSamples(h, mono.subarray(k, Math.min(n, k + step)));
        pollEvents(h).forEach(function (e) { if (e.kind === "final") fin += e.text; });
      }
      flushEvents(h).forEach(function (e) { if (e.kind === "final") fin += e.text; });
      var ts = performance.now() - t0; W.md_drop(h);
      out.textContent = "";
      var add = function (label, text, extra) {
        var l = document.createElement("div"); l.textContent = label + " · " + extra; out.appendChild(l);
        var t = document.createElement("div"); t.className = "t"; t.textContent = text || "(nothing decoded)"; out.appendChild(t);
      };
      var dur = n / ab.sampleRate;
      add("Batch", r.text, r.status.replace("_", " ") + (r.wpm ? ", " + r.wpm.toFixed(1) + " WPM" : "") + (r.carrier_hz ? ", " + r.carrier_hz.toFixed(0) + " Hz" : "") + ", " + dur.toFixed(1) + " s audio in " + tb.toFixed(0) + " ms");
      add("Streaming", fin.trim(), "20 ms chunks, " + ts.toFixed(0) + " ms");
    }).catch(function (err) { out.textContent = "Could not decode this file: " + err.message; });
  }

  setMode("key"); updNoise(); bind(); drawScope();
  loadWasm().then(function () { $("pPower").disabled = false; $("pPower").textContent = "Start receiver"; }).catch(function (err) {
    $("pPower").textContent = "Decoder unavailable";
    showErr("The decoder could not load in this view (" + err.message + "). Everything else on the page still works.");
    $("pPower").disabled = true;
  });
})();
