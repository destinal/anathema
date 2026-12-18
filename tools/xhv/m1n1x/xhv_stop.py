#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""After xhv stopped a guest (triple fault, reset attempt, unexpected exit): connects with m1n1 v1.9.9's proxyclient,
prints the context, the kernel's panic buffer and the end of its log from xboot's log area, and optionally resets.

    PYTHONPATH=<m1n1-1.9.9>/proxyclient:<this dir> M1N1DEVICE=<tty> xhv_stop.py [--log 4000] [--reboot]
"""

import argparse

import xboot_proxy
import xhv_ctx


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--log", type=int, default=3000, help="bytes of the kernel log ring to show")
    ap.add_argument("--reboot", action="store_true")
    a = ap.parse_args()
    iface, p, stop = xboot_proxy.connect()
    if stop != "hv":
        raise SystemExit(f"the loader is at its {stop} stop, not a stopped guest")
    code, info = iface.hv_stop
    print(f"REQ_BOOT START_HV: exit reason {code:#x}, context at {info:#x}")
    c, _ = p.hv_ctx()
    print(xhv_ctx.text(c))
    rip_pa = p.translate(c["rip"])
    print(f"rip {c['rip']:#x} -> guest physical {rip_pa if rip_pa is None else hex(rip_pa)}")
    pa, hdr, ring, panic, serial = c["log_area"]
    pbuf = iface.readmem(pa + hdr + ring, panic).split(b"\0")[0]
    print(f"--- panic buffer ({len(pbuf)} bytes) ---")
    print(pbuf.decode(errors="replace")[-4000:])
    kp = iface.readmem(pa + hdr + ring + panic, serial)
    kp = kp.replace(b"\0", b"")
    print(f"--- end of the kprintf ring ({len(kp)} bytes non-zero) ---")
    print(kp[-a.log:].decode(errors="replace"))
    if a.reboot:
        p.reboot()  # m1n1's own call: P_REBOOT without waiting for a reply (the machine is gone)
        print("P_REBOOT sent")


if __name__ == "__main__":
    main()
