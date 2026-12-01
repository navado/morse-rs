// Back channel between camera.html (role "rx") and send.html (role "keyer"),
// through the relay in scripts/light-serve.py. Times in messages are on the
// server's clock (ms): each page measures its offset to it with short pings
// and uses the one with the smallest round trip among the recent ones, so
// the two pages' times can be compared to a few ms.
//
//   var link = MorseLink(role, sid);
//   link.on(function (msg) { ... });     every message in the session (own ones too),
//                                        plus local {type:"link"} and {type:"clock"}
//   link.send({ type: "...", ... });     adds from: role and cid; retries; rejects on failure
//   link.cid;                            random id of this page (two keyers can be told apart)
//   link.now();                          server clock now, ms
//   link.toServer(perfMs);               performance.now() time -> server ms
//   link.peers();                        {rx: n, keyer: n}
//   link.sync();                         {offset, rtt} of the best recent ping
//   link.resync();                       fresh burst of pings (before a run); a promise
(function () {
  "use strict";
  var KEEP_MS = 30000; // older pings are dropped: a clock that drifted or jumped is not trusted
  window.MorseLink = function (role, sid) {
    var subs = [], roles = {}, best = null, samples = [], es = null, state = "connecting", retryMs = 1000, bursting = null;
    var cid = window.MorseLink.newId();
    function emit(m) { subs.forEach(function (f) { try { f(m); } catch (e) { console.error(e); } }); }
    function pick() {
      var now = performance.now();
      samples = samples.filter(function (s) { return now - s.at < KEEP_MS; });
      // the shortest round trip has the least room for asymmetry
      best = samples.length ? samples.reduce(function (x, y) { return y.rtt < x.rtt ? y : x; }) : best;
    }
    function ping() {
      var a = performance.now();
      return fetch("api/time", { cache: "no-store" }).then(function (r) { return r.json(); }).then(function (j) {
        var b = performance.now(), s = { rtt: b - a, offset: j.t - (a + b) / 2, at: b };
        if (!(s.rtt >= 0) || !isFinite(s.offset)) return;
        // Both offsets are good to ±rtt/2. If they disagree by more, this
        // page's clock (or the server's) jumped, e.g. the phone dozed and
        // performance.now() stood still: start over from this ping.
        if (best && Math.abs(s.offset - best.offset) > (s.rtt + best.rtt) / 2 + 2) {
          var d = s.offset - best.offset;
          samples = [];
          emit({ type: "clock", jump: d });
        }
        samples.push(s); pick();
      }).catch(function () {});
    }
    function burst(n) {
      var p = Promise.resolve(); for (var i = 0; i < n; i++) p = p.then(ping);
      return p.then(pick);
    }
    function resync() {
      if (!bursting) bursting = burst(6).then(function () { bursting = null; return best; });
      return bursting;
    }
    burst(10);
    // one ping every 5 s keeps several fresh samples in the 30 s window and
    // catches a clock jump within 5 s
    setInterval(ping, 5000);
    // performance.now() stands still while a phone dozes, and the wall clock
    // can be stepped: when the two disagree, re-measure right away instead
    // of waiting for the next ping
    var wd = { p: performance.now(), w: Date.now() };
    setInterval(function () {
      var p = performance.now(), w = Date.now();
      if (Math.abs((p - wd.p) - (w - wd.w)) > 20) resync();
      wd = { p: p, w: w };
    }, 1000);
    if (typeof document !== "undefined" && document.addEventListener) {
      document.addEventListener("visibilitychange", function () { if (document.visibilityState === "visible") resync(); });
    }
    if (window.addEventListener) window.addEventListener("online", function () { resync(); if (es && es.readyState === 2) open(); });
    function open() {
      if (es) { try { es.close(); } catch (e) {} }
      es = new EventSource("api/s/" + encodeURIComponent(sid) + "/events?role=" + role);
      var mine = es;
      es.onopen = function () { retryMs = 1000; state = "open"; emit({ type: "link", state: state }); resync(); };
      es.onerror = function () {
        if (mine !== es) return;
        state = "reconnecting"; roles = {}; emit({ type: "link", state: state });
        // The browser retries by itself after a dropped connection, but gives
        // up for good (readyState 2) after an HTTP error such as the 502 a
        // proxy answers while the relay restarts: reopen with backoff.
        if (es.readyState === 2) {
          setTimeout(function () { if (mine === es) open(); }, retryMs);
          retryMs = Math.min(15000, retryMs * 2);
        }
      };
      es.onmessage = function (e) {
        var m; try { m = JSON.parse(e.data); } catch (x) { return; }
        if (!m || typeof m !== "object" || Array.isArray(m)) return;
        if (m.type === "peers") roles = m.roles && typeof m.roles === "object" ? m.roles : {};
        emit(m);
      };
    }
    open();
    // POST with two retries for network errors and 5xx (a proxy's 502 while
    // the relay restarts); 4xx is final. Rejects with an Error on failure.
    function post(body, left, wait) {
      return fetch("api/s/" + encodeURIComponent(sid) + "/msg", { method: "POST", headers: { "Content-Type": "application/json" }, body: body })
        .then(function (r) {
          if (r.ok) return r.json();
          var err = new Error("HTTP " + r.status); err.final = r.status < 500; throw err;
        })
        .catch(function (e) {
          if (e.final || left <= 0) throw e;
          return new Promise(function (res) { setTimeout(res, wait); }).then(function () { return post(body, left - 1, wait * 3); });
        });
    }
    return {
      sid: sid, role: role, cid: cid,
      on: function (f) { subs.push(f); },
      send: function (m) { m.from = role; m.cid = cid; return post(JSON.stringify(m), 2, 300); },
      now: function () { return performance.now() + (best ? best.offset : 0); },
      toServer: function (perfMs) { return perfMs + (best ? best.offset : 0); },
      peers: function () { return roles; },
      sync: function () { return best; },
      resync: resync,
      state: function () { return state; },
    };
  };
  // Random session id for a new pairing: 16 letters of 31, about 79 bits.
  // Anyone who knows the id can join the session, so it must not be
  // guessable. Bytes >= 248 are dropped so every letter is equally likely.
  window.MorseLink.newId = function () {
    var A = "abcdefghjkmnpqrstuvwxyz23456789", out = "", a = new Uint8Array(32);
    while (out.length < 16) {
      crypto.getRandomValues(a);
      for (var i = 0; i < a.length && out.length < 16; i++) if (a[i] < 248) out += A[a[i] % 31];
    }
    return out;
  };
})();
