"""A power cut while the boot partition is being written, in QEMU, then recovery.

A full install runs to the boot-partition step; the VM is killed 0.3 s after "Writing and verifying the boot partition".
Checks: the drive still has our three partitions, typed as work in progress, and nothing on it is named BOOTX64.EFI; started
alone (no stick) the firmware does not run our loader; started with the stick, menu 9 offers the drive and erases it.

    python3 powercut.py IMAGE TARGET.raw OVMF_CODE OVMF_VARS [--size-gib 119]
"""
import argparse
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import time

import interrupt
from e2e import PASSWORD, Serial, partitions, sh


def esp_bytes(target):
    p = partitions(target)[0]
    with open(target, "rb") as f:
        f.seek(p["start"] * 512)
        return f.read(p["size"] * 512)


def boot_alone(a, nvram, seconds):
    """The target as the only disk: what a PC does after the power came back and the stick is gone."""
    listener = socket.socket()
    listener.bind(("127.0.0.1", 0))
    listener.listen(1)
    listener.settimeout(60)
    qemu = [os.getenv("QEMU", "qemu-system-x86_64"), "-machine", "q35,accel=kvm", "-cpu", "host", "-m", "4096", "-smp", "2",
            "-display", "none", "-monitor", "none", "-serial", f"tcp:127.0.0.1:{listener.getsockname()[1]}",
            "-drive", f"if=pflash,format=raw,readonly=on,file={a.code}", "-drive", f"if=pflash,format=raw,file={nvram}",
            "-drive", f"if=none,id=target,format=raw,file={a.target},snapshot=on",
            "-device", "nvme,serial=ANATHEMA0001,drive=target,bootindex=1", "-nic", "none", "-no-reboot", "-name", "online-e2e"]
    proc = subprocess.Popen(qemu)
    seen = b""
    try:
        with listener.accept()[0] as sock:
            sock.settimeout(5)
            end = time.monotonic() + seconds
            while time.monotonic() < end:
                try:
                    chunk = sock.recv(65536)
                except socket.timeout:
                    continue
                if not chunk:
                    break
                seen += chunk
    except socket.timeout:
        pass
    finally:
        proc.kill()
        proc.wait()
        listener.close()
    return seen


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("image", type=Path)
    ap.add_argument("target", type=Path)
    ap.add_argument("code", type=Path)
    ap.add_argument("vars", type=Path)
    ap.add_argument("--size-gib", type=int, default=119)
    ap.add_argument("--mem", type=int, default=8192)
    ap.add_argument("--smp", type=int, default=4)
    ap.add_argument("--log", type=Path, default=Path("powercut-console.log"))
    ap.add_argument("--delay", type=float, default=0.3)
    a = ap.parse_args()
    if subprocess.run(["pgrep", "-f", "^qemu-system"], stdout=subprocess.DEVNULL).returncode != 1:
        raise SystemExit("QEMU slot unavailable")
    with a.target.open("xb") as f:
        f.truncate(a.size_gib << 30)
    nvram = a.target.with_suffix(".vars.fd")
    shutil.copyfile(a.vars, nvram)
    stick = a.target.with_suffix(".stick.img")
    shutil.copyfile(a.image, stick)

    proc, listener = interrupt.boot(a, nvram, a.log, stick, readonly=False)
    with a.log.open("wb") as log:
        try:
            with listener.accept()[0] as sock:
                s = Serial(sock, log)
                interrupt.to_menu(s)
                s.send("4\r")
                s.expect(r"Destination name \(Enter cancels\) > ", 60)
                s.send("nvme0n1\r")
                s.expect(rb"\(END\)|Apple|terms|agree|AGREE", 180)
                s.send("q")
                s.expect(r"Type AGREE to accept Apple's displayed license > ", 60)
                s.send("AGREE\r")
                s.expect(r"New password for the anathema account > ")
                s.send(PASSWORD + "\r")
                s.expect(r"Repeat password > ")
                s.send(PASSWORD + "\r")
                s.expect(r"Size \(Enter for standard\) > ")
                s.send("1\r")
                m = s.expect(r"Type (ERASE \S+ \S+) to begin > ")
                s.send(m.group(1).decode() + "\r")
                s.expect(rb"Writing and verifying the boot partition", 6 * 3600)
                time.sleep(a.delay)
                print("cutting the power during the boot partition write")
        finally:
            proc.kill()
            proc.wait()
            listener.close()

    t = partitions(a.target)
    print("the drive holds:", ", ".join(f"{p.get('name')} ({p['type'][:8]})" for p in t))
    assert [p.get("name") for p in t] == ["Anathema EFI", "Anathema macOS", "Anathema build"], "unexpected table"
    assert all(p["type"] not in ("C12A7328-F81F-11D2-BA4B-00A0C93EC93B", "7C3457EF-0000-11AA-AA11-00306543ECAC") for p in t), \
        "a partition is already typed for booting"
    esp = esp_bytes(a.target)
    assert b"BOOTX64 EFI" not in esp, "the boot partition holds a file named BOOTX64.EFI"
    print("nothing on the boot partition is named BOOTX64.EFI;", "the hidden loader entry is there" if b"BOOTX64 LDR" in esp
          else "the cut came before the directory was written")

    seen = boot_alone(a, nvram, 90)
    assert b"anathema-xboot" not in seen and b"xkernel" not in seen, "the firmware started our loader"
    print(f"started alone for 90 s: our loader did not run ({len(seen)} bytes of console)")

    proc, listener = interrupt.boot(a, nvram, a.log, stick, readonly=False)
    with a.log.open("ab") as log:
        try:
            with listener.accept()[0] as sock:
                s = Serial(sock, log)
                interrupt.to_menu(s)
                s.send("9\r")
                s.expect(r"nvme0n1 .*\(unfinished Anathema install\)", 60)
                s.expect(r"Drive to erase \(Enter cancels\) > ")
                s.send("nvme0n1\r")
                m = s.expect(r"Type (ERASE UNFINISHED \S+ \S+) to begin > ")
                s.send(m.group(1).decode() + "\r")
                s.expect(r"erased the unfinished install on nvme0n1", 120)
                s.expect(b"Choose > ")
                s.send("0\r")
                proc.wait(timeout=120)
        finally:
            if proc.poll() is None:
                proc.kill()
            listener.close()
    out = subprocess.run(["sfdisk", "--json", str(a.target)], text=True, capture_output=True)
    assert out.returncode != 0 or '"partitions"' not in out.stdout, "the drive still has partitions"
    print("menu 9 offered the drive and erased it: power cut at the boot-partition step recovered")


if __name__ == "__main__":
    sys.exit(main())
