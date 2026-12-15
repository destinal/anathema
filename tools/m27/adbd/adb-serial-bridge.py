#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""adb-serial-bridge: the host's end of nocry-adbd --tty, for the stock adb client.

usage: adb-serial-bridge.py [-p PORT] [--qmp ENDPOINT] [--probe-silent SECONDS] [-v] LINE

LINE is the guest's serial line as QEMU exposes it:
    unix:/path/to.sock  or  /path/to.sock    a unix socket   (-serial unix:PATH,server=on,wait=off)
    tcp:HOST:PORT       or  HOST:PORT        a TCP socket    (-serial tcp:HOST:PORT,server=on,wait=off)
    /dev/pts/N, /dev/ttyUSB0                 a pty or device (-serial pty), set raw here

The bridge listens on 127.0.0.1:PORT (default 5555); then

    adb connect 127.0.0.1:PORT

and adb shell / push / pull / forward work as with any device.  There is NO AUTHENTICATION:
whoever can reach the port is root in the guest.  It only ever listens on the loopback address.

The bridge is the one host on the line (docs/serial.md); every client on the port is given
stream numbers of that one session, so several clients work at once.  The four rules of the line:

1. Nothing is written before the daemon has spoken: the line is listened on until its CNXN comes.
2. Its answer to our CNXN is a CNXN; one more that says the same right after it is an
   announcement that crossed ours, and is passed over.
3. To start over (bytes in a session that are no message, a wrong checksum) we send CNXN again.
4. A CNXN from the daemon in a session means that session is over (the daemon was restarted,
   the guest rebooted, or it could not follow): the clients are hung up and our CNXN starts the
   next one.  adb connects again by itself.

When the line's socket goes away (QEMU ended) it is taken again when it is back.

Rule 1 has one case it cannot serve: a bridge started on a line whose daemon is still in a
session with a bridge that is gone hears nothing, for ever.  --probe-silent SECONDS sends a CNXN
into a line that was silent that long (the daemon announces itself every two seconds when it has
no session, so three is enough).  That breaks rule 1 and is off by default; it is harmless where
bytes into a line nobody reads are just lost.

