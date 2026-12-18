#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""MSR and MMIO tracing of a guest under xhv, printed as the events arrive (m1n1 v1.9.9's EVT_MMIOTRACE layout:
flags with width/write/cpu, pc, addr, data; MSR traces use the same layout with event 0x80 and addr = MSR).

    PYTHONPATH=<m1n1-1.9.9>/proxyclient:<this dir> M1N1DEVICE=<tty> xhv_trace.py --msr 0x1b,0x199 \\
        --mmio 0xfebf0000:0x1000 [--secs 20] [--out trace.txt]

The guest is stopped briefly to set the traces up and again at the end to take them off. Every traced MMIO access
is emulated by the hypervisor (decoding only the faulting instruction), so trace small ranges.
"""

import argparse
import struct
import time

import xboot_proxy

EVT_MMIOTRACE, EVT_MSR = 1, 0x80


def parse(v):
    return int(v, 0)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--msr", default="")
    ap.add_argument("--mmio", action="append", default=[], help="GPA:LEN")
    ap.add_argument("--secs", type=float, default=10)
    ap.add_argument("--out")
    ap.add_argument("--symbols", help="kernel file: print rip as symbol+offset (gdb lookup, no disassembly)")
    a = ap.parse_args()
    msrs = [parse(m) for m in a.msr.split(",") if m]
    mmio = [tuple(parse(x) for x in m.split(":")) for m in a.mmio]
    iface, p, stop = xboot_proxy.connect()
    if stop != "hv":
        raise SystemExit(f"not running under xhv (stop: {stop})")
    for m in msrs:
        p.request(0x8106, m, 1)
    for g, n in mmio:
        pages = p.request(0x8107, g, n, 1)
        print(f"mmio {g:#x}+{n:#x}: {pages} pages traced")
    p.exit(0)
    out = open(a.out, "w") if a.out else None
    dev = iface.dev
    dev.timeout = 0.1
    buf = bytearray()
    end = time.time() + a.secs
    count = 0
    while time.time() < end:
        buf += dev.read(65536)
        while True:
            i = buf.find(b"\xff\x55\xaa\x05")
            if i < 0 or len(buf) < i + 8:
                break
            n, kind = struct.unpack_from("<HH", buf, i + 4)
            if len(buf) < i + 8 + n + 4:
                break
            pkt = bytes(buf[i:i + 8 + n + 4])
            del buf[:i + 8 + n + 4]
            if iface.checksum(pkt[:-4]) != struct.unpack("<I", pkt[-4:])[0] or n < 32:
                continue
            flags, _r, pc, addr, data = struct.unpack_from("<IIQQQ", pkt, 8)
            width = 1 << (flags & 0x1F)
            rw = "W" if flags & 0x20 else "R"
            cpu = (flags >> 16) & 0xFF
            what = "msr " if kind == EVT_MSR else "mmio"
            line = f"{time.time():.3f} cpu{cpu} {what} {rw}{width * 8:<2} {addr:#014x} = {data:#0{width * 2 + 2}x}  rip {pc:#x}"
            print(line, flush=True)
            if out:
                out.write(line + "\n")
            count += 1
        if len(buf) > 1 << 20:
            del buf[:-4096]
    iface, p, stop = xboot_proxy.connect()
    for m in msrs:
        p.request(0x8106, m, 0)
    for g, n in mmio:
        p.request(0x8107, g, n, 0)
    p.exit(0)
    print(f"{count} events in {a.secs:g} s; traces off, guest running")


if __name__ == "__main__":
    main()
