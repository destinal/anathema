#!/usr/bin/env python3
"""serve.py [MB]: a web server on the VM's host for rounds.sh and sleep.sh; prints its port. GET answers MB of random bytes with
their SHA-256 in X-Sum; PUT takes a body and answers its SHA-256. On QEMU's user network the guest reaches it at its gateway."""
import hashlib, os, sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

BLOB = os.urandom(int(sys.argv[1] if len(sys.argv) > 1 else 32) << 20)
SUM = hashlib.sha256(BLOB).hexdigest()


class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def answer(self, body):
        self.send_response(200); self.send_header("X-Sum", SUM); self.send_header("Content-Length", str(len(body))); self.end_headers()
        self.wfile.write(body)
    def do_GET(self): self.answer(BLOB)
    def do_PUT(self):
        if self.headers.get("Expect"): self.send_response_only(100); self.end_headers()
        h, left = hashlib.sha256(), int(self.headers["Content-Length"])
        while left:
            b = self.rfile.read(min(left, 1 << 20))
            if not b: return
            h.update(b); left -= len(b)
        self.answer(h.hexdigest().encode())
    def log_message(self, *a): pass


s = ThreadingHTTPServer(("127.0.0.1", 0), H); print(s.server_port, flush=True); s.serve_forever()
