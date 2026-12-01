// Screenshots and short screen recordings of the web pages for the docs
// (docs/media/), taken headless with synthetic media only: getUserMedia is
// replaced before any page script runs, so a canvas with a blinking lamp is
// the camera and a keyed WebAudio oscillator is the microphone. No real
// camera or microphone is ever opened.
//
//   scripts/build-wasm.sh
//   node scripts/capture-media.mjs [OUT_DIR]       (default docs/media/raw, git-ignored)
//
// Then scripts/encode-media.sh turns the recordings into docs/media/*.mp4/.gif.
// Needs playwright-core and its Chromium (PLAYWRIGHT_CORE: path to the
// package; default: resolved from node_modules) and python3 for the light
// relay. Ports: CAPTURE_STATIC_PORT and CAPTURE_RELAY_PORT, or else the
// first free ones in 8082-8089 (never 8081).
import http from "node:http";
import net from "node:net";
import fs from "node:fs";
import path from "node:path";
import { spawn } from "node:child_process";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const web = path.join(repo, "web");
const out = path.resolve(process.argv[2] || path.join(repo, "docs/media/raw"));
fs.mkdirSync(out, { recursive: true });
const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_CORE || "playwright-core");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

for (const p of ["light", "live", "band-live", "playground"]) {
  if (!fs.existsSync(path.join(web, p, "morse.wasm"))) throw new Error(`web/${p}/morse.wasm missing: run scripts/build-wasm.sh`);
}

// ---------------------------------------------------------------- servers
// the port from the environment, or the first free one in 8082-8089
async function pickPort(env, skip = []) {
  if (process.env[env]) return +process.env[env];
  for (let p = 8082; p <= 8089; p++) {
    if (skip.includes(p)) continue;
    const free = await new Promise((ok) => {
      const s = net.createServer().once("error", () => ok(false)).listen(p, "127.0.0.1", () => s.close(() => ok(true)));
    });
    if (free) return p;
  }
  throw new Error(`no free port in 8082-8089 (set ${env})`);
}
function staticServer(root, port) {
  const types = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".wasm": "application/wasm", ".json": "application/json" };
  const srv = http.createServer((req, res) => {
    let rel = decodeURIComponent(new URL(req.url, "http://x").pathname).replace(/^\/+/, "");
    let p = path.join(root, rel);
    if (fs.existsSync(p) && fs.statSync(p).isDirectory()) p = path.join(p, "index.html");
    if (!p.startsWith(root) || !fs.existsSync(p)) { res.writeHead(404); res.end(); return; }
    res.writeHead(200, { "content-type": types[path.extname(p)] || "application/octet-stream" });
    fs.createReadStream(p).pipe(res);
  });
  return new Promise((ok, fail) => { srv.once("error", fail); srv.listen(port, "127.0.0.1", () => ok(srv)); });
}

async function lightRelay(port) {
  const py = spawn("python3", [path.join(repo, "scripts/light-serve.py"), String(port)], { stdio: ["ignore", "pipe", "pipe"] });
  for (let i = 0; i < 50; i++) {
    try { const r = await fetch(`http://127.0.0.1:${port}/api/time`); if (r.ok) return py; } catch (e) {}
    await sleep(100);
  }
  py.kill();
  throw new Error("light relay did not start");
}

// --------------------------------------------------------- fake media
const MORSE = { A: ".-", B: "-...", C: "-.-.", D: "-..", E: ".", F: "..-.", G: "--.", H: "....", I: "..", J: ".---", K: "-.-", L: ".-..", M: "--", N: "-.", O: "---", P: ".--.", Q: "--.-", R: ".-.", S: "...", T: "-", U: "..-", V: "...-", W: ".--", X: "-..-", Y: "-.--", Z: "--..", 0: "-----", 1: ".----", 2: "..---", 3: "...--", 4: "....-", 5: ".....", 6: "-....", 7: "--...", 8: "---..", 9: "----." };
// key-down spans of `text` repeated with a pause, and the period
function schedule(text, wpm, pause) {
  const u = 1.2 / wpm, sp = [];
  let t = 0;
  text.split(" ").forEach((w, wi) => {
    if (wi) t += 4 * u;
    [...w].forEach((ch, ci) => {
      if (ci) t += 2 * u;
      [...MORSE[ch]].forEach((s, si) => {
        if (si) t += u;
        const d = (s === "." ? 1 : 3) * u;
        sp.push([t, t + d]);
        t += d;
      });
      t += 3 * u;
    });
  });
  return { sp, period: t + pause };
}

