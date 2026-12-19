"""Menu 8 and sector 0 / the table's usable range, in QEMU.

  A: a disk with a hybrid MBR (sgdisk --hybrid) must be refused at the choice of where to install; nothing is written.
  B: a disk with a protective MBR that carries boot code and a table made by sfdisk with its own first and last usable
     LBA: menu 8 goes as far as the partitions being made (the "downloading" step), the VM is killed there, and sector 0,
     the usable range and every existing partition must be exactly as before.

    python3 sector0.py IMAGE WORKDIR OVMF_CODE OVMF_VARS
"""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import sys

import interrupt
from e2e import PASSWORD, Serial, partitions, sh


def sector0(path):
    with open(path, "rb") as f:
        return f.read(512)


def table(path):
    t = __import__("json").loads(sh("sfdisk", "--json", str(path)))["partitiontable"]
    return t["firstlba"], t["lastlba"], t["partitions"]


def pick_menu8(s):
    interrupt.to_menu(s)
    s.send("8\r")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("image", type=Path)
    ap.add_argument("work", type=Path)
    ap.add_argument("code", type=Path)
    ap.add_argument("vars", type=Path)
    ap.add_argument("--mem", type=int, default=4096)
    ap.add_argument("--smp", type=int, default=2)
    ap.add_argument("--log", type=Path, default=Path("sector0-console.log"))
    a = ap.parse_args()
    if subprocess.run(["pgrep", "-f", "^qemu-system"], stdout=subprocess.DEVNULL).returncode != 1:
        raise SystemExit("QEMU slot unavailable")
    a.work.mkdir(exist_ok=True)
    nvram = a.work / "vars.fd"
    gib = 119
    results = []

    for scenario in ("hybrid", "odd-range"):
        a.target = a.work / f"{scenario}.raw"
        a.target.unlink(missing_ok=True)
        shutil.copyfile(a.vars, nvram)
        with a.target.open("xb") as f:
            f.truncate(gib << 30)
        if scenario == "hybrid":
            sh("sgdisk", "-n", "1:2048:+100M", "-t", "1:ef00", "-n", "2:0:+20G", "-t", "2:0700", str(a.target))
            sh("sgdisk", "-h", "1:2", str(a.target))
            mbr = sector0(a.target)
            assert mbr[446 + 16 * 1 + 4] != 0, "the test disk is not hybrid"
        else:
            script = f"label: gpt\nfirst-lba: 4096\nlast-lba: {(gib << 21) - 8192}\n\nstart=4096, size=204800, type=U\nstart=208896, size=41943040, type=EBD0A0A2-B9E5-4433-87C0-68B6B72699C7\n"
            subprocess.run(["sfdisk", str(a.target)], input=script, text=True, check=True, capture_output=True)
            with open(a.target, "r+b") as f:  # boot code in the protective MBR, as a BIOS-booting GRUB would leave
                f.write(b"\xeb\x63\x90" + bytes(range(1, 255)) * 1 + b"\x00" * 183)
            assert sector0(a.target)[510:512] == b"\x55\xaa" and sector0(a.target)[446 + 4] == 0xEE
        mbr_before, tbl_before = sector0(a.target), table(a.target)
        proc, listener = interrupt.boot(a, nvram, a.log, a.image)
        with a.log.open("ab") as log:
            try:
                with listener.accept()[0] as sock:
                    s = Serial(sock, log)
                    pick_menu8(s)
                    s.expect(r"Where to install \(number, Enter cancels\) > ", 60)
                    s.send("1\r")
                    if scenario == "hybrid":
                        s.expect(r"hybrid or unusual MBR", 30)
                        s.expect(b"Choose > ", 30)
                        print("hybrid: refused with the MBR message")
                    else:
                        s.expect(r"Kept exactly as they are on nvme0n1:", 30)
                        s.expect(rb"\(END\)|Apple|terms|agree|AGREE", 180)
                        s.send("q")
                        s.expect(r"Type AGREE to accept Apple's displayed license > ", 60)
                        s.send("AGREE\r")
                        s.expect(r"New password for the anathema account > ")
                        s.send(PASSWORD + "\r")
                        s.expect(r"Repeat password > ")
                        s.send(PASSWORD + "\r")
                        s.expect(r"Size \(Enter for standard\) > ")
                        s.send("\r")
                        m = s.expect(r"Type (INSTALL BESIDE \S+ \S+) to begin > ")
                        s.send(m.group(1).decode() + "\r")
                        s.expect(r"downloading macOS", 300)
                        print("odd-range: partitions made, download started")
            finally:
                proc.kill()
                proc.wait()
                listener.close()
        after_t = table(a.target)
        assert sector0(a.target) == mbr_before, f"{scenario}: sector 0 changed"
        assert after_t[0] == tbl_before[0] and after_t[1] == tbl_before[1], f"{scenario}: first/last usable LBA changed"
        kept = {p["node"].rsplit("p", 1)[-1] if "p" in p["node"] else p["node"][-1]: p for p in tbl_before[2]}
        now = {p["node"].rsplit("p", 1)[-1] if "p" in p["node"] else p["node"][-1]: p for p in after_t[2]}
        for k, p in kept.items():
            assert now.get(k, {}).get("start") == p["start"] and now[k]["size"] == p["size"], f"{scenario}: partition {k} changed"
        if scenario == "hybrid":
            assert len(after_t[2]) == len(tbl_before[2]), "hybrid: the table was changed"
        else:
            assert len(after_t[2]) > len(tbl_before[2]), "odd-range: no partitions were added"
        results.append(f"{scenario}: sector 0 identical, usable range {after_t[0]}..{after_t[1]} unchanged, "
                       f"{len(kept)} existing partitions identical, {len(after_t[2]) - len(tbl_before[2])} added")
    print("\n".join(results))
    print("sector0 ok")


if __name__ == "__main__":
    sys.exit(main())