Without help the bridge learns of a guest's reboot only when the new daemon announces itself;
until then it takes the old session for alive, and what clients send goes into the line.
--qmp ENDPOINT (a QMP socket of the same QEMU, unix:PATH or tcp:HOST:PORT, one that no other
program uses) tells it of resets at once: the session is dropped and nothing is written, a
probe included, until the new daemon has spoken.
"""
import argparse
import collections
import errno
import json
import os
import selectors
import socket
import stat
import struct
import sys
import time

A_CNXN, A_OPEN, A_OKAY, A_CLSE, A_WRTE = 0x4E584E43, 0x4E45504F, 0x59414B4F, 0x45534C43, 0x45545257
KNOWN = (A_CNXN, A_OPEN, A_OKAY, A_CLSE, A_WRTE)
NAMES = {A_CNXN: "CNXN", A_OPEN: "OPEN", A_OKAY: "OKAY", A_CLSE: "CLSE", A_WRTE: "WRTE"}
VERSION_SUMS = 0x01000000  # every payload carries a checksum
VERSION = 0x01000001       # none does
HELLO = b"host::features=shell_v2,stat_v2,ls_v2,fixed_push_mkdir,fixed_push_symlink_timestamp,sendrecv_v2\0"
# the most data in one message on the line: what the daemon offers there, and why (serial.md)
LINE_PAYLOAD = 16 * 1024
GREETING_MAX = 4096       # a CNXN that could be the daemon's carries no more than this
ANSWER_WAIT = 5.0         # for the daemon's answer to our CNXN
CROSSED_WITHIN = 1.0      # an announcement that crossed our CNXN comes this soon after the answer
CLIENT_HELLO_WAIT = 10.0  # for a client's CNXN
CLIENT_SESSION_WAIT = 4.0 # a client that came while there is no session is kept this long
RETRY = 0.5               # between two tries to take the line

verbose = 0


def log(level, text):
    if level <= verbose:
        sys.stderr.write("adb-serial-bridge: %s %s\n" % (time.strftime("%H:%M:%S"), text))
        sys.stderr.flush()


def checksum(data):
    return sum(data) & 0xFFFFFFFF


def pack(cmd, arg0, arg1, data=b"", sums=False):
    return struct.pack("<6I", cmd, arg0, arg1, len(data), checksum(data) if sums else 0, cmd ^ 0xFFFFFFFF) + data


def parse(buf, limit):
    """The message at the start of buf: None (more is needed), False (it is none), or
    (cmd, arg0, arg1, data, sum, size)."""
    if len(buf) < 24:
        return None
    cmd, arg0, arg1, n, total, magic = struct.unpack_from("<6I", buf)
    if cmd != magic ^ 0xFFFFFFFF or cmd not in KNOWN or n > limit:
        return False
    if len(buf) < 24 + n:
        return None
    return cmd, arg0, arg1, bytes(buf[24:24 + n]), total, 24 + n


def parse_endpoint(spec):
    """("unix", path) | ("tcp", (host, port)) | ("dev", path)"""
    if spec.startswith("unix:"):
        return "unix", spec[5:]
    if spec.startswith("tcp:"):
        spec = spec[4:]
    elif "/" in spec:
        try:
            if stat.S_ISSOCK(os.stat(spec).st_mode):
                return "unix", spec
        except OSError:
            # not there yet: a name in /dev is a device, any other a socket QEMU will make
            if not spec.startswith("/dev/"):
                return "unix", spec
        return "dev", spec
    host, sep, port = spec.rpartition(":")
    if not sep or not port.isdigit():
        raise ValueError("%r: wanted is a path, unix:PATH, or HOST:PORT" % spec)
    return "tcp", (host.strip("[]") or "127.0.0.1", int(port))


class Line:
    """The serial line: a socket or a device, non-blocking either way."""

    def __init__(self, kind, where):
        self.sock = None
        if kind == "dev":
            self.fd = os.open(where, os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK)
            try:
                if os.isatty(self.fd):
                    import termios
                    import tty
                    tty.setraw(self.fd, termios.TCSANOW)
                    a = termios.tcgetattr(self.fd)
                    a[2] |= termios.CLOCAL | termios.CREAD
                    a[2] &= ~(termios.CRTSCTS | termios.HUPCL)
                    termios.tcsetattr(self.fd, termios.TCSANOW, a)
                    # what the line said before we were here is not for us
                    termios.tcflush(self.fd, termios.TCIFLUSH)
            except Exception:
                os.close(self.fd)
                raise
        else:
            if kind == "unix":
                s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            else:
                s = socket.socket(socket.AF_INET6 if ":" in where[0] else socket.AF_INET, socket.SOCK_STREAM)
            try:
                s.settimeout(2)
                s.connect(where)
                if kind == "tcp":
                    s.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
                s.setblocking(False)
            except Exception:
                s.close()
                raise
            self.sock = s
            self.fd = s.fileno()

    def fileno(self):
        return self.fd

    def read(self, n):
        """bytes; b"" when nothing is there now; None when the line is gone"""
        try:
            data = self.sock.recv(n) if self.sock else os.read(self.fd, n)
        except (BlockingIOError, InterruptedError):
            return b""
        except OSError:
            return None  # a pty whose other end went answers EIO
        return data or None

    def write(self, data):
        """how much was taken; None when the line is gone"""
        try:
            return self.sock.send(data) if self.sock else os.write(self.fd, data)
        except (BlockingIOError, InterruptedError):
            return 0
        except OSError:
            return None

    def close(self):
        if self.sock:
            self.sock.close()
        else:
            os.close(self.fd)


class Route:
    """One stream of a client's, by its number on the line."""
    __slots__ = ("client", "local", "remote", "orphan", "rest")

    def __init__(self, client, local):
        self.client = client
        self.local = local
        self.remote = None   # the daemon's number, once it answered
        self.orphan = False  # its client went before the daemon answered the OPEN
        self.rest = collections.deque()  # the rest of a message larger than the client takes


class Client:
    def __init__(self, sock, name):
        self.sock = sock
        self.name = name
        self.inbuf = bytearray()
        self.out = bytearray()
        self.state = "hello"  # hello: its CNXN is waited for; waiting: for a session; up
        self.deadline = time.monotonic() + CLIENT_HELLO_WAIT
        self.hello = None
        self.max = 4096
        self.sums = False
        self.streams = {}  # its number -> the line's
        self.writing = False

    def fileno(self):
        return self.sock.fileno()


