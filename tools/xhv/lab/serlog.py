#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Serial link daemon for the remote lab: owns one debug link, logs it per boot, and shares it.

    serlog.py --name com1 --dev /dev/serial/by-id/usb-Silicon_Labs_CP2102...   (a tty, 115200 8N1 raw)
    serlog.py --name dell --dev '/dev/serial/by-id/usb-FTDI_*-port0'           (a glob: opened whenever one appears)
    serlog.py --name qemu --dev unix:/path/serial.sock                         (QEMU's chardev, reconnects)
    serlog.py --name com1 --ctl newboot "power cycle 3"                        (ask a running daemon)
    serlog.py --name com1 --ctl status

Files under LAB/logs/serial/NAME/ (LAB = --lab or $XHV_LAB or ~/xhv-lab):
    YYYYmmdd-HHMMSS-N.log   one per boot: every line "[wall time] [+secs since boot start] text"; bytes that are
                            not printable (the binary console protocol) are written as \\xNN
    current.log             symlink to the boot being written
    link.sock               raw byte stream, both ways: tools (xconsole.py --dev link.sock, xhv.py) connect here
                            instead of opening the tty; several readers get every byte, anything written goes out
    ctl.sock                control: "newboot REASON", "status"
A new file starts on "newboot" (the boot loop harness sends it at each power-on) or when a boot banner arrives after
2 s of silence (stage0's hello, xboot's start line, OVMF's first line).
"""

import argparse
import datetime
import glob
import json
import os
import re
import selectors
import socket
import sys
import termios
import time
import tty

BANNERS = (b"anathema-stage0: hello", b"anathema-xboot: start", b"BdsDxe:", b"UEFI Interactive Shell")
QUIET_FOR_AUTOSPLIT = 2.0


def lab_dir(a):
    return os.path.abspath(os.path.expanduser(a.lab or os.environ.get("XHV_LAB") or "~/xhv-lab"))


def wall():
    return datetime.datetime.now().strftime("%Y-%m-%d %H:%M:%S.%f")[:-3]


BAUDS = {9600: termios.B9600, 19200: termios.B19200, 38400: termios.B38400, 57600: termios.B57600,
         115200: termios.B115200, 230400: termios.B230400, 460800: termios.B460800, 921600: termios.B921600}


class Link:
    """The device: a tty or a unix socket (QEMU). reopen() after a loss."""

    def __init__(self, spec, baud):
        self.spec, self.baud, self.fd, self.sock = spec, baud, None, None

    def open(self):
        if self.spec.startswith("unix:"):
            s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            s.connect(self.spec[5:])
            s.setblocking(False)
            self.sock, self.fd = s, s.fileno()
        else:
            # looked up at every try, so a cable plugged in later (or into another port) is picked up by itself
            found = sorted(glob.glob(self.spec))
            if not found:
                raise FileNotFoundError(self.spec)
            fd = os.open(found[0], os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK)
            tty.setraw(fd)
            at = termios.tcgetattr(fd)
            at[4] = at[5] = BAUDS[self.baud]
            at[2] = (at[2] & ~termios.CRTSCTS) | termios.CLOCAL | termios.CREAD
            termios.tcsetattr(fd, termios.TCSANOW, at)
            self.fd = fd
        return self.fd

    def close(self):
        try:
            if self.sock:
                self.sock.close()
            elif self.fd is not None:
                os.close(self.fd)
        except OSError:
            pass
        self.fd = self.sock = None

    def read(self):
        return os.read(self.fd, 65536)

    def write(self, data):
        while data:
            try:
                n = os.write(self.fd, data)
                data = data[n:]
            except BlockingIOError:
                time.sleep(0.001)


class BootLog:
    def __init__(self, d):
        self.dir = d
        self.f = None
        self.t0 = time.monotonic()
        self.partial = b""
        self.nbytes = 0
        self.path = None
        self.last_rx = 0.0
        self.seq = 0

    def new(self, reason):
        self.flush(force=True)
        if self.f:
            self.f.close()
        self.seq += 1
        name = datetime.datetime.now().strftime("%Y%m%d-%H%M%S") + f"-{self.seq}.log"
        self.path = os.path.join(self.dir, name)
        self.f = open(self.path, "a", buffering=1)
        cur = os.path.join(self.dir, "current.log")
        try:
            os.unlink(cur)
        except FileNotFoundError:
            pass
        os.symlink(name, cur)
        self.t0 = time.monotonic()
        self.nbytes = 0
        self.f.write(f"[{wall()}] [+0.000] ==== new boot: {reason} ====\n")

    @staticmethod
    def text(b):
        out = []
        for c in b:
            if c == 9 or 32 <= c < 127:
                out.append(chr(c))
            else:
                out.append(f"\\x{c:02x}")
        return "".join(out)

    def line(self, b):
        self.f.write(f"[{wall()}] [+{time.monotonic() - self.t0:.3f}] {self.text(b)}\n")

    def feed(self, data):
        now = time.monotonic()
        if any(x in data for x in BANNERS) and now - self.last_rx > QUIET_FOR_AUTOSPLIT and self.nbytes > 0:
            self.new("banner after silence")
        self.last_rx = now
        self.nbytes += len(data)
        buf = self.partial + data
        *lines, self.partial = re.split(rb"\r?\n", buf)
        for ln in lines:
            self.line(ln.replace(b"\r", b""))
        if len(self.partial) > 4096:
            self.flush(force=True)

    def flush(self, force=False):
        if self.partial and (force or time.monotonic() - self.last_rx > 0.2):
            self.line(self.partial)
            self.partial = b""


def serve(a):
    lab = lab_dir(a)
    d = os.path.join(lab, "logs", "serial", a.name)
    os.makedirs(d, exist_ok=True)
    log = BootLog(d)
    log.new("daemon start")
    link = Link(a.dev, a.baud)
    sel = selectors.DefaultSelector()
    socks = {}
    for nm in ("link.sock", "ctl.sock"):
        p = os.path.join(d, nm)
        try:
            os.unlink(p)
        except FileNotFoundError:
            pass
        s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        s.bind(p)
        s.listen(8)
        s.setblocking(False)
        sel.register(s, selectors.EVENT_READ, ("listen", nm))
        socks[nm] = s
    clients = set()
    link_open = False
    next_try = 0.0
    with open(os.path.join(d, "serlog.pid"), "w") as f:
        f.write(f"{os.getpid()}\n")
    while True:
        if not link_open and time.monotonic() >= next_try:
            try:
                sel.register(link.open(), selectors.EVENT_READ, ("link", None))
                link_open = True
                if log.nbytes > 0:
                    # a VM's socket came back: a new machine run
                    log.new("link reopened")
                log.line(f"==== link open: {a.dev} {a.baud} ====".encode())
            except OSError:
                next_try = time.monotonic() + 1.0
        for key, _ in sel.select(0.2):
            kind, nm = key.data
            if kind == "listen":
                c, _ = key.fileobj.accept()
                c.setblocking(False)
                sel.register(c, selectors.EVENT_READ, ("client" if nm == "link.sock" else "ctl", None))
                if nm == "link.sock":
                    clients.add(c)
            elif kind == "link":
                try:
                    data = link.read()
                except (BlockingIOError, InterruptedError):
                    continue
                except OSError:
                    data = b""
                if not data:
                    sel.unregister(link.fd)
                    link.close()
                    link_open = False
                    next_try = time.monotonic() + 1.0
                    log.line(b"==== link lost ====")
                    continue
                log.feed(data)
                for c in list(clients):
                    try:
                        c.sendall(data)
                    except OSError:
                        sel.unregister(c)
                        clients.discard(c)
                        c.close()
            elif kind == "client":
                c = key.fileobj
                try:
                    data = c.recv(65536)
                except OSError:
                    data = b""
                if not data:
                    sel.unregister(c)
                    clients.discard(c)
                    c.close()
                elif link_open:
                    link.write(data)
            elif kind == "ctl":
                c = key.fileobj
                try:
                    req = c.recv(4096).decode(errors="replace").strip()
                except OSError:
                    req = ""
                if req.startswith("newboot"):
                    log.new(req[7:].strip() or "newboot")
                    rep = {"file": log.path}
                elif req == "status":
                    rep = {"file": log.path, "bytes": log.nbytes, "link": link_open, "clients": len(clients),
                           "quiet_secs": round(time.monotonic() - log.last_rx, 1) if log.last_rx else None}
                else:
                    rep = {"error": "unknown request"}
                try:
                    c.sendall((json.dumps(rep) + "\n").encode())
                except OSError:
                    pass
                sel.unregister(c)
                c.close()
        log.flush()


def ctl(a):
    p = os.path.join(lab_dir(a), "logs", "serial", a.name, "ctl.sock")
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.connect(p)
    s.sendall(" ".join(a.ctl).encode())
    print(s.makefile().readline().strip())


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--lab")
    ap.add_argument("--name", required=True)
    ap.add_argument("--dev")
    ap.add_argument("--baud", type=int, default=115200)
    ap.add_argument("--ctl", nargs="+")
    a = ap.parse_args()
    if a.ctl:
        ctl(a)
    elif a.dev:
        serve(a)
    else:
        sys.exit("--dev or --ctl")


if __name__ == "__main__":
    main()
