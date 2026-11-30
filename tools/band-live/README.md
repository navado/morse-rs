# Morse band view for WebSDR (Chrome extension)

Decodes every CW station in a WebSDR's audio passband live, in the browser,
with the project's WebAssembly decoder: one pinned stream decoder per carrier
(`StreamDecoder::pinned`), carriers found by `md_scan_*`. Nothing leaves the
browser. The page's own audio path is unchanged (the tap is an extra connection).

1. `scripts/build-band-live.sh` (needs the wasm32 target), which copies `morse.wasm` here.
2. Chrome → `chrome://extensions` → Developer mode → **Load unpacked** → this folder.
3. Open a WebSDR (e.g. http://sdr.websdrmaasbree.nl:8901/), start its audio,
   tune to a CW segment, then in the panel at the bottom press **Wide USB** and **Start**.

Rows are sorted by RF frequency (USB/LSB: dial ± tone); yellow text is still
provisional, white is final. The status line shows the carriers found and the
decoding speed as a multiple of real time. Retuning resets all channels.
