#!/usr/bin/env python3
"""What the drive screen says about drives that hold something, in QEMU with image files as drives.

  e2e-partitions.py anathema-installer.img reasons --license-sha256 HEX --out DIR

`reasons` attaches a full drive like one Windows is on, a Linux drive whose free space is in pieces, an old drive with an
MBR and an empty one, looks at each on the screen, and compares every byte of all of them before and after: looking must
change nothing. Never point this at real disks: it makes its own sparse files and refuses names that exist.
"""
import argparse
import json
import os
import struct
import subprocess
import sys
import time
from importlib.machinery import SourceFileLoader
from pathlib import Path

HERE = Path(__file__).resolve().parent
eb = SourceFileLoader("e2e_beside", str(HERE / "e2e-beside.py")).load_module()
ENV = eb.ENV
MIB, GIB = 1 << 20, 1 << 30
ESP_T, LINUX_T = eb.ESP_T, eb.LINUX_T
MSR_T = "E3C9E316-0B5C-4DB8-817D-F92DF00215AE"
DATA_T = "EBD0A0A2-B9E5-4433-87C0-68B6B72699C7"
WINRE_T = "DE94BBA4-06D1-4D40-A16A-BFD50179D6AC"


def make_drive(path, size, parts):
    """parts: (type, start MiB, size MiB, name, what). `what` is esp:FOLDER, ntfs, bitlocker, ext4 or raw. Every section
    gets random data at its first and last MiB (behind the signature) and in the middle."""
    eb.make_gpt(path, size, [(t, s * 2048, (s + n) * 2048 - 1, name) for t, s, n, name, _ in parts])
    fill(path, [(s * MIB, n * MIB, what) for _, s, n, _, what in parts])


