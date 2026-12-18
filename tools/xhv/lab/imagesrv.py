#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""HTTP side of the lab disk imager (lab only). Serves, from LAB:

    GET  /imager/manifest.txt, /imager/manifest.sig, /imager/chunks.bin
    GET  /images/<name>            with Range: bytes=a-b (the imager fetches only chunks that differ)
    POST /report?kind=...&id=...   the imager's inventory and write log -> LAB/imager/reports/<time>-<kind>.txt

The first manifest request of an armed imaging boot ends the one-shot: LAB/tftp/BOOTX64.EFI goes back to the normal
loader (LAB/tftp/xboot.efi), so the next network boot is xboot again whatever happens to the imager.

    imagesrv.py [--bind 0.0.0.0] [--port 8090]
"""

import argparse
import datetime
import os
import re
import shutil
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlparse

LOCK = threading.Lock()


def lab_dir(a):
    return os.path.abspath(os.path.expanduser(a.lab or os.environ.get("XHV_LAB") or "~/xhv-lab"))


def end_one_shot(lab):
    flag = os.path.join(lab, "netboot", "imaging-armed")
    with LOCK:
        if not os.path.exists(flag):
            return
        tftp = os.path.join(lab, "tftp")
        shutil.copyfile(os.path.join(tftp, "xboot.efi"), os.path.join(tftp, "BOOTX64.EFI"))
        os.unlink(flag)
        print(f"{datetime.datetime.now():%H:%M:%S} one-shot imaging boot taken: BOOTX64.EFI is xboot again", flush=True)


def make_handler(lab):
    class H(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, fmt, *args):
            sys.stderr.write(f"{datetime.datetime.now():%H:%M:%S} {self.client_address[0]} {fmt % args}\n")

        def send_bytes(self, code, data, extra=()):
            self.send_response(code)
            self.send_header("Content-Length", str(len(data)))
            self.send_header("Connection", "close")
            for k, v in extra:
                self.send_header(k, v)
            self.end_headers()
            self.wfile.write(data)

        def do_GET(self):
            u = urlparse(self.path)
            m = re.fullmatch(r"/imager/(manifest\.txt|manifest\.sig|chunks\.bin)", u.path)
            if m:
                p = os.path.join(lab, "imager", m.group(1))
                if not os.path.exists(p):
                    return self.send_bytes(404, b"")
                if m.group(1) == "manifest.txt":
                    end_one_shot(lab)
                return self.send_bytes(200, open(p, "rb").read())
            m = re.fullmatch(r"/images/([A-Za-z0-9._-]+)", u.path)
            if not m:
                return self.send_bytes(404, b"")
            p = os.path.join(lab, "images", m.group(1))
            if not os.path.isfile(p):
                return self.send_bytes(404, b"")
            size = os.path.getsize(p)
            rng = self.headers.get("Range")
            a, b = 0, size - 1
            code = 200
            if rng:
                r = re.fullmatch(r"bytes=(\d+)-(\d+)", rng.strip())
                if not r:
                    return self.send_bytes(416, b"")
                a, b = int(r.group(1)), min(int(r.group(2)), size - 1)
                if a > b:
                    return self.send_bytes(416, b"")
                code = 206
            if b - a + 1 > 64 << 20:
                return self.send_bytes(413, b"")
            with open(p, "rb") as f:
                f.seek(a)
                data = f.read(b - a + 1)
            extra = [("Content-Range", f"bytes {a}-{b}/{size}")] if code == 206 else []
            self.send_bytes(code, data, extra)

        def do_POST(self):
            u = urlparse(self.path)
            if u.path != "/report":
                return self.send_bytes(404, b"")
            q = parse_qs(u.query)
            kind = re.sub(r"[^a-z]", "", q.get("kind", ["report"])[0])[:16] or "report"
            n = int(self.headers.get("Content-Length", "0"))
            body = self.rfile.read(min(n, 4 << 20))
            d = os.path.join(lab, "imager", "reports")
            os.makedirs(d, exist_ok=True)
            p = os.path.join(d, f"{datetime.datetime.now():%Y%m%d-%H%M%S}-{kind}.txt")
            open(p, "wb").write(body)
            print(f"{datetime.datetime.now():%H:%M:%S} report ({kind}) from {self.client_address[0]}: {p}", flush=True)
            sys.stdout.write(body.decode(errors="replace") + "\n")
            sys.stdout.flush()
            self.send_bytes(200, b"ok\n")

    return H


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--lab")
    ap.add_argument("--bind", default="0.0.0.0")
    ap.add_argument("--port", type=int, default=8090)
    a = ap.parse_args()
    lab = lab_dir(a)
    srv = ThreadingHTTPServer((a.bind, a.port), make_handler(lab))
    print(f"imagesrv: {lab} on {a.bind}:{a.port}", flush=True)
    srv.serve_forever()


if __name__ == "__main__":
    main()
