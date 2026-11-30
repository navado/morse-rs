#!/usr/bin/env python3
"""Serve tools/light and relay messages between the light-link pages.

Static files from tools/light, plus a tiny relay so camera.html (receiver)
can drive send.html (keyer) and measure it:

  GET  /api/time                     {"t": server clock, ms}; pages sync to it
  GET  /api/info                     {"phone_base": "https://<this machine>.ts.net"}
                                     when Tailscale is running, for the QR code
  GET  /api/s/<sid>/events?role=R    Server-Sent Events: every message posted
                                     to the session, plus {"type":"peers"}
                                     whenever someone joins or leaves
  POST /api/s/<sid>/msg              JSON body; stamped with "ts" (server ms)
                                     and sent to everyone in the session

Sessions live in memory only. Binds 127.0.0.1 so only this computer and
`tailscale serve` (which proxies to it) can reach it.
"""
import json
import os
import queue
import re
import subprocess
import sys
import threading
import time
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "tools", "light")
SID = re.compile(r"^/api/s/([A-Za-z0-9_-]{1,32})/(events|msg)$")
lock = threading.Lock()
sessions = {}  # sid -> list of (role, queue)


def tailscale_base():
    try:
        out = subprocess.run(["tailscale", "status", "--self", "--json"], capture_output=True, timeout=5, text=True).stdout
        name = json.loads(out)["Self"]["DNSName"].rstrip(".")
        return "https://" + name if name else None
    except Exception:
        return None


PHONE_BASE = tailscale_base()


def now_ms():
    return time.time() * 1000.0


def broadcast(sid, msg):
    data = json.dumps(msg, separators=(",", ":"))
    with lock:
        subs = list(sessions.get(sid, []))
    for _, q in subs:
        q.put(data)


def peers(sid):
    with lock:
        roles = {}
        for r, _ in sessions.get(sid, []):
            roles[r] = roles.get(r, 0) + 1
    broadcast(sid, {"type": "peers", "roles": roles, "ts": now_ms()})


class Handler(SimpleHTTPRequestHandler):
    def __init__(self, *a, **kw):
        super().__init__(*a, directory=ROOT, **kw)

    def log_message(self, fmt, *args):  # keep the event stream out of the log
        if "/api/" not in (self.path or ""):
            super().log_message(fmt, *args)

    def end_headers(self):
        self.send_header("Cache-Control", "no-store")
        super().end_headers()

    def _json(self, code, obj):
        body = json.dumps(obj).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        path = self.path.split("?", 1)[0]
        if path == "/api/time":
            return self._json(200, {"t": now_ms()})
        if path == "/api/info":
            return self._json(200, {"phone_base": PHONE_BASE})
        m = SID.match(path)
        if m and m.group(2) == "events":
            return self._events(m.group(1))
        return super().do_GET()

    def do_POST(self):
        m = SID.match(self.path.split("?", 1)[0])
        if not m or m.group(2) != "msg":
            return self._json(404, {"error": "not found"})
        n = int(self.headers.get("Content-Length") or 0)
        if n > 256 * 1024:
            return self._json(413, {"error": "too large"})
        try:
            msg = json.loads(self.rfile.read(n) or b"{}")
            assert isinstance(msg, dict)
        except Exception:
            return self._json(400, {"error": "bad json"})
        msg["ts"] = now_ms()
        broadcast(m.group(1), msg)
        return self._json(200, {"ok": True, "ts": msg["ts"]})

    def _events(self, sid):
        q = self.path.split("?", 1)[1] if "?" in self.path else ""
        role = (re.search(r"(?:^|&)role=([a-z]{1,12})", q) or [None, "anon"])[1]
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("X-Accel-Buffering", "no")
        self.end_headers()
        mine = queue.Queue()
        with lock:
            sessions.setdefault(sid, []).append((role, mine))
        peers(sid)
        try:
            self.wfile.write(b": hello\n\n")
            self.wfile.flush()
            while True:
                try:
                    data = mine.get(timeout=15)
                    self.wfile.write(b"data: " + data.encode() + b"\n\n")
                except queue.Empty:
                    self.wfile.write(b": ping\n\n")  # keeps proxies from closing it
                self.wfile.flush()
        except (BrokenPipeError, ConnectionResetError, OSError):
            pass
        finally:
            with lock:
                lst = sessions.get(sid, [])
                lst[:] = [s for s in lst if s[1] is not mine]
                if not lst:
                    sessions.pop(sid, None)
            peers(sid)


if __name__ == "__main__":
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 8081
    ThreadingHTTPServer.daemon_threads = True
    print(f"serving {os.path.normpath(ROOT)} on http://127.0.0.1:{port}", flush=True)
    ThreadingHTTPServer(("127.0.0.1", port), Handler).serve_forever()