class Bridge:
    def __init__(self, endpoint, port, probe_silent=0.0, qmp=None):
        self.endpoint = endpoint
        self.probe_silent = probe_silent
        self.sel = selectors.DefaultSelector()
        self.listener = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self.listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.listener.bind(("127.0.0.1", port))
        self.listener.listen(16)
        self.listener.setblocking(False)
        self.port = self.listener.getsockname()[1]
        self.sel.register(self.listener, selectors.EVENT_READ, "listener")
        self.clients = set()
        self.line = None
        self.line_writing = False
        self.retry_at = 0.0
        self.complained = False
        self.buf = bytearray()
        self.out = collections.deque()  # whole messages for the line
        self.out_off = 0                # how much of the first is written
        # listening: nothing may be written; greeted: our CNXN went; up: a session
        self.phase = "listening"
        self.phase_until = 0.0
        self.up_since = 0.0
        self.may_cross = False
        self.session = None  # (version, max, banner)
        self.routes = {}
        self.next_stream = 0
        self.taken_at = 0.0
        self.last_rx = 0.0
        self.probed = False
        self.qmp_endpoint = qmp
        self.qmp = None
        self.qmp_buf = b""
        self.qmp_retry_at = 0.0

    # ---- the line ----

    def take_line(self):
        now = time.monotonic()
        if now < self.retry_at:
            return
        self.retry_at = now + RETRY
        try:
            self.line = Line(*self.endpoint)
        except Exception as e:
            if not self.complained:
                log(0, "the line %s: %s; trying again until it is there" % (self.endpoint[1], e))
                self.complained = True
            return
        self.complained = False
        self.line_writing = False
        self.buf.clear()
        self.out.clear()
        self.out_off = 0
        self.phase = "listening"
        self.taken_at = self.last_rx = now
        self.probed = False
        self.sel.register(self.line, selectors.EVENT_READ, "line")
        log(0, "the line %s is open; waiting for the daemon to speak" % (self.endpoint[1],))

    def drop_line(self, why):
        log(0, "the line is gone (%s); taking it again when it is back" % why)
        self.end_session("the line is gone")
        self.sel.unregister(self.line)
        self.line.close()
        self.line = None
        self.out.clear()
        self.out_off = 0
        self.phase = "listening"
        self.retry_at = time.monotonic() + RETRY

    def to_line(self, cmd, arg0, arg1, data=b"", force_sum=False):
        if not self.line:
            return
        sums = force_sum or (self.session is not None and self.session[0] < VERSION)
        log(2, "line > %s %d %d [%d]" % (NAMES[cmd], arg0, arg1, len(data)))
        self.out.append(pack(cmd, arg0, arg1, data, sums))
        self.flush_line()

    def flush_line(self):
        while self.out and self.line:
            n = self.line.write(memoryview(self.out[0])[self.out_off:])
            if n is None:
                self.drop_line("write failed")
                return
            if n == 0:
                break
            self.out_off += n
            if self.out_off == len(self.out[0]):
                self.out.popleft()
                self.out_off = 0
        want = bool(self.out)
        if self.line and want != self.line_writing:
            self.line_writing = want
            self.sel.modify(self.line, selectors.EVENT_READ | (selectors.EVENT_WRITE if want else 0), "line")

    def end_session(self, why):
        """The session is over: its clients are hung up, its streams forgotten, and nothing of
        it goes out any more - but a message that is half written is finished, or the daemon
        could not find the next one."""
        if self.session is not None:
            log(0, "session over: %s" % why)
        self.session = None
        self.routes.clear()
        if self.out:
            first = self.out[0] if self.out_off else None
            self.out.clear()
            if first is not None:
                self.out.append(first)
        for c in list(self.clients):
            if c.state == "up":
                self.drop_client(c, "the session ended", tell_daemon=False)

    def listen(self, why):
        self.end_session(why)
        self.phase = "listening"

    def greet(self, why):
        self.end_session(why)
        log(1, "greeting the daemon")
        # the greeting carries its sum: neither side knows the other's version yet
        self.to_line(A_CNXN, VERSION, LINE_PAYLOAD, HELLO, force_sum=True)
        if self.line:
            self.phase = "greeted"
            self.phase_until = time.monotonic() + ANSWER_WAIT

    def line_readable(self):
        data = self.line.read(256 * 1024)
        if data is None:
            self.drop_line("closed")
            return
        if not data:
            return
        self.last_rx = time.monotonic()
        self.buf += data
        while self.line and self.buf:
            up = self.phase == "up"
            if not up:
                # before a session only the daemon's CNXN counts; the rest (noise, the tail of
                # a message whose start was missed) is passed over
                at = self.buf.find(b"CNXN")
                if at < 0:
                    del self.buf[:max(0, len(self.buf) - 3)]
                    return
                del self.buf[:at]
            m = parse(self.buf, self.session[1] if up else GREETING_MAX)
            if m is None:
                return
            if m is False or (not up and (m[0] != A_CNXN or m[1] >> 8 != VERSION_SUMS >> 8)):
                if up:
                    head = bytes(self.buf[:24]).hex()
                    self.buf.clear()
                    self.greet("what came is no message (%s); starting over" % head)
                    return
                del self.buf[:1]
                continue
            cmd, arg0, arg1, payload, total, size = m
            del self.buf[:size]
            log(2, "line < %s %d %d [%d]" % (NAMES[cmd], arg0, arg1, len(payload)))
            if up and self.session[0] < VERSION and cmd != A_CNXN and total != checksum(payload):
                self.buf.clear()
                self.greet("a payload's checksum is wrong; starting over")
                return
            if cmd == A_CNXN:
                self.daemon_cnxn(arg0, arg1, payload)
            elif up:
                self.may_cross = False
                self.from_daemon(cmd, arg0, arg1, payload)

    def daemon_cnxn(self, version, maxdata, banner):
        now = time.monotonic()
        if self.phase == "listening":
            self.greet("the daemon spoke")
        elif self.phase == "greeted":
            self.session = (min(version, VERSION), max(256, min(maxdata, LINE_PAYLOAD)), banner)
            self.phase = "up"
            self.up_since = now
            self.may_cross = True
            log(0, "connected: %s" % banner.rstrip(b"\0;").decode("utf-8", "replace"))
            for c in list(self.clients):
                if c.state == "waiting":
                    self.client_up(c)
        elif self.may_cross and now - self.up_since < CROSSED_WITHIN and banner == self.session[2]:
            self.may_cross = False  # its announcement crossed our CNXN: it says the same
        else:
            self.greet("the daemon started over (restarted, or it could not follow)")

    def from_daemon(self, cmd, arg0, arg1, data):
        """A message of the daemon's in a session: to the client whose stream it is for."""
        r = self.routes.get(arg1)
        if r is None:
            if cmd == A_WRTE:  # data for a stream that is gone here: the daemon is told
                self.to_line(A_CLSE, arg1, arg0)
            return
        if cmd == A_OKAY:
            r.remote = arg0
            if r.orphan:
                del self.routes[arg1]
                self.to_line(A_CLSE, arg1, arg0)
                return
        elif cmd == A_WRTE:
            r.remote = arg0
            if not r.orphan and len(data) > r.client.max:
                # more than this client takes in one message: in pieces, and the client's OKAY
                # is passed on to the daemon only for the last
                step = r.client.max
                r.rest.extend(data[i:i + step] for i in range(step, len(data), step))
                data = data[:step]
        elif cmd == A_CLSE:
            del self.routes[arg1]
            if not r.orphan:
                r.client.streams.pop(r.local, None)
        else:
            return
        if not r.orphan:
            self.to_client(r.client, cmd, arg0, r.local, data)

    # ---- the clients ----

    def accept(self):
        try:
            s, peer = self.listener.accept()
        except OSError:
            return
        s.setblocking(False)
        s.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        c = Client(s, "%s:%d" % peer)
        self.clients.add(c)
        self.sel.register(c, selectors.EVENT_READ, c)
        log(1, "%s: a client" % c.name)

    def drop_client(self, c, why, tell_daemon=True):
        if c not in self.clients:
            return
        log(1, "%s: closed (%s)" % (c.name, why))
        self.clients.discard(c)
        self.sel.unregister(c)
        try:
            c.sock.close()
        except OSError:
            pass
        if not tell_daemon:
            return
        # its streams are closed at the daemon; one whose OPEN has no answer yet, when that comes
        for local, n in c.streams.items():
            r = self.routes.get(n)
            if r is None or r.client is not c:
                continue
            if r.remote is not None:
                del self.routes[n]
                self.to_line(A_CLSE, n, r.remote)
            else:
                r.orphan = True
        c.streams.clear()

    def to_client(self, c, cmd, arg0, arg1, data=b""):
        if c not in self.clients:
            return
        c.out += pack(cmd, arg0, arg1, data, c.sums or cmd == A_CNXN)
        self.flush_client(c)

    def flush_client(self, c):
        while c.out:
            try:
                n = c.sock.send(c.out)
            except (BlockingIOError, InterruptedError):
                break
            except OSError as e:
                self.drop_client(c, "write: %s" % e.strerror)
                return
            del c.out[:n]
        want = bool(c.out)
        if want != c.writing:
            c.writing = want
            self.sel.modify(c, selectors.EVENT_READ | (selectors.EVENT_WRITE if want else 0), c)

    def client_up(self, c):
        """The daemon's greeting, as this client's version wants it."""
        version, maxdata, banner = self.session
        _, his_version, his_max, _ = c.hello
        v = min(his_version, version)
        c.sums = v < VERSION
        c.max = max(256, min(his_max, maxdata))
        c.state = "up"
        if c.sums and not banner.endswith(b"\0"):
            banner += b"\0"  # the first version takes it for a C string
        self.to_client(c, A_CNXN, v, c.max, banner)

    def client_readable(self, c):
        try:
            data = c.sock.recv(256 * 1024)
        except (BlockingIOError, InterruptedError):
            return
        except OSError as e:
            self.drop_client(c, e.strerror)
            return
        if not data:
            self.drop_client(c, "it went")
            return
        c.inbuf += data
        while c in self.clients and c.inbuf:
            m = parse(c.inbuf, max(c.max, 4096) if c.state == "up" else 1024 * 1024)
            if m is None:
                return
            if m is False:
                self.drop_client(c, "what it sent is no message")
                return
            cmd, arg0, arg1, payload, total, size = m
            del c.inbuf[:size]
            if c.state != "up":
                if c.state != "hello" or cmd != A_CNXN or arg0 < VERSION_SUMS:
                    self.drop_client(c, "no CNXN first")
                    return
                c.hello = (cmd, arg0, arg1, payload)
                if self.session is not None:
                    self.client_up(c)
                else:
                    # a client that comes while the daemon is being greeted: kept a little
                    c.state = "waiting"
                    c.deadline = time.monotonic() + CLIENT_SESSION_WAIT
                continue
            if c.sums and total != checksum(payload):
                self.drop_client(c, "a wrong checksum")
                return
            self.from_client(c, cmd, arg0, arg1, payload)

    def from_client(self, c, cmd, arg0, arg1, data):
        if cmd == A_OPEN:
            if arg0 == 0 or arg0 in c.streams:
                self.drop_client(c, "a stream number that is taken")
                return
            while True:
                self.next_stream = (self.next_stream % 0xFFFFFFFF) + 1
                if self.next_stream not in self.routes:
                    break
            n = self.next_stream
            self.routes[n] = Route(c, arg0)
            c.streams[arg0] = n
            log(1, "%s: stream %d: %s" % (c.name, n, data.rstrip(b"\0").decode("utf-8", "replace")[:120]))
            self.to_line(A_OPEN, n, 0, data)
        elif cmd in (A_WRTE, A_OKAY, A_CLSE):
            n = c.streams.get(arg0)
            if n is None:
                return
            r = self.routes[n]
            if cmd == A_OKAY and r.rest and r.remote is not None:
                # its OKAY to a piece of a message that came in several: the next piece
                self.to_client(c, A_WRTE, r.remote, arg0, r.rest.popleft())
                return
            if cmd == A_CLSE:
                del self.routes[n]
                del c.streams[arg0]
            self.to_line(cmd, n, arg1, data)
        else:
            # a client that starts over, or says something else: hung up (adb connects again)
            self.drop_client(c, "%s in a session" % NAMES.get(cmd, "?"))

    # ---- the guest's resets, if a monitor tells of them ----

    def qmp_take(self):
        now = time.monotonic()
        if now < self.qmp_retry_at:
            return
        self.qmp_retry_at = now + 1.0
        kind, where = self.qmp_endpoint
        try:
            s = socket.socket(socket.AF_UNIX if kind == "unix" else socket.AF_INET, socket.SOCK_STREAM)
            s.settimeout(2)
            s.connect(where)
            s.sendall(b'{"execute":"qmp_capabilities"}\n')
            s.setblocking(False)
        except OSError:
            return
        self.qmp = s
        self.qmp_buf = b""
        self.sel.register(s, selectors.EVENT_READ, "qmp")

    def qmp_readable(self):
        try:
            data = self.qmp.recv(65536)
        except (BlockingIOError, InterruptedError):
            return
        except OSError:
            data = b""
        if not data:
            self.sel.unregister(self.qmp)
            self.qmp.close()
            self.qmp = None
            return
        *lines, self.qmp_buf = (self.qmp_buf + data).split(b"\n")
        for l in lines:
            try:
                event = json.loads(l).get("event")
            except (ValueError, AttributeError):
                continue
            if event in ("RESET", "SHUTDOWN") and self.line:
                # the daemon is gone until it speaks again, and nothing is written until then
                self.buf.clear()
                self.listen("the guest was reset")
                self.out.clear()
                self.out_off = 0
                # (its silence is now explained: --probe-silent does not ask into a guest that boots)
                self.probed = True

    # ---- the loop ----

    def tick(self):
        now = time.monotonic()
        if self.line is None:
            self.take_line()
        elif self.phase == "greeted" and now >= self.phase_until:
            self.listen("the daemon did not answer; waiting for it to speak")
        elif (self.phase == "listening" and self.probe_silent > 0 and not self.probed and
              now - max(self.taken_at, self.last_rx) >= self.probe_silent):
            self.probed = True
            log(0, "the line was silent for %gs; asking (--probe-silent)" % self.probe_silent)
            self.greet("probing a silent line")
        if self.qmp_endpoint and self.qmp is None:
            self.qmp_take()
        for c in list(self.clients):
            if c.state != "up" and now >= c.deadline:
                self.drop_client(c, "no CNXN from it" if c.state == "hello" else "no session on the line: the daemon has not spoken")

    def run(self):
        log(0, "listening on 127.0.0.1:%d; adb connect 127.0.0.1:%d" % (self.port, self.port))
        while True:
            self.tick()
            for key, events in self.sel.select(0.25):
                who = key.data
                if who == "listener":
                    self.accept()
                elif who == "line":
                    if self.line is not None and events & selectors.EVENT_WRITE:
                        self.flush_line()
                    if self.line is not None and events & selectors.EVENT_READ:
                        self.line_readable()
                elif who == "qmp":
                    if self.qmp is not None:
                        self.qmp_readable()
                elif who in self.clients:
                    if events & selectors.EVENT_WRITE:
                        self.flush_client(who)
                    if who in self.clients and events & selectors.EVENT_READ:
                        self.client_readable(who)


