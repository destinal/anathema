#!/usr/bin/env python3
"""Makes a TEST image from a finished installer image: one that takes ready files (translations made by an earlier
installation) from a drive of the VM instead of making them again. For test installations only.

    cargo build --release -p anathema-core --features ready-files --target x86_64-unknown-linux-musl
    ready-image.py --in anathema-installer.img --core anathema-core --installer anathema-installer --out test.img

The two programs and the marker /etc/anathema/ready-files are added behind the image's own files; its translator,
runtime, kexts, kernel and base system stay as they are. The programs have to come from the commit the image was
made from (plus this feature), or the test is about another installer. pack-from-bundle.sh refuses all three.
Needs mtools and zstd.
"""
import argparse
import os
import shutil
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import mkefi

MAGIC = b"ANATHEMA-TEST ready files 1\n"  # crates/anathema-core/src/ready.rs
SHOWN = b"TEST: uses ready files"


def cpio(files):
    """A newc archive of {path: (mode, bytes)}, owned by root."""
    out = bytearray()
    for n, (name, (mode, data)) in enumerate([*files.items(), ("TRAILER!!!", (0, b""))]):
        raw = name.encode() + b"\0"
        out += b"070701" + b"".join(b"%08x" % v for v in (n + 1, mode, 0, 0, 1, 0, len(data), 0, 0, 0, 0, len(raw), 0)) + raw
        out += bytes(-len(out) % 4) + data
        out += bytes(-len(out) % 4)
    return bytes(out)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--in", dest="source", type=Path, required=True)
    ap.add_argument("--core", type=Path, required=True)
    ap.add_argument("--installer", type=Path, required=True)
    ap.add_argument("--out", type=Path, required=True)
    a = ap.parse_args()
    core, installer = a.core.read_bytes(), a.installer.read_bytes()
    if MAGIC not in core:
        sys.exit(f"{a.core} was not built with --features ready-files")
    if SHOWN not in installer:
        sys.exit(f"{a.installer} does not say on its screen that it is a test: build it from a checkout that has this script")
    env = {**os.environ, "MTOOLS_SKIP_CHECK": "1"}
    work = a.out.with_name(a.out.name + ".work")
    work.mkdir()
    try:
        old = f"{a.source}@@{1 << 20}"
        get = lambda name, to: subprocess.run(["mcopy", "-n", "-s", "-i", old, name, str(to)], check=True, env=env)
        get("::EFI/BOOT/BOOTX64.EFI", work / "old.efi")
        get("::anathema/wifi.sqfs", work / "wifi.sqfs")
        get("::anathema/image-id", work / "image-id")
        get("::LICENSES", work / "LICENSES")
        listed = subprocess.run(["mdir", "-b", "-i", old, "::anathema"], check=True, env=env, stdout=subprocess.PIPE, text=True).stdout
        firmware = []
        if "macos.firmware" in listed:  # images up to 0.1.4 have none
            get("::anathema/macos.firmware", work / "macos.firmware")
            get("::anathema/macos.firmware.txt", work / "macos.firmware.txt")
            firmware = ["--macos-firmware", str(work / "macos.firmware")]
        pe = (work / "old.efi").read_bytes()
        part = {n: mkefi.get(pe, n) for n in (".linux", ".initrd", ".cmdline")}
        more = cpio({
            "etc/anathema/ready-files": (0o100644, b"test image\n"),
            "opt/anathema/anathema-core": (0o100755, core),
            "usr/bin/anathema-installer": (0o100755, installer),
        })
        packed = subprocess.run(["zstd", "-q", "-10", "-c"], input=more, stdout=subprocess.PIPE, check=True).stdout
        # the kernel unpacks one archive after the other, the later one wins; each starts at a multiple of four
        initrd = part[".initrd"] + bytes(-len(part[".initrd"]) % 4) + packed
        (work / "new.efi").write_bytes(mkefi.build(pe, part[".linux"], initrd, part[".cmdline"].split(b"\0")[0].decode()))
        subprocess.run([sys.executable, str(Path(__file__).with_name("mkimage.py")), "--efi", str(work / "new.efi"), "--pack", str(work / "wifi.sqfs"),
                        "--id", (work / "image-id").read_text().strip(), "--licenses", str(work / "LICENSES"), *firmware, "--out", str(a.out)], check=True)
    finally:
        shutil.rmtree(work)
    print(f"{a.out}: a TEST image, it uses ready files. Never give it to anyone.")


if __name__ == "__main__":
    main()
