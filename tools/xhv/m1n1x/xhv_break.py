#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Stops a guest running under xhv, shows where every CPU was, and lets it go on (m1n1 P_EXIT), unless --hold.

    PYTHONPATH=<m1n1-1.9.9>/proxyclient:<this dir> M1N1DEVICE=<tty> xhv_break.py [--cpus 4] [--hold]
"""

import argparse
import time

import xboot_proxy
import xhv_ctx


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--cpus", type=int, default=2, help="how many per-CPU contexts to show")
    ap.add_argument("--hold", action="store_true", help="leave the guest stopped")
    a = ap.parse_args()
    t = time.time()
    iface, p, stop = xboot_proxy.connect()
    if stop != "hv":
        raise SystemExit(f"not stopped by the hypervisor (stop: {stop})")
    code, info = iface.hv_stop
    print(f"stopped in {time.time() - t:.2f} s: REQ_BOOT START_HV, exit reason {code}, context {info:#x}")
    for cpu in range(a.cpus):
        b = iface.readmem(p.request(p.P_X_HV_CTX, cpu + 1), xhv_ctx.SIZE)
        if b[:8] != b"XHVCTX01":
            print(f"cpu {cpu}: no context (not parked)")
            continue
        c = xhv_ctx.decode(b)
        pa = p.translate(c["rip"]) if cpu == 0 else None
        print(f"cpu {c['cpu']}: rip {c['rip']:#x} rsp {c['rsp']:#x} cr3 {c['cr3']:#x} rflags {c['rflags']:#x} ({c['why']})"
              + (f" -> rip pa {pa:#x}" if pa is not None else ""))
    if not a.hold:
        p.exit(0)
        print("P_EXIT: guest running again")


if __name__ == "__main__":
    main()
