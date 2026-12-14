#!/usr/bin/env python3
"""kdp.py: a small KDP (Apple's kernel debugging protocol, UDP) client, for a macOS 27 kernel that is stopped in its
debugger. lldb's kdp-remote is the usual client; on Linux (lldb 23.1.5) it never sends a packet, so this one exists.

usage: kdp.py [--host H] [--port P] [--wait S] [--kernel KERNEL] COMMAND...
  info                 protocol version, cpus, kernel version string, largest read
  read ADDR|SYM LEN    hexdump LEN bytes of kernel memory (a symbol name is looked up in --kernel with llvm-nm)
  str ADDR|SYM         a NUL-terminated string
  regs [CPU]           x86_64 thread state of a cpu (default 0)
  stay                 end without disconnecting (the kernel keeps waiting for a debugger)
Commands run in one session in the order given; the session ends with a disconnect, which lets the kernel run on
(a panicked kernel waits for the next connection instead).

Protocol: xnu osfmk/kdp/kdp_protocol.h. Every packet starts with an 8-byte header (request:7, is_reply:1, seq,
len, key), little-endian on x86. The kernel listens on UDP 41139 only while it is in the debugger, and sends replies
and exception notes to the ports named in the CONNECT request, at the address the request came from. In QEMU with
user networking: hostfwd=udp:127.0.0.1:41139-:41139, and the replies come back through that forward.
"""
import argparse, socket, struct, subprocess, sys, time

CONNECT, DISCONNECT, HOSTINFO, VERSION, MAXBYTES = 0, 1, 2, 3, 4
READREGS, EXCEPTION, READMEM64, KERNELVERSION = 7, 13, 20, 24
ERRORS = {0: "ok", 1: "already connected", 2: "bad byte count", 3: "bad register flavor", 4: "bad access"}
X86_THREAD_STATE64 = 4
REGS = "rax rbx rcx rdx rdi rsi rbp rsp r8 r9 r10 r11 r12 r13 r14 r15 rip rflags cs fs gs".split()


class KDP:
    def __init__(self, host, port, timeout=2.0):
        self.dst = (host, port)
        self.s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.s.bind(("0.0.0.0", 0))
        self.local_port = self.s.getsockname()[1]
        self.s.settimeout(timeout)
        self.seq, self.key = 0, 0x4b445021

    def _hdr(self, req, length, reply=False, seq=None):
        return struct.pack("<BBHI", req | (0x80 if reply else 0), self.seq if seq is None else seq, length, self.key)

    def request(self, req, body=b"", tries=5):
        pkt = self._hdr(req, 8 + len(body)) + body
        for _ in range(tries):
            self.s.sendto(pkt, self.dst)
            deadline = time.time() + self.s.gettimeout()
            while time.time() < deadline:
                try:
                    data, src = self.s.recvfrom(2048)
                except socket.timeout:
                    break
                if len(data) < 8:
                    continue
                r, seq, length, key = struct.unpack_from("<BBHI", data)
                if not r & 0x80:
                    # a note from the kernel (KDP_EXCEPTION after it stops): acknowledge it, as lldb does
                    if r & 0x7F == EXCEPTION:
                        self.s.sendto(self._hdr(EXCEPTION, 8, reply=True, seq=seq), src)
                    continue
                if r & 0x7F == req and seq == self.seq:
                    self.seq = (self.seq + 1) & 0xFF
                    return data[8:length]
        raise TimeoutError("no reply to request %d" % req)

    def connect(self, wait):
        # the two reply ports go in network byte order (the kernel puts them in its UDP header as they are)
        body = struct.pack(">HH", self.local_port, self.local_port) + b"greetings\0"
        end = time.time() + wait
        while True:
            try:
                err = struct.unpack_from("<I", self.request(CONNECT, body, tries=1))[0]
                if err:
                    raise RuntimeError("connect: " + ERRORS.get(err, str(err)))
                return
            except TimeoutError:
                if time.time() > end:
                    raise TimeoutError("no kernel answered on %s:%d (is it stopped in the debugger?)" % self.dst)

    def disconnect(self):
        self.request(DISCONNECT, tries=2)

    def read(self, addr, n):
        out = b""
        while n > 0:
            k = min(n, 1024)
            d = self.request(READMEM64, struct.pack("<QI", addr, k))
            err = struct.unpack_from("<I", d)[0]
            if err:
                raise RuntimeError("read %#x: %s" % (addr, ERRORS.get(err, str(err))))
            out += d[4:4 + k]
            addr, n = addr + k, n - k
        return out


