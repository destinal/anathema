#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
#
# QEMU checks of the console's listening rules, against a machine that is booting right now:
#
#   noise:   COM1 and the USB serial adapter get line noise, a serial mouse, a 3D printer's and an Arduino's chatter
#            and near misses of the wake sequence for the whole loader phase. Passes when the boot goes through
#            (COM1 shows the hand-over to the kernel), nothing woke the loader, and the adapter got not one byte
#            before boot services ended.
#   usbwake: wakes the loader on the USB adapter, runs a few commands there and boots.
#
#   qemu_listen.py noise|usbwake --serial RUN/serial.sock --usb USBSOCK --log RUN/serial.log
#
# The USB adapter is QEMU's usb-serial (an FTDI FT232) on a chardev socket: QEMU plugs it in when a client connects.

import argparse
import os
import random
import socket
import sys
import time

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
import xconsole  # noqa: E402

HANDOVER = b"anathema-xboot: exiting boot services"


def connect(path, wait=60):
    end = time.time() + wait
    while True:
        try:
            s = socket.socket(socket.AF_UNIX)
            s.connect(path)
            s.setblocking(False)
            return s
        except OSError:
            if time.time() > end:
                raise
            time.sleep(0.05)


def chatter(rng):
    """One burst of something that is not our client."""
    kind = rng.randrange(6)
    if kind == 0:
        return bytes(rng.randrange(256) for _ in range(rng.randrange(1, 200)))
    if kind == 1:  # Microsoft serial mouse packets
        out = bytearray()
        for _ in range(rng.randrange(1, 30)):
            out += bytes([0x40 | rng.randrange(64), rng.randrange(64), rng.randrange(64)])
        return bytes(out)
    if kind == 2:
        return b"ok T:210.0 /210.0 B:60.0 /60.0 @:64 B@:0\necho:busy: processing\n"
    if kind == 3:
        return b"sensor=512 temp=21.5C\r\n"
    if kind == 4:  # the wake sequence with one byte wrong
        w = bytearray(xconsole.WAKE)
        w[rng.randrange(len(w))] ^= 1 << rng.randrange(8)
        return bytes(w)
    # the wake sequence cut short, then something else
    return xconsole.WAKE[: rng.randrange(1, len(xconsole.WAKE))] + b"\r\n"


def noise(a):
    rng = random.Random(1234)
    usb = connect(a.usb)
    ser = connect(a.serial)
    usb_got = bytearray()
    log = bytearray()  # COM1 as received: QEMU stops the guest's COM1 when nobody reads the socket
    sent = 0
    end = time.time() + a.timeout

    def drain():
        try:
            while True:
                d = ser.recv(65536)
                if not d:
                    break
                log.extend(d)
        except BlockingIOError:
            pass

    # the firmware's boot menu would take chatter on COM1 as key presses: start once the loader runs
    while time.time() < end and b"anathema-xboot: start" not in log:
        drain()
        time.sleep(0.02)
    while time.time() < end:
        for s in (usb, ser):
            b = chatter(rng)
            try:
                s.send(b)
                sent += len(b)
            except BlockingIOError:
                pass
        try:
            usb_got += usb.recv(65536)
        except BlockingIOError:
            pass
        drain()
        if HANDOVER in log:
            break
        time.sleep(0.01)
    # what the adapter got up to the hand-over is all there can be from the loader
    try:
        usb_got += usb.recv(65536)
    except BlockingIOError:
        pass
    handed_over = HANDOVER in log
    woken = b"xconsole: woken" in log
    print(f"sent {sent} bytes of chatter; hand-over reached: {handed_over}; woken: {woken}; "
          f"bytes the usb adapter received: {len(usb_got)}")
    ok = handed_over and not woken and len(usb_got) == 0
    print("PASS" if ok else "FAIL")
    return 0 if ok else 1


def usbwake(a):
    xc = xconsole.XConsole(a.usb, timeout=15)
    print("stopped at:", xc.wake(a.timeout))
    print(xc.state())
    print("args:", xc.args())
    print(xc.command("cpuid 0"))
    xc.boot()
    xc.close()
    return 0


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("mode", choices=["noise", "usbwake"])
    ap.add_argument("--serial", required=True)
    ap.add_argument("--usb", required=True)
    ap.add_argument("--log", required=True)
    ap.add_argument("--timeout", type=float, default=240)
    a = ap.parse_args()
    return noise(a) if a.mode == "noise" else usbwake(a)


if __name__ == "__main__":
    sys.exit(main())
