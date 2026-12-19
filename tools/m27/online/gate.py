"""The processor check before an erase, in QEMU: a virtual CPU the table does not know must be warned about, a wrong phrase
must cancel without touching the drive, and TRY ANYWAY must go on (to the license prompt; nothing is installed).

    python3 gate.py IMAGE TARGET.raw OVMF_CODE OVMF_VARS [--model 170]
"""
import argparse
from pathlib import Path
import shutil
import subprocess
import sys

import interrupt
from e2e import Serial, sh


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("image", type=Path)
    ap.add_argument("target", type=Path)
    ap.add_argument("code", type=Path)
    ap.add_argument("vars", type=Path)
    ap.add_argument("--model", type=int, default=170, help="the virtual CPU's model number (family 6, Intel)")
    ap.add_argument("--size-gib", type=int, default=119)
    ap.add_argument("--mem", type=int, default=4096)
    ap.add_argument("--smp", type=int, default=2)
    ap.add_argument("--log", type=Path, default=Path("gate-console.log"))
    a = ap.parse_args()
    if subprocess.run(["pgrep", "-f", "^qemu-system"], stdout=subprocess.DEVNULL).returncode != 1:
        raise SystemExit("QEMU slot unavailable")
    with a.target.open("xb") as f:
        f.truncate(a.size_gib << 30)
    nvram = a.target.with_suffix(".vars.fd")
    shutil.copyfile(a.vars, nvram)
    cpu = f"host,family=6,model={a.model}"
    for phrase, expect in [("", "Cancelled"), ("TRY ANYWAY sda", "Cancelled"), ("TRY ANYWAY nvme0n1", None)]:
        proc, listener = interrupt.boot(a, nvram, a.log, a.image, cpu=cpu)
        with a.log.open("ab") as log:
            try:
                with listener.accept()[0] as sock:
                    s = Serial(sock, log)
                    interrupt.to_menu(s)
                    s.send("4\r")
                    s.expect(r"Destination name \(Enter cancels\) > ", 60)
                    s.send("nvme0n1\r")
                    m = s.expect(r"WARNING: (.*?) has not been seen to start macOS 27 yet \((\w+)", 120)
                    print(f"warned about {m.group(1).decode()!r}, verdict {m.group(2).decode()}")
                    s.expect(r"Type (TRY ANYWAY \S+) to go on, or press Enter to cancel > ", 30)
                    s.send(phrase + "\r")
                    if expect:
                        s.expect(expect, 30)
                        s.expect(b"Choose > ", 30)
                        print(f"phrase {phrase!r}: cancelled")
                    else:
                        s.expect(rb"\(END\)|Apple|terms|agree|AGREE", 180)
                        print("the right phrase went on to the license")
            finally:
                proc.kill()
                proc.wait()
                listener.close()
        out = subprocess.run(["sfdisk", "--json", str(a.target)], text=True, capture_output=True)
        assert out.returncode != 0 or '"partitions"' not in out.stdout, "the drive was touched"
    print("gate ok: warned, cancelled twice without touching the drive, went on with the phrase")


if __name__ == "__main__":
    sys.exit(main())