def fill(path, sections):
    for start, size, what in sections:
        if what.startswith("esp:"):
            fat = f"{path}@@{start}"
            subprocess.run(["mformat", "-i", fat, "-F", "-T", str(size // 512), "-v", "ESP", "::"], check=True, env=ENV)
            subprocess.run(["mmd", "-i", fat, "::EFI", "::EFI/" + what[4:]], check=True, env=ENV)
            note = Path(str(path) + ".note")
            note.write_bytes(os.urandom(100000))
            subprocess.run(["mcopy", "-i", fat, str(note), f"::EFI/{what[4:]}/loader.efi"], check=True, env=ENV)
            note.unlink()
            continue
        with open(path, "r+b") as f:
            if what == "ext4":
                # a real file system, made in the file at the section's place
                subprocess.run(["mke2fs", "-q", "-F", "-t", "ext4", "-L", "linux", "-E", f"offset={start},lazy_itable_init=1,lazy_journal_init=1", str(path), f"{size // 1024}k"], check=True, stderr=subprocess.DEVNULL)
                at = [start + size // 2]
            else:
                sig = {"ntfs": b"\xeb\x52\x90NTFS    ", "bitlocker": b"\xeb\x58\x90-FVE-FS-"}.get(what)
                if sig:
                    f.seek(start)
                    f.write(sig.ljust(510, b"\0") + b"\x55\xaa")
                at = [start + 4096 * 17, start + size // 2, start + size - MIB]
            for a in at:
                f.seek(a)
                f.write(os.urandom(min(MIB, size // 4) - 4096 * 17 if a == start + 4096 * 17 else min(MIB, size // 4)))


def make_mbr(path, size, parts):
    """An old drive: (type byte, start MiB, size MiB, what) in the four slots of sector 0."""
    mbr = bytearray(os.urandom(440).ljust(512, b"\0"))
    for i, (t, s, n, _) in enumerate(parts):
        struct.pack_into("<BBBBBBBBII", mbr, 446 + 16 * i, 0x80 if i == 0 else 0, 0xFE, 0xFF, 0xFF, t, 0xFE, 0xFF, 0xFF, s * 2048, n * 2048)
    mbr[510:512] = b"\x55\xaa"
    with open(path, "xb") as f:
        f.truncate(size)
        f.write(mbr)
    fill(path, [(s * MIB, n * MIB, what) for _, s, n, what in parts])


def windows_like(path, gib, what="ntfs"):
    total = gib * 1024
    make_drive(path, gib * GIB, [(ESP_T, 1, 100, "EFI system partition", "esp:Microsoft"), (MSR_T, 101, 16, "Microsoft reserved partition", "raw"),
                                 (DATA_T, 117, total - 117 - 700, "Basic data partition", what), (WINRE_T, total - 700, 699, "", "ntfs")])


def reasons(a):
    out = a.out
    win, linux, old, empty = out / "windows.raw", out / "linux.raw", out / "old.raw", out / "empty.raw"
    windows_like(win, 300)
    make_drive(linux, 400 * GIB, [(ESP_T, 1, 512, "EFI", "esp:ubuntu"), (LINUX_T, 60_000, 150_000, "root", "ext4"), (LINUX_T, 280_000, 60_000, "home", "ext4")])
    make_mbr(old, 250 * GIB, [(7, 1, 100, "ntfs"), (7, 101, 200_000, "ntfs")])
    with open(empty, "xb") as f:
        f.truncate(200 * GIB)
    drives = [(win, "WINDOWS000001"), (linux, "LINUX00000001"), (old, "OLDDRIVE00001"), (empty, "EMPTY00000001")]
    before = {s: eb.digest_whole(p) for p, s in drives}
    run = eb.Run(a, "install", drives)
    d, seen, checks = run.d, {}, {}
    try:
        st = run.to_disk_screen()
        for x in st["disks"]:
            seen[x["serial"]] = {"table": x["table"], "systems": x["systems"], "refusal": x["refusal"], "parts": [(p["number"], p["kind"], p["fs"], p["reserved"]) for p in x["parts"]]}
        for _, serial in drives:
            run.pick_drive(serial)
            w = d.widgets()
            ticks = [(x["label"], x["enabled"]) for x in w if x["kind"] == "tick"]
            install = next(x["enabled"] for x in w if x["label"] == "Install…")
            seen[serial].update(ticks=ticks, install=install)
            run.shot(f"disk-{serial}")
            if any(x["label"] == "How to make room…" for x in w):
                d.click("How to make room…")
                time.sleep(1)
                seen[serial]["room"] = [x["label"] for x in d.widgets() if x["kind"] not in ("button", "link")][-12:]
                run.shot(f"room-{serial}")
                d.click("Close")
                time.sleep(1)
        off = lambda serial, text: any(text in label and not on for label, on in seen[serial]["ticks"])
        checks = {
            "windows: full, nothing ticked, install shut": off("WINDOWS000001", "there’s no free space") and not seen["WINDOWS000001"]["install"],
            "linux: free space in pieces": off("LINUX00000001", "in 3 pieces") and not seen["LINUX00000001"]["install"],
            "mbr: the old kind of table": off("OLDDRIVE00001", "(MBR)") and not seen["OLDDRIVE00001"]["install"],
            "empty: ready to install": seen["EMPTY00000001"]["install"] and not seen["EMPTY00000001"]["ticks"],
        }
    finally:
        run.finish()
    for p, s in drives:
        checks[f"{s}: every byte as before"] = eb.digest_whole(p) == before[s]
    finish(a, "reasons", {"seen": seen, "checks": checks})


def finish(a, name, result):
    result["ok"] = bool(result["checks"]) and all(result["checks"].values())
    text = json.dumps(result, indent=1, ensure_ascii=False)
    (a.out / f"{name}.json").write_text(text + "\n")
    print(text, flush=True)
    if not result["ok"]:
        raise SystemExit("FAILED: " + ", ".join(k for k, v in result["checks"].items() if not v))


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("image", type=Path, help="the installer's USB stick image")
    ap.add_argument("scenario", choices=["reasons"])
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--license-sha256", required=True)
    ap.add_argument("--port", type=int, default=17940)
    ap.add_argument("--mem", type=int, default=3000)
    ap.add_argument("--smp", type=int, default=2)
    ap.add_argument("--ovmf-code")
    ap.add_argument("--ovmf-vars")
    a = ap.parse_args()
    if not a.ovmf_code:
        found = next(((c, v) for c, v in eb.e2e.OVMF if os.path.exists(c) and os.path.exists(v)), None)
        if not found:
            raise SystemExit("OVMF not found")
        a.ovmf_code, a.ovmf_vars = found
    a.out = a.out.resolve()
    a.out.mkdir(parents=True, exist_ok=True)
    globals()[a.scenario.replace("-", "_")](a)


if __name__ == "__main__":
    sys.exit(main())
