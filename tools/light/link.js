// Back channel between camera.html (role "rx") and send.html (role "keyer"),
// through the relay in scripts/light-serve.py. Times in messages are on the
// server's clock (ms): each page measures its offset to it with short pings
// and keeps the one with the smallest round trip, so the two pages' times
// can be compared to a few ms.
//
//   var link = MorseLink(role, sid);
//   link.on(function (msg) { ... });     every message in the session (own ones too)
//   link.send({ type: "...", ... });     adds from: role
//   link.now();                          server clock now, ms
//   link.toServer(perfMs);               performance.now() time -> server ms
//   link.peers();                        {rx: n, keyer: n}
//   link.sync();                         {offset, rtt} of the best ping
(function () {
  "use strict";
  window.MorseLink = function (role, sid) {
    var subs = [], roles = {}, best = null, samples = [], es = null, state = "connecting";
    function emit(m) { subs.forEach(function (f) { try { f(m); } catch (e) { console.error(e); } }); }
    function ping() {
      var a = performance.now();
      return fetch("api/time", { cache: "no-store" }).then(function (r) { return r.json(); }).then(function (j) {
        var b = performance.now(), s = { rtt: b - a, offset: j.t - (a + b) / 2, at: b };
        samples.push(s); if (samples.length > 40) samples.shift();
        // the shortest round trip has the least room for asymmetry
        best = samples.reduce(function (x, y) { return y.rtt < x.rtt ? y : x; });
      }).catch(function () {});
    }
    function burst(n) { var p = Promise.resolve(); for (var i = 0; i < n; i++) p = p.then(ping); return p; }
    burst(10);
    setInterval(function () { burst(3); }, 20000); // clocks drift a little
    function open() {
      es = new EventSource("api/s/" + encodeURIComponent(sid) + "/events?role=" + role);
      es.onopen = function () { state = "open"; emit({ type: "link", state: state }); };
      es.onerror = function () { state = "reconnecting"; roles = {}; emit({ type: "link", state: state }); };
      es.onmessage = function (e) {
        var m; try { m = JSON.parse(e.data); } catch (x) { return; }
        if (m.type === "peers") roles = m.roles || {};
        emit(m);
      };
    }
    open();
    return {
      sid: sid, role: role,
      on: function (f) { subs.push(f); },
      send: function (m) {
        m.from = role;
        return fetch("api/s/" + encodeURIComponent(sid) + "/msg", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(m) })
          .then(function (r) { return r.json(); });
      },
      now: function () { return performance.now() + (best ? best.offset : 0); },
      toServer: function (perfMs) { return perfMs + (best ? best.offset : 0); },
      peers: function () { return roles; },
      sync: function () { return best; },
      state: function () { return state; },
    };
  };
  // Random session id for a new pairing.
  window.MorseLink.newId = function () {
    var a = new Uint8Array(6); crypto.getRandomValues(a);
    return Array.prototype.map.call(a, function (b) { return "abcdefghjkmnpqrstuvwxyz23456789"[b % 31]; }).join("");
  };
})();
