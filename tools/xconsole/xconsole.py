#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
#
# Host client for anathema-xboot's remote console. It speaks m1n1 1.9.9's uartproxy protocol: the framing, the
# checksum and the request/reply handling of class UartInterface below follow m1n1 1.9.9
# proxyclient/m1n1/proxy.py (SPDX-License-Identifier: MIT, Copyright The Asahi Linux Contributors). The rest (the
# wake sequence, transports, the loader's own x86 and xboot commands, the CLI) is Anathema's.
#
# Standard library only. Usage: xconsole.py --dev PATH COMMAND...   (xconsole.py --help)

import argparse
import os
import select
import socket
import struct
import sys
import termios
import time

WAKE = b"~xboot-wake-7e1c9a5~"
CODE_WOKEN = 0x100
STAGES = {1: "start", 2: "ready"}

# m1n1 1.9.9 opcodes the loader answers
P_NOP, P_EXIT, P_CALL, P_GET_BOOTARGS, P_GET_BASE, P_SET_BAUD, P_UDELAY = 0, 1, 2, 3, 4, 5, 6
P_GET_EXC_COUNT, P_REBOOT = 8, 0x10
P_WRITE64, P_WRITE32, P_WRITE16, P_WRITE8 = 0x100, 0x101, 0x102, 0x103
P_READ64, P_READ32, P_READ16, P_READ8 = 0x104, 0x105, 0x106, 0x107
P_SET64, P_CLEAR64, P_MASK64, P_WRITEREAD64 = 0x108, 0x10C, 0x110, 0x114
P_MEMCPY64, P_MEMSET64, P_MEMSET8 = 0x200, 0x204, 0x207
P_XZDEC, P_GZDEC = 0x400, 0x401
P_MALLOC, P_MEMALIGN, P_FREE = 0x601, 0x602, 0x603
P_IODEV_SET_USAGE, P_IODEV_CAN_READ, P_IODEV_CAN_WRITE, P_IODEV_READ, P_IODEV_WRITE, P_IODEV_WHOAMI = range(0x900, 0x906)

# the loader's own commands (0x8000 on: a range m1n1 does not use)
P_X_IN8, P_X_IN16, P_X_IN32, P_X_OUT8, P_X_OUT16, P_X_OUT32 = range(0x8000, 0x8006)
P_X_RDMSR, P_X_WRMSR = 0x8010, 0x8011
P_X_CPUID = 0x8020
P_X_PCI_READ, P_X_PCI_WRITE, P_X_PCI_LIST = 0x8030, 0x8031, 0x8032
P_X_ACPI_LIST, P_X_ACPI_GET = 0x8040, 0x8041
P_X_MEMMAP = 0x8050
P_X_VAR_READ, P_X_VAR_LIST, P_X_VAR_WRITE = 0x8060, 0x8061, 0x8062
P_X_FILE_LIST, P_X_FILE_READ, P_X_FILE_WRITE, P_X_FILE_DELETE = 0x8070, 0x8071, 0x8072, 0x8073
P_X_STATE, P_X_ARGS_GET, P_X_ARGS_SET, P_X_PATCHES, P_X_PATCH_SET = 0x8080, 0x8081, 0x8082, 0x8083, 0x8084
P_X_USBMAP, P_X_DEVTREE, P_X_LOG, P_X_PREV_LOG, P_X_REPORT, P_X_BOOT_LOG = 0x8085, 0x8086, 0x8087, 0x8088, 0x8089, 0x808A
P_X_BOOT, P_X_LOAD_IMAGE = 0x8090, 0x8091
P_X_WDT_INFO, P_X_WDT_SET, P_X_TCO_SET, P_X_REPORT_MODE = 0x80A0, 0x80A1, 0x80A2, 0x80A3
P_X_INFO, P_X_RESULT = 0x80FE, 0x80FF

STATUS = {0: "ok", -1: "unsupported command", -16: "denied (write=0 in \\anathema\\xconsole)",
          -17: "fault (address not accessible)", -18: "invalid argument", -19: "firmware call failed",
          -20: "not available at this stop"}

