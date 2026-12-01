// MAIN world, before the page's own scripts. Only remembers which audio nodes
// feed the speakers; it does not change the audio path. band.js later taps
// those nodes with an extra connection (a node may feed several outputs).
//
// The nodes are held through WeakRefs, so the page can still free them; a
// node that is disconnected from the speakers, or whose context was closed,
// is dropped. window.__morseSources returns the live ones.
(() => {
  if (window.__morseSources) return;
  const MAX = 64;
  const orig = AudioNode.prototype.connect, origDis = AudioNode.prototype.disconnect;
  let refs = [];
  const marked = new WeakSet();
  const alive = (n) => n && n.context && n.context.state !== "closed";
  const prune = () => { refs = refs.filter((r) => { const n = r.deref(); if (alive(n)) return true; if (n) marked.delete(n); return false; }); };
  AudioNode.prototype.connect = function (dest, ...rest) {
    if (dest instanceof AudioDestinationNode && !marked.has(this)) {
      marked.add(this);
      refs.push(new WeakRef(this));
      if (refs.length > MAX) { prune(); while (refs.length > MAX) { const n = refs.shift().deref(); if (n) marked.delete(n); } }
    }
    return orig.call(this, dest, ...rest);
  };
  AudioNode.prototype.disconnect = function (...args) {
    // disconnect() from everything, or from the speakers: no longer a source
    if (marked.has(this) && (!args.length || args[0] instanceof AudioDestinationNode)) {
      marked.delete(this);
      refs = refs.filter((r) => r.deref() !== this);
    }
    return origDis.apply(this, args);
  };
  Object.defineProperty(window, "__morseSources", {
    configurable: true,
    get() { prune(); return refs.map((r) => r.deref()).filter(Boolean); },
  });
})();
