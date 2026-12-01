// MAIN world, before the page's own scripts. Only remembers which audio nodes
// feed the speakers; it does not change the audio path. band.js later taps
// those nodes with an extra connection (a node may feed several outputs).
(() => {
  const orig = AudioNode.prototype.connect;
  const seen = (window.__morseSources = []);
  AudioNode.prototype.connect = function (dest, ...rest) {
    if (dest instanceof AudioDestinationNode && !seen.includes(this)) seen.push(this);
    return orig.call(this, dest, ...rest);
  };
})();
