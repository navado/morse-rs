// Headless test of web/live: a synthetic Morse microphone (and camera)
// replaces getUserMedia, so no real device is ever opened.
//
//   node web/live/test/live.test.mjs
//
// Needs playwright-core and its Chromium (PLAYWRIGHT_CORE: path to the
// playwright-core package; default: resolved from node_modules) and
// web/live/morse.wasm (cargo build --release --target wasm32-unknown-unknown
// -p morse-wasm, then copy). Serves web/live on the first free port of
// 8085-8089 (never 8081; LIVE_TEST_PORT picks one).
import http from "node:http";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, "..");
const require = createRequire(import.meta.url);
const pwPath = process.env.PLAYWRIGHT_CORE || "playwright-core";
const { chromium } = require(pwPath);

const MORSE = { A: ".-", B: "-...", C: "-.-.", D: "-..", E: ".", F: "..-.", G: "--.", H: "....", I: "..", J: ".---", K: "-.-", L: ".-..", M: "--", N: "-.", O: "---", P: ".--.", Q: "--.-", R: ".-.", S: "...", T: "-", U: "..-", V: "...-", W: ".--", X: "-..-", Y: "-.--", Z: "--..", 0: "-----", 1: ".----", 2: "..---", 3: "...--", 4: "....-", 5: ".....", 6: "-....", 7: "--...", 8: "---..", 9: "----." };
// key-down spans [start, end] in seconds from 0
function spans(text, wpm) {
  const u = 1.2 / wpm, out = [];
  let t = 0;
  text.split(" ").forEach((w, wi) => {
    if (wi) t += 4 * u; // 3 already added after the last letter
    [...w].forEach((ch, ci) => {
      if (ci) t += 2 * u;
      [...MORSE[ch]].forEach((s, si) => {
        if (si) t += u;
        const d = (s === "." ? 1 : 3) * u;
        out.push([t, t + d]);
        t += d;
      });
      if (ci === w.length - 1) t += 3 * u;
    });
  });
  return out;
}

function serve() {
  const types = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm" };
  const srv = http.createServer((req, res) => {
    const p = path.join(root, decodeURIComponent(new URL(req.url, "http://x").pathname).replace(/^\/+/, "") || "index.html");
    if (!p.startsWith(root) || !fs.existsSync(p) || fs.statSync(p).isDirectory()) { res.writeHead(404); res.end(); return; }
    res.writeHead(200, { "content-type": types[path.extname(p)] || "application/octet-stream" });
    fs.createReadStream(p).pipe(res);
  });
  return new Promise((ok, fail) => {
    // one listener for the port that worked: a callback passed to listen()
    // stays attached after a failed try and would report the busy port
    srv.once("listening", () => ok({ srv, port: srv.address().port }));
    const tryPort = (port) => {
      if (port === 8081) port++;
      if (port > 8089) return fail(new Error("no free port in 8085-8089"));
      srv.once("error", () => tryPort(port + 1));
      srv.listen(port, "127.0.0.1");
    };
    tryPort(+process.env.LIVE_TEST_PORT || 8085);
  });
}

// Runs in the page before its scripts: getUserMedia returns a synthetic
// stream (WebAudio oscillator keyed by the schedule, with a noise floor; a
// canvas lamp keyed by the same schedule for video). Never the real device.
function fakeMedia({ sched, lead, tone, videoLag }) {
  const real = navigator.mediaDevices;
  let t0 = null; // performance.now() seconds of the schedule origin
  const origin = () => { if (t0 === null) t0 = performance.now() / 1000 + lead; return t0; };
  const fake = async (c) => {
    if (c && c.audio) {
      const ac = new AudioContext();
      try { await ac.resume(); } catch (e) {}
      const dest = ac.createMediaStreamDestination();
      const osc = ac.createOscillator(); osc.frequency.value = tone;
      const g = ac.createGain(); g.gain.value = 0;
      osc.connect(g).connect(dest);
      const nb = ac.createBuffer(1, ac.sampleRate * 2, ac.sampleRate), nd = nb.getChannelData(0);
      for (let i = 0; i < nd.length; i++) nd[i] = (Math.random() * 2 - 1) * 0.003;
      const ns = ac.createBufferSource(); ns.buffer = nb; ns.loop = true; ns.connect(dest); ns.start();
      const base = ac.currentTime + (origin() - performance.now() / 1000);
      for (const [a, b] of sched) {
        g.gain.setValueAtTime(0, base + a);
        g.gain.linearRampToValueAtTime(0.5, base + a + 0.004);
        g.gain.setValueAtTime(0.5, base + b - 0.004);
        g.gain.linearRampToValueAtTime(0, base + b);
      }
      osc.start();
      window.__fakeAudio = { ac, base };
      return dest.stream;
    }
    if (c && c.video) {
      const cv = document.createElement("canvas"); cv.width = 320; cv.height = 240;
      const x = cv.getContext("2d");
      const draw = () => {
        const t = performance.now() / 1000 - origin() - videoLag;
        const on = sched.some(([a, b]) => t >= a && t < b);
        x.fillStyle = "#3a3a3a"; x.fillRect(0, 0, 320, 240);
        x.fillStyle = on ? "#f0f0f0" : "#202020"; x.fillRect(150, 100, 40, 40);
        requestAnimationFrame(draw);
      };
      draw();
      return cv.captureStream(30);
    }
    throw new DOMException("no such fake device", "NotFoundError");
  };
  Object.defineProperty(real, "getUserMedia", { value: fake, configurable: true });
}

