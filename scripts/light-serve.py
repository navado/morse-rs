#!/usr/bin/env python3
"""Serve web/light and relay messages between the light-link pages.

Static files from web/light, plus a tiny relay so camera.html (receiver)
can drive send.html (keyer) and measure it:

  GET  /api/time                     {"t": server clock, ms}; pages sync to it
  GET  /api/info                     {"phone_base": "https://<this machine>.ts.net"}
                                     when Tailscale is running, for the QR code
  GET  /api/s/<sid>/events?role=R    Server-Sent Events: every message posted
                                     to the session, plus {"type":"peers"}
                                     whenever someone joins or leaves
  POST /api/s/<sid>/msg              JSON body (Content-Type application/json,
                                     at most 4 MB); stamped with "ts" (server
                                     ms) and sent to everyone in the session

Sessions live in memory only. Binds 127.0.0.1 so only this computer and
`tailscale serve` (which proxies to it) can reach it.

What goes through the relay: everything the pages post, which is the plan of
every run (its text and key timing), the edge reports, the phone's browser
user agent (first 120 characters) and the decoded result summaries. With
`tailscale serve` that traffic also crosses the tailnet (inside its
encryption). Nothing is written to disk.

Checks on every request:
  - Host must be 127.0.0.1:<port>, localhost:<port> or the Tailscale name
    (plus any in LIGHT_ALLOWED_HOSTS, comma-separated host[:port]), so a
    DNS-rebinding page cannot reach the relay under another name;
  - an Origin header, when present, must be this server's own origin (POSTs
    and the event stream; other API GETs too);
  - limits: MAX_SUBS_PER_SESSION event streams per session, MAX_SUBS_TOTAL in
    all, MAX_SESSIONS sessions; no directory listings.
"""
import json
import os
import queue
import re
import select
import socket
import subprocess
import sys
import threading
import time
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlsplit

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "web", "light")
SID = re.compile(r"^/api/s/([A-Za-z0-9_-]{1,32})/(events|msg)$")
lock = threading.Lock()
sessions = {}  # sid -> list of Sub
MAX_BODY = 4 * 1024 * 1024  # a long WAV's plan carries thousands of spans
MAX_SUBS_PER_SESSION = 8   # a receiver, a phone, and room for reconnects
MAX_SUBS_TOTAL = 64
MAX_SESSIONS = 32
MAX_QUEUED = 1000           # messages, per subscriber
MAX_QUEUED_BYTES = 16 * 1024 * 1024
PING_S = 5                  # keeps proxies from closing an idle stream


def tailscale_base():
    try:
        out = subprocess.run(["tailscale", "status", "--self", "--json"], capture_output=True, timeout=5, text=True).stdout
        name = json.loads(out)["Self"]["DNSName"].rstrip(".")
        return "https://" + name if name else None
    except Exception:
        return None


# Looked up in the background: `tailscale status` can take a second, and the
# server should answer right away.
PHONE_BASE = None
_base_known = threading.Event()


def _lookup_base():
    global PHONE_BASE
    try:
        PHONE_BASE = tailscale_base()
    finally:
        _base_known.set()


threading.Thread(target=_lookup_base, daemon=True).start()

# The pages sync to this clock, so it must not jump when the system clock is
# stepped (NTP, sleep): monotonic time, anchored to wall time once at start.
_EPOCH_MS = time.time() * 1000.0 - time.monotonic() * 1000.0


def now_ms():
    return time.monotonic() * 1000.0 + _EPOCH_MS


class Sub:
    """One event-stream listener. Its queue is bounded: a reader that stops
    reading (stalled proxy, frozen tab) is disconnected instead of growing the
    queue without limit; a live page reconnects on its own."""

    def __init__(self, role, sock):
        self.role, self.sock, self.q = role, sock, queue.Queue()
        self.bytes, self.dead, self.lock = 0, False, threading.Lock()

    def put(self, data):
        with self.lock:
            if self.dead:
                return
            if self.q.qsize() >= MAX_QUEUED or self.bytes + len(data) > MAX_QUEUED_BYTES:
                self.dead = True
            else:
                self.bytes += len(data)
                self.q.put(data)
                return
        try:  # unblocks the writer thread, which then cleans up
            self.sock.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass
        self.q.put(None)

    def get(self, timeout):
        data = self.q.get(timeout=timeout)
        if data is not None:
            with self.lock:
                self.bytes -= len(data)
        return data


def closed(sock):
    """True once the client has closed its end (readable with nothing to
    read), so a peer that left is dropped within a second instead of at the
    next failed write."""
    try:
        r, _, _ = select.select([sock], [], [], 0)
        return bool(r) and sock.recv(1, socket.MSG_PEEK) == b""
    except (OSError, ValueError):
        return True


def broadcast(sid, msg):
    data = json.dumps(msg, separators=(",", ":"))
    with lock:
        subs = list(sessions.get(sid, []))
    for sub in subs:
        sub.put(data)


def peers(sid):
    with lock:
        roles = {}
        for sub in sessions.get(sid, []):
            if not sub.dead:
                roles[sub.role] = roles.get(sub.role, 0) + 1
    broadcast(sid, {"type": "peers", "roles": roles, "ts": now_ms()})


PORT = 8081
EXTRA_HOSTS = {h.strip().lower() for h in os.environ.get("LIGHT_ALLOWED_HOSTS", "").split(",") if h.strip()}