// Runs in the page before its own scripts.
function fakeMedia({ sp, period, lead, tone }) {
  const md = navigator.mediaDevices;
  let t0 = null;
  const origin = () => { if (t0 === null) t0 = performance.now() / 1000 + lead; return t0; };
  const keyed = (t) => { if (t < 0) return false; const x = t % period; return sp.some(([a, b]) => x >= a && x < b); };
  const fake = async (c) => {
    if (c && c.audio) {
      const ac = new AudioContext();
      try { await ac.resume(); } catch (e) {}
      const dest = ac.createMediaStreamDestination();
      const osc = ac.createOscillator(); osc.frequency.value = tone;
      const g = ac.createGain(); g.gain.value = 0;
      osc.connect(g).connect(dest);
      const nb = ac.createBuffer(1, ac.sampleRate * 2, ac.sampleRate), nd = nb.getChannelData(0);
      for (let i = 0; i < nd.length; i++) nd[i] = (Math.random() * 2 - 1) * 0.01;
      const ns = ac.createBufferSource(); ns.buffer = nb; ns.loop = true; ns.connect(dest); ns.start();
      const base = ac.currentTime + (origin() - performance.now() / 1000);
      for (let rep = 0; rep < 40; rep++) {
        for (const [a, b] of sp) {
          const s = base + rep * period;
          g.gain.setValueAtTime(0, s + a);
          g.gain.linearRampToValueAtTime(0.5, s + a + 0.004);
          g.gain.setValueAtTime(0.5, s + b - 0.004);
          g.gain.linearRampToValueAtTime(0, s + b);
        }
      }
      osc.start();
      return dest.stream;
    }
    if (c && c.video) {
      const W = 640, H = 480;
      const cv = document.createElement("canvas"); cv.width = W; cv.height = H;
      const x = cv.getContext("2d");
      const draw = () => {
        const t = performance.now() / 1000 - origin();
        const on = keyed(t);
        // a dim desk, a phone propped up on it, its torch blinking
        const bg = x.createLinearGradient(0, 0, 0, H);
        bg.addColorStop(0, "#2b2f33"); bg.addColorStop(1, "#1a1c1e");
        x.fillStyle = bg; x.fillRect(0, 0, W, H);
        x.fillStyle = "#3b3125"; x.fillRect(0, 340, W, 140);
        x.fillStyle = "#0d0f11"; x.beginPath(); x.roundRect(250, 120, 120, 230, 14); x.fill();
        x.fillStyle = "#222"; x.beginPath(); x.roundRect(258, 128, 104, 214, 10); x.fill();
        if (on) {
          const gl = x.createRadialGradient(310, 175, 4, 310, 175, 90);
          gl.addColorStop(0, "rgba(255,250,235,0.95)"); gl.addColorStop(0.25, "rgba(255,240,200,0.45)"); gl.addColorStop(1, "rgba(255,240,200,0)");
          x.fillStyle = gl; x.fillRect(200, 80, 220, 200);
        }
        x.fillStyle = on ? "#fffbea" : "#3a3a3a"; x.beginPath(); x.arc(310, 175, 12, 0, 7); x.fill();
        // sensor noise
        for (let i = 0; i < 400; i++) { const v = (Math.random() * 40) | 0; x.fillStyle = `rgb(${v},${v},${v})`; x.fillRect(Math.random() * W, Math.random() * H, 2, 2); }
        requestAnimationFrame(draw);
      };
      draw();
      return cv.captureStream(30);
    }
    throw new DOMException("no such fake device", "NotFoundError");
  };
  Object.defineProperty(md, "getUserMedia", { value: fake, configurable: true });
  Object.defineProperty(md, "enumerateDevices", {
    value: async () => [
      { kind: "videoinput", deviceId: "synthetic-lamp", groupId: "synthetic", label: "Synthetic blinking lamp" },
      { kind: "audioinput", deviceId: "synthetic-tone", groupId: "synthetic", label: "Synthetic Morse tone" },
    ],
    configurable: true,
  });
}

