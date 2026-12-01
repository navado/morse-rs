# Morse band view for WebSDR (Chrome extension)

Decodes every CW station in a WebSDR's audio passband live, in the browser,
with the project's WebAssembly decoder: one pinned stream decoder per carrier
(`StreamDecoder::pinned`), carriers found by `md_scan_*`. Nothing leaves the
browser. The page's own audio path is unchanged (the tap is an extra connection).

The scripts load only on likely WebSDR addresses: `websdr` in the URL, or
port 8901 (the `include_globs` in `manifest.json`; add a pattern there for a
receiver with another address). The panel appears only on pages titled
WebSDR. `hook.js` notes which audio nodes feed the speakers through weak
references, so the page can still free them. The decoder (`morse.wasm`) is
handed to the page by `bridge.js`; the extension's address is never written
into the page.

1. `scripts/build-wasm.sh` (needs the wasm32 target), which copies `morse.wasm` here.
2. Chrome → `chrome://extensions` → Developer mode → **Load unpacked** → this folder.
3. Open a WebSDR (e.g. http://sdr.websdrmaasbree.nl:8901/), start its audio,
   tune to a CW segment, then in the panel at the bottom press **Wide USB** and **Start**.

Rows are sorted by RF frequency (USB/LSB: dial ± tone); yellow text is still
provisional, white is final. The status line shows the carriers found and the
decoding speed as a multiple of real time. Retuning resets all channels.
