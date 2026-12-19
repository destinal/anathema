"""An install that is killed halfway, then erased with menu 9, as a user would do it over the serial console.

Phase A: menu 4 on a fresh virtual NVMe; the VM is killed (power loss) once the download has started, so the three
partitions exist and the build area is open. Phase B: boot the installer again, check that menu 4 refuses the drive and that
menu 9 offers it, refuse a wrong phrase, erase with the right one, and check the drive is blank. The disk is then ready for
e2e.py --existing, which does the full reinstall.

    python3 interrupt.py IMAGE TARGET.raw OVMF_CODE OVMF_VARS [--size-gib 119]
"""
import argparse
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile

import e2e
from e2e import PASSWORD, Serial, partitions, sh


def boot(a, nvram, log_path, stick, readonly=True, cpu="host"):
    """Start the VM; returns (process, listener) so the caller can drive the serial console."""
    listener = socket.socket()
    listener.bind(("127.0.0.1", 0))
    listener.listen(1)
    listener.settimeout(60)
    qemu = [os.getenv("QEMU", "qemu-system-x86_64"), "-machine", "q35,accel=kvm", "-cpu", cpu, "-m", str(a.mem),
            "-smp", str(a.smp), "-display", "none", "-monitor", "none",
            "-serial", f"tcp:127.0.0.1:{listener.getsockname()[1]}",
            "-drive", f"if=pflash,format=raw,readonly=on,file={a.code}", "-drive", f"if=pflash,format=raw,file={nvram}",
            "-device", "qemu-xhci", "-drive", f"if=none,id=stick,{'readonly=on,' if readonly else ''}format=raw,file={stick}",
            "-device", "usb-storage,drive=stick,bootindex=1",
            "-drive", f"if=none,id=target,format=raw,file={a.target},cache=unsafe",
            "-device", "nvme,serial=ANATHEMA0001,drive=target,bootindex=2", "-nic", "user,model=e1000", "-no-reboot",
            "-name", "online-e2e"]
    return subprocess.Popen(qemu), listener


def to_menu(s):
    s.expect(b"online installer", 120)
    s.send("s")
    s.expect(b"Choose > ", 300)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("image", type=Path)
    ap.add_argument("target", type=Path)
    ap.add_argument("code", type=Path)
    ap.add_argument("vars", type=Path)
    ap.add_argument("--size-gib", type=int, default=119)
    ap.add_argument("--mem", type=int, default=8192)
    ap.add_argument("--smp", type=int, default=4)
    ap.add_argument("--log", type=Path, default=Path("interrupt-console.log"))
    a = ap.parse_args()
    if subprocess.run(["pgrep", "-f", "^qemu-system"], stdout=subprocess.DEVNULL).returncode != 1:
        raise SystemExit("QEMU slot unavailable")
    with a.target.open("xb") as f:
        f.truncate(a.size_gib << 30)
    nvram = a.target.with_suffix(".vars.fd")
    shutil.copyfile(a.vars, nvram)
    stick = a.target.with_suffix(".stick.img")
    shutil.copyfile(a.image, stick)

    # phase A: start an install and pull the plug once the download has begun
    proc, listener = boot(a, nvram, a.log, stick, readonly=False)
    with a.log.open("wb") as log:
        try:
            with listener.accept()[0] as sock:
                s = Serial(sock, log)
                to_menu(s)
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
                s.expect(rb"downloading macOS 27\.3", 300)
                s.expect(rb"[0-9,]+ / [0-9,]+ bytes", 300)
                print("download started, killing the VM")
        finally:
            proc.kill()
            proc.wait()
            listener.close()
    t = partitions(a.target)
    names = [p.get("name") for p in t]
    assert names == list(("Anathema EFI", "Anathema macOS", "Anathema build")), f"unexpected table after the kill: {names}"
    print("after the kill the drive holds:", ", ".join(f"{p['name']} ({p['type']})" for p in t))

    # phase B: menu 4 must refuse it, menu 9 must offer it
    proc, listener = boot(a, nvram, a.log, stick, readonly=False)
    with a.log.open("ab") as log:
        try:
            with listener.accept()[0] as sock:
                s = Serial(sock, log)
                to_menu(s)
                s.send("4\r")
                s.expect(r"No empty, non-removable SATA/NVMe drive", 60)
                s.expect(b"Choose > ")
                print("menu 4 refuses the drive")
                s.send("9\r")
                s.expect(r"nvme0n1 .*\(unfinished Anathema install\)", 60)
                s.expect(r"Drive to erase \(Enter cancels\) > ")
                s.send("nvme0n1\r")
                s.expect(r"Type (ERASE UNFINISHED \S+ \S+) to begin > ")
                s.send("ERASE nvme0n1\r")
                s.expect(r"Cancelled", 30)
                s.expect(b"Choose > ")
                assert len(partitions(a.target)) == 3, "a wrong phrase changed the drive"
                print("a wrong phrase leaves the drive alone")
                s.send("9\r")
                s.expect(r"Drive to erase \(Enter cancels\) > ")
                s.send("nvme0n1\r")
                m = s.expect(r"Type (ERASE UNFINISHED \S+ \S+) to begin > ")
                s.send(m.group(1).decode() + "\r")
                s.expect(r"erased the unfinished install on nvme0n1", 120)
                s.expect(b"Choose > ")
                s.send("9\r")
                s.expect(r"No drive with an unfinished Anathema install was found", 60)
                s.expect(b"Choose > ")
                s.send("0\r")
                proc.wait(timeout=120)
        finally:
            if proc.poll() is None:
                proc.kill()
            listener.close()
    out = subprocess.run(["sfdisk", "--json", str(a.target)], text=True, capture_output=True)
    assert out.returncode != 0 or '"partitions"' not in out.stdout, f"the drive still has partitions: {out.stdout}"
    assert not sh("wipefs", "--no-act", "--noheadings", "--output", "TYPE", str(a.target)).strip(), "signatures remain"
    e2e.check_saved_logs(stick, ("poweroff",))
    print("drive is blank again, the log was saved to the stick. Reinstall with: e2e.py --existing --rw-stick")


if __name__ == "__main__":
    sys.exit(main())
