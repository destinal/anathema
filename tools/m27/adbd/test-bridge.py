#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""End-to-end test of adb-serial-bridge.py, on Linux, with the stock adb client:

    stock adb  ->  bridge (127.0.0.1:PORT)  ->  "cable"  ->  nocry-adbd --tty

usage: test-bridge.py [WORKDIR]        (or $WORK; default: a temporary directory, removed after)
       NOCRY_ADBD=/path/to/nocry-adbd  the daemon to test (default: built with make into WORKDIR)
       ADB=/path/to/adb                the client (default: the one in PATH)

The cable is this process: a pseudo terminal for the daemon's end and, for the bridge's end, a
unix socket served the way QEMU serves a guest's serial port (one client; what the guest says
while nobody is connected is lost), or a second pseudo terminal.  It can also do what the real
thing does to a host: drop the socket, and put bytes on the line that are no message.

No root, no network beyond the loopback interface.  The adb servers started here have ports of
their own (ANDROID_ADB_SERVER_PORT) and a HOME of their own; they, the daemon and the bridge
are stopped at the end.
"""
import hashlib
import os
import re
import select
import shutil
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time
import tty

HERE = os.path.dirname(os.path.abspath(__file__))
ADB = os.environ.get("ADB") or shutil.which("adb")


class Cable(threading.Thread):
    """The serial line between the daemon and the bridge."""

    def __init__(self, sock_path=None):
        super().__init__(daemon=True)
        # the daemon's end.  The slave stays open here: the line is there whether a daemon
        # runs or not, as a UART is (the daemon lets its parent hold the line open).
        self.dm, self.ds = os.openpty()
        tty.setraw(self.ds)
        self.daemon_path = os.ttyname(self.ds)
        os.set_blocking(self.dm, False)
        self.listener = self.client = None
        self.hm = self.hs = None
        if sock_path:
            self.listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            self.listener.bind(sock_path)
            self.listener.listen(1)
            self.host_path = sock_path
        else:
            self.hm, self.hs = os.openpty()
            tty.setraw(self.hs)
            self.host_path = os.ttyname(self.hs)
            os.set_blocking(self.hm, False)
        self.to_daemon = bytearray()
        self.to_host = bytearray()
        self.host_bytes = 0  # what the host's end wrote, ever
        self.lock = threading.Lock()
        self.orders = []
        self.wake_r, self.wake_w = os.pipe()
        self.stopping = False

    def order(self, what, data=b""):
        with self.lock:
            self.orders.append((what, data))
        os.write(self.wake_w, b"x")

    def drop_host(self):
        """as when QEMU ends: the socket closes"""
        self.order("drop")

    def noise_to_host(self, data):
        self.order("noise", data)

    def stop(self):
        self.stopping = True
        os.write(self.wake_w, b"x")

    def run(self):
        while not self.stopping:
            host = self.client if self.listener else self.hm
            rd, wr = [self.wake_r], []
            if not self.to_host:
                rd.append(self.dm)
            elif host is not None:
                wr.append(host)
            if self.to_daemon:
                wr.append(self.dm)
            elif host is not None:
                rd.append(host)
            if self.listener and self.client is None:
                rd.append(self.listener)
            r, w, _ = select.select(rd, wr, [], 1.0)
            if self.wake_r in r:
                os.read(self.wake_r, 64)
                with self.lock:
                    orders, self.orders = self.orders, []
                for what, data in orders:
                    if what == "drop" and self.client is not None:
                        self.client.close()
                        self.client = None
                        self.to_host.clear()
                        self.to_daemon.clear()
                    elif what == "noise":
                        self.to_host += data
                continue
            if self.listener in r:
                self.client, _ = self.listener.accept()
                self.client.setblocking(False)
                continue
            try:
                if self.dm in r:
                    data = os.read(self.dm, 65536)
                    if self.listener and self.client is None:
                        data = b""  # nobody is connected: lost, as with QEMU's wait=off
                    self.to_host += data
                if self.dm in w:
                    n = os.write(self.dm, self.to_daemon)
                    del self.to_daemon[:n]
            except BlockingIOError:
                pass
            if host is None:
                continue
            try:
                if host in r:
                    data = host.recv(65536) if self.listener else os.read(host, 65536)
                    if not data:
                        raise ConnectionResetError
                    self.host_bytes += len(data)
                    self.to_daemon += data
                if host in w:
                    n = host.send(self.to_host) if self.listener else os.write(host, self.to_host)
                    del self.to_host[:n]
            except BlockingIOError:
                pass
            except OSError:
                if self.listener:
                    self.client.close()
                    self.client = None
                    self.to_host.clear()


class Failed(Exception):
    pass


def check(ok, what):
    if not ok:
        raise Failed(what)


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


class Rig:
    def __init__(self, work, adbd):
        self.work = work
        self.adbd = adbd
        self.procs = []
        self.daemon = self.bridge = None
        self.bridge_port = free_port()
        self.serial = "127.0.0.1:%d" % self.bridge_port
        self.servers = []
        self.bridge_log = os.path.join(work, "bridge.log")
        self.daemon_log = os.path.join(work, "daemon.log")
        self.device_dir = os.path.join(work, "device")
        os.makedirs(self.device_dir, exist_ok=True)

    def new_server(self):
        home = tempfile.mkdtemp(prefix="adb-home-", dir=self.work)
        env = {k: v for k, v in os.environ.items()
               if k not in ("ANDROID_SERIAL", "ADB_SERVER_SOCKET", "ADB_TRACE", "ADB_VENDOR_KEYS", "ANDROID_ADB_SERVER_ADDRESS")}
        env.update(ANDROID_ADB_SERVER_PORT=str(free_port()), HOME=home, TMPDIR=home, ADB_MDNS="0", ADB_MDNS_OPENSCREEN="0")
        self.servers.append(env)
        return len(self.servers) - 1

    def adb(self, *args, server=0, timeout=120, stdin=None):
        return subprocess.run([ADB] + list(args), env=self.servers[server], input=stdin, stdout=subprocess.PIPE,
                              stderr=subprocess.PIPE, timeout=timeout)

    def start_daemon(self, cable, options=""):
        log = open(self.daemon_log, "ab")
        self.daemon = subprocess.Popen([self.adbd, "--tty", cable.daemon_path + options, "--prop", "ro.product.model=bridgetest"],
                                       stdin=subprocess.DEVNULL, stdout=log, stderr=log, cwd=self.work)
        log.close()
        self.procs.append(self.daemon)

    def stop_daemon(self, sig=signal.SIGKILL):
        if self.daemon and self.daemon.poll() is None:
            self.daemon.send_signal(sig)
            self.daemon.wait(10)

    def start_bridge(self, cable, *options):
        log = open(self.bridge_log, "ab")
        self.bridge = subprocess.Popen([sys.executable, "-B", os.path.join(HERE, "adb-serial-bridge.py"), "-v", "-p", str(self.bridge_port)]
                                       + list(options) + [cable.host_path], stdin=subprocess.DEVNULL, stdout=log, stderr=log)
        log.close()
        self.procs.append(self.bridge)
        until = time.time() + 10
        while time.time() < until:
            with socket.socket() as s:
                if s.connect_ex(("127.0.0.1", self.bridge_port)) == 0:
                    return
            time.sleep(0.05)
        raise Failed("the bridge does not listen")

    def stop_bridge(self):
        if self.bridge and self.bridge.poll() is None:
            self.bridge.terminate()
            self.bridge.wait(10)

    def instances(self):
        with open(self.bridge_log, errors="replace") as f:
            return re.findall(r"connected: .*nocry\.instance=([0-9a-f]{32})", f.read())

    def wait_device(self, server=0, seconds=40):
        """until a command runs through: the client is told to connect until it has"""
        until = time.time() + seconds
        last = b""
        while time.time() < until:
            r = self.adb("connect", self.serial, server=server, timeout=20)
            last = r.stdout + r.stderr
            if b"connected to" in r.stdout:
                r = self.adb("-s", self.serial, "shell", "echo up", server=server, timeout=20)
                last = r.stdout + r.stderr
                if r.returncode == 0 and r.stdout.strip() == b"up":
                    return
            self.adb("disconnect", self.serial, server=server, timeout=20)
            time.sleep(0.5)
        raise Failed("no device through the bridge within %d s: %r" % (seconds, last))

    def cleanup(self):
        for env in self.servers:
            try:
                subprocess.run([ADB, "kill-server"], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=10)
            except Exception:
                pass
        for p in self.procs:
            if p.poll() is None:
                p.kill()
                p.wait()


def sha(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def push_pull(rig, name, size, server=0):
    src = os.path.join(rig.work, name + ".src")
    dev = os.path.join(rig.device_dir, name)
    back = os.path.join(rig.work, name + ".back")
    with open(src, "wb") as f:
        f.write(os.urandom(size))
    t0 = time.time()
    r = rig.adb("-s", rig.serial, "push", src, dev, server=server)
    check(r.returncode == 0, "push: %r" % (r.stdout + r.stderr))
    t1 = time.time()
    r = rig.adb("-s", rig.serial, "pull", dev, back, server=server)
    check(r.returncode == 0, "pull: %r" % (r.stdout + r.stderr))
    t2 = time.time()
    want = sha(src)
    check(sha(dev) == want, "what was pushed differs on the device")
    check(sha(back) == want, "what was pulled differs")
    return "%d bytes, sha256 %s..: pushed in %.1f s, pulled in %.1f s" % (size, want[:12], t1 - t0, t2 - t1)


def tests(rig):
    sock = os.path.join(rig.work, "line.sock")
    cable = Cable(sock)
    cable.start()
    rig.new_server()

    # -- rule 1 --
    cable.noise_to_host(b"\r\n[    0.000000] a kernel's console noise, CNXN and all\r\n" + os.urandom(300))
    rig.start_bridge(cable)
    time.sleep(1.0)
    r = rig.adb("connect", rig.serial, timeout=30)
    time.sleep(2.5)
    check(cable.host_bytes == 0, "the bridge wrote %d bytes to a line whose daemon has not spoken" % cable.host_bytes)
    r = rig.adb("-s", rig.serial, "shell", "echo up", timeout=20)
    check(r.returncode != 0, "a shell without a daemon")
    rig.adb("disconnect", rig.serial)
    yield "nothing is written before the daemon has spoken (noise on the line, a client waiting)", ""

    # -- a session --
    rig.start_daemon(cable)
    rig.wait_device()
    check(len(rig.instances()) == 1, "one session was expected, the bridge's log has %d" % len(rig.instances()))
    r = rig.adb("devices", "-l")
    check(b"bridgetest" in r.stdout, "adb devices -l: %r" % r.stdout)
    yield "adb connect: the daemon's CNXN, ours, its answer", r.stdout.decode().strip().splitlines()[-1]

    r = rig.adb("-s", rig.serial, "shell", "echo out; echo err >&2; exit 7")
    check(r.returncode == 7 and r.stdout == b"out\n" and r.stderr == b"err\n", "shell: %d %r %r" % (r.returncode, r.stdout, r.stderr))
    r = rig.adb("-s", rig.serial, "shell", "kill -TERM $$")
    check(r.returncode == 128 + 15, "a command killed by a signal: %d" % r.returncode)
    yield "adb shell COMMAND: both output streams, exit status 7, 143 for SIGTERM", ""

    r = rig.adb("-s", rig.serial, "shell", "-tt", stdin=b"tty; stty size; echo hi-$((6*7))\nexit 3\n")
    out = r.stdout.replace(b"\r", b"")
    check(r.returncode == 3 and b"hi-42" in out and b"/dev/pts/" in out and b"24 80" in out,
          "interactive shell: %d %r" % (r.returncode, r.stdout))
    r = rig.adb("-s", rig.serial, "shell", "-T", stdin=b"echo one\nread x; echo got-$x\nfoo\n")
    check(r.returncode == 0 and r.stdout == b"one\ngot-foo\n", "shell on pipes: %d %r" % (r.returncode, r.stdout))
    yield "an interactive shell: a terminal (24x80), typed commands, exit status 3; and one on pipes", ""

    yield "push and pull", push_pull(rig, "five", 5 * 1024 * 1024 + 12345)

    # -- two clients at once: a second adb server, a connection of its own to the bridge --
    two = rig.new_server()
    rig.wait_device(server=two)
    results = {}

    def worker(key, fn):
        try:
            results[key] = fn()
        except Exception as e:  # noqa: BLE001
            results[key] = e

    jobs = [threading.Thread(target=worker, args=("a", lambda: push_pull(rig, "both-a", 3 * 1024 * 1024, server=0))),
            threading.Thread(target=worker, args=("b", lambda: push_pull(rig, "both-b", 3 * 1024 * 1024 + 1, server=two))),
            threading.Thread(target=worker, args=("c", lambda: [rig.adb("-s", rig.serial, "shell", "echo n-%d; exit %d" % (i, i), server=i % 2)
                                                                for i in range(20)]))]
    for j in jobs:
        j.start()
    for j in jobs:
        j.join()
    for key in "ab":
        if isinstance(results[key], Exception):
            raise Failed("two clients at once: %s" % results[key])
    check(not isinstance(results["c"], Exception), "shells beside the transfers: %s" % results["c"])
    for i, r in enumerate(results["c"]):
        check(r.returncode == i and r.stdout == b"n-%d\n" % i, "shell %d beside the transfers: %d %r" % (i, r.returncode, r.stdout))
    yield "two clients at once (two adb servers): a push and pull each, 20 shells between them", ""

    # -- bytes that are no message, in a session: both ends start over --
    n = len(rig.instances())
    cable.noise_to_host(b"\x00garbage where a header should be" * 4)
    time.sleep(1.0)
    rig.wait_device()
    seen = rig.instances()
    check(len(seen) > n and seen[-1] == seen[n - 1], "after garbage: a new session with the same daemon was expected: %r" % seen[n - 1:])
    yield "garbage in a session: our CNXN starts the next one, with the same daemon", ""

    # -- the daemon is restarted in the middle of a session --
    hung = subprocess.Popen([ADB, "-s", rig.serial, "shell", "sleep 300"], env=rig.servers[0], stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    time.sleep(1.0)
    check(hung.poll() is None, "a sleeping shell ended early")
    rig.stop_daemon()
    time.sleep(0.5)
    rig.start_daemon(cable)
    try:
        hung.wait(20)
    except subprocess.TimeoutExpired:
        hung.kill()
        raise Failed("a shell of the old daemon was not hung up when the new one announced itself")
    check(hung.returncode != 0, "the hung-up shell claimed success")
    rig.wait_device()
    seen = rig.instances()
    check(seen[-1] != seen[0], "the daemon's instance did not change")
    detail = push_pull(rig, "after-restart", 1024 * 1024)
    yield "the daemon restarted mid-session: its CNXN ends the session, the client is hung up and comes back", detail

    # -- the line's socket goes away and comes back (QEMU restarted: a new daemon too) --
    rig.stop_daemon()
    cable.drop_host()
    time.sleep(1.5)
    rig.start_daemon(cable)
    rig.wait_device()
    check(rig.instances()[-1] != seen[-1], "a new daemon was expected after the line came back")
    r = rig.adb("-s", rig.serial, "shell", "exit 5")
    check(r.returncode == 5, "after the line came back: %d" % r.returncode)
    yield "the line's socket dropped and back, with a new daemon: the bridge takes it again", ""

    # -- the bridge is restarted while the daemon is in a session: it is silent --
    seen = rig.instances()
    rig.stop_bridge()
    before = cable.host_bytes
    rig.start_bridge(cable)
    rig.adb("connect", rig.serial, timeout=30)
    time.sleep(4.0)
    check(cable.host_bytes == before, "a new bridge wrote to a silent line without being told to")
    check(len(rig.instances()) == len(seen), "a session on a silent line")
    rig.stop_bridge()
    rig.start_bridge(cable, "--probe-silent", "2")
    rig.wait_device()
    check(rig.instances()[-1] == seen[-1], "the same daemon was expected")
    yield "a bridge restarted on a daemon in a session: silent by default, back with --probe-silent", ""

    # -- a client of the first protocol version: 4 KiB a message, every payload with its sum --
    def msg(cmd, a0, a1, data=b""):
        c = int.from_bytes(cmd, "little")
        return struct.pack("<6I", c, a0, a1, len(data), sum(data), c ^ 0xFFFFFFFF) + data

    def recv_msg(f):
        cmd, a0, a1, n, total, _ = struct.unpack("<6I", f.read(24))
        data = f.read(n)
        check(sum(data) == total, "a payload for an old client without its checksum")
        return cmd.to_bytes(4, "little"), a0, a1, data

    with socket.create_connection(("127.0.0.1", rig.bridge_port), timeout=20) as s:
        f = s.makefile("rb")
        s.sendall(msg(b"CNXN", 0x01000000, 4096, b"host::\0"))
        cmd, version, most, banner = recv_msg(f)
        check(cmd == b"CNXN" and version == 0x01000000 and most == 4096 and banner.endswith(b"\0"),
              "the answer to an old client: %r %#x %d" % (cmd, version, most))
        s.sendall(msg(b"OPEN", 5, 0, b"shell:head -c 100000 /dev/zero | tr '\\0' x; echo done\0"))
        got, sizes = b"", []
        while True:
            cmd, a0, a1, data = recv_msg(f)
            check(a1 == 5, "a message for another stream: %r %d %d" % (cmd, a0, a1))
            if cmd == b"WRTE":
                got += data
                sizes.append(len(data))
                s.sendall(msg(b"OKAY", 5, a0))
            elif cmd == b"CLSE":
                break
        check(got == b"x" * 100000 + b"done\n", "an old client got %d bytes" % len(got))
        check(max(sizes) <= 4096, "a message of %d bytes for a client that takes 4096" % max(sizes))
    yield "a client of the first protocol version: the line's 16 KiB messages in pieces of 4 KiB, with checksums", ""

    # -- a monitor tells of the guest's reset: the session ends, and nothing is written until the daemon speaks --
    rig.stop_bridge()
    qmp_path = os.path.join(rig.work, "qmp.sock")
    qmp = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    qmp.bind(qmp_path)
    qmp.listen(1)
    rig.start_bridge(cable, "--probe-silent", "2", "--qmp", qmp_path)
    qmp.settimeout(10)
    monitor, _ = qmp.accept()
    monitor.sendall(b'{"QMP": {"version": {}, "capabilities": []}}\r\n')
    check(b"qmp_capabilities" in monitor.recv(4096), "the bridge did not greet the monitor")
    monitor.sendall(b'{"return": {}}\r\n')
    rig.wait_device()
    hung = subprocess.Popen([ADB, "-s", rig.serial, "shell", "sleep 300"], env=rig.servers[0], stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    time.sleep(1.0)
    rig.stop_daemon()  # the guest is gone ...
    time.sleep(0.3)
    before = cable.host_bytes
    monitor.sendall(b'{"timestamp": {"seconds": 1, "microseconds": 2}, "event": "RESET", "data": {"guest": true, "reason": "guest-reset"}}\r\n')
    try:
        hung.wait(20)
    except subprocess.TimeoutExpired:
        hung.kill()
        raise Failed("a shell was not hung up at the guest's reset")
    rig.adb("connect", rig.serial, timeout=30)
    time.sleep(4.0)  # (longer than --probe-silent: after a reset the silence is no reason to ask)
    check(cable.host_bytes == before, "the bridge wrote %d bytes to the line of a guest that was reset" % (cable.host_bytes - before))
    seen = rig.instances()
    rig.start_daemon(cable)  # ... and back
    rig.wait_device()
    check(rig.instances()[-1] != seen[-1], "a new daemon was expected after the reset")
    monitor.close()
    qmp.close()
    yield "--qmp: a RESET event ends the session; silence until the new daemon has spoken", ""

    # -- checksums (a real cable): the first protocol version on the line and to the client --
    rig.stop_daemon()
    rig.start_daemon(cable, ",checksum")
    rig.wait_device()
    detail = push_pull(rig, "sums", 1024 * 1024 + 7)
    r = rig.adb("-s", rig.serial, "shell", "exit 9")
    check(r.returncode == 9, "with checksums: %d" % r.returncode)
    with open(rig.daemon_log, errors="replace") as f:
        check("version 0x1000000," in f.read(), "the daemon's log shows no session of the first protocol version")
    yield "a line with checksums (--tty DEV,checksum)", detail

    # -- the bridge's end as a pseudo terminal (-serial pty) --
    rig.stop_bridge()
    rig.stop_daemon()
    cable.stop()
    cable2 = Cable()
    cable2.start()
    rig.start_daemon(cable2)
    rig.start_bridge(cable2)
    rig.wait_device()
    detail = push_pull(rig, "pty", 1024 * 1024)
    r = rig.adb("-s", rig.serial, "shell", "exit 4")
    check(r.returncode == 4, "over a pty: %d" % r.returncode)
    yield "the line as a pseudo terminal on the bridge's end", detail
    cable2.stop()


def main():
    if not ADB:
        sys.exit("test-bridge: no adb client found (PATH, or ADB=)")
    given = sys.argv[1] if len(sys.argv) > 1 else os.environ.get("WORK")
    work = given or tempfile.mkdtemp(prefix="adb-bridgetest-")
    os.makedirs(work, exist_ok=True)
    work = tempfile.mkdtemp(prefix="run-", dir=work)
    adbd = os.environ.get("NOCRY_ADBD")
    if not adbd:
        out = os.path.join(work, "build")
        r = subprocess.run(["make", "-s", "-C", HERE, "O=" + out], stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        if r.returncode:
            sys.exit("test-bridge: building the daemon failed:\n" + r.stdout.decode())
        adbd = os.path.join(out, "nocry-adbd")
    print("daemon: %s\nclient: %s\nfiles:  %s" % (adbd, subprocess.run([ADB, "version"], stdout=subprocess.PIPE).stdout.decode().splitlines()[0], work))
    rig = Rig(work, adbd)
    failed = None
    count = 0
    try:
        for name, detail in tests(rig):
            count += 1
            print("ok %2d  %s%s" % (count, name, "\n         " + detail if detail else ""), flush=True)
    except (Failed, subprocess.TimeoutExpired) as e:
        failed = e
    finally:
        rig.cleanup()
    if failed:
        print("FAILED after %d: %s" % (count, failed))
        for log in (rig.bridge_log, rig.daemon_log):
            print("---- the last of %s" % log)
            with open(log, errors="replace") as f:
                sys.stdout.write("".join(f.readlines()[-25:]))
        return 1
    print("all %d passed" % count)
    if not given:
        shutil.rmtree(work, ignore_errors=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
