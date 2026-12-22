"""Which drives the text installer touches and which it leaves alone, in QEMU, one scenario per boot (the drive is nvme0n1).

  blank       menu 4 on a blank drive: offered, goes as far as the download, three partitions made.
  beside      menu 8 on a GPT drive with free space beside a partition full of data: offered, the existing partitions and
              their contents identical, ours added.
  odd-range   the same with boot code in sector 0 and a table with its own first and last usable LBA: all of it stays.
  hybrid      menu 8 on a drive with a hybrid MBR: refused, unchanged.
  unknown     menus 4 and 8 on a drive that is one big partition of data nobody recognises, zeros at its
              start: not offered, unchanged.
  full        menus 4 and 8 on a drive whose partitions leave no room: not offered, unchanged.
  random      menu 4 on a drive full of data without a signature: "Not offered", every sampled byte unchanged.
  raid        menu 4 on a drive carrying a RAID superblock and no table: refused, unchanged.
  raid-gpt    menu 8 on a GPT drive with free space that also carries a RAID superblock: refused, unchanged.
  short-gpt   menu 8 on a GPT made on a smaller drive and copied to a bigger one (backup table not at the end): refused.
  damaged     menu 9 on a finished install whose boot partition is damaged: says so, offers nothing, unchanged.
  finished    menu 9 on a finished install with its loader in place: offers nothing, unchanged.
  waiting     menu 9 on an install cut just before the loader got its name: offered, erased, then menu 4 offers the drive.
  swap-blank  menu 4: the drive is replaced (hot-unplugged, another one with the same serial plugged in) after the choice and
              before the first write. Refused, and the drive that came in its place is untouched.
  swap-beside the same for menu 8.
  mbr-size    menu 8 on a GPT drive whose protective entry holds another size and whose sector 0 has boot code: sgdisk really
              rewrites the size when it makes our partitions. The installer must say it put sector 0 back, and sector 0 must
              be byte for byte what it was.

A refused drive counts as untouched when a sha256 over everything it holds is the same before and after. The images are
sparse files, so the hash covers each stretch of data and the position of every hole: a write of zeros into a hole shows too.

    python3 drives.py --core anathema-core IMAGE WORKDIR OVMF_CODE OVMF_VARS [scenario ...]
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import time

from e2e import PASSWORD, Serial, partitions, sh

GIB = 1 << 30
MIB = 1 << 20
SIZE = 119 * GIB
SCENARIOS = ("blank", "beside", "odd-range", "hybrid", "unknown", "full", "random", "raid", "raid-gpt", "short-gpt", "damaged", "finished", "waiting", "swap-blank",
             "swap-beside", "mbr-size")
SECTOR = 512
# The text of Apple's licence for 26C62 that was read before these tests were allowed to type AGREE.
LICENCE = "b88e92f33a05ecd7ffd7b4c0dde34c985658f24cf24ca5724634b5c078cec523"


def check_licence(core):
    """The core shows the licence without accepting anything. Another text than the reviewed one: nobody agreed to it."""
    with tempfile.TemporaryDirectory() as tmp:
        said = subprocess.run([str(core.resolve()), "fetch", "--cache", tmp], text=True, capture_output=True, stdin=subprocess.DEVNULL).stdout
    for line in said.splitlines():
        event = json.loads(line) if line.startswith("{") else {}
        if event.get("event") == "license":
            digest = hashlib.sha256(event["text"].encode()).hexdigest()
            if digest != LICENCE:
                raise SystemExit(f"Apple's licence is not the reviewed one ({digest}). Not agreeing to it.")
            print("licence: the reviewed text", flush=True)
            return
    raise SystemExit("the core showed no licence")


def sample_places(size):
    return sorted({0, size - MIB, *(size // 17 * n // MIB * MIB for n in range(1, 17))})


def fingerprint(path):
    """sha256 over the whole drive image: the offset and bytes of every stretch of data, and so where the holes are. A
    hole that gets zeros written into it becomes data and changes the hash."""
    h = hashlib.sha256()
    with open(path, "rb") as f:
        fd, end, at = f.fileno(), f.seek(0, 2), 0
        h.update(end.to_bytes(8, "big"))
        while at < end:
            try:
                start = os.lseek(fd, at, os.SEEK_DATA)
            except OSError:  # ENXIO: nothing but a hole is left
                break
            stop = os.lseek(fd, start, os.SEEK_HOLE)
            h.update(start.to_bytes(8, "big") + stop.to_bytes(8, "big"))
            f.seek(start)
            left = stop - start
            while left:
                chunk = f.read(min(left, 16 * MIB))
                h.update(chunk)
                left -= len(chunk)
            at = stop
    return h.hexdigest()


def make_gpt_with_free_space(path):
    sh("sgdisk", "-n", "1:2048:+100M", "-t", "1:ef00", "-n", "2:0:+5G", "-t", "2:0700", str(path))
    fill(path)


def fill(path):
    """Data without a signature at the start, in the middle and at the end of each partition."""
    with open(path, "r+b") as f:
        for p in partitions(path):
            for at in (0, p["size"] // 2 * SECTOR, p["size"] * SECTOR - 4 * MIB):
                f.seek(p["start"] * SECTOR + at)
                f.write(os.urandom(4 * MIB))


def contents(path, parts):
    """sha256 of each partition's bytes, holes read as zeros."""
    out = []
    with open(path, "rb") as f:
        for p in parts:
            h, left = hashlib.sha256(), p["size"] * SECTOR
            f.seek(p["start"] * SECTOR)
            while left:
                chunk = f.read(min(left, 16 * MIB))
                h.update(chunk)
                left -= len(chunk)
            out.append(h.hexdigest())
    return out