def symbols(kernel, names):
    want = {n if n.startswith("_") else "_" + n: n for n in names}
    out = subprocess.run(["llvm-nm", "--defined-only", kernel], capture_output=True, text=True).stdout
    found = {}
    for line in out.splitlines():
        p = line.split()
        if len(p) == 3 and p[2] in want:
            found[want[p[2]]] = int(p[0], 16)
    return found


def hexdump(addr, data):
    for i in range(0, len(data), 16):
        b = data[i:i + 16]
        print("%016x  %-48s %s" % (addr + i, " ".join("%02x" % c for c in b),
                                   "".join(chr(c) if 32 <= c < 127 else "." for c in b)))


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--host", default="127.0.0.1")
    ap.add_argument("--port", type=int, default=41139)
    ap.add_argument("--wait", type=float, default=30, help="seconds to keep trying to connect")
    ap.add_argument("--kernel", help="the KDK kernel, for symbol names")
    ap.add_argument("cmd", nargs="+")
    a = ap.parse_args()

    names = [w for w in a.cmd if not w[0].isdigit() and w not in ("info", "read", "str", "regs", "stay")]
    syms = symbols(a.kernel, names) if a.kernel and names else {}

    def addr(w):
        if w[0].isdigit():
            return int(w, 0)
        if w not in syms:
            sys.exit("unknown symbol %s (give --kernel)" % w)
        return syms[w]

    k = KDP(a.host, a.port)
    k.connect(a.wait)
    print("connected to %s:%d (replies to local port %d)" % (a.host, a.port, k.local_port))
    stay, c = False, a.cmd
    i = 0
    while i < len(c):
        w = c[i]
        if w == "info":
            v, feat = struct.unpack_from("<II", k.request(VERSION))
            mask, ctype, sub = struct.unpack_from("<III", k.request(HOSTINFO))
            maxb = struct.unpack_from("<I", k.request(MAXBYTES))[0]
            kv = k.request(KERNELVERSION).split(b"\0")[0].decode(errors="replace")
            print("kdp version %d, features %#x, cpus mask %#x, cpu type %#x/%#x, max read %d" % (v, feat, mask, ctype, sub, maxb))
            print("kernel: " + kv)
        elif w == "read":
            ad, n = addr(c[i + 1]), int(c[i + 2], 0)
            hexdump(ad, k.read(ad, n))
            i += 2
        elif w == "str":
            ad = addr(c[i + 1])
            print(k.read(ad, 256).split(b"\0")[0].decode(errors="replace"))
            i += 1
        elif w == "regs":
            cpu = 0
            if i + 1 < len(c) and c[i + 1].isdigit():
                cpu, i = int(c[i + 1]), i + 1
            d = k.request(READREGS, struct.pack("<II", cpu, X86_THREAD_STATE64))
            err = struct.unpack_from("<I", d)[0]
            if err:
                raise RuntimeError("regs: " + ERRORS.get(err, str(err)))
            vals = struct.unpack_from("<%dQ" % len(REGS), d, 4)
            for j in range(0, len(REGS), 4):
                print("  ".join("%-6s %016x" % (REGS[x], vals[x]) for x in range(j, min(j + 4, len(REGS)))))
        elif w == "stay":
            stay = True
        else:
            sys.exit("unknown command " + w)
        i += 1
    if not stay:
        k.disconnect()
        print("disconnected")


if __name__ == "__main__":
    main()
