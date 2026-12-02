// Record clips from a public WebSDR (PA3FWM software) from the command line:
// headless Chromium loads the page with web/websdr/tap.js injected, tunes each
// frequency in turn, records it and saves an 8 kHz WAV plus a JSON sidecar
// (dial_khz, mode, filter_khz, start_utc, seconds, ...) for morse-real.
//
//   node scripts/websdr-capture.mjs --url http://websdr.ewi.utwente.nl:8901 \
//     --freqs 7010,7015,7020 --mode usb --seconds 60 [--filter 0.3,3] \
//     [--out data/websdr] [--settle 3] [--max-minutes 30] [--headed]
//
// One page, one connection; the frequencies are visited one after another
// with a settle pause after each retune. Output on the speakers is muted (the
// tap leaves it silent); no microphone or camera is used. Clips with no audio
// (0 s or silence) are reported and not saved. Exit status 1 when no clip had
// audio. Needs playwright-core and its Chromium (PLAYWRIGHT_CORE: path to the
// package; default: resolved from node_modules). See docs/evaluation.md,
// "Real radio: WebSDR and KiwiSDR".
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const require = createRequire(import.meta.url);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const log = (s) => process.stderr.write(s + "\n");

const USAGE = `usage: node scripts/websdr-capture.mjs --url URL --freqs F1,F2,... (kHz)
  [--mode usb|lsb|cw] (default usb)  [--seconds N] (default 60)
  [--filter LO,HI] audio passband in kHz relative to the dial
                   (default usb 0.3,3; lsb -3,-0.3; cw -0.95,-0.55)
  [--out DIR] (default data/websdr)  [--settle S] pause after each retune (default 3)
  [--max-minutes M] refuse longer plans (default 30)  [--headed]`;

function parseArgs(argv) {
  const a = { mode: "usb", seconds: 60, out: path.join(repo, "data/websdr"), settle: 3, maxMinutes: 30, headed: false };
  for (let i = 0; i < argv.length; i++) {
    const k = argv[i], v = () => { if (i + 1 >= argv.length) throw new Error(`${k} needs a value`); return argv[++i]; };
    switch (k) {
      case "--url": a.url = v(); break;
      case "--freqs": a.freqs = v().split(",").map((x) => x.trim()).filter(Boolean).map(Number); break;
      case "--mode": a.mode = v().toLowerCase(); break;
      case "--seconds": a.seconds = Number(v()); break;
      case "--filter": a.filter = v().split(",").map(Number); break;
      case "--out": a.out = path.resolve(v()); break;
      case "--settle": a.settle = Number(v()); break;
      case "--max-minutes": a.maxMinutes = Number(v()); break;
      case "--headed": a.headed = true; break;
      case "-h": case "--help": log(USAGE); process.exit(0); break;
      default: throw new Error(`unknown argument ${k}`);
    }
  }
  if (!a.url || !a.freqs?.length) throw new Error("--url and --freqs are required");
  if (a.freqs.some((f) => !(f > 0))) throw new Error("--freqs: positive kHz values, comma-separated");
  if (!["usb", "lsb", "cw"].includes(a.mode)) throw new Error("--mode: usb, lsb or cw");
  if (!(a.seconds >= 1)) throw new Error("--seconds: at least 1");
  if (!(a.settle >= 1)) throw new Error("--settle: at least 1 s between retunes");
  a.filter ??= { usb: [0.3, 3], lsb: [-3, -0.3], cw: [-0.95, -0.55] }[a.mode];
  if (a.filter.length !== 2 || a.filter.some((x) => !Number.isFinite(x)) || a.filter[0] >= a.filter[1]) throw new Error("--filter: LO,HI in kHz, LO < HI");
  const total = (a.freqs.length * (a.seconds + a.settle)) / 60;
  if (total > a.maxMinutes) throw new Error(`plan is ${total.toFixed(1)} min, over --max-minutes ${a.maxMinutes}`);
  return a;
}

let args;
try { args = parseArgs(process.argv.slice(2)); } catch (e) { log(`websdr-capture: ${e.message}\n${USAGE}`); process.exit(2); }

const { chromium } = require(process.env.PLAYWRIGHT_CORE || "playwright-core");
fs.mkdirSync(args.out, { recursive: true });

// Raw tapped audio below this is treated as no audio (a connected receiver
// always has band noise far above it).
const SILENT_PEAK = 1e-4;