def usable(path):
    t = json.loads(sh("sfdisk", "--json", str(path)))["partitiontable"]
    return t["firstlba"], t["lastlba"]


def odd_sector0(path):
    """Boot code, and a protective entry that says 0xFFFFFFFF, which sgdisk 1.0.10 replaces by the real size when it saves. Returns sector 0 as it is now."""
    with open(path, "r+b") as f:
        f.write(bytes(range(1, 241)) * 1 + b"BOOTCODE-OF-ANOTHER-SYSTEM".ljust(200, b"."))
        f.seek(446 + 12)
        f.write((0xFFFFFFFF).to_bytes(4, "little"))
        f.seek(0)
        return f.read(512)


def raid_superblock(path):
    """A version 0.90 md superblock where a RAID member has it, in the last 64 KiB-aligned block before the end."""
    with open(path, "r+b") as f:
        size = f.seek(0, 2)
        f.seek((size & ~0xFFFF) - 0x10000)
        f.write(bytes.fromhex("fc4e2ba9") + bytes(4) + (90).to_bytes(4, "little") + bytes(4096 - 12))


def final_install(path, esp_files):
    """The table a finished install has. `esp_files` maps paths in the boot partition to their content; None leaves the
    partition without a file system (a damaged one)."""
    sh("sgdisk", "-n", "1:2048:+200M", "-t", "1:ef00", "-c", "1:Anathema EFI", "-n", "2:0:+30G", "-t", "2:af0a",
       "-c", "2:Anathema macOS", str(path))
    if esp_files is None:
        with open(path, "r+b") as f:
            f.seek(MIB)
            f.write(os.urandom(4 * MIB))
        return
    fat = Path(str(path) + ".esp")
    fat.unlink(missing_ok=True)
    with fat.open("wb") as f:
        f.truncate(200 * MIB)
    sh("mkfs.fat", "-F", "32", str(fat))
    for folder in ("EFI", "EFI/BOOT", "anathema"):
        subprocess.run(["mmd", "-i", str(fat), "::/" + folder], check=True, capture_output=True)
    for name, data in esp_files.items():
        src = Path(str(path) + ".tmp")
        src.write_bytes(data)
        sh("mcopy", "-i", str(fat), str(src), "::/" + name)
        src.unlink()
    with open(path, "r+b") as f, fat.open("rb") as g:
        f.seek(MIB)
        shutil.copyfileobj(g, f)
    fat.unlink()