function editDistance(a, b) {
  let prev = Array.from({ length: b.length + 1 }, (_, j) => j);
  for (let i = 1; i <= a.length; i++) {
    const cur = [i];
    for (let j = 1; j <= b.length; j++) cur[j] = Math.min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (a[i - 1] === b[j - 1] ? 0 : 1));
    prev = cur;
  }
  return prev[b.length];
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function waitFor(page, fn, ms, what, arg) {
  const end = Date.now() + ms;
  while (Date.now() < end) {
    if (await page.evaluate(fn, arg)) return;
    await sleep(250);
  }
  const st = await page.evaluate(() => ({ final: window.__live.final, partial: window.__live.partial, log: window.__live.log, errors: window.__live.errors, redecodes: window.__live.redecodes, found: window.__live.found }));
  throw new Error(`timeout: ${what}\n${JSON.stringify(st, null, 1)}`);
}

let failed = 0;
async function scenario(browser, port, name, { msg, wpm, camera }) {
  const ctx = await browser.newContext();
  const sched = spans(msg, wpm);
  await ctx.addInitScript(fakeMedia, { sched, lead: 1.5, tone: 650, videoLag: 0.05 });
  const page = await ctx.newPage();
  page.on("pageerror", (e) => console.error("pageerror", e.message));
  await page.goto(`http://127.0.0.1:${port}/index.html`);
  if (camera) await page.check("#cam");
  await page.click("#start");
  const dur = (sched[sched.length - 1][1] + 1.5 + 2) * 1000;
  try {
    // live text appears while the message is still being sent
    await waitFor(page, () => (window.__live.final + window.__live.partial).length > 3, dur, "live text");
    // the automatic re-decode on lock arrives
    await waitFor(page, () => window.__live.log.some((r) => r.reason === "lock" && r.ok), dur + 5000, "lock re-decode");
    await waitFor(page, (m) => (window.__live.final + window.__live.partial).trim() === m, dur + 8000, `text ${msg}`, msg);
    // button: re-decode the last 30 s
    const n0 = await page.evaluate(() => window.__live.redecodes);
    await page.click("#redecode");
    await waitFor(page, (n) => window.__live.redecodes > n && window.__live.log.some((r) => r.reason === "request"), 8000, "requested re-decode", n0);
    const req = await page.evaluate(() => window.__live.log.filter((r) => r.reason === "request" && r.source === "audio").pop());
    if (!req.ok || !msg.replace(/ /g, "").includes(req.text.replace(/ /g, ""))) throw new Error("requested re-decode text " + JSON.stringify(req));
    if (camera) {
      await waitFor(page, () => window.__live.found > 0 && window.__live.last && window.__live.last.light, 6000, "light found");
      const lt = await page.evaluate(() => window.__live.last.lightText);
      // headless frame timing is uneven (dropped and late frames): allow two edits
      if (editDistance(lt.trim(), msg) > 2) throw new Error("light text " + JSON.stringify(lt));
      const st = await page.evaluate(() => window.__live.last);
      if (st.frames !== 0 || st.trace === 0) throw new Error("ring after the light was found: " + JSON.stringify({ frames: st.frames, trace: st.trace }));
    }
    await page.click("#stop");
    await waitFor(page, (m) => window.__live.final === m && window.__live.partial === "", 5000, "final after stop", msg);
    const st = await page.evaluate(() => ({ ringS: window.__live.last.ringS, errors: window.__live.errors }));
    if (st.ringS > 30.5) throw new Error("ring longer than 30 s: " + st.ringS);
    if (st.errors.length) throw new Error("errors " + st.errors.join("; "));
    await page.screenshot({ path: path.join(here, `live-${name}.png`) });
    console.log(`ok   ${name}`);
  } catch (e) {
    failed++;
    console.log(`FAIL ${name}: ${e.message}`);
  }
  await ctx.close();
}

const { srv, port } = await serve();
const browser = await chromium.launch({ headless: true, args: ["--use-fake-device-for-media-stream", "--use-fake-ui-for-media-stream", "--autoplay-policy=no-user-gesture-required"] });
try {
  await scenario(browser, port, "audio", { msg: "CQ CQ DE M9TEST K", wpm: 20, camera: false });
  await scenario(browser, port, "audio-camera", { msg: "CQ DE M9 K", wpm: 12, camera: true });
} finally {
  await browser.close();
  srv.close();
}
process.exit(failed ? 1 : 0);