// ------------------------------------------------------------- capture
const VIEW = { width: 1280, height: 800 };
const browser = await chromium.launch({ headless: true, args: ["--use-fake-device-for-media-stream", "--use-fake-ui-for-media-stream", "--autoplay-policy=no-user-gesture-required"] });

async function capture(name, url, { media, init = [], run, seconds, shotAt = seconds, view = VIEW }) {
  const ctx = await browser.newContext({ viewport: view, deviceScaleFactor: 1, recordVideo: { dir: out, size: view }, colorScheme: "dark" });
  if (media) await ctx.addInitScript(fakeMedia, media);
  for (const s of init) await ctx.addInitScript(s);
  const page = await ctx.newPage();
  const errs = [];
  page.on("pageerror", (e) => errs.push(e.message));
  await page.goto(url);
  const t0 = Date.now();
  await run(page);
  const until = async (s) => { const left = s * 1000 - (Date.now() - t0); if (left > 0) await sleep(left); };
  await until(shotAt);
  await page.screenshot({ path: path.join(out, `${name}.png`) });
  await until(seconds);
  const video = page.video();
  await ctx.close();
  fs.renameSync(await video.path(), path.join(out, `${name}.webm`));
  console.log(`${name}: ${errs.length ? "page errors: " + errs.join("; ") : "ok"}`);
}

const servers = [];
let relay = null;
try {
  const sp = await pickPort("CAPTURE_STATIC_PORT");
  servers.push(await staticServer(web, sp));
  const rp = await pickPort("CAPTURE_RELAY_PORT", [sp]);
  relay = await lightRelay(rp);
  const S = `http://127.0.0.1:${sp}`, R = `http://127.0.0.1:${rp}`;
  const msg = (text, wpm, pause = 2.5) => ({ ...schedule(text, wpm, pause), lead: 1.0, tone: 650 });

  await capture("playground", S + "/playground/", {
    seconds: 20,
    shotAt: 8.5,
    run: async (p) => {
      await p.click('[data-mode="text"]');
      await p.fill("#pText", "CQ CQ DE M0RSE K");
      await p.click("#pPower");
      await sleep(800);
      await p.click("#pSend");
    },
  });

  await capture("light-camera", R + "/camera.html", {
    media: msg("CQ CQ DE M0RSE K", 12, 2.0),
    seconds: 30,
    run: async (p) => {
      await sleep(1000);
      await p.click("#open");
      await sleep(3500);
      if (await p.isEnabled("#find")) await p.click("#find");
    },
  });

  await capture("live", S + "/live/index.html", {
    media: msg("CQ CQ DE M0RSE M0RSE K", 20, 2.0),
    seconds: 22,
    run: async (p) => {
      await p.check("#cam");
      await p.click("#start");
    },
  });

  const hook = fs.readFileSync(path.join(web, "band-live/hook.js"), "utf8");
  await capture("band-view", S + "/band-live/mock-websdr.html", {
    init: ['window.__morseBase = "/band-live/";', hook],
    seconds: 30,
    run: async (p) => {
      await p.click("#play");
      await p.addScriptTag({ path: path.join(web, "band-live/band.js") });
      await sleep(500);
      await p.click("#go");
    },
  });

  await capture("rig", S + "/rig/index.html", {
    media: msg("PARIS", 15, 1.5),
    view: { width: 430, height: 900 },
    seconds: 8,
    run: async (p) => {
      await sleep(500);
      await p.click("#cam");
      await sleep(2500);
      // the lamp in the preview: sets the measurement box
      const b = await p.locator("#pv").boundingBox();
      if (b) await p.mouse.click(b.x + b.width * (310 / 640), b.y + b.height * (175 / 480));
    },
  });
} finally {
  await browser.close();
  for (const s of servers) s.close();
  if (relay) relay.kill();
}
