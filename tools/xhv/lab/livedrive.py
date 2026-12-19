#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""See and drive a Debian live image's text console (the online installer) on the test PC from this PC, with the image
unchanged: a root shell is added through systemd options (netboot.py image --mode stick --options puts them in an EFI
variable), and everything here goes through that shell. The installer itself runs on the PC's own screen as always.

    livedrive.py options --via serial|net [--server IP]   print the systemd options
        serial  the shell is on the FTDI cable (/dev/ttyUSB0 there, 115200; serlog.py owns this end)
        net     the shell is on TCP 7100 and answers --server (this PC) only; plain text, for a trusted LAN
    livedrive.py TARGET screen                 the text on the PC's screen (virtual console 1)
    livedrive.py TARGET type 'TEXT' [--no-enter]
    livedrive.py TARGET wait REGEX [--timeout S]   until the screen matches; prints it
    livedrive.py TARGET run 'COMMAND'          a command in the shell and its output
    livedrive.py TARGET attach                 show the screen at every change, send typed lines (Ctrl-D leaves); for
                                               a person, e.g. to accept a licence or choose a password themself
    livedrive.py TARGET efi-clean              remove the options variable and the lab's boot entry
TARGET: --sock LAB/logs/serial/dell/link.sock, or --net IP[:7100]
"""
import argparse
import base64
import getpass
import os
import re
import select
import socket
import sys
import time

PORT = 7100
SERIAL_UNIT = """[Service]
ExecStart=/bin/bash -c 'modprobe ftdi_sio;while sleep 2;do [ -c /dev/ttyUSB0 ]||continue;exec 3<>/dev/ttyUSB0;stty 115200 raw -echo clocal <&3;bash <&3 >&3 2>&1;exec 3>&-;done'
"""
NET_SOCKET = """[Socket]
ListenStream=%d
Accept=yes
IPAddressDeny=any
IPAddressAllow=%s
"""
# the address again in the service: without BPF the socket's filter would be skipped silently
NET_UNIT = """[Service]
ExecStart=-/bin/bash -c '[ "$REMOTE_ADDR" = %s ]&&exec bash'
StandardInput=socket
"""
SCREEN = """
import struct
d=open('/dev/vcsa1','rb').read(4);r,c=d[0],d[1]
t=open('/dev/vcs1','rb').read().decode('latin1')
print('\\n'.join(t[i*c:(i+1)*c].rstrip() for i in range(r)).rstrip())
"""
TYPE = """
import fcntl,os,sys
f=os.open('/dev/tty1',os.O_RDWR|os.O_NOCTTY)
for b in bytes.fromhex('%s'): fcntl.ioctl(f,0x5412,bytes([b]))
"""
EFI_CLEAN = r"""
cd /sys/firmware/efi/efivars || exit 1
v=SystemdOptions-8cf2644b-4b0b-428f-9387-6d876050dc67
if [ -e $v ]; then chattr -i $v; rm $v && echo "SystemdOptions removed"; else echo "SystemdOptions not set"; fi
for n in $(efibootmgr | sed -n 's/^Boot\([0-9A-F]\{4\}\)[* ] *Anathema lab stick.*/\1/p'); do efibootmgr -q -b $n -B && echo "Boot$n removed"; done
efibootmgr | cut -c1-70
"""


def options(a):
    units, wants = [], []
    if a.via == "serial":
        units.append(("labshell.service", SERIAL_UNIT))
        wants.append("labshell.service")
    else:
        if not a.server:
            sys.exit("--via net needs --server IP (this PC, the only address let in)")
        units += [("labshell.socket", NET_SOCKET % (PORT, a.server)), ("labshell@.service", NET_UNIT % a.server)]
        wants.append("labshell.socket")
    out = [f"systemd.set_credential_binary=systemd.extra-unit.{n}:{base64.b64encode(t.encode()).decode()}" for n, t in units]
    print(" ".join(out + [f"systemd.wants={w}" for w in wants]))


class Shell:
    def __init__(self, a):
        if a.sock:
            self.s = socket.socket(socket.AF_UNIX)
            self.s.connect(a.sock)
        else:
            host, _, port = a.net.partition(":")
            self.s = socket.create_connection((host, int(port or PORT)), 10)
        self.n = 0

    def run(self, cmd, timeout=30):
        """The output of `cmd`. It travels as base64 between markers, so a noisy line shows as an error."""
        self.n += 1
        m = f"LD{os.getpid()}x{self.n}"
        # split in the command text, so an echoing terminal could never be taken for the answer
        line = (f"echo;echo {m[:3]}''{m[3:]}B;(eval \"$(echo {base64.b64encode(cmd.encode()).decode()}|base64 -d)\") </dev/null 2>&1|base64 -w0;"
                f"echo;echo {m[:3]}''{m[3:]}E")
        self.s.sendall(line.encode() + b"\n")
        buf, end = b"", time.monotonic() + timeout
        rx = re.compile(rf"{m}B\s+([A-Za-z0-9+/=]*)\s+{m}E".encode())
        while not (hit := rx.search(buf)):
            left = end - time.monotonic()
            if left <= 0 or not select.select([self.s], [], [], left)[0]:
                raise TimeoutError(f"no answer from the live system's shell in {timeout} s")
            got = self.s.recv(65536)
            if not got:
                raise ConnectionError("the shell closed the connection")
            buf += got
        return base64.b64decode(hit.group(1)).decode(errors="replace")

    def python(self, code, timeout=30):
        out = self.run(f"python3 -c \"import base64;exec(base64.b64decode('{base64.b64encode(code.encode()).decode()}'))\" || echo LDFAIL", timeout)
        if "LDFAIL" in out:
            raise RuntimeError(out)
        return out

    def screen(self):
        return self.python(SCREEN).rstrip("\n")

    def type(self, text):
        self.python(TYPE % text.encode().hex())


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--sock")
    ap.add_argument("--net")
    ap.add_argument("--via", choices=["serial", "net"])
    ap.add_argument("--server")
    ap.add_argument("--timeout", type=float, default=60)
    ap.add_argument("--no-enter", action="store_true")
    ap.add_argument("cmd", choices=["options", "screen", "type", "wait", "run", "attach", "efi-clean"])
    ap.add_argument("arg", nargs="?", default="")
    a = ap.parse_args()
    if a.cmd == "options":
        if not a.via:
            sys.exit("--via serial|net")
        return options(a)
    if not (a.sock or a.net):
        sys.exit("--sock or --net")
    sh = Shell(a)
    if a.cmd == "screen":
        print(sh.screen())
    elif a.cmd == "type":
        sh.type(a.arg + ("" if a.no_enter else "\r"))
    elif a.cmd == "run":
        print(sh.run(a.arg, a.timeout), end="")
    elif a.cmd == "efi-clean":
        print(sh.run(EFI_CLEAN), end="")
    elif a.cmd == "wait":
        end = time.monotonic() + a.timeout
        while True:
            t = sh.screen()
            if re.search(a.arg, t):
                print(t)
                return
            if time.monotonic() > end:
                sys.exit(f"not on the screen after {a.timeout:.0f} s: {a.arg}\n{t}")
            time.sleep(1)
    elif a.cmd == "attach":
        last = None
        while True:
            t = sh.screen()
            if t != last:
                print("\033[2J\033[H" + t + "\n---- type a line and Enter; Ctrl-D leaves ----", flush=True)
                last = t
            if re.search(r"password[^\n]*> *$", t, re.I):
                # a password prompt on the PC: not echoed here either
                sh.type(getpass.getpass("password (not shown) > ") + "\r")
                time.sleep(1.5)  # until the PC's screen shows the next prompt
                continue
            if select.select([sys.stdin], [], [], 1)[0]:
                line = sys.stdin.readline()
                if not line:
                    return
                sh.type(line.rstrip("\n") + "\r")


if __name__ == "__main__":
    main()