def main():
    global verbose
    ap = argparse.ArgumentParser(
        usage="%(prog)s [-p PORT] [--qmp ENDPOINT] [--probe-silent SECONDS] [-v] LINE",
        description="The host's end of nocry-adbd --tty: serves the guest's adb daemon, reached over a "
                    "serial line, to the stock adb client on 127.0.0.1:PORT.  NO AUTHENTICATION: whoever "
                    "reaches the port is root in the guest.")
    ap.add_argument("line", metavar="LINE", help="unix:PATH, a socket's path, tcp:HOST:PORT, HOST:PORT, or a pty/device path")
    ap.add_argument("-p", "--port", type=int, default=5555, help="the loopback port for adb connect (5555; 0: any, it is logged)")
    ap.add_argument("--qmp", metavar="ENDPOINT", help="a QMP socket of the same QEMU (unix:PATH or tcp:HOST:PORT): its RESET events end the session")
    ap.add_argument("--probe-silent", type=float, default=0.0, metavar="SECONDS",
                    help="send CNXN into a line that said nothing for this long (breaks rule 1 of serial.md; "
                         "for a bridge restarted on a daemon that is still in a session)")
    ap.add_argument("-v", "--verbose", action="count", default=0, help="clients and streams; twice: every message")
    a = ap.parse_args()
    verbose = a.verbose
    try:
        endpoint = parse_endpoint(a.line)
        qmp = parse_endpoint(a.qmp) if a.qmp else None
        if qmp and qmp[0] == "dev":
            raise ValueError("%r: a QMP socket is wanted" % a.qmp)
    except ValueError as e:
        ap.error(str(e))
    try:
        Bridge(endpoint, a.port, a.probe_silent, qmp).run()
    except KeyboardInterrupt:
        return 0
    except OSError as e:
        if e.errno == errno.EADDRINUSE:
            sys.exit("adb-serial-bridge: 127.0.0.1:%d is taken; give another with -p" % a.port)
        raise


if __name__ == "__main__":
    sys.exit(main())
