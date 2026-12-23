#!/usr/bin/env python3
"""The step that gives the loader its name, cut after every single write to the drive.

    sudo python3 test-loader-cuts.py TEST-PROGRAM DIR

TEST-PROGRAM is the installer crate's unit test program (`cargo test --no-run -p anathema-installer --lib`). Needs root for
a loop device, dm-log-writes and mounts; it uses nothing but files in DIR.

A boot partition like the one at the end of an installation is made in a file, and `fat::name_loader` runs on it while
dm-log-writes keeps every write in its order. Then, for every point in that list, the partition is put together as a cut
there leaves it, also with any one of the writes since the last flush missing (the drive's own cache), and `name_loader`
runs again, as "Carry on" does. The loader and the start menu have to be whole after that, every time. With Linux's rename
in its place (until 2026-12-23) one cut in seven left no loader."""
import hashlib, os, struct, subprocess, sys
from pathlib import Path

SIZE = 64 << 20
FILES = {"BOOT/BOOTX64.EFI": 69120, "Anathema/menu.efi": 69120, "Anathema/BOOTX64.EFI": 408576, "BOOT/.contentVisibility": 8}
NAME = "anathema-cuts"


def run(*cmd, **kw):
    return subprocess.run(cmd, check=True, capture_output=True, text=True, **kw).stdout.strip()


def loop(path):
    return run("losetup", "--find", "--show", str(path))


class Mounted:
    def __init__(self, dev, at):
        self.dev, self.at = dev, at

    def __enter__(self):
        run("mount", "-t", "vfat", "-o", "nodev,nosuid,noexec,flush", self.dev, str(self.at))

    def __exit__(self, *_):
        run("umount", str(self.at))


def place(test, dev):
    return subprocess.run([test, "--ignored", "--nocapture", "--exact", "platform::linux::fat::tests::name_loader_here"], capture_output=True, text=True, env={**os.environ, "ANATHEMA_TEST_ESP": str(dev)})


def content(name, size):
    return (hashlib.sha256(name.encode()).digest() * (size // 32 + 1))[:size]


def writes(log):
    """The log of dm-log-writes: (sector, bytes, flags) in the order they were done."""
    f = open(log, "rb")
    magic, version, count, sector = struct.unpack("<QQQI", f.read(28))
    assert magic == 0x6A736677736872 and version == 1, "not a log of dm-log-writes"
    at = sector
    for _ in range(count):
        f.seek(at)
        where, sectors, flags, n = struct.unpack("<QQQQ", f.read(32))
        at += sector
        data = b""
        # flags: 1 flush, 2 fua, 4 discard, 8 mark
        if sectors and not flags & 4:
            f.seek(at)
            data = f.read(sectors * 512)
            at += (len(data) + sector - 1) // sector * sector
        yield where * 512, data, flags


def main():
    test, d = os.path.abspath(sys.argv[1]), Path(sys.argv[2]).resolve()
    d.mkdir()
    base, log, mnt = d / "base.img", d / "log.img", d / "mnt"
    mnt.mkdir()
    for f, size in ((base, SIZE), (log, 4 * SIZE)):
        with open(f, "xb") as h:
            h.truncate(size)
    run("mkfs.vfat", "-F", "32", "-s", "1", "-n", "EFI", str(base))
    dev, ldev = loop(base), loop(log)
    try:
        with Mounted(dev, mnt):
            for f, size in FILES.items():
                p = mnt / "EFI" / f.replace("BOOTX64.EFI", "BOOTX64.LDR")
                p.parent.mkdir(parents=True, exist_ok=True)
                p.write_bytes(content(f, size))
        os.sync()
        before = base.read_bytes()
        run("dmsetup", "create", NAME, "--table", f"0 {SIZE // 512} log-writes {dev} {ldev}")
        try:
            r = place(test, f"/dev/mapper/{NAME}")
            assert r.returncode == 0 and "menu: true" in r.stdout, r.stdout + r.stderr
        finally:
            run("dmsetup", "remove", "--retry", NAME)
    finally:
        run("losetup", "-d", dev)
        run("losetup", "-d", ldev)
    entries = list(writes(log))
    cuts = [(n, None) for n in range(len(entries) + 1)]
    # the drive's own cache: any one write since the last flush may not have arrived though later ones did
    since = 0
    for i, (_, data, flags) in enumerate(entries):
        if flags & 1:
            since = i
        cuts += [(i + 1, j) for j in range(since, i) if data and entries[j][1] and not entries[j][2] & 3]
    assert any(data for _, data, _ in entries), "nothing was written"
    bad = []
    for n, lost in cuts:
        image = bytearray(before)
        for i, (at, data, _) in enumerate(entries[:n]):
            if i != lost:
                image[at:at + len(data)] = data
        cut = d / "cut.img"
        cut.write_bytes(image)
        r = place(test, cut)
        dev = loop(cut)
        try:
            run("fsck.vfat", "-n", dev)
            with Mounted(dev, mnt):
                got = {f: (mnt / "EFI" / f).read_bytes() == content(f, s) if (mnt / "EFI" / f).exists() else None for f, s in FILES.items()}
                got["nothing waits"] = not list(mnt.glob("EFI/*/*.LDR"))
        except (subprocess.CalledProcessError, OSError) as e:
            got = {"error": False}
            print(e, getattr(e, "stdout", ""))
        finally:
            run("losetup", "-d", dev)
        if r.returncode or not all(got.values()):
            bad.append((n, lost))
            print(f"cut after write {n}" + (f", write {lost} lost" if lost is not None else "") + f": the loader is not whole: {got}", flush=True)
    plain = sum(l is None for _, l in cuts)
    print(f"{len(entries)} writes; {plain} cuts, {sum(l is None for _, l in bad)} bad; {len(cuts) - plain} cuts with one lost write, {sum(l is not None for _, l in bad)} bad")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