ANATHEMA_VAR_GUID = "a5b3c1f0-7e2d-4c8a-9b61-3d0e5f2a8c47"


class ConsoleError(RuntimeError):
    pass


class RemoteError(ConsoleError):
    def __init__(self, op, status, retval=0, why=""):
        self.op, self.status, self.retval = op, status, retval
        msg = f"op {op:#x}: {STATUS.get(status, 'error')} ({status})"
        if status == -19:
            msg += f", efi status {retval:#x}"
        if why:
            msg += f": {why}"
        super().__init__(msg)


# ---------------------------------------------------------------- transports

class Transport:
    """A byte pipe with a timeout: a serial device, a unix socket (QEMU's chardev) or tcp host:port."""

    def __init__(self, spec, baud=115200):
        self.spec = spec
        self.sock = None
        self.fd = None
        if spec.startswith("tcp:"):
            host, port = spec[4:].rsplit(":", 1)
            self.sock = socket.create_connection((host, int(port)))
        elif os.path.exists(spec) and not os.path.isfile(spec) and __import__("stat").S_ISSOCK(os.stat(spec).st_mode):
            self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            self.sock.connect(spec)
        else:
            self.fd = os.open(spec, os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK)
            attrs = termios.tcgetattr(self.fd)
            speed = getattr(termios, f"B{baud}", None)
            if speed is None:
                raise ConsoleError(f"baud {baud} not supported by termios")
            attrs[0] = 0                          # iflag
            attrs[1] = 0                          # oflag
            attrs[2] = termios.CS8 | termios.CREAD | termios.CLOCAL
            attrs[3] = 0                          # lflag: raw
            attrs[4] = attrs[5] = speed
            attrs[6][termios.VMIN] = 0
            attrs[6][termios.VTIME] = 0
            termios.tcsetattr(self.fd, termios.TCSANOW, attrs)
            termios.tcflush(self.fd, termios.TCIOFLUSH)

    def fileno(self):
        return self.sock.fileno() if self.sock else self.fd

    def write(self, data):
        if self.sock:
            self.sock.sendall(data)
            return
        view = memoryview(data)
        while view:
            select.select([], [self.fd], [], 1.0)
            try:
                n = os.write(self.fd, view)
            except BlockingIOError:
                continue
            view = view[n:]

    def read(self, n, timeout):
        """Up to n bytes; b'' after `timeout` seconds without any."""
        r, _, _ = select.select([self.fileno()], [], [], timeout)
        if not r:
            return b""
        try:
            d = self.sock.recv(n) if self.sock else os.read(self.fd, n)
        except BlockingIOError:
            return b""
        if not d:
            raise ConsoleError("the other end closed the connection")
        return d

    def close(self):
        if self.sock:
            self.sock.close()
        elif self.fd is not None:
            os.close(self.fd)


# ---------------------------------------------------------------- m1n1 framing (after m1n1 1.9.9 proxy.py)

