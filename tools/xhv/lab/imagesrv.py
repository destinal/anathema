#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""HTTP side of the lab disk imager (lab only). Serves, from LAB:

    GET  /imager/manifest.txt, /imager/manifest.sig, /imager/chunks.bin
    GET  /images/<name>            with Range: bytes=a-b (the imager fetches only chunks that differ)
    POST /report?kind=...&id=...   the imager's inventory and write log -> LAB/imager/reports/<time>-<kind>.txt
    GET  /imager/files/<name>      files a trace run fetches (modules, firmware, lspci), checked by the manifest
    POST /trace?id=&kind=&part=N[&last=1]   trace data -> TRACES/<id>/<kind>.txt (parts joined when the last arrives)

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
        keep = os.path.join(tftp, "xboot.efi")
        boot = os.path.join(tftp, "BOOTX64.EFI")
        if os.path.exists(keep):
            shutil.copyfile(keep, boot)
            what = "is xboot again"
        else:
            if os.path.exists(boot):
                os.unlink(boot)
            what = "removed (next PXE falls through to disk)"
        # legacy side (legacy-imager-arm): the imager's own Linux is not booted twice; either the prepared follow-up
        # config (chain-load a disk) takes its place, or lpxelinux.0 goes away
        cfg = os.path.join(tftp, "pxelinux.cfg")
        if os.path.exists(os.path.join(tftp, "imager-linux")):
            if os.path.exists(os.path.join(cfg, "next")):
                os.replace(os.path.join(cfg, "next"), os.path.join(cfg, "default"))
                logp = os.path.join(lab, "netboot", "dnsmasq.log")
                pos = os.path.getsize(logp) if os.path.exists(logp) else 0
                open(os.path.join(lab, "netboot", "chain-armed"), "w").write(f"chain {pos}\n")
                what += "; legacy: pxelinux now chain-loads the written disk (one shot)"
            elif os.path.exists(os.path.join(tftp, "lpxelinux.0")):
                os.unlink(os.path.join(tftp, "lpxelinux.0"))
                what += "; legacy: lpxelinux.0 removed"
        os.unlink(flag)
        print(f"{datetime.datetime.now():%H:%M:%S} one-shot imaging boot taken: BOOTX64.EFI {what}", flush=True)


def end_live_shot(lab):
    flag = os.path.join(lab, "netboot", "live-armed")
    with LOCK:
        if not os.path.exists(flag):
            return
        boot = os.path.join(lab, "tftp", "BOOTX64.EFI")
        if os.path.exists(boot):
            os.unlink(boot)
        os.unlink(flag)
        print(f"{datetime.datetime.now():%H:%M:%S} one-shot live boot taken: BOOTX64.EFI removed, next PXE falls through to disk", flush=True)


def watch_efi_shot(lab):
    """One-shots that end on a TFTP transfer (nothing of them comes over HTTP), from dnsmasq's log after the arm
    point: efi-armed (netboot.py efi-arm) ends at a complete BOOTX64.EFI and removes it; chain-armed (after a
    legacy imager run) ends at chain.c32 and removes lpxelinux.0. An aborted size probe does not count."""
    import time
    log = os.path.join(lab, "netboot", "dnsmasq.log")
    shots = (("efi-armed", "BOOTX64\\.EFI", ("BOOTX64.EFI",)), ("chain-armed", "chain\\.c32", ("lpxelinux.0",)))
    while True:
        time.sleep(1)
        for flagname, pat, remove in shots:
            flag = os.path.join(lab, "netboot", flagname)
            try:
                pos = int(open(flag).read().split()[1])
            except (OSError, IndexError, ValueError):
                continue
            try:
                with open(log, "rb") as f:
                    f.seek(pos)
                    new = f.read().decode(errors="replace")
            except OSError:
                continue
            m = re.search(r"dnsmasq-tftp\[\d+\]: sent \S*/" + pat + r" to (\S+)", new)
            if not m:
                continue
            with LOCK:
                for f in remove:
                    if os.path.exists(os.path.join(lab, "tftp", f)):
                        os.unlink(os.path.join(lab, "tftp", f))
                if os.path.exists(flag):
                    os.unlink(flag)
            print(f"{datetime.datetime.now():%H:%M:%S} one-shot {flagname} taken by {m.group(1)}: {', '.join(remove)} removed, "
                  "next PXE falls through", flush=True)