const browser = await chromium.launch({
  headless: !args.headed,
  args: ["--autoplay-policy=no-user-gesture-required", "--mute-audio", "--disable-background-timer-throttling", "--disable-renderer-backgrounding", "--disable-backgrounding-occluded-windows"],
});
let status = 1;
try {
  const ua = (await browser.newPage().then(async (p) => { const u = await p.evaluate(() => navigator.userAgent); await p.close(); return u; }))
    .replace("HeadlessChrome", "Chrome") + " morse-rs-websdr-capture";
  const ctx = await browser.newContext({ userAgent: ua, permissions: [] });
  await ctx.addInitScript({ path: path.join(repo, "web/websdr/tap.js") });
  const page = await ctx.newPage();
  page.on("pageerror", () => {});
  log(`websdr-capture: ${args.url}, ${args.freqs.length} × ${args.seconds} s ${args.mode.toUpperCase()} filter ${args.filter.join("..")} kHz -> ${args.out}`);
  await page.goto(args.url, { waitUntil: "load", timeout: 60000 });

  // wait for the WebSDR script and for audio to reach the tap
  const t0 = Date.now();
  let kicked = false;
  for (;;) {
    const s = await page.evaluate(() => ({
      ready: typeof setfreqif === "function" && typeof setmf === "function",
      sr: window.__cap?.ctxSr || 0,
      body: (document.body?.innerText || "").slice(0, 300),
    }));
    if (/too busy|Idle time out|blocked/i.test(s.body)) throw new Error(`WebSDR refused the session: ${s.body.trim().split("\n")[0]}`);
    if (s.ready && s.sr > 0) break;
    if (s.ready && !kicked && Date.now() - t0 > 5000) {
      // the page's own "start audio" handlers, as a click on them would do
      kicked = true;
      await page.evaluate(() => {
        try { chrome_audio_start(); } catch (e) {}
        try { soundapplet.audioresume(); } catch (e) {}
      });
    }
    if (Date.now() - t0 > 45000) throw new Error(s.ready ? "no audio from the WebSDR after 45 s" : "page did not load the WebSDR script (is it a PA3FWM WebSDR?)");
    await sleep(500);
  }

  const plan = args.freqs.map((f) => ({ dial_khz: f, mode: args.mode, lo: args.filter[0], hi: args.filter[1], secs: args.seconds, settle_ms: args.settle * 1000 }));
  await page.evaluate((p) => window.__runPlan(p), plan);

  const results = [];
  const deadline = Date.now() + plan.length * (args.seconds + args.settle + 20) * 1000 + 30000;
  for (;;) {
    const c = await page.evaluate(() => window.__takeClip());
    if (c) {
      const m = c.meta, n = results.length + 1;
      const dbm = Number.isFinite(m.smeter_mean) ? `S-meter ${(m.smeter_mean / 100 - 127).toFixed(1)} dB` : "S-meter -";
      const silent = !(m.seconds >= 1) || !(m.in_peak >= SILENT_PEAK);
      const head = `[${n}/${plan.length}] ${String(m.requested_khz ?? m.dial_khz).padStart(8)} kHz ${m.mode.toUpperCase()} ${m.seconds.toFixed(1).padStart(5)} s peak ${(m.in_peak ?? 0).toFixed(4)} ${dbm}`;
      if (silent) {
        log(`${head}  NO AUDIO, not saved`);
      } else {
        fs.writeFileSync(path.join(args.out, c.id + ".wav"), Buffer.from(c.wav_b64, "base64"));
        fs.writeFileSync(path.join(args.out, c.id + ".json"), JSON.stringify(m, null, 1) + "\n");
        log(`${head}  -> ${c.id}.wav`);
      }
      results.push({ id: c.id, seconds: m.seconds, saved: !silent });
      continue;
    }
    const st = await page.evaluate(() => ({ ...window.__status(), body: (document.body?.innerText || "").slice(0, 300) }));
    if (st.phase === "done" && st.unsaved === 0) break;
    if (/too busy|Idle time out/i.test(st.body)) { log(`websdr-capture: session ended by the WebSDR: ${st.body.trim().split("\n")[0]}`); break; }
    if (Date.now() > deadline) { log(`websdr-capture: timed out in phase ${st.phase} (clip ${st.idx + 1} of ${st.of})`); break; }
    await sleep(1000);
  }

  const saved = results.filter((r) => r.saved);
  const minutes = saved.reduce((s, r) => s + r.seconds, 0) / 60;
  log(`websdr-capture: ${saved.length} of ${plan.length} clips saved (${minutes.toFixed(1)} min), ${results.length - saved.length} without audio, ${plan.length - results.length} not recorded; in ${args.out}`);
  status = saved.length ? 0 : 1;
} catch (e) {
  log(`websdr-capture: ${e.message}`);
  status = 1;
} finally {
  await browser.close();
}
process.exit(status);