class UartInterface:
    REQ_NOP = 0x00AA55FF
    REQ_PROXY = 0x01AA55FF
    REQ_MEMREAD = 0x02AA55FF
    REQ_MEMWRITE = 0x03AA55FF
    REQ_BOOT = 0x04AA55FF
    REQ_EVENT = 0x05AA55FF

    ST_OK, ST_BADCMD, ST_INVAL, ST_XFERERR, ST_CSUMERR = 0, -1, -2, -3, -4
    CMD_LEN = 56
    REPLY_LEN = 36
    EVENT_HDR_LEN = 8

    def __init__(self, transport, timeout=5.0, tty=None):
        self.dev = transport
        self.timeout = timeout
        self.tty = tty               # called with console text that is not part of a packet
        self.text = bytearray()      # every such byte, for read_log
        self.boot_msgs = []          # REQ_BOOT messages seen: (reason, code, info)
        self.debug = False

    @staticmethod
    def checksum(data):
        s = 0xDEADBEEF
        for c in data:
            s = (s * 31337 + (c ^ 0x5A)) & 0xFFFFFFFF
        return (s ^ 0xADDEDBAD) & 0xFFFFFFFF

    def readfull(self, size, timeout=None):
        timeout = self.timeout if timeout is None else timeout
        d = b""
        while len(d) < size:
            block = self.dev.read(size - len(d), timeout)
            if not block:
                raise ConsoleError(f"timeout: expected {size} bytes, got {len(d)}")
            d += block
        return d

    def cmd(self, cmd, payload=b""):
        if len(payload) > self.CMD_LEN:
            raise ValueError(f"payload too long ({len(payload)})")
        command = struct.pack("<I", cmd) + payload.ljust(self.CMD_LEN, b"\0")
        command += struct.pack("<I", self.checksum(command))
        self.dev.write(command)

    def unkhandler(self, s):
        self.text += s
        if self.tty:
            self.tty(s)

    def reply(self, cmd, timeout=None):
        """The next reply of type `cmd`; text between packets goes to unkhandler, REQ_BOOT messages are kept.
        `timeout` bounds the whole wait (a line busy with log text must not keep it waiting for ever)."""
        deadline = time.time() + (self.timeout if timeout is None else timeout)
        reply = b""
        while True:
            if time.time() > deadline:
                raise ConsoleError("timeout: no reply")
            timeout = max(0.05, deadline - time.time())
            if not reply or reply[-1] != 255:
                reply = self.readfull(1, timeout)
                if reply != b"\xff":
                    self.unkhandler(reply)
                    continue
            else:
                reply = b"\xff"
            reply += self.readfull(1, timeout)
            if reply != b"\xff\x55":
                self.unkhandler(reply)
                continue
            reply += self.readfull(1, timeout)
            if reply != b"\xff\x55\xaa":
                self.unkhandler(reply)
                continue
            reply += self.readfull(1, timeout)
            cmdin = struct.unpack("<I", reply)[0]
            if cmdin == self.REQ_EVENT:
                reply += self.readfull(self.EVENT_HDR_LEN - 4, timeout)
                data_len, _event = struct.unpack("<HH", reply[4:])
                reply += self.readfull(data_len + 4, timeout)
                reply = b""
                continue
            reply += self.readfull(self.REPLY_LEN - 4, timeout)
            status, data, csum = struct.unpack("<i24sI", reply[4:])
            if csum != self.checksum(reply[:-4]):
                raise ConsoleError("reply checksum error")
            if cmdin == self.REQ_BOOT and cmd != self.REQ_BOOT:
                self.boot_msgs.append(struct.unpack("<IIQ", data[:16]))
                reply = b""
                continue
            if cmdin != cmd:
                raise ConsoleError(f"reply command mismatch: expected {cmd:#010x}, got {cmdin:#010x}")
            if status != self.ST_OK:
                names = {-1: "bad command", -2: "invalid argument", -3: "data transfer failed", -4: "data checksum failed"}
                raise ConsoleError(f"reply error: {names.get(status, status)}")
            return data

    def nop(self):
        self.cmd(self.REQ_NOP, struct.pack("<Q", 0))
        return struct.unpack("<QQQ", self.reply(self.REQ_NOP))[0]

    def proxyreq(self, req):
        self.cmd(self.REQ_PROXY, req)
        return self.reply(self.REQ_PROXY)

    def writemem(self, addr, data):
        self.cmd(self.REQ_MEMWRITE, struct.pack("<QQI", addr, len(data), self.checksum(data)))
        for i in range(0, len(data), 8192):
            self.dev.write(data[i:i + 8192])
        # a slow line: give the reply time for the whole transfer at the current rate
        self.reply(self.REQ_MEMWRITE, timeout=self.timeout + len(data) / 5000)

    def readmem(self, addr, size):
        if size == 0:
            return b""
        self.cmd(self.REQ_MEMREAD, struct.pack("<QQ", addr, size))
        reply = self.reply(self.REQ_MEMREAD)
        csum = struct.unpack("<I", reply[:4])[0]
        data = self.readfull(size, timeout=self.timeout + size / 5000)
        if csum != self.checksum(data):
            raise ConsoleError(f"data checksum error at {addr:#x}")
        return data


