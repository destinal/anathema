"""Boot the disk the installer wrote, with no USB, and take screenshots until the login window shows.

    python3 boot.py TARGET.raw OVMF_CODE OVMF_VARS [--seconds 1200] [--shots DIR] [--smp 4] [--idle-at 1200]

The screenshots are PNG files from QEMU's monitor, every 30 s, plus the serial log next to them. Look at the last
one: the system stops at the login window and never logs in by itself.

With --idle-at SECONDS the run measures idle CPU: from 4 minutes before that time a key press and a mouse move go in
every 20 s (so the display does not sleep and skew it), then three 60 s windows record how much host CPU the whole
virtual machine used (every vCPU thread, in percent of one core) into cpu.log next to the shots.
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

TICKS = os.sysconf("SC_CLK_TCK")


def vm_cpu_seconds(pid):
    """CPU time (user + system) the process and all its threads have used, in seconds."""
    total = 0
    for stat in Path(f"/proc/{pid}/task").glob("*/stat"):
        try:
            fields = stat.read_text().rsplit(")", 1)[1].split()
        except OSError:
            continue
        total += int(fields[11]) + int(fields[12])
    return total / TICKS


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("target", type=Path)
    ap.add_argument("code", type=Path)
    ap.add_argument("vars", type=Path)
    ap.add_argument("--seconds", type=int, default=1200)
    ap.add_argument("--shots", type=Path, default=Path("boot-shots"))
    ap.add_argument("--mem", type=int, default=8192)
    ap.add_argument("--smp", type=int, default=4)
    ap.add_argument("--idle-at", type=int, default=0, help="measure idle CPU in three 60 s windows starting at this many seconds")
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
                    end = a.seconds if not a.idle_at else a.idle_at + 3 * 60 + 30
                    last_wake = 0
                    cpu_log = (a.shots / "cpu.log").open("w")
                    measured = []
                    while proc.poll() is None and time.monotonic() - t0 < end:
                        now = time.monotonic() - t0
                        if a.idle_at and a.idle_at - 240 <= now < a.idle_at and now - last_wake >= 20:
                            last_wake = now
                            m.sendall(b"sendkey shift\nmouse_move 12 0\n")
                            time.sleep(0.2)
                            m.sendall(b"mouse_move -12 0\n")
                        if a.idle_at and now >= a.idle_at and len(measured) < 3:
                            c0, w0 = vm_cpu_seconds(proc.pid), time.monotonic()
                            time.sleep(60)
                            pct = 100 * (vm_cpu_seconds(proc.pid) - c0) / (time.monotonic() - w0)
                            measured.append(pct)
                            line = f"idle window {len(measured)} at {int(now)} s: VM used {pct:.0f}% of one core, {a.smp} vCPUs"
                            print(line, flush=True)
                            cpu_log.write(line + "\n")
                            cpu_log.flush()
                            continue
                        time.sleep(10 if a.idle_at and a.idle_at - 240 <= now < a.idle_at else 30)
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
