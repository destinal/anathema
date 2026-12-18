#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""What the CPUs really run at, measured by the hypervisor under a live macOS (the Dell's slowness question):
effective clock per CPU from APERF/MPERF over a window, time in C0, the P-state asked for (IA32_PERF_CTL) and the
one in effect (IA32_PERF_STATUS), turbo and EIST switches, package power from RAPL, temperature.

    PYTHONPATH=<m1n1-1.9.9>/proxyclient:<this dir> M1N1DEVICE=<tty> xhv_freq.py [--secs 10] [--cpus 4]

The guest is stopped twice for a few tens of milliseconds (start and end of the window) and runs in between.
"""

import argparse
import struct
import time

import xboot_proxy

BUS_MHZ = 100  # Sandy Bridge and later


def msrs(p, iface):
    n = p.request(0x8105)
    b = iface.readmem(p.request(p.P_X_RESULT), n)
    return {m: (None if v == (1 << 64) - 1 else v) for m, v in struct.iter_unpack("<QQ", b)}


def slots(p, iface, cpus, rebase=False):
    pa = p.request(0x8104, 1 if rebase else 0)
    out = []
    for c in range(cpus):
        f = struct.unpack("<12Q", iface.readmem(pa + c * 128, 96))
        out.append({"base": f[0:3], "last": f[3:6], "perf_status": f[6], "perf_ctl": f[7], "therm": f[8],
                    "samples": f[9], "flags": f[10]})
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--secs", type=float, default=10)
    ap.add_argument("--cpus", type=int, default=2)
    a = ap.parse_args()
    iface, p, stop = xboot_proxy.connect()
    if stop != "hv":
        raise SystemExit(f"not running under xhv (stop: {stop})")
    m = msrs(p, iface)
    e1 = m.get(0x611)
    slots(p, iface, a.cpus, rebase=True)
    t0 = time.time()
    p.exit(0)
    time.sleep(a.secs)
    iface, p, stop = xboot_proxy.connect()
    dt = time.time() - t0
    m2 = msrs(p, iface)
    s = slots(p, iface, a.cpus)
    p.exit(0)

    def ratio(v, sh=8):
        return None if v is None else (v >> sh) & 0xFF

    pi = m.get(0xCE)
    nonturbo = ratio(pi)
    print(f"max non-turbo ratio {nonturbo} ({(nonturbo or 0) * BUS_MHZ} MHz), max efficiency ratio "
          f"{None if pi is None else (pi >> 40) & 0xFF}" if pi is not None else "MSR_PLATFORM_INFO: not readable")
    me = m.get(0x1A0)
    if me is not None:
        print(f"IA32_MISC_ENABLE {me:#x}: EIST {'on' if me >> 16 & 1 else 'OFF'}, turbo {'DISABLED' if me >> 38 & 1 else 'allowed'}")
    tr = m.get(0x1AD)
    if tr is not None:
        print("turbo ratio limits (1..4 cores active): " + " ".join(f"{(tr >> (8 * i)) & 0xFF}" for i in range(4)))
    if m.get(0xE2) is not None:
        print(f"MSR_PKG_CST_CONFIG_CONTROL {m[0xE2]:#x} (package C-state limit {m[0xE2] & 7}), POWER_CTL "
              f"{m.get(0x1FC) or 0:#x} (C1E {'on' if (m.get(0x1FC) or 0) >> 1 & 1 else 'off'})")
    if m.get(0x770) is not None:
        print(f"HWP: PM_ENABLE {m[0x770]:#x} caps {m.get(0x771) or 0:#x} request {m.get(0x774) or 0:#x}")
    else:
        print("HWP: not present (Haswell has none; P-states are IA32_PERF_CTL's job)")
    tj = ratio(m.get(0x1A2), 16)
    for c, x in enumerate(s):
        dtsc = x["last"][0] - x["base"][0]
        if x["flags"] & 1 and x["last"][2] > x["base"][2] and dtsc:
            da, dm = x["last"][1] - x["base"][1], x["last"][2] - x["base"][2]
            eff = da / dm * (nonturbo or 0) * BUS_MHZ
            c0 = dm / dtsc * 100
            clock = f"effective {eff:.0f} MHz while running, C0 {c0:.1f}% of the time"
        else:
            clock = "APERF/MPERF not readable"
        st, ctl = ratio(x["perf_status"]), ratio(x["perf_ctl"])
        temp = None if tj is None or x["therm"] == 0 else tj - ((x["therm"] >> 16) & 0x7F)
        print(f"cpu {c}: {clock}; PERF_STATUS ratio {st} ({(st or 0) * BUS_MHZ} MHz), PERF_CTL asks {ctl}"
              f"{' (turbo disengaged)' if x['perf_ctl'] >> 32 & 1 else ''}; {x['samples']} samples"
              + (f"; {temp} C" if temp is not None else ""))
    u, e2 = m.get(0x606), m2.get(0x611)
    if u is not None and e1 is not None and e2 is not None:
        joules = ((e2 - e1) & 0xFFFFFFFF) / (1 << ((u >> 8) & 0x1F))
        print(f"package power {joules / dt:.1f} W over {dt:.1f} s (RAPL)")
    else:
        print("RAPL: not readable")


if __name__ == "__main__":
    main()