# ---------------------------------------------------------------- the loader's console

class XConsole:
    def __init__(self, dev, baud=115200, timeout=5.0, tty=None):
        self.t = Transport(dev, baud)
        self.u = UartInterface(self.t, timeout, tty)
        self.typed = False

    def close(self):
        self.t.close()

    # waking --------------------------------------------------------------

    def wake(self, timeout=120.0, every=0.25):
        """Sends the wake sequence again and again until the loader answers, then waits until it reached a safe
        point. Returns the stop's name. The loader may be anywhere in its work; it stops at its next safe point."""
        end = time.time() + timeout
        seen = bytearray()
        woken = False
        last = 0.0
        while time.time() < end:
            if not woken and time.time() - last >= every:
                self.t.write(WAKE)
                last = time.time()
            d = self.t.read(4096, 0.05)
            if d:
                seen += d
                self.u.unkhandler(d)
            stage = self._find_boot(seen)
            if stage is not None:
                seen = bytearray()
                if stage == CODE_WOKEN:
                    woken = True
                    continue
                self.typed = False
                return STAGES.get(stage, str(stage))
        raise ConsoleError("no answer to the wake sequence" if not woken else "woken, but no stop reached in time")

    def _find_boot(self, buf):
        i = buf.find(b"\xff\x55\xaa\x04")
        while i >= 0 and i + 36 <= len(buf):
            pkt = bytes(buf[i:i + 36])
            if UartInterface.checksum(pkt[:32]) == struct.unpack("<I", pkt[32:])[0]:
                _reason, code = struct.unpack("<II", pkt[8:16])
                del buf[:i + 36]
                return code
            i = buf.find(b"\xff\x55\xaa\x04", i + 1)
        return None

    def wait_stop(self, timeout=300.0):
        """After `cont`: waits for the loader's next stop and returns its name."""
        end = time.time() + timeout
        while self.u.boot_msgs:
            _r, code, _i = self.u.boot_msgs.pop(0)
            if code != CODE_WOKEN:
                return STAGES.get(code, str(code))
        while time.time() < end:
            data = self.u.reply(UartInterface.REQ_BOOT, timeout=max(0.1, end - time.time()))
            code = struct.unpack("<II", data[:8])[1]
            if code != CODE_WOKEN:
                self.typed = False
                return STAGES.get(code, str(code))
        raise ConsoleError("no stop reached in time")

    # proxy calls ---------------------------------------------------------

    def call(self, op, *args, ok=(0,)):
        args = [a & 0xFFFFFFFFFFFFFFFF for a in args] + [0] * (6 - len(args))
        data = self.u.proxyreq(struct.pack("<7Q", op, *args))
        rop, status, retval = struct.unpack("<QqQ", data)
        if rop != op:
            raise ConsoleError(f"reply opcode mismatch: {rop:#x} for {op:#x}")
        if status not in ok:
            why = ""
            if status in (-18, -19):
                try:
                    why = self.result(64 * 1024, quiet=True).decode("utf-8", "replace").strip()
                except ConsoleError:
                    pass
            raise RemoteError(op, status, retval, why)
        return retval

    def result(self, n, quiet=False):
        if n == 0:
            return b""
        addr = self.call(P_X_RESULT)
        return self.u.readmem(addr, n)

    def data(self, op, *args):
        """A command that returns data: its length, then the bytes from the result buffer."""
        return self.result(self.call(op, *args))

    def scratch(self, data):
        """Puts bytes into a buffer of the loader's (always writable) and returns its address."""
        p = self.call(P_MALLOC, max(len(data), 1))
        if p == 0:
            raise ConsoleError("the loader has no memory for a buffer")
        if data:
            self.u.writemem(p, data)
        return p

    def free(self, p):
        self.call(P_FREE, p)

    def with_bytes(self, op, data, *more):
        p = self.scratch(data)
        try:
            return self.call(op, p, len(data), *more)
        finally:
            self.free(p)

    def with_bytes_data(self, op, data, *more):
        p = self.scratch(data)
        try:
            return self.result(self.call(op, p, len(data), *more))
        finally:
            self.free(p)

    # typed console -------------------------------------------------------

    def command(self, line, timeout=30.0):
        """Runs one typed-console line and returns its output (the typed console and the binary protocol share
        the line: packets are understood in typed mode too)."""
        if not self.typed:
            self.t.write(b"\r")
            self._until_prompt(timeout)
            self.typed = True
        self.u.text.clear()
        self.t.write(line.encode() + b"\r")
        out = self._until_prompt(timeout)
        # drop the echo of the line itself
        out = out.replace("\r", "")
        first, _, rest = out.partition("\n")
        return rest if first.strip() == line.strip() else out

    def _until_prompt(self, timeout):
        end = time.time() + timeout
        buf = bytearray()
        while time.time() < end:
            d = self.t.read(65536, 0.1)
            if d:
                buf += d
                self.u.unkhandler(d)
                if buf.endswith(b"xboot> "):
                    return buf[:-7].decode("utf-8", "replace")
        raise ConsoleError("no prompt")

    # the loader's commands -----------------------------------------------

    def info(self):
        v = self.call(P_X_INFO)
        return {"version": v & 0xFF, "write": bool(v >> 8 & 1), "stop": STAGES.get(v >> 16 & 0xFF), "req_size": v >> 32}

    def state(self):
        return self.data(P_X_STATE).decode()

    def args(self):
        return self.data(P_X_ARGS_GET).decode()

    def set_args(self, line):
        self.with_bytes(P_X_ARGS_SET, line.encode())

    def patches(self):
        return self.data(P_X_PATCHES).decode()

    def patch(self, index, on):
        """`index` in the patch list, or the patch's kernel address."""
        if index >= 0xFFFFFF8000000000:
            self.call(P_X_PATCH_SET, (1 << 64) - 1, 1 if on else 0, index)
        else:
            self.call(P_X_PATCH_SET, index, 1 if on else 0)

    def log(self, offset=0):
        d = self.data(P_X_LOG, offset)
        return struct.unpack("<Q", d[:8])[0], d[8:].decode("utf-8", "replace")

    def text_of(self, op):
        return self.data(op).decode("utf-8", "replace")

    def acpi_tables(self):
        d = self.data(P_X_ACPI_LIST)
        out = []
        for i in range(0, len(d), 16):
            sig, ln, addr = struct.unpack("<4sIQ", d[i:i + 16])
            out.append((sig.decode("latin1"), addr, ln))
        return out

    def acpi_table(self, sig, index=0):
        return self.data(P_X_ACPI_GET, struct.unpack("<I", sig.encode().ljust(4)[:4])[0], index)

    def pci_list(self):
        d = self.data(P_X_PCI_LIST, 0)
        out = []
        for i in range(0, len(d), 16):
            sbdf, ident, cls, hdr, msi, msix = struct.unpack("<IIIBBH", d[i:i + 16])
            out.append({"bdf": f"{sbdf >> 8 & 0xff:02x}:{sbdf >> 3 & 0x1f:02x}.{sbdf & 7}", "vendor": ident & 0xFFFF,
                        "device": ident >> 16, "class": cls >> 8, "rev": cls & 0xFF, "header": hdr, "msi": msi, "msix": msix})
        return out

    def memmap(self):
        d = self.data(P_X_MEMMAP)
        return [struct.unpack("<I4xQQQQ", d[i:i + 40]) for i in range(0, len(d), 40)]

    def cpuid(self, leaf, sub=0):
        return struct.unpack("<4I", self.data(P_X_CPUID, leaf, sub))

    def rdmsr(self, msr):
        return self.call(P_X_RDMSR, msr)

    def ls(self, path):
        return self.with_bytes_data(P_X_FILE_LIST, path.encode()).decode()

    def get_file(self, path):
        return self.with_bytes_data(P_X_FILE_READ, path.encode())

    def put_file(self, path, data):
        pp = self.scratch(path.encode())
        dp = self.scratch(data)
        try:
            self.call(P_X_FILE_WRITE, pp, len(path.encode()), dp, len(data))
        finally:
            self.free(pp)
            self.free(dp)

    def rm(self, path):
        self.with_bytes(P_X_FILE_DELETE, path.encode())

    def read_mem(self, addr, size, chunk=0x10000):
        out = bytearray()
        while len(out) < size:
            n = min(chunk, size - len(out))
            out += self.u.readmem(addr + len(out), n)
        return bytes(out)

    def write_mem(self, addr, data):
        for i in range(0, len(data), 0x10000):
            self.u.writemem(addr + i, data[i:i + 0x10000])

    def watchdog(self):
        return self.text_of(P_X_WDT_INFO)

    def load_image(self, data):
        """Uploads an EFI image and starts it (a new loader build without rewriting the stick)."""
        p = self.call(P_MEMALIGN, 0x1000, len(data))
        if p == 0:
            raise ConsoleError("the loader has no memory for the image")
        self.write_mem(p, data)
        self.call(P_X_LOAD_IMAGE, p, len(data))

    def cont(self):
        """Goes on; True when the loader will stop again (at `ready`), False when it boots."""
        return self.call(P_X_BOOT, 1) == 1

    def boot(self):
        self.call(P_X_BOOT, 0)


