"""Install through the live USB image into a virtual NVMe disk, as a user would, over the serial console.

Boots the image, picks the serial console entry, runs the hardware check, answers the license, password and erase
prompts, then waits for the install to finish and powers the guest off. Times every stage from the installer's own
log lines. The result is a raw disk the second stage (boot.sh style) can boot with the stick removed.

    python3 e2e.py IMAGE TARGET.raw OVMF_CODE OVMF_VARS [--size-gib 230] [--mem 8192] [--smp 4]

Needs KVM and a free QEMU slot. The password is a throwaway test value.
"""
import argparse
import os
from pathlib import Path
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import time

PASSWORD = "anathema-test-1234"


class Serial:
    def __init__(self, sock, log):
        self.sock, self.log, self.buf = sock, log, b""
        self.t0 = time.monotonic()

    def expect(self, pattern, seconds=300):
        rx = re.compile(pattern if isinstance(pattern, bytes) else pattern.encode(), re.S)
        end = time.monotonic() + seconds
        while True:
            m = rx.search(self.buf)
            if m:
                self.buf = self.buf[m.end():]
                return m
            self.sock.settimeout(max(0.1, end - time.monotonic()))
            try:
                chunk = self.sock.recv(65536)
            except socket.timeout:
                raise RuntimeError(f"timed out after {seconds} s waiting for {pattern!r}; tail: {self.buf[-400:]!r}")
            if not chunk:
                raise RuntimeError(f"guest closed the console while waiting for {pattern!r}; tail: {self.buf[-400:]!r}")
            self.log.write(chunk)
            self.log.flush()
            self.buf += chunk

    def send(self, text):
        self.sock.sendall(text.encode())

    def elapsed(self):
        return time.monotonic() - self.t0


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("image", type=Path)
    ap.add_argument("target", type=Path)
    ap.add_argument("code", type=Path)
    ap.add_argument("vars", type=Path)
    ap.add_argument("--size-gib", type=int, default=230)
    ap.add_argument("--mem", type=int, default=8192)
    ap.add_argument("--smp", type=int, default=4)
    ap.add_argument("--log", type=Path, default=Path("e2e-console.log"))
    a = ap.parse_args()
    if subprocess.run(["pgrep", "-f", "^qemu-system"], stdout=subprocess.DEVNULL).returncode != 1:
        raise SystemExit("QEMU slot unavailable")
    with a.target.open("xb") as f:
        f.truncate(a.size_gib << 30)
    nvram = a.target.with_suffix(".vars.fd")
    shutil.copyfile(a.vars, nvram)
    with tempfile.TemporaryDirectory() as tmp, socket.socket() as listener, a.log.open("wb") as log:
        listener.bind(("127.0.0.1", 0))
        listener.listen(1)
        listener.settimeout(30)
        qemu = [os.getenv("QEMU", "qemu-system-x86_64"), "-machine", "q35,accel=kvm", "-cpu", "host",
                "-m", str(a.mem), "-smp", str(a.smp), "-display", "none", "-monitor", "none",
                "-serial", f"tcp:127.0.0.1:{listener.getsockname()[1]}",
                "-drive", f"if=pflash,format=raw,readonly=on,file={a.code}",
                "-drive", f"if=pflash,format=raw,file={nvram}",
                "-device", "qemu-xhci", "-drive", f"if=none,id=stick,readonly=on,format=raw,file={a.image}",
                "-device", "usb-storage,drive=stick,bootindex=1",
                "-drive", f"if=none,id=target,format=raw,file={a.target},cache=unsafe",
                "-device", "nvme,serial=ANATHEMA0001,drive=target,bootindex=2",
                "-nic", "user,model=e1000", "-no-reboot", "-name", "online-e2e"]
        t_start = time.monotonic()
        stages = {}
        with subprocess.Popen(qemu) as proc:
            try:
                with listener.accept()[0] as sock:
                    s = Serial(sock, log)
                    s.expect(b"online installer", 120)
                    s.send("s")
                    s.expect(b"Choose > ", 300)
                    stages["boot to menu"] = time.monotonic() - t_start
                    s.send("1\r")
                    s.expect(b"Choose > ")
                    s.send("3\r")
                    s.expect(b"Apple HTTPS reachable", 60)
                    s.expect(b"Choose > ")
                    s.send("4\r")
                    s.expect(r"Destination name \(Enter cancels\) > ", 60)
                    s.send("nvme0n1\r")
                    t0 = time.monotonic()
                    s.expect(rb"\(END\)|Apple|terms|agree|AGREE", 180)
                    s.send("q")
                    s.expect(r"Type AGREE to accept Apple's displayed license > ", 60)
                    stages["catalog and license"] = time.monotonic() - t0
                    s.send("AGREE\r")
                    s.expect(r"New password for the anathema account > ")
                    s.send(PASSWORD + "\r")
                    s.expect(r"Repeat password > ")
                    s.send(PASSWORD + "\r")
                    s.expect(r"Size \(Enter for standard\) > ")
                    s.send(os.getenv("MACOS_SIZE", "") + "\r")
                    m = s.expect(r"Type (ERASE \S+ \S+) to begin > ")
                    s.send(m.group(1).decode() + "\r")
                    t_install = time.monotonic()
                    s.expect(rb"done\. peak RAM in use (\d+) MiB", 6 * 3600)
                    stages["install, all stages"] = time.monotonic() - t_install
                    print(f"guest reported install complete after {stages['install, all stages']:.0f} s")
                    s.expect(b"Choose > ", 60)
                    s.send("0\r")
                    try:
                        proc.wait(timeout=120)
                    except subprocess.TimeoutExpired:
                        print("guest did not power off, killing it")
            finally:
                if proc.poll() is None:
                    proc.kill()
        for k, v in stages.items():
            print(f"{k}: {v:.0f} s")
        print(f"console log: {a.log}  (the [  t s] lines are the installer's per-stage times)")


if __name__ == "__main__":
    sys.exit(main())
