#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Drives xboot with m1n1 v1.9.9's proxyclient: memory read/write, MSR/CPUID, upload-and-run, boot.

    PYTHONPATH=<m1n1-1.9.9>/proxyclient:<this dir> M1N1DEVICE=<tty> xdemo.py [--upload stage1.efi] [--boot]
"""

import argparse
import os
import struct
import time

import xboot_proxy


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--upload", help="EFI image to upload and start (stage0 -> stage1)")
    ap.add_argument("--boot", action="store_true", help="after everything, m1n1 P_EXIT: let the loader boot")
    a = ap.parse_args()

    iface, p, stop = xboot_proxy.connect()
    print(f"woken: stopped at {stop}; {p.x_info()}")
    print("state:", p.x_state().splitlines()[0])

    # m1n1 generic calls on a buffer of the loader's heap
    buf = p.malloc(4096)
    pattern = bytes(range(256)) * 16
    iface.writemem(buf, pattern)
    assert iface.readmem(buf, 4096) == pattern
    p.write32(buf + 0x10, 0xDEADBEEF)
    p.write64(buf + 0x20, 0x0123456789ABCDEF)
    print(f"malloc {buf:#x}: REQ_MEMWRITE/REQ_MEMREAD 4 KiB ok; read32 {p.read32(buf + 0x10):#x} read64 {p.read64(buf + 0x20):#x}")
    p.memset8(buf, 0x5A, 64)
    print("memset8 ->", iface.readmem(buf, 8).hex())
    p.free(buf)
    print(f"rdmsr IA32_TSC {p.rdmsr(0x10):#x}, MTRRcap {p.rdmsr(0xFE):#x}")
    eax, ebx, ecx, edx = p.cpuid(0)
    print("cpuid 0:", struct.pack("<3I", ebx, edx, ecx).decode())
    print("iodev whoami:", p.iodev_whoami())

    if a.upload:
        data = open(a.upload, "rb").read()
        t = time.time()
        p.load_image(data)
        print(f"uploaded and started {os.path.basename(a.upload)} ({len(data)} bytes, {time.time() - t:.1f} s)")
        iface.dev.close()
        time.sleep(1.0)
        iface, p, stop = xboot_proxy.connect()
        print(f"the uploaded loader answers: stopped at {stop}; args: {p.x_args()[:60]}...")
    if a.boot:
        p.exit(0)
        print("P_EXIT sent: the loader boots")


if __name__ == "__main__":
    main()