def make_handler(lab, traces):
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

        def send_live(self, p, done=None):
            # streamed (live-boot fetches the whole squashfs in one GET); the one-shot ends only when all of it went out
            if not os.path.isfile(p):
                return self.send_bytes(404, b"")
            size = os.path.getsize(p)
            self.send_response(200)
            self.send_header("Content-Length", str(size))
            self.send_header("Connection", "close")
            self.end_headers()
            sent = 0
            with open(p, "rb") as f:
                while b := f.read(1 << 20):
                    self.wfile.write(b)
                    sent += len(b)
            if sent == size:
                (done or (lambda: end_live_shot(lab)))()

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
            m = re.fullmatch(r"/imager/files/([A-Za-z0-9._+-]+)", u.path)
            if m:
                p = os.path.join(lab, "imager", "files", m.group(1))
                return self.send_bytes(200, open(p, "rb").read()) if os.path.isfile(p) else self.send_bytes(404, b"")
            if u.path == "/live/filesystem.squashfs":
                return self.send_live(os.path.join(lab, "live", "filesystem.squashfs"))
            m = re.fullmatch(r"/live/([A-Za-z0-9._-]+\.img)", u.path)
            if m:
                # a dos-arm disk image for memdisk: served whole, then the legacy one-shot ends
                return self.send_live(os.path.join(lab, "live", m.group(1)), lambda: end_dos_shot(lab))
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
            if u.path == "/trace":
                return self.trace(u)
            if u.path == "/live":
                # one line at a time, appended at once (a test that may end with the machine dying keeps all it sent)
                q = parse_qs(u.query)
                tid = re.sub(r"[^0-9A-Za-z-]", "", q.get("id", ["noid"])[0])[:40] or "noid"
                kind = re.sub(r"[^0-9A-Za-z-]", "", q.get("kind", ["live"])[0])[:40] or "live"
                body = self.rfile.read(min(int(self.headers.get("Content-Length", "0")), 1 << 20))
                d = os.path.join(traces, tid)
                os.makedirs(d, exist_ok=True)
                with open(os.path.join(d, kind + ".txt"), "ab") as f:
                    f.write(f"{datetime.datetime.now():%H:%M:%S} ".encode() + body)
                return self.send_bytes(200, b"ok\n")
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

        def trace(self, u):
            q = parse_qs(u.query)
            tid = re.sub(r"[^0-9A-Za-z-]", "", q.get("id", ["noid"])[0])[:40] or "noid"
            kind = re.sub(r"[^0-9A-Za-z-]", "", q.get("kind", ["data"])[0])[:40] or "data"
            part = int(q.get("part", ["0"])[0])
            n = int(self.headers.get("Content-Length", "0"))
            d = os.path.join(traces, tid)
            os.makedirs(d, exist_ok=True)
            with open(os.path.join(d, f"{kind}.part{part:05d}"), "wb") as f:
                left = n
                while left > 0:
                    b = self.rfile.read(min(left, 1 << 20))
                    if not b:
                        break
                    f.write(b)
                    left -= len(b)
            if q.get("last") == ["1"]:
                parts = sorted(x for x in os.listdir(d) if x.startswith(kind + ".part"))
                with open(os.path.join(d, kind + ".txt"), "wb") as out:
                    for x in parts:
                        with open(os.path.join(d, x), "rb") as f:
                            out.write(f.read())
                        os.unlink(os.path.join(d, x))
                print(f"{datetime.datetime.now():%H:%M:%S} trace {tid}: {kind}.txt complete ({len(parts)} parts)", flush=True)
            self.send_bytes(200, b"ok\n")

    return H


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--lab")
    ap.add_argument("--bind", default="0.0.0.0")
    ap.add_argument("--port", type=int, default=8090)
    ap.add_argument("--traces", help="where trace runs land (default $XHV_TRACES or LAB/traces)")
    a = ap.parse_args()
    lab = lab_dir(a)
    traces = os.path.abspath(os.path.expanduser(a.traces or os.environ.get("XHV_TRACES") or os.path.join(lab, "traces")))
    srv = ThreadingHTTPServer((a.bind, a.port), make_handler(lab, traces))
    print(f"imagesrv: {lab} on {a.bind}:{a.port}", flush=True)
    threading.Thread(target=watch_efi_shot, args=(lab,), daemon=True).start()
    srv.serve_forever()


if __name__ == "__main__":
    main()
