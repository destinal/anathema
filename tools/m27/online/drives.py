"""Which drives the text installer touches and which it leaves alone, in QEMU, one scenario per boot (the drive is nvme0n1).

  blank       menu 4 on a blank drive: offered, goes as far as the download, three partitions made.
  beside      menu 8 on a GPT drive with free space: offered, existing partitions identical, ours added.
  random      menu 4 on a drive full of data without a signature: "Not offered", every sampled byte unchanged.
  raid        menu 4 on a drive carrying a RAID superblock and no table: refused, unchanged.
  raid-gpt    menu 8 on a GPT drive with free space that also carries a RAID superblock: refused, unchanged.
  short-gpt   menu 8 on a GPT made on a smaller drive and copied to a bigger one (backup table not at the end): refused.
  damaged     menu 9 on a finished install whose boot partition is damaged: says so, offers nothing, unchanged.
  finished    menu 9 on a finished install with its loader in place: offers nothing, unchanged.
  waiting     menu 9 on an install cut just before the loader got its name: offered, erased, then menu 4 offers the drive.

    python3 drives.py IMAGE WORKDIR OVMF_CODE OVMF_VARS [scenario ...]
"""
import argparse
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import sys

import interrupt
from e2e import PASSWORD, Serial, partitions, sh

GIB = 1 << 30
MIB = 1 << 20
SIZE = 119 * GIB
SCENARIOS = ("blank", "beside", "random", "raid", "raid-gpt", "short-gpt", "damaged", "finished", "waiting")


def sample_places(size):
    return sorted({0, size - MIB, *(size // 17 * n // MIB * MIB for n in range(1, 17))})


def fingerprint(path):
    """A hash of every sampled MiB plus the first and last 4 MiB, and the blocks the file really uses."""
    h = hashlib.sha256()
    with open(path, "rb") as f:
        size = f.seek(0, 2)
        for at in sample_places(size) + [0, MIB, 2 * MIB, 3 * MIB, size - 4 * MIB, size - 3 * MIB, size - 2 * MIB]:
            f.seek(at)
            h.update(f.read(MIB))
    return h.hexdigest(), os.stat(path).st_blocks


def make_gpt_with_free_space(path):
    sh("sgdisk", "-n", "1:2048:+100M", "-t", "1:ef00", "-n", "2:0:+5G", "-t", "2:0700", str(path))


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
    if scenario == "random":
        with open(path, "r+b") as f:  # no signature, and not at the start: only a drive read in many places shows it
            f.seek(SIZE // 17 * 9 // MIB * MIB)
            f.write(os.urandom(MIB))
    elif scenario == "raid":
        raid_superblock(path)
    elif scenario == "raid-gpt":
        make_gpt_with_free_space(path)
        raid_superblock(path)
    elif scenario == "beside":
        make_gpt_with_free_space(path)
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


def start_install(s, menu, serial_menu8=False):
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
    s.send(m.group(1).decode() + "\r")
    s.expect(r"downloading macOS", 300)


def run_scenario(a, scenario, nvram, log_path):
    target = a.work / f"{scenario}.raw"
    prepare(scenario, target)
    a.target = target
    before = fingerprint(target)
    table_before = partitions(target) if scenario in ("beside", "raid-gpt", "short-gpt", "damaged", "finished", "waiting") else []
    shutil.copyfile(a.vars, nvram)
    proc, listener = interrupt.boot(a, nvram, log_path, a.image, readonly=False)
    said = ""
    with log_path.open("ab") as log:
        try:
            with listener.accept()[0] as sock:
                s = Serial(sock, log)
                interrupt.to_menu(s)
                if scenario == "blank":
                    s.send("4\r")
                    s.expect(r"nvme0n1 .*serial ending", 60)
                    s.expect(r"Destination name \(Enter cancels\) > ", 60)
                    s.send("nvme0n1\r")
                    start_install(s, 4)
                    said = "offered, partitions made, download started"
                elif scenario == "beside":
                    s.send("8\r")
                    m = s.expect(r"  (\d+)  nvme0n1  .*free space", 60)
                    s.expect(r"Where to install \(number, Enter cancels\) > ", 30)
                    s.send(m.group(1).decode() + "\r")
                    s.expect(r"Kept exactly as they are on nvme0n1:", 30)
                    start_install(s, 8)
                    said = "offered, existing partitions kept, ours added, download started"
                elif scenario == "random":
                    s.send("4\r")
                    s.expect(r"nvme0n1 .*Not offered: contains data we don't recognise, may be encrypted", 60)
                    s.expect(r"No empty, non-removable SATA/NVMe drive", 30)
                    s.expect(b"Choose > ")
                    said = "menu 4: Not offered, may be encrypted"
                elif scenario == "raid":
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
    table_after = partitions(target) if table_before and scenario != "waiting" else []
    if scenario in ("blank",):
        names = [p.get("name") for p in partitions(target)]
        assert names == ["Anathema EFI", "Anathema macOS", "Anathema build"], f"{scenario}: unexpected table {names}"
    elif scenario == "beside":
        kept = [(p["start"], p["size"]) for p in table_before]
        now = [(p["start"], p["size"]) for p in table_after]
        assert all(k in now for k in kept) and len(now) > len(kept), f"{scenario}: existing partitions changed or none added"
    elif scenario == "waiting":
        assert not subprocess.run(["sfdisk", "--json", str(target)], text=True, capture_output=True).stdout.count('"partitions"'), \
            "the drive still has partitions"
        assert not sh("wipefs", "--no-act", "--noheadings", "--output", "TYPE", str(target)).strip(), "signatures remain"
    else:
        assert after == before, f"{scenario}: the drive was changed"
        if table_before:
            assert table_after == table_before, f"{scenario}: the partition table was changed"
    target.unlink(missing_ok=True)
    return f"{scenario}: {said}" + ("" if scenario in ("blank", "beside", "waiting") else ", drive byte-identical")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("image", type=Path)
    ap.add_argument("work", type=Path)
    ap.add_argument("code", type=Path)
    ap.add_argument("vars", type=Path)
    ap.add_argument("scenarios", nargs="*", default=list(SCENARIOS))
    ap.add_argument("--mem", type=int, default=4096)
    ap.add_argument("--smp", type=int, default=2)
    ap.add_argument("--log", type=Path, default=Path("drives-console.log"))
    a = ap.parse_args()
    if subprocess.run(["pgrep", "-f", "^qemu-system"], stdout=subprocess.DEVNULL).returncode != 1:
        raise SystemExit("QEMU slot unavailable")
    a.work.mkdir(exist_ok=True)
    nvram = a.work / "vars.fd"
    stick = a.work / "stick.img"
    shutil.copyfile(a.image, stick)
    a.image = stick
    results = []
    for scenario in a.scenarios:
        print(f"-- {scenario}", flush=True)
        results.append(run_scenario(a, scenario, nvram, a.log))
        print(results[-1], flush=True)
    print("\n".join(results))
    print("drives ok")


if __name__ == "__main__":
    sys.exit(main())
