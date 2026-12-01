// Isolated world: hands morse.wasm to band.js (page world) on request. The
// bytes cross over with postMessage; the extension's own URL never reaches
// the page.
window.addEventListener("message", (e) => {
  if (e.source !== window || !e.data || typeof e.data.morseBandWant !== "string") return;
  const id = e.data.morseBandWant;
  fetch(chrome.runtime.getURL("morse.wasm"))
    .then((r) => { if (!r.ok) throw new Error("morse.wasm: HTTP " + r.status); return r.arrayBuffer(); })
    .then((buf) => window.postMessage({ morseBandWasm: id, buf }, "*", [buf]),
          (err) => window.postMessage({ morseBandWasm: id, error: String((err && err.message) || err) }, "*"));
});
