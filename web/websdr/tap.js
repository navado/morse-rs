// Injected before a WebSDR (PA3FWM software) page loads: taps the audio going
// to the speakers (and mutes it), records scheduled clips at 8 kHz, keeps them
// as WAV blobs with a JSON sidecar. Driven from the command line by
// scripts/websdr-capture.mjs (see docs/evaluation.md, "Real radio: WebSDR and
// KiwiSDR"); drain.js saves the clips from a manual browser-automation session.
//
//   window.__runPlan([{ dial_khz, mode, lo, hi, secs, settle_ms? }, ...])
//   window.__status()     -> phase (idle/next/settle/rec/done), idx, clips, ...
//   window.__takeClip()   -> next unsaved clip as { id, meta, wav_b64 } or null
//   window.__nextDownload() -> next unsaved clip as two download links
(() => {
  const OUT_SR = 8000;
  const orig = AudioNode.prototype.connect;
  const st = window.__cap = { ctxSr: 0, chunks: [], capturing: false, clips: [], log: [], plan: [], idx: -1, phase: "idle", t0: 0, smeter: [] };
  AudioNode.prototype.connect = function (dest, ...rest) {
    if (dest instanceof AudioDestinationNode && !this.__tapped) {
      this.__tapped = true;
      const ctx = this.context;
      const sp = ctx.createScriptProcessor(4096, 1, 1);
      sp.onaudioprocess = (e) => {
        st.ctxSr = ctx.sampleRate;
        // stop at the planned length even if the page's timers run late
        if (st.capturing && st.got < st.need) { st.chunks.push(new Float32Array(e.inputBuffer.getChannelData(0))); st.got += e.inputBuffer.length; }
        // output left silent: nothing plays on the speakers
      };
      orig.call(this, sp);
      return orig.call(sp, dest, ...rest);
    }
    return orig.call(this, dest, ...rest);
  };

  function toWav(chunks, inSr) {
    let n = 0; chunks.forEach(c => n += c.length);
    const x = new Float32Array(n); let o = 0; chunks.forEach(c => { x.set(c, o); o += c.length; });
    const r = inSr / OUT_SR, m = Math.floor(x.length / r), y = new Int16Array(m), w = Math.max(1, Math.round(r));
    let peak = 1e-9, ss = 0; for (let i = 0; i < x.length; i++) { peak = Math.max(peak, Math.abs(x[i])); ss += x[i] * x[i]; }
    const g = Math.min(1 / peak, 50) * 0.9;
    for (let i = 0; i < m; i++) {
      const c = Math.floor(i * r); let s = 0, k = 0;
      for (let j = c - (w >> 1); j < c - (w >> 1) + w; j++) if (j >= 0 && j < x.length) { s += x[j]; k++; }
      y[i] = Math.max(-32767, Math.min(32767, Math.round((k ? s / k : 0) * g * 32767)));
    }
    const buf = new ArrayBuffer(44 + y.length * 2), v = new DataView(buf);
    const ws = (p, s) => { for (let i = 0; i < s.length; i++) v.setUint8(p + i, s.charCodeAt(i)); };
    ws(0, "RIFF"); v.setUint32(4, 36 + y.length * 2, true); ws(8, "WAVE"); ws(12, "fmt "); v.setUint32(16, 16, true);
    v.setUint16(20, 1, true); v.setUint16(22, 1, true); v.setUint32(24, OUT_SR, true); v.setUint32(28, OUT_SR * 2, true);
    v.setUint16(32, 2, true); v.setUint16(34, 16, true); ws(36, "data"); v.setUint32(40, y.length * 2, true);
    new Int16Array(buf, 44).set(y);
    return { blob: new Blob([buf], { type: "audio/wav" }), seconds: y.length / OUT_SR, gain: g, peak: n ? peak : 0, rms: n ? Math.sqrt(ss / n) : 0 };
  }

  // plan entries: { dial_khz, mode, lo, hi, secs, settle_ms (default 3000) }
  window.__runPlan = (plan) => { st.plan = plan; st.idx = -1; st.phase = "next"; };
  setInterval(() => {
    const now = performance.now();
    if (st.capturing) { try { st.smeter.push(+soundapplet.smeter()); } catch (e) { } }
    if (st.phase === "next") {
      st.idx++;
      if (st.idx >= st.plan.length) { st.phase = "done"; return; }
      const p = st.plan[st.idx];
      // mode and filter first: setfreqif treats the typed frequency as the
      // passband centre when the filter is narrow (iscw())
      try { setmf(p.mode, p.lo, p.hi); setfreqif(String(p.dial_khz)); } catch (e) { st.log.push("tune error " + e.message); }
      st.phase = "settle"; st.t0 = now;
    } else if (st.phase === "settle" && now - st.t0 > (st.plan[st.idx].settle_ms ?? 3000)) {
      st.chunks = []; st.smeter = []; st.got = 0; st.need = st.plan[st.idx].secs * (st.ctxSr || 48000); st.capturing = true; st.phase = "rec"; st.t0 = now; st.startUtc = new Date().toISOString();
    } else if (st.phase === "rec" && (st.got >= st.need || now - st.t0 > st.plan[st.idx].secs * 1000 + 5000)) {
      st.capturing = false;
      const p = st.plan[st.idx], w = toWav(st.chunks, st.ctxSr);
      const id = st.startUtc.replace(/[-:]/g, "").slice(0, 15) + "Z-" + p.dial_khz + "-" + p.mode.toLowerCase();
      const sm = st.smeter.filter(Number.isFinite);
      // the frequency the page actually tuned (the BFO); differs from the
      // requested one in narrow (CW) filters
      const dial = (typeof freq === "number" && freq > 0) ? freq : p.dial_khz;
      st.clips.push({ id, blob: w.blob, saved: false, meta: { id, source: "websdr", url: location.origin, start_utc: st.startUtc, dial_khz: dial, requested_khz: p.dial_khz, mode: p.mode, filter_khz: [p.lo, p.hi], seconds: w.seconds, in_sr: st.ctxSr, sr: OUT_SR, normalise_gain: w.gain, in_peak: w.peak, in_rms: w.rms, smeter_mean: sm.length ? sm.reduce((a, b) => a + b, 0) / sm.length : null, note: "Audio tapped from the WebSDR page output; tone frequency = RF - dial for USB, dial - RF for LSB or a negative filter (CW)." } });
      st.log.push(id + " " + w.seconds.toFixed(1) + " s");
      st.phase = "next";
    }
  }, 250);

  window.__status = () => ({ phase: st.phase, idx: st.idx, of: st.plan.length, sr: st.ctxSr, clips: st.clips.length, unsaved: st.clips.filter(c => !c.saved).length, log: st.log.slice(-5), freq: (typeof freq !== "undefined" ? freq : null), mode: (typeof mode !== "undefined" ? mode : null) });
  // one unsaved clip with its WAV as base64 (for scripts/websdr-capture.mjs)
  window.__takeClip = async () => {
    const c = st.clips.find(c => !c.saved); if (!c) return null;
    c.saved = true;
    const b = new Uint8Array(await c.blob.arrayBuffer());
    let s = ""; for (let i = 0; i < b.length; i += 0x8000) s += String.fromCharCode.apply(null, b.subarray(i, i + 0x8000));
    return { id: c.id, meta: c.meta, wav_b64: btoa(s) };
  };
  // expose one unsaved clip as a download link; returns its file names or null
  window.__nextDownload = () => {
    const c = st.clips.find(c => !c.saved); if (!c) return null;
    c.saved = true;
    const mk = (blob, name) => { const a = document.createElement("a"); a.href = URL.createObjectURL(blob); a.download = name; a.id = "dl-" + name.replace(/[^a-z0-9]/gi, "_"); a.textContent = name; document.body.appendChild(a); return a.id; };
    return [mk(c.blob, c.id + ".wav"), mk(new Blob([JSON.stringify(c.meta, null, 1)], { type: "application/json" }), c.id + ".json")];
  };
})();