def prepare(scenario, path):
    path.unlink(missing_ok=True)
    with path.open("xb") as f:
        f.truncate(SIZE)
    if scenario in ("swap-blank", "swap-beside"):
        if scenario == "swap-beside":
            make_gpt_with_free_space(path)
        return
    if scenario == "random":
        with open(path, "r+b") as f:  # no signature, and not at the start: only a drive read in many places shows it
            f.seek(SIZE // 17 * 9 // MIB * MIB)
            f.write(os.urandom(MIB))
    elif scenario == "raid":
        raid_superblock(path)
    elif scenario == "raid-gpt":
        make_gpt_with_free_space(path)
        raid_superblock(path)
    elif scenario in ("beside", "mbr-size"):
        make_gpt_with_free_space(path)
    elif scenario == "odd-range":
        table = (f"label: gpt\nfirst-lba: 4096\nlast-lba: {SIZE // SECTOR - 8192}\n\nstart=4096, size=204800, type=U\n"
                 "start=208896, size=10485760, type=EBD0A0A2-B9E5-4433-87C0-68B6B72699C7\n")
        subprocess.run(["sfdisk", str(path)], input=table, text=True, check=True, capture_output=True)
        fill(path)
        with open(path, "r+b") as f:  # as a BIOS-booting GRUB leaves it
            f.write(b"\xeb\x63\x90" + bytes(range(1, 255)) + bytes(183))
    elif scenario == "hybrid":
        make_gpt_with_free_space(path)
        sh("sgdisk", "-h", "1:2", str(path))
    elif scenario == "unknown":
        sh("sgdisk", "-n", "1:0:0", "-t", "1:8300", str(path))
        fill(path)
        with open(path, "r+b") as f:  # its start is zeros: only a partition read in many places shows the data
            f.seek(MIB)
            f.write(bytes(4 * MIB))
    elif scenario == "full":
        sh("sgdisk", "-n", "1:2048:+100M", "-t", "1:ef00", "-n", "2:0:+80G", "-t", "2:0700", "-n", "3:0:0", "-t", "3:8300", str(path))
        fill(path)
    elif scenario == "short-gpt":
        with path.open("r+b") as f:
            f.truncate(112 * GIB)
        make_gpt_with_free_space(path)
        with path.open("r+b") as f:
            f.truncate(SIZE)
    elif scenario == "damaged":
        final_install(path, None)
    elif scenario == "finished":
        final_install(path, {"EFI/BOOT/BOOTX64.EFI": b"MZ loader", "anathema/xargs.txt": b"-v\n"})
    elif scenario == "waiting":
        final_install(path, {"EFI/BOOT/BOOTX64.LDR": b"MZ loader", "anathema/xargs.txt": b"-v\n"})


def hmp(port, *commands):
    with socket.create_connection(("127.0.0.1", port), timeout=30) as m:
        m.recv(4096)
        for c in commands:
            m.sendall(c.encode() + b"\n")
            time.sleep(1)
            m.recv(65536)


def boot(a, nvram, log_path, stick):
    """Start the VM; returns (process, listener) so the caller can drive the serial console."""
    listener = socket.socket()
    listener.bind(("127.0.0.1", 0))
    listener.listen(1)
    listener.settimeout(60)
    qemu = [os.getenv("QEMU", "qemu-system-x86_64"), "-machine", "q35,accel=kvm", "-cpu", "host", "-m", str(a.mem),
            "-smp", str(a.smp), "-display", "none", "-monitor", "none",
            "-serial", f"tcp:127.0.0.1:{listener.getsockname()[1]}",
            "-drive", f"if=pflash,format=raw,readonly=on,file={a.code}", "-drive", f"if=pflash,format=raw,file={nvram}",
            "-device", "qemu-xhci", "-drive", f"if=none,id=stick,format=raw,file={stick}",
            "-device", "usb-storage,drive=stick,bootindex=1",
            "-drive", f"if=none,id=target,format=raw,file={a.target},cache=unsafe",
            "-device", "nvme,serial=ANATHEMA0001,drive=target,bootindex=2", "-nic", "user,model=e1000", "-no-reboot",
            "-name", "online-e2e"]
    return subprocess.Popen(qemu), listener


def to_menu(s):
    s.expect(b"online installer", 120)
    s.send("s")
    s.expect(b"Choose > ", 300)


def boot_hot(a, nvram, log_path, target, other):
    """boot() with the target behind a hot-pluggable root port, a spare drive that is not plugged in, and a monitor."""
    listener = socket.socket()
    listener.bind(("127.0.0.1", 0))
    listener.listen(1)
    listener.settimeout(60)
    free = socket.socket()
    free.bind(("127.0.0.1", 0))
    mon = free.getsockname()[1]
    free.close()
    qemu = [os.getenv("QEMU", "qemu-system-x86_64"), "-machine", "q35,accel=kvm", "-cpu", "host", "-m", str(a.mem),
            "-smp", str(a.smp), "-display", "none", "-monitor", f"tcp:127.0.0.1:{mon},server,nowait",
            "-serial", f"tcp:127.0.0.1:{listener.getsockname()[1]}",
            "-drive", f"if=pflash,format=raw,readonly=on,file={a.code}", "-drive", f"if=pflash,format=raw,file={nvram}",
            "-device", "qemu-xhci", "-drive", f"if=none,id=stick,format=raw,file={a.image}",
            "-device", "usb-storage,drive=stick,bootindex=1",
            "-device", "pcie-root-port,id=rp1,chassis=1,slot=1",
            "-drive", f"if=none,id=target,format=raw,file={target},cache=unsafe",
            "-drive", f"if=none,id=other,format=raw,file={other},cache=unsafe",
            "-device", "nvme,id=nv1,serial=ANATHEMA0001,drive=target,bus=rp1,bootindex=2",
            "-nic", "user,model=e1000", "-no-reboot", "-name", "online-e2e"]
    return subprocess.Popen(qemu), listener, mon


def swap_drive(mon):
    """Out with the drive and in with another one of the same serial number, as if a stick were pulled and replaced."""
    hmp(mon, "device_del nv1")
    time.sleep(6)
    hmp(mon, "device_add nvme,id=nv2,serial=ANATHEMA0001,drive=other,bus=rp1")
    time.sleep(6)


def start_install(s, menu, swap=None, restored=False):
    """Everything after the drive is chosen, to the point where the download has started."""
    s.expect(rb"\(END\)|Apple|terms|agree|AGREE", 180)
    s.send("q")
    s.expect(r"Type AGREE to accept Apple's displayed license > ", 60)
    s.send("AGREE\r")
    s.expect(r"New password for the anathema account > ")
    s.send(PASSWORD + "\r")
    s.expect(r"Repeat password > ")
    s.send(PASSWORD + "\r")
    s.expect(r"Size \(Enter for standard\) > ")
    s.send("1\r" if menu == 4 else "\r")
    m = s.expect(r"Type ((?:ERASE|INSTALL BESIDE) \S+ \S+) to begin > ")
    if swap:
        swap()
    s.send(m.group(1).decode() + "\r")
    if restored:
        s.expect(r"sector 0 was rewritten by the partition tool and has been restored", 120)
    if swap:
        s.expect(r"Drive was removed or replaced", 120)
        s.expect(b"Choose > ", 60)
        return
    s.expect(r"downloading macOS", 300)


def odd_read(path):
    with open(path, "rb") as f:
        return f.read(512)


def run_scenario(a, scenario, nvram, log_path):
    target = a.work / f"{scenario}.raw"
    prepare(scenario, target)
    a.target = target
    sector0_before = odd_sector0(target) if scenario == "mbr-size" else None
    before, first_sector = fingerprint(target), odd_read(target)
    table_before = partitions(target) if scenario in ("beside", "odd-range", "hybrid", "unknown", "full", "mbr-size", "raid-gpt", "short-gpt", "damaged", "finished", "waiting") else []
    range_before = usable(target) if table_before else None
    contents_before = contents(target, table_before) if scenario in ("beside", "odd-range", "mbr-size") else None
    shutil.copyfile(a.vars, nvram)
    other, other_before, swap = None, None, None
    if scenario.startswith("swap-"):
        # what comes in its place has the same serial number. For menu 4 it is also blank, so that nothing but the drive's
        # generation tells it from the one that was chosen. For menu 8 it has a table of its own, with a partition added.
        other = a.work / f"{scenario}-other.raw"
        prepare("beside" if scenario == "swap-beside" else scenario, other)
        if scenario == "swap-beside":
            sh("sgdisk", "-n", "3:0:+1G", "-t", "3:8300", str(other))
            with open(other, "r+b") as f:
                f.seek(SIZE // 2)
                f.write(os.urandom(MIB))
        other_before = fingerprint(other)
        proc, listener, mon = boot_hot(a, nvram, log_path, target, other)
        swap = lambda: swap_drive(mon)
    else:
        proc, listener = boot(a, nvram, log_path, a.image)
    said = ""
    with log_path.open("ab") as log:
        try:
            with listener.accept()[0] as sock:
                s = Serial(sock, log)
                to_menu(s)
                if scenario == "blank":
                    s.send("4\r")
                    s.expect(r"nvme0n1 .*serial ending", 60)
                    s.expect(r"Destination name \(Enter cancels\) > ", 60)
                    s.send("nvme0n1\r")
                    start_install(s, 4)
                    said = "offered, partitions made, download started"
                elif scenario in ("beside", "odd-range", "mbr-size"):
                    s.send("8\r")
                    m = s.expect(r"  (\d+)  nvme0n1  .*free space", 60)
                    s.expect(r"Where to install \(number, Enter cancels\) > ", 30)
                    s.send(m.group(1).decode() + "\r")
                    s.expect(r"Kept exactly as they are on nvme0n1:", 30)
                    start_install(s, 8, restored=scenario == "mbr-size")
                    said = ("offered, existing partitions kept, ours added, download started"
                            if scenario != "mbr-size" else "sgdisk rewrote sector 0, the installer put it back")
                elif scenario == "swap-blank":
                    s.send("4\r")
                    s.expect(r"Destination name \(Enter cancels\) > ", 60)
                    s.send("nvme0n1\r")
                    start_install(s, 4, swap)
                    said = "a blank drive with the same serial came in its place after the choice: refused, nothing written"
                elif scenario == "swap-beside":
                    s.send("8\r")
                    m = s.expect(r"  (\d+)  nvme0n1  .*free space", 60)
                    s.expect(r"Where to install \(number, Enter cancels\) > ", 30)
                    s.send(m.group(1).decode() + "\r")
                    s.expect(r"Kept exactly as they are on nvme0n1:", 30)
                    start_install(s, 8, swap)
                    said = "drive replaced after the choice: refused, nothing written"
                elif scenario == "random":
                    s.send("4\r")
                    s.expect(r"nvme0n1 .*Not offered: contains data we don't recognise, may be encrypted", 60)
                    s.expect(r"No empty, non-removable SATA/NVMe drive", 30)
                    s.expect(b"Choose > ")
                    said = "menu 4: Not offered, may be encrypted"
                elif scenario == "hybrid":
                    s.send("8\r")
                    s.expect(r"Where to install \(number, Enter cancels\) > ", 60)
                    s.send("1\r")
                    s.expect(r"hybrid or unusual MBR", 30)
                    s.expect(b"Choose > ")
                    said = "menu 8: refused, hybrid MBR"
                elif scenario in ("raid", "unknown", "full"):
                    s.send("4\r")
                    s.expect(r"No empty, non-removable SATA/NVMe drive", 60)
                    s.expect(b"Choose > ")
                    s.send("8\r")
                    s.expect(r"No internal GPT disk", 60)
                    s.expect(b"Choose > ")
                    said = "menus 4 and 8: refused"
                elif scenario in ("raid-gpt", "short-gpt"):
                    s.send("8\r")
                    if scenario == "short-gpt":
                        s.expect(r"nvme0n1 .*Not offered: the backup of the partition table is not at the end", 60)
                    s.expect(r"No internal GPT disk", 60)
                    s.expect(b"Choose > ")
                    said = "menu 8: " + ("never listed (the drive reads as a RAID member)" if scenario == "raid-gpt"
                                         else "Not offered, backup table not at the end")
                elif scenario == "damaged":
                    s.send("9\r")
                    s.expect(r"nvme0n1 .*finished install with a damaged boot partition.*nothing was changed", 60)
                    s.expect(r"No drive with an unfinished Anathema install was found", 30)
                    s.expect(b"Choose > ")
                    said = "menu 9: says damaged finished install, offers nothing"
                elif scenario == "finished":
                    s.send("9\r")
                    s.expect(r"No drive with an unfinished Anathema install was found", 60)
                    s.expect(b"Choose > ")
                    said = "menu 9: offers nothing"
                elif scenario == "waiting":
                    s.send("9\r")
                    s.expect(r"nvme0n1 .*\(unfinished Anathema install\)", 60)
                    s.expect(r"Drive to erase \(Enter cancels\) > ")
                    s.send("nvme0n1\r")
                    m = s.expect(r"Type (ERASE UNFINISHED \S+ \S+) to begin > ")
                    s.send(m.group(1).decode() + "\r")
                    s.expect(r"erased the unfinished install on nvme0n1", 120)
                    s.expect(b"Choose > ")
                    s.send("4\r")
                    s.expect(r"nvme0n1 .*serial ending", 60)
                    s.expect(r"Destination name \(Enter cancels\) > ", 30)
                    s.send("\r")
                    s.expect(b"Choose > ")
                    said = "menu 9: offered, erased, menu 4 offers the drive afterwards"
        finally:
            proc.kill()
            proc.wait()
            listener.close()
    after = fingerprint(target)
    if other:
        assert fingerprint(other) == other_before, f"{scenario}: the drive that came in its place was written to"
        other.unlink(missing_ok=True)
    table_after = partitions(target) if table_before and scenario != "waiting" else []
    if scenario in ("blank",):
        names = [p.get("name") for p in partitions(target)]
        assert names == ["Anathema EFI", "Anathema macOS", "Anathema build"], f"{scenario}: unexpected table {names}"
    elif scenario in ("beside", "odd-range", "mbr-size"):
        if scenario == "mbr-size":
            assert odd_read(target) == sector0_before, "mbr-size: sector 0 is not what it was"
        kept = [(p["start"], p["size"]) for p in table_before]
        now = [(p["start"], p["size"]) for p in table_after]
        assert all(k in now for k in kept) and len(now) > len(kept), f"{scenario}: existing partitions changed or none added"
        assert odd_read(target) == first_sector, f"{scenario}: sector 0 changed"
        assert usable(target) == range_before, f"{scenario}: the first or last usable LBA changed"
        assert contents(target, table_before) == contents_before, f"{scenario}: an existing partition's bytes changed"
    elif scenario == "waiting":
        assert not subprocess.run(["sfdisk", "--json", str(target)], text=True, capture_output=True).stdout.count('"partitions"'), \
            "the drive still has partitions"
        assert not sh("wipefs", "--no-act", "--noheadings", "--output", "TYPE", str(target)).strip(), "signatures remain"
    else:
        assert after == before, f"{scenario}: the drive was changed"
        if table_before:
            assert table_after == table_before, f"{scenario}: the partition table was changed"
    target.unlink(missing_ok=True)
    return f"{scenario}: {said}" + ("" if scenario in ("blank", "beside", "odd-range", "mbr-size", "waiting") else ", drive unchanged (sha256 over all of it)")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("image", type=Path)
    ap.add_argument("work", type=Path)
    ap.add_argument("code", type=Path)
    ap.add_argument("vars", type=Path)
    ap.add_argument("--core", type=Path, required=True, help="the image's anathema-core: shows the licence, which must be the reviewed text")
    ap.add_argument("--shared", action="store_true", help="other VMs may run on this machine")
    ap.add_argument("--keep-going", action="store_true", help="run the other scenarios after one fails")
    ap.add_argument("scenarios", nargs="*", default=list(SCENARIOS))
    ap.add_argument("--mem", type=int, default=4096)
    ap.add_argument("--smp", type=int, default=2)
    ap.add_argument("--log", type=Path, default=Path("drives-console.log"))
    a = ap.parse_args()
    if not a.shared and subprocess.run(["pgrep", "-f", "^qemu-system"], stdout=subprocess.DEVNULL).returncode != 1:
        raise SystemExit("QEMU slot unavailable")
    check_licence(a.core)
    a.work.mkdir(exist_ok=True)
    nvram = a.work / "vars.fd"
    stick = a.work / "stick.img"
    shutil.copyfile(a.image, stick)
    a.image = stick
    results, failed = [], 0
    for scenario in a.scenarios:
        print(f"-- {scenario}", flush=True)
        try:
            results.append(run_scenario(a, scenario, nvram, a.log))
        except (AssertionError, TimeoutError, RuntimeError, OSError) as err:
            if not a.keep_going:
                raise
            failed += 1
            results.append(f"{scenario}: FAILED: {str(err)[-300:]}")
            for left in (f"{scenario}.raw", f"{scenario}-other.raw"):
                (a.work / left).unlink(missing_ok=True)
        print(results[-1], flush=True)
    print("\n".join(results))
    print(f"{failed} failed" if failed else "drives ok")
    return int(failed > 0)


if __name__ == "__main__":
    sys.exit(main())