def allowed_hosts():
    hosts = {f"127.0.0.1:{PORT}", f"localhost:{PORT}"} | EXTRA_HOSTS
    if PHONE_BASE:
        name = urlsplit(PHONE_BASE).netloc.lower()
        # tailscale serve forwards the name the phone used, with or without
        # the default https port
        hosts |= {name, name + ":443"}
    return hosts


def host_ok(host):
    """The Host header names this server. Anything else is a DNS-rebinding
    attempt (a hostile name resolving to 127.0.0.1) or a misdirected
    request."""
    if not host:
        return False
    host = host.strip().lower()
    if host in allowed_hosts():
        return True
    # the Tailscale name may still be being looked up (first second or so)
    return not _base_known.is_set() and _base_known.wait(6) and host in allowed_hosts()


def origin_ok(origin, host):
    """Browsers send Origin on cross-site requests (POSTs, cross-origin
    EventSource); same-origin GETs and scripts may leave it out. Only this
    server's own pages may post or listen. host has passed host_ok."""
    if not origin:
        return True
    o = urlsplit(origin)
    if host and o.netloc.lower() == host.strip().lower():
        return True
    return bool(PHONE_BASE) and origin.rstrip("/") == PHONE_BASE


class Handler(SimpleHTTPRequestHandler):
    timeout = 30  # a client that stops sending mid-request frees its thread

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

    def list_directory(self, path):  # serve index.html or nothing: no listings
        self.send_error(404, "File not found")
        return None

    def _refuse(self):
        """Host and Origin checks for every request; True if refused."""
        host = self.headers.get("Host")
        if not host_ok(host):
            self.close_connection = True
            self._json(421, {"error": "unknown host"})
            return True
        if self.path.startswith("/api/") and not origin_ok(self.headers.get("Origin"), host):
            self.close_connection = True
            self._json(403, {"error": "origin not allowed"})
            return True
        return False

    def do_HEAD(self):
        if self._refuse():
            return
        return super().do_HEAD()

    def do_GET(self):
        if self._refuse():
            return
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
        # nothing is read from a refused request, so don't keep the connection
        self.close_connection = True
        if self._refuse():
            return
        # a plain form or text/plain post (possible cross-site without CORS)
        # is refused; the pages always send JSON
        if (self.headers.get("Content-Type") or "").split(";")[0].strip().lower() != "application/json":
            return self._json(415, {"error": "needs Content-Type application/json"})
        cl = (self.headers.get("Content-Length") or "").strip()
        if not cl.isdigit():
            return self._json(400, {"error": "bad Content-Length"})
        n = int(cl)
        if n > MAX_BODY:
            return self._json(413, {"error": "too large"})
        try:
            self.connection.settimeout(10)
            body = self.rfile.read(n)
        except socket.timeout:
            return self._json(408, {"error": "body too slow"})
        except OSError:
            return
        if len(body) != n:
            return self._json(400, {"error": "short body"})
        try:
            msg = json.loads(body or b"{}")
            assert isinstance(msg, dict)
        except Exception:
            return self._json(400, {"error": "bad json"})
        self.close_connection = False
        # presence comes from the server only
        if msg.get("type") in ("peers", "link"):
            return self._json(400, {"error": "reserved type"})
        msg["ts"] = now_ms()
        broadcast(m.group(1), msg)
        return self._json(200, {"ok": True, "ts": msg["ts"]})

    def _events(self, sid):
        q = self.path.split("?", 1)[1] if "?" in self.path else ""
        role = (re.search(r"(?:^|&)role=([a-z]{1,12})", q) or [None, "anon"])[1]
        mine = Sub(role, self.connection)
        with lock:
            total = sum(len(v) for v in sessions.values())
            lst = sessions.get(sid)
            why = ("too many listeners" if total >= MAX_SUBS_TOTAL
                   else "too many sessions" if lst is None and len(sessions) >= MAX_SESSIONS
                   else "session full" if lst is not None and len(lst) >= MAX_SUBS_PER_SESSION
                   else None)
            if why is None:
                sessions.setdefault(sid, []).append(mine)
        if why:
            self.close_connection = True
            return self._json(503, {"error": why})
        try:
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.send_header("X-Accel-Buffering", "no")
            self.end_headers()
            peers(sid)
            self.wfile.write(b": hello\n\n")
            self.wfile.flush()
            idle = 0
            while True:
                try:
                    data = mine.get(timeout=1)
                    if data is None:
                        break
                    self.wfile.write(b"data: " + data.encode() + b"\n\n")
                    idle = 0
                except queue.Empty:
                    if closed(self.connection):
                        break
                    idle += 1
                    if idle < PING_S:
                        continue
                    self.wfile.write(b": ping\n\n")
                    idle = 0
                self.wfile.flush()
        except (BrokenPipeError, ConnectionResetError, OSError):
            pass
        finally:
            mine.dead = True
            with lock:
                lst = sessions.get(sid, [])
                lst[:] = [s for s in lst if s is not mine]
                if not lst:
                    sessions.pop(sid, None)
            peers(sid)


class Server(ThreadingHTTPServer):
    daemon_threads = True
    # every page holds an event stream open and fetches several files at
    # once; the default backlog of 5 resets connections under that burst
    request_queue_size = 128


if __name__ == "__main__":
    PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 8081
    print(f"serving {os.path.normpath(ROOT)} on http://127.0.0.1:{PORT}", flush=True)
    Server(("127.0.0.1", PORT), Handler).serve_forever()
