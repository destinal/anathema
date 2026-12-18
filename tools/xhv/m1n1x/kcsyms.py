#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""gdb commands that load each kext's symbols at the addresses it has in our kext collection (xkc.bin).

The KC drops kexts' symbol tables but keeps each kext's Mach-O header with its new section addresses, and its
prelink plist names the bundle. For every kext this finds the same binary in a KDK (or in a directory of our own
kext builds) and prints `add-symbol-file BINARY -s SECT ADDR ...` with the KC's section addresses. Headers and load
commands only: nothing is disassembled.

    kcsyms.py XKC.bin --kdk <KDK>/System/Library/Extensions [--own DIR] > kexts.gdb ; gdb ... -x kexts.gdb
"""

import argparse
import os
import plistlib
import re
import struct
import sys

LC_SEGMENT_64 = 0x19


def kc_plist(d):
    i = d.find(b"<key>_PrelinkInfoDictionary</key>")
    if i < 0:
        raise SystemExit("no prelink plist in the KC")
    s = d.rfind(b"<dict>", 0, i)
    e = d.find(b"\0", i)
    raw = d[s:e if e > 0 else len(d)].rstrip()
    if raw.endswith(b"</plist>"):
        raw = raw[:-8]
    # IOKit plists carry size="64" on integers; plistlib does not mind attributes
    return plistlib.loads(b'<?xml version="1.0"?><plist version="1.0">' + raw + b"</plist>")


def kc_base(d):
    # ANAXKC header: magic(8), base_va(8), ... (crates/anathema-kc); the KC image follows at offset 64
    if d[:6] != b"ANAXKC":
        raise SystemExit("not an xkc.bin (ANAXKC header)")
    return struct.unpack_from("<Q", d, 8)[0], 64


def sections(d, off):
    """(name, addr) of every section of the Mach-O header at `off`."""
    magic, _cpu, _sub, _ft, ncmds, _sz, _fl, _r = struct.unpack_from("<8I", d, off)
    if magic != 0xFEEDFACF:
        return []
    out = []
    p = off + 32
    for _ in range(ncmds):
        cmd, cmdsize = struct.unpack_from("<II", d, p)
        if cmd == LC_SEGMENT_64:
            segname = d[p + 8:p + 24].split(b"\0")[0].decode()
            nsects = struct.unpack_from("<I", d, p + 64)[0]
            for i in range(nsects):
                s = p + 72 + i * 80
                sect = d[s:s + 16].split(b"\0")[0].decode()
                seg = d[s + 16:s + 32].split(b"\0")[0].decode()
                addr = struct.unpack_from("<Q", d, s + 32)[0]
                out.append((f"{seg}.{sect}", addr))
            del segname
        p += cmdsize
    return out


def thin_x86(path, cache):
    """gdb (BFD) reads thin Mach-O only and does not know the kext-bundle file type: the x86_64 slice, with the
    header's file type set to MH_BUNDLE (8) instead of MH_KEXT_BUNDLE (11), cached. Symbols and sections unchanged."""
    full = open(path, "rb").read()
    if struct.unpack_from(">I", full, 0)[0] == 0xCAFEBABE:
        n = struct.unpack_from(">I", full, 4)[0]
        for i in range(n):
            cpu, _sub, off, size, _al = struct.unpack_from(">IIIII", full, 8 + i * 20)
            if cpu == 0x01000007:
                full = full[off:off + size]
                break
        else:
            return None
    if struct.unpack_from("<I", full, 0)[0] != 0xFEEDFACF:
        return None
    if struct.unpack_from("<I", full, 12)[0] == 11:
        full = full[:12] + struct.pack("<I", 8) + full[16:]
    os.makedirs(cache, exist_ok=True)
    out = os.path.join(cache, os.path.basename(path) + ".x86_64")
    if not os.path.exists(out):
        open(out, "wb").write(full)
    return out


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("kc")
    ap.add_argument("--kdk", required=True, help="KDK System/Library/Extensions")
    ap.add_argument("--own", action="append", default=[], help="directories with our own kext builds")
    ap.add_argument("--cache", default=os.path.expanduser("~/.cache/xhv-kcsyms"), help="thin x86_64 copies of KDK kexts")
    a = ap.parse_args()
    d = open(a.kc, "rb").read()
    base, hdr = kc_base(d)
    info = kc_plist(d).get("_PrelinkInfoDictionary", [])
    found = missing = 0
    for k in info:
        load = k.get("_PrelinkExecutableLoadAddr")
        rel = k.get("_PrelinkExecutableRelativePath")
        bundle = k.get("_PrelinkBundlePath", "")
        if not load or not rel:
            continue
        name = os.path.basename(bundle)
        cands = [os.path.join(a.kdk, name, rel)] + [os.path.join(o, name, rel) for o in a.own]
        # KDK kexts can sit in PlugIns of another kext
        if "/PlugIns/" in bundle:
            cands.append(os.path.join(a.kdk, bundle.split("/Extensions/", 1)[-1], rel))
        path = next((c for c in cands if os.path.exists(c)), None)
        if path:
            path = thin_x86(path, a.cache)
        off = load - base + hdr
        secs = sections(d, off) if 0 <= off < len(d) else []
        if not path or not secs:
            missing += 1
            print(f"# {k.get('CFBundleIdentifier')}: {'no binary' if not path else 'no header in the KC'}")
            continue
        args = " ".join(f"-s {n} {addr:#x}" for n, addr in secs if n == "__TEXT_EXEC.__text" or not n.startswith("__TEXT_EXEC"))
        text = next((addr for n, addr in secs if n == "__TEXT_EXEC.__text"), secs[0][1])
        print(f"add-symbol-file {path} {text:#x} {args}")
        found += 1
    print(f"# {found} kexts mapped, {missing} without symbols", file=sys.stderr)


if __name__ == "__main__":
    main()
