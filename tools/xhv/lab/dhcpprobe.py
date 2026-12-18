#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Test helper for netlab.sh: from another machine on the test LAN, send a plain DHCPDISCOVER and a PXE one
(vendor class PXEClient, as any other PXE-booting PC would) with MACs that are not the lab test PC's, and print
every offer and which server sent it. The lab server must answer neither; the router answers the plain one.

    dhcpprobe.py IFACE [SECONDS]
"""

import os
import socket
import struct
import sys
import time


def discover(mac, xid, pxe):
    pkt = struct.pack("!BBBBIHH4s4s4s4s16s64s128s", 1, 1, 6, 0, xid, 0, 0x8000, b"\0" * 4, b"\0" * 4, b"\0" * 4,
                      b"\0" * 4, mac.ljust(16, b"\0"), b"\0" * 64, b"\0" * 128)
    opts = b"\x63\x82\x53\x63" + b"\x35\x01\x01"
    if pxe:
        vc = b"PXEClient:Arch:00007:UNDI:003016"
        opts += bytes([60, len(vc)]) + vc + bytes([93, 2, 0, 7]) + bytes([97, 17, 0]) + os.urandom(16)
    return pkt + opts + b"\xff"


def main():
    iface = sys.argv[1]
    secs = float(sys.argv[2]) if len(sys.argv) > 2 else 8
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    s.setsockopt(socket.SOL_SOCKET, socket.SO_BROADCAST, 1)
    s.setsockopt(socket.SOL_SOCKET, socket.SO_BINDTODEVICE, iface.encode())
    s.bind(("0.0.0.0", 68))
    probes = {0x1111: (b"\x02\x00\x00\x00\x00\x01", False), 0x2222: (b"\x02\x00\x00\x00\x00\x02", True)}
    for xid, (mac, pxe) in probes.items():
        s.sendto(discover(mac, xid, pxe), ("255.255.255.255", 67))
        print(f"sent {'PXE' if pxe else 'plain'} DISCOVER from {mac.hex(':')} xid {xid:#x}", flush=True)
    s.settimeout(0.5)
    end = time.time() + secs
    while time.time() < end:
        try:
            d, src = s.recvfrom(2048)
        except socket.timeout:
            continue
        xid = struct.unpack("!I", d[4:8])[0]
        yi = socket.inet_ntoa(d[16:20])
        opts, i, sid, mtype, vc = d[240:], 0, "?", "?", ""
        while i < len(opts) and opts[i] != 255:
            if opts[i] == 0:
                i += 1
                continue
            t, l = opts[i], opts[i + 1]
            v = opts[i + 2:i + 2 + l]
            if t == 54:
                sid = socket.inet_ntoa(v)
            elif t == 53:
                mtype = v[0]
            elif t == 60:
                vc = v.decode(errors="replace")
            i += 2 + l
        print(f"reply type {mtype} xid {xid:#x} from {src[0]} server-id {sid} yiaddr {yi} vendor {vc!r}", flush=True)


if __name__ == "__main__":
    main()
