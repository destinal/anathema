"""Boot the disk the installer wrote, with no USB, and take screenshots until the login window shows.

    python3 boot.py TARGET.raw OVMF_CODE OVMF_VARS [--seconds 1200] [--shots DIR]

The screenshots are PNG files from QEMU's monitor, every 30 s, plus the serial log next to them. Look at the last
one: the system stops at the login window and never logs in by itself.
"""
import argparse
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import time


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("target", type=Path)
    ap.add_argument("code", type=Path)
    ap.add_argument("vars", type=Path)
    ap.add_argument("--seconds", type=int, default=1200)
    ap.add_argument("--shots", type=Path, default=Path("boot-shots"))
    ap.add_argument("--mem", type=int, default=8192)
    ap.add_argument("--smp", type=int, default=4)
    a = ap.parse_args()
    if subprocess.run(["pgrep", "-f", "^qemu-system"], stdout=subprocess.DEVNULL).returncode != 1:
        raise SystemExit("QEMU slot unavailable")
    a.shots.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        nvram = shutil.copyfile(a.vars, Path(tmp) / "vars.fd")
        mon = Path(tmp) / "mon.sock"
        qemu = [os.getenv("QEMU", "qemu-system-x86_64"), "-machine", "q35,accel=kvm,sata=off", "-cpu", os.getenv("CPU", "host"),
                "-m", str(a.mem), "-smp", str(a.smp), "-display", "none", "-vga", "std",
                "-monitor", f"unix:{mon},server,nowait", "-serial", f"file:{a.shots / 'serial.log'}",
                "-drive", f"if=pflash,format=raw,readonly=on,file={a.code}",
                "-drive", f"if=pflash,format=raw,file={nvram}",
                "-device", "qemu-xhci", "-device", "usb-kbd", "-device", "usb-tablet",
                "-drive", f"if=none,id=target,format=raw,file={a.target},snapshot=on",
                "-device", "nvme,serial=ANATHEMA0001,drive=target,bootindex=1",
                "-nic", "user,model=virtio-net-pci", "-no-reboot", "-name", "online-boot"]
        t0 = time.monotonic()
        with subprocess.Popen(qemu) as proc:
            try:
                while not mon.exists():
                    time.sleep(0.2)
                with socket.socket(socket.AF_UNIX) as m:
                    m.connect(str(mon))
                    m.settimeout(5)
                    m.recv(4096)
                    n = 0
                    while proc.poll() is None and time.monotonic() - t0 < a.seconds:
                        time.sleep(30)
                        n += 1
                        name = a.shots / f"shot-{n:03d}-{int(time.monotonic() - t0)}s.png"
                        m.sendall(f"screendump {name} -f png\n".encode())
                        time.sleep(0.5)
                        try:
                            m.recv(65536)
                        except socket.timeout:
                            pass
            finally:
                if proc.poll() is None:
                    proc.kill()


if __name__ == "__main__":
    sys.exit(main())
