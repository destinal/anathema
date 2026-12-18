#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""GDB remote server for a guest running under xhv, on this PC (the m1n1 way: the target only has primitives,
the GDB protocol lives on the host). The structure follows m1n1 v1.9.9's proxyclient hv/gdbserver (MIT); the
register set and the primitives are x86's and xhv's.

    PYTHONPATH=<m1n1-1.9.9>/proxyclient:<this dir> M1N1DEVICE=<tty> xhv_gdb.py [--port 1234] [--cpus 2]
    gdb <KDK kernel> -ex 'target remote :1234'

Threads are CPUs (thread n = cpu n-1). Breakpoints (Z0/Z1) and watchpoints (Z2-Z4) use the 4 debug registers;
memory goes through the stopped CPU's page tables (P_HV_TRANSLATE). Ctrl-C in gdb sends the wake sequence, which
stops the guest at the next preemption-timer exit. Only symbols, registers, memory and backtraces: do not use gdb's
disassembler on Apple code (x/i, disassemble).
"""

import argparse
import socket
import struct
import threading
import time

import xboot_proxy
import xhv_ctx

GPR_GDB = ["rax", "rbx", "rcx", "rdx", "rsi", "rdi", "rbp", "rsp", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15"]
SEG = ["cs", "ss", "ds", "es", "fs", "gs"]
CTX_GPR_OFF = 48  # struct Ctx: gpr[16] in CPU register-number order, then rip, rflags
CTX_RIP_OFF = 176
CTX_RFLAGS_OFF = 184
G_LEN = 16 * 8 + 8 + 4 + 6 * 4 + 8 * 10 + 8 * 4 + 16 * 16 + 4

TARGET_XML = """<?xml version="1.0"?>
<!DOCTYPE target SYSTEM "gdb-target.dtd">
<target version="1.0">
<architecture>i386:x86-64</architecture>
<feature name="org.gnu.gdb.i386.core">
""" + "".join(f'<reg name="{n}" bitsize="64" type="{"data_ptr" if n in ("rbp", "rsp") else "int64"}"/>\n' for n in GPR_GDB) + \
"""<reg name="rip" bitsize="64" type="code_ptr"/>
<reg name="eflags" bitsize="32" type="int32"/>
""" + "".join(f'<reg name="{n}" bitsize="32" type="int32"/>\n' for n in SEG) + \
"".join(f'<reg name="st{i}" bitsize="80" type="i387_ext"/>\n' for i in range(8)) + \
"".join(f'<reg name="{n}" bitsize="32" type="int" group="float"/>\n' for n in ("fctrl", "fstat", "ftag", "fiseg", "fioff", "foseg", "fooff", "fop")) + \
"""</feature>
<feature name="org.gnu.gdb.i386.sse">
""" + "".join(f'<reg name="xmm{i}" bitsize="128" type="uint128"/>\n' for i in range(16)) + \
"""<reg name="mxcsr" bitsize="32" type="int" group="vector"/>
</feature>
</target>
"""


class Target:
    def __init__(self, iface, p, cpus):
        self.iface, self.p, self.cpus = iface, p, cpus
        self.lock = threading.Lock()
        self.hw = {}  # slot -> (addr, kind, len)
        self.stop_cpu = 0
        self.reason = None
        self.running = False

    def ctx_pa(self, cpu):
        return self.p.request(self.p.P_X_HV_CTX, cpu + 1)

    def ctx(self, cpu):
        b = self.iface.readmem(self.ctx_pa(cpu), xhv_ctx.SIZE)
        return xhv_ctx.decode(b) if b[:8] == b"XHVCTX01" else None

    def set_reg(self, cpu, name, value):
        pa = self.ctx_pa(cpu)
        if name == "rip":
            off = CTX_RIP_OFF
        elif name == "eflags":
            off = CTX_RFLAGS_OFF
        else:
            off = CTX_GPR_OFF + 8 * xhv_ctx.GPR.index(name)
        self.iface.writemem(pa + off, struct.pack("<Q", value & (1 << 64) - 1))

    def read_va(self, va, n):
        out = b""
        while n > 0:
            take = min(n, 0x1000 - (va & 0xFFF))
            pa = self.p.translate(va)
            if pa is None:
                return out if out else None
            out += self.iface.readmem(pa, take)
            va, n = va + take, n - take
        return out

    def write_va(self, va, data):
        while data:
            take = min(len(data), 0x1000 - (va & 0xFFF))
            pa = self.p.translate(va)
            if pa is None:
                return False
            self.iface.writemem(pa, data[:take])
            va, data = va + take, data[take:]
        return True

    def which_stopped(self):
        """The CPU that stopped for its own reason (breakpoint, step) wins over parked ones."""
        best = 0
        for c in range(self.cpus):
            x = self.ctx(c)
            if x and not x["why"].startswith("parked"):
                return c
        return best

    def resume(self, step_cpu=None):
        if step_cpu is not None:
            self.p.request(0x8102, step_cpu)
        self.p.exit(0)
        self.running = True

    def wait_stop(self, interrupted):
        """Waits for the next REQ_BOOT START_HV; `interrupted()` true sends the wake sequence (Ctrl-C)."""
        dev = self.iface.dev
        old = dev.timeout
        dev.timeout = 0.1
        buf = bytearray()
        sent = 0.0
        try:
            while True:
                if interrupted() and time.time() - sent > 0.25:
                    dev.write(xboot_proxy.WAKE)
                    sent = time.time()
                buf += dev.read(4096)
                i = buf.find(b"\xff\x55\xaa\x04")
                while i >= 0 and i + 36 <= len(buf):
                    pkt = bytes(buf[i:i + 36])
                    if self.iface.checksum(pkt[:32]) == struct.unpack("<I", pkt[32:])[0]:
                        reason, code = struct.unpack("<II", pkt[8:16])
                        del buf[:i + 36]
                        if reason == xboot_proxy.START.HV:
                            self.reason = code
                            self.running = False
                            return code
                        i = buf.find(b"\xff\x55\xaa\x04")
                    else:
                        i = buf.find(b"\xff\x55\xaa\x04", i + 1)
                if len(buf) > 65536:
                    del buf[:-64]
        finally:
            dev.timeout = old

    def set_hw(self, slot, addr, kind, length):
        self.p.request(0x8103, slot, addr, kind, length)
        if kind:
            self.hw[slot] = (addr, kind, length)
        else:
            self.hw.pop(slot, None)


def checksum(b):
    return sum(b) & 0xFF


class Server:
    def __init__(self, t, port):
        self.t = t
        self.port = port
        self.hg = 0
        self.hc = 0
        self.interrupt = threading.Event()

    def send(self, conn, data):
        if isinstance(data, str):
            data = data.encode()
        # gdb's +/- acknowledgements are read (and dropped) by the reader thread
        conn.sendall(b"$" + data + b"#" + b"%02x" % checksum(data))

    def stop_reply(self):
        c = self.t.which_stopped()
        self.hg = self.hc = c
        sig = "02" if self.t.reason == 52 else "05"
        return f"T{sig}thread:{c + 1:x};"

    def regs(self, cpu):
        c = self.t.ctx(cpu)
        b = b"".join(struct.pack("<Q", c[n]) for n in GPR_GDB)
        b += struct.pack("<QI", c["rip"], c["rflags"] & 0xFFFFFFFF)
        b += b"".join(struct.pack("<I", c[n]["sel"]) for n in SEG)
        b += b"\0" * (G_LEN - len(b))
        return b.hex()

    def handle(self, conn, d):
        t = self.t
        if d == "?":
            return self.stop_reply()
        if d.startswith("qSupported"):
            return "PacketSize=4000;qXfer:features:read+;swbreak-;hwbreak+"
        if d.startswith("qXfer:features:read:target.xml:"):
            off, length = (int(x, 16) for x in d.split(":")[4].split(","))
            chunk = TARGET_XML[off:off + length]
            return ("l" if off + length >= len(TARGET_XML) else "m") + chunk
        if d == "qAttached":
            return "1"
        if d == "qC":
            return f"QC{self.hg + 1:x}"
        if d == "qfThreadInfo":
            return "m" + ",".join(f"{c + 1:x}" for c in range(t.cpus))
        if d == "qsThreadInfo":
            return "l"
        if d.startswith("T"):
            return "OK" if 1 <= int(d[1:], 16) <= t.cpus else "E01"
        if d.startswith("H"):
            n = int(d[2:], 16) if d[2:] not in ("", "-1", "0") else self.hg + 1
            if d[1] == "g":
                self.hg = n - 1
            else:
                self.hc = n - 1
            return "OK"
        if d == "g":
            return self.regs(self.hg)
        if d.startswith("P"):
            n, v = d[1:].split("=")
            n, v = int(n, 16), int.from_bytes(bytes.fromhex(v), "little")
            names = GPR_GDB + ["rip", "eflags"]
            if n < len(names):
                t.set_reg(self.hg, names[n], v)
            return "OK"
        if d.startswith("G"):
            b = bytes.fromhex(d[1:])
            for i, n in enumerate(GPR_GDB):
                t.set_reg(self.hg, n, struct.unpack_from("<Q", b, i * 8)[0])
            t.set_reg(self.hg, "rip", struct.unpack_from("<Q", b, 128)[0])
            t.set_reg(self.hg, "eflags", struct.unpack_from("<I", b, 136)[0])
            return "OK"
        if d.startswith("m"):
            a, n = (int(x, 16) for x in d[1:].split(","))
            data = t.read_va(a, n)
            return data.hex() if data else "E14"
        if d.startswith("M"):
            head, hexdata = d[1:].split(":")
            a = int(head.split(",")[0], 16)
            return "OK" if t.write_va(a, bytes.fromhex(hexdata)) else "E14"
        if d[0] in "Zz":
            kind, addr, length = d[1:].split(",")[:3]
            addr, length = int(addr, 16), int(length, 16)
            hwkind = {"0": 1, "1": 1, "2": 2, "3": 3, "4": 3}[kind]
            if d[0] == "Z":
                free = [s for s in range(4) if s not in t.hw]
                if not free:
                    return "E28"
                t.set_hw(free[0], addr, hwkind, length if hwkind != 1 else 1)
            else:
                for s, (a, k, _l) in list(t.hw.items()):
                    if a == addr and k == hwkind:
                        t.set_hw(s, 0, 0, 0)
            return "OK"
        if d[0] in "cs" or d.startswith("vCont;c") or d.startswith("vCont;s"):
            step = self.hc if d[0] == "s" or d.startswith("vCont;s") else None
            self.interrupt.clear()
            t.resume(step)
            t.wait_stop(self.interrupt.is_set)
            return self.stop_reply()
        if d == "vCont?":
            return "vCont;c;s"
        if d in ("D", "k"):
            t.resume()
            return "OK"
        return ""

    def reader(self, conn, q):
        # gdb's Ctrl-C (0x03) can arrive while we wait for the guest
        buf = b""
        while True:
            try:
                b = conn.recv(4096)
            except OSError:
                return
            if not b:
                q.append(None)
                return
            for ch in b:
                if ch == 3:
                    self.interrupt.set()
                elif ch in b"+-" and not buf:
                    continue
                else:
                    buf += bytes([ch])
            while True:
                s = buf.find(b"$")
                e = buf.find(b"#", s + 1)
                if s < 0 or e < 0 or len(buf) < e + 3:
                    break
                q.append(buf[s + 1:e].decode(errors="replace"))
                buf = buf[e + 3:]

    def run(self):
        srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        srv.bind(("127.0.0.1", self.port))
        srv.listen(1)
        print(f"xhv_gdb: listening on 127.0.0.1:{self.port}", flush=True)
        while True:
            conn, _ = srv.accept()
            if self.t.running:
                # a new gdb session on a running guest: stop it first
                self.t.wait_stop(lambda: True)
            q = []
            threading.Thread(target=self.reader, args=(conn, q), daemon=True).start()
            while True:
                while not q:
                    time.sleep(0.005)
                d = q.pop(0)
                if d is None:
                    break
                conn.sendall(b"+")
                try:
                    reply = self.handle(conn, d)
                except Exception as e:  # keep the session alive, tell gdb
                    print(f"xhv_gdb: {d[:40]}: {e}", flush=True)
                    reply = "E01"
                self.send(conn, reply)
                if d in ("D", "k"):
                    break
            conn.close()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--port", type=int, default=1234)
    ap.add_argument("--cpus", type=int, default=2)
    a = ap.parse_args()
    iface, p, stop = xboot_proxy.connect()
    if stop != "hv":
        raise SystemExit(f"not stopped by the hypervisor (stop: {stop})")
    iface.tty_enable = False
    t = Target(iface, p, a.cpus)
    t.reason = iface.hv_stop[0]
    Server(t, a.port).run()


if __name__ == "__main__":
    main()
