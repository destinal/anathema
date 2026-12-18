# SPDX-License-Identifier: MIT
"""m1n1's proxyclient (pinned to v1.9.9, the last MIT release) talking to xboot on an x86 PC.

Nothing in proxyclient is patched. This module is the x86 shim:
  - wake(): xboot's console only takes packets after its 20-byte wake sequence (so line noise cannot stop a boot);
    proxyclient has no notion of it, so we send it on proxyclient's own serial object and wait for the stop.
  - XbootProxy: M1N1Proxy plus xboot's own opcodes (0x8000 range, docs/xconsole.md): port I/O, MSRs, CPUID, PCI,
    ACPI, files, kernel command line, LOAD_IMAGE, BOOT. m1n1's generic opcodes (memory, malloc, gzdec, iodev,
    call, exit, reboot) are used as they are.
  - connect() replaces m1n1.setup: that one assumes an Apple SoC (chip id, ADT boot args, PMU, 1.5 Mbaud).

    PYTHONPATH=<m1n1 v1.9.9>/proxyclient:<this dir> M1N1DEVICE=/dev/ttyUSB0 python -c 'import xboot_proxy as x; ...'
"""

import struct
import time

from m1n1.proxy import M1N1Proxy, UartInterface, START

WAKE = b"~xboot-wake-7e1c9a5~"
CODE_WOKEN = 0x100
STOPS = {1: "start", 2: "ready"}


class XbootProxy(M1N1Proxy):
    P_X_IN8, P_X_IN16, P_X_IN32, P_X_OUT8, P_X_OUT16, P_X_OUT32 = range(0x8000, 0x8006)
    P_X_RDMSR, P_X_WRMSR = 0x8010, 0x8011
    P_X_CPUID = 0x8020
    P_X_PCI_READ, P_X_PCI_WRITE = 0x8030, 0x8031
    P_X_STATE, P_X_ARGS_GET, P_X_ARGS_SET = 0x8080, 0x8081, 0x8082
    P_X_BOOT, P_X_LOAD_IMAGE = 0x8090, 0x8091
    P_X_INFO, P_X_RESULT = 0x80FE, 0x80FF

    def x_result(self, n):
        return self.iface.readmem(self.request(self.P_X_RESULT), n) if n else b""

    def x_info(self):
        v = self.request(self.P_X_INFO)
        return {"version": v & 0xFF, "write": bool(v >> 8 & 1), "stop": STOPS.get(v >> 16 & 0xFF), "req_size": v >> 32}

    def x_state(self):
        return self.x_result(self.request(self.P_X_STATE)).decode()

    def x_args(self):
        return self.x_result(self.request(self.P_X_ARGS_GET)).decode()

    def rdmsr(self, msr):
        return self.request(self.P_X_RDMSR, msr)

    def cpuid(self, leaf, sub=0):
        return struct.unpack("<4I", self.x_result(self.request(self.P_X_CPUID, leaf, sub)))

    def inb(self, port):
        return self.request(self.P_X_IN8, port)

    def load_image(self, data):
        """Uploads an EFI image (m1n1 memalign + REQ_MEMWRITE) and starts it on the same boot volume."""
        p = self.memalign(0x1000, len(data))
        for i in range(0, len(data), 0x10000):
            self.iface.writemem(p + i, data[i:i + 0x10000])
        self.request(self.P_X_LOAD_IMAGE, p, len(data))

    P_X_HV_CTX, P_X_HV_REASON = 0x8100, 0x8101
    P_HV_TRANSLATE = 0xC03

    def hv_ctx(self):
        """The stopped guest's context (xhv_ctx.decode) and its address."""
        import xhv_ctx
        pa = self.request(self.P_X_HV_CTX)
        return xhv_ctx.decode(self.iface.readmem(pa, xhv_ctx.SIZE)), pa

    def translate(self, va):
        """Guest virtual -> guest physical through the stopped guest's page tables (None if not mapped)."""
        pa = self.request(self.P_HV_TRANSLATE, va)
        return None if pa == (1 << 64) - 1 else pa

    def x_boot(self, next_stop=False):
        return self.request(self.P_X_BOOT, 1 if next_stop else 0)


def wake(iface, timeout=60.0):
    """Sends the wake sequence until xboot stops at a safe point; returns the stop's name."""
    dev = iface.dev
    old = dev.timeout
    dev.timeout = 0.05
    end = time.time() + timeout
    buf = bytearray()
    last = 0.0
    woken = False
    try:
        while time.time() < end:
            if not woken and time.time() - last > 0.25:
                dev.write(WAKE)
                last = time.time()
            buf += dev.read(4096)
            i = buf.find(b"\xff\x55\xaa\x04")
            while i >= 0 and i + 36 <= len(buf):
                pkt = bytes(buf[i:i + 36])
                if iface.checksum(pkt[:32]) == struct.unpack("<I", pkt[32:])[0]:
                    reason, code = struct.unpack("<II", pkt[8:16])
                    del buf[:i + 36]
                    if reason == START.BOOT and code == CODE_WOKEN:
                        woken = True
                    elif reason == START.BOOT:
                        return STOPS.get(code, str(code))
                    elif reason == START.HV:
                        # the hypervisor stopped the guest: code = VM exit reason, info = context address
                        info = struct.unpack("<Q", pkt[16:24])[0]
                        iface.hv_stop = (code, info)
                        return "hv"
                    i = buf.find(b"\xff\x55\xaa\x04")
                else:
                    i = buf.find(b"\xff\x55\xaa\x04", i + 1)
    finally:
        dev.timeout = old
    raise TimeoutError("xboot did not answer the wake sequence")


def connect(device=None, timeout=60.0):
    """(iface, proxy, stop): woken and ready for m1n1 proxy calls."""
    iface = UartInterface(device)
    stop = wake(iface, timeout)
    iface.nop()
    return iface, XbootProxy(iface), stop