def hexdump(base, data):
    lines = []
    for i in range(0, len(data), 16):
        chunk = data[i:i + 16]
        hx = " ".join(f"{b:02x}" for b in chunk[:8]) + "  " + " ".join(f"{b:02x}" for b in chunk[8:])
        asc = "".join(chr(b) if 32 <= b < 127 else "." for b in chunk)
        lines.append(f"{base + i:016x}  {hx:<49}  |{asc}|")
    return "\n".join(lines)


# ---------------------------------------------------------------- CLI

def num(s):
    return int(s, 0)


def main(argv=None):
    ap = argparse.ArgumentParser(description="anathema-xboot remote console client",
                                 epilog="commands: wake, term, state, info, args [NEW...], patches, patch N on|off, "
                                        "log, prevlog, report, bootlog, usbmap, watchdog, acpi [SIG [N]], pci, memmap, "
                                        "cpuid LEAF [SUB], rdmsr MSR, md ADDR LEN, dump ADDR LEN FILE, ls PATH, "
                                        "get PATH FILE, put FILE PATH, rm PATH, load FILE.efi, cont, boot, reboot, "
                                        "do 'typed command'. Several commands: separate them with ';'.")
    ap.add_argument("--dev", default=os.environ.get("XCONSOLE_DEV"), help="serial device, unix socket or tcp:host:port")
    ap.add_argument("--baud", type=int, default=115200)
    ap.add_argument("--timeout", type=float, default=10.0)
    ap.add_argument("--no-wake", action="store_true", help="the loader is already stopped (do not send the wake sequence)")
    ap.add_argument("--wake-timeout", type=float, default=120.0)
    ap.add_argument("words", nargs="+")
    a = ap.parse_args(argv)
    if not a.dev:
        ap.error("--dev (or XCONSOLE_DEV) is needed")
    xc = XConsole(a.dev, a.baud, a.timeout, tty=lambda b: None)
    cmds, cur = [], []
    for w in a.words:
        if w == ";":
            cmds.append(cur)
            cur = []
        else:
            cur.append(w)
    cmds.append(cur)
    if not a.no_wake and cmds[0][:1] != ["term"]:
        print(f"stopped at: {xc.wake(a.wake_timeout)}", file=sys.stderr)
    for c in [c for c in cmds if c]:
        run(xc, c, a)
    xc.close()


def run(xc, c, a):
    w, rest = c[0], c[1:]
    if w == "wake":
        print(xc.wake(a.wake_timeout))
    elif w == "term":
        term(xc, a)
    elif w == "state":
        print(xc.state(), end="")
    elif w == "info":
        print(xc.info())
    elif w == "args":
        if rest:
            xc.set_args(" ".join(rest))
        print(xc.args())
    elif w == "patches":
        print(xc.patches(), end="")
    elif w == "patch":
        xc.patch(num(rest[0]), rest[1] == "on")
    elif w in ("prevlog", "report", "bootlog", "usbmap", "watchdog"):
        op = {"prevlog": P_X_PREV_LOG, "report": P_X_REPORT, "bootlog": P_X_BOOT_LOG, "usbmap": P_X_USBMAP,
              "watchdog": P_X_WDT_INFO}[w]
        print(xc.text_of(op), end="")
    elif w == "log":
        print(xc.log(num(rest[0]) if rest else 0)[1], end="")
    elif w == "acpi":
        if rest:
            print(hexdump(0, xc.acpi_table(rest[0], num(rest[1]) if len(rest) > 1 else 0)))
        else:
            for sig, addr, ln in xc.acpi_tables():
                print(f"{sig} {addr:#012x} {ln:7} bytes")
    elif w == "pci":
        for d in xc.pci_list():
            print(f"{d['bdf']} {d['vendor']:04x}:{d['device']:04x} class {d['class']:06x} msi {d['msi'] or '-'} msi-x {d['msix'] or '-'}")
    elif w == "memmap":
        for ty, phys, _virt, pages, attr in xc.memmap():
            print(f"{phys:#014x}-{phys + pages * 4096:#014x} type {ty:2} attr {attr:#x}")
    elif w == "cpuid":
        r = xc.cpuid(num(rest[0]), num(rest[1]) if len(rest) > 1 else 0)
        print(" ".join(f"{v:#010x}" for v in r))
    elif w == "rdmsr":
        print(f"{xc.rdmsr(num(rest[0])):#018x}")
    elif w == "md":
        addr = num(rest[0])
        print(hexdump(addr, xc.read_mem(addr, num(rest[1]) if len(rest) > 1 else 0x100)))
    elif w == "dump":
        data = xc.read_mem(num(rest[0]), num(rest[1]))
        open(rest[2], "wb").write(data)
        print(f"{len(data)} bytes to {rest[2]}")
    elif w == "ls":
        print(xc.ls(rest[0] if rest else "\\"), end="")
    elif w == "get":
        data = xc.get_file(rest[0])
        open(rest[1], "wb").write(data)
        print(f"{len(data)} bytes to {rest[1]}")
    elif w == "put":
        data = open(rest[0], "rb").read()
        xc.put_file(rest[1], data)
        print(f"{len(data)} bytes to {rest[1]}")
    elif w == "rm":
        xc.rm(rest[0])
    elif w == "load":
        xc.load_image(open(rest[0], "rb").read())
        print("image started")
    elif w == "cont":
        if xc.cont():
            print(f"stopped at: {xc.wait_stop()}")
        else:
            print("no stop after this one: booting")
    elif w == "boot":
        xc.boot()
    elif w == "reboot":
        xc.call(P_REBOOT)
    elif w == "do":
        print(xc.command(" ".join(rest)), end="")
    else:
        raise SystemExit(f"unknown command {w}")


def term(xc, a):
    """Wakes the loader and connects this terminal to its typed console (Ctrl-] leaves)."""
    import tty
    print(f"stopped at: {xc.wake(a.wake_timeout)}; Ctrl-] leaves", file=sys.stderr)
    xc.t.write(b"\r")
    fd = sys.stdin.fileno()
    old = termios.tcgetattr(fd)
    tty.setraw(fd)
    try:
        while True:
            r, _, _ = select.select([fd, xc.t.fileno()], [], [])
            if fd in r:
                k = os.read(fd, 64)
                if b"\x1d" in k:
                    break
                xc.t.write(k)
            if xc.t.fileno() in r:
                os.write(sys.stdout.fileno(), xc.t.read(4096, 0))
    finally:
        termios.tcsetattr(fd, termios.TCSADRAIN, old)


if __name__ == "__main__":
    try:
        main()
    except ConsoleError as e:
        raise SystemExit(f"xconsole: {e}")
