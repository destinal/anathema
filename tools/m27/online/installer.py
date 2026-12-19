#!/usr/bin/env python3
"""Interactive Linux console for installing 27.3 onto one empty, dedicated drive."""
import getpass
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess as sp
import sys
import tempfile
import threading
import time
import warnings

HERE = Path(__file__).resolve().parent
ASSETS = HERE / "assets"
CORE = HERE / "anathema-core"
GIB = 1 << 30
MIB = 1 << 20
ESP = 200 * MIB
# The system container is as large as the disk allows, between these. The build (download, extracted
# installer, translated programs, the image itself) lives in an encrypted partition behind it, which
# is deleted at the end; that space stays unallocated.
# The installed system measured 26.7 GB (24.9 GiB) at the end of the build. The floor adds about 15 GB of working
# room: swap files, logs, caches and Spotlight took 2.3 GB in a 3 h session and swap failed at 255 MiB free.
ROOT_MIN = 40 * GIB
ROOT_DEFAULT = 64 * GIB
ROOT_MAX = 512 * GIB
# The build area. Without the range fetch the peak was about 100 GiB. With it (download 10 GB instead of 18, no
# aot_shared_cache, download store removed after the extract step) destinal measured 58.7 GB; 72 GiB leaves a quarter
# of margin. Every install logs its own peak ("peak scratch") so this can be checked against real runs.
SCRATCH = 72 * GIB
MIN_DISK = ESP + ROOT_MIN + SCRATCH + 2 * GIB
WORK = Path("/run/anathema")
MAPPER = "/dev/mapper/ana-build"
CLANG = "/usr/bin/clang-19"
LOG = Path("/run/anathema-install.log")


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


def run(*cmd, **kw):
    return sp.run(cmd, check=True, **kw)


def output(*cmd):
    return sp.check_output(cmd, text=True).strip()


def check_assets():
    for tool in ("clang-19", "nmcli", "nmtui", "sgdisk", "mkfs.fat", "mcopy", "mkfs.ext4",
                 "cryptsetup", "wipefs", "lsblk", "udevadm", "less", "curl", "nm-online"):
        require(shutil.which(tool), f"Missing {tool}")
    for tool in (CORE, ASSETS / "m27aot"):
        require(os.access(tool, os.X_OK), f"Missing executable {tool.name}")
    for name in ("BOOTX64.EFI", "AnathemaACPIPlatform.kext/Contents/MacOS/AnathemaACPIPlatform",
                 "AnathemaAccel.kext/Contents/MacOS/AnathemaAccel"):
        require((ASSETS / name).stat().st_size, f"Missing {name}")
    require((ASSETS / "rt" / "rt.manifest").is_file(), "Missing the runtime manifest")


T0 = time.monotonic()
PEAK = {"used_mib": 0, "scratch_gib": 0.0}


def note(text):
    """One line on the console and in the install log, with the time since the installer started."""
    line = f"[{time.monotonic() - T0:7.1f}s] {text}"
    print(line, flush=True)
    try:
        with LOG.open("a") as f:
            f.write(line + "\n")
    except OSError:
        pass


def watch_memory():
    """Remember the most RAM in use (MemTotal - MemAvailable) while the installer runs."""
    def loop():
        while True:
            try:
                m = {l.split(":")[0]: int(l.split()[1]) for l in open("/proc/meminfo")}
                PEAK["used_mib"] = max(PEAK["used_mib"], (m["MemTotal"] - m["MemAvailable"]) // 1024)
            except (OSError, ValueError, KeyError):
                pass
            time.sleep(2)
    threading.Thread(target=loop, daemon=True).start()


def watch_scratch():
    """Remember the most of the build area in use (the scratch peak that sets the smallest usable drive)."""
    def loop():
        while WORK.is_mount():
            try:
                u = shutil.disk_usage(WORK)
                PEAK["scratch_gib"] = max(PEAK["scratch_gib"], (u.total - u.free) / GIB)
            except OSError:
                pass
            time.sleep(5)
    threading.Thread(target=loop, daemon=True).start()


def wait_online(seconds=60):
    """DHCP and Wi-Fi association take a few seconds after the link comes up."""
    if sp.run(["nm-online", "--quiet", "--timeout", str(seconds)]).returncode:
        print("No network connection yet. Use option 2 to connect (Wi-Fi asks for its password there).")


def engine(*args, password=None, preview=False):
    # Consume the core's JSON stream. Never put account credentials on the command line.
    license_text = None
    with sp.Popen([CORE, *args], text=True, stdout=sp.PIPE, stdin=sp.PIPE) as p:
        if password is not None:
            p.stdin.write(password + "\n")
        p.stdin.close()
        for line in p.stdout:
            try:
                event = json.loads(line)
                kind = event["event"]
            except (ValueError, TypeError, KeyError):
                # the engine's helpers print plain progress text too; never stop reading, a closed pipe kills it
                print(line.rstrip(), flush=True)
                continue
            if kind == "license":
                license_text = event["text"]
                if preview:
                    require(hashlib.sha256(license_text.encode()).hexdigest() == event["sha256"],
                            "License digest mismatch")
            elif kind == "log" and preview and event["text"].startswith("Apple product "):
                print(event["text"])
            elif kind == "check":
                print(event["name"], event["status"], event["detail"])
            elif kind == "progress":
                print(f"\r{event['done']:,} / {event['total']:,} {event['unit']}   ", end="", flush=True)
            elif kind == "step":
                note(event["title"])
            elif kind in ("error", "warn") and not (preview and event.get("code") == "license"):
                print("\n", event["text"], event.get("hint", ""))
        code = p.wait()
    require(code == (3 if preview else 0), f"Engine stopped during {args[0]} (exit {code})")
    if preview:
        require(license_text and license_text.strip(), "No Apple license returned")
    return license_text


def eligible(d):
    # A stick or an existing OS/data disk must never be a candidate.
    return (d["type"] == "disk" and d["tran"] in ("nvme", "sata", "ata")
            and not d["rm"] and not d["ro"] and d["log-sec"] == 512
            and d["size"] >= MIN_DISK and not d.get("children")
            and not any(d["mountpoints"]) and not d["fstype"] and not d["pttype"]
            and bool((d["serial"] or "").strip()) and not d["hotplug"]
            and re.fullmatch(r"(sd[a-z]+|nvme\d+n\d+)", d["name"]) is not None)


def disks():
    run("udevadm", "settle")
    fields = "NAME,TYPE,TRAN,SIZE,MODEL,SERIAL,RM,RO,LOG-SEC,MOUNTPOINTS,FSTYPE,PTTYPE,HOTPLUG"
    return json.loads(output("lsblk", "--bytes", "--json", "--output", fields))["blockdevices"]


def blank(d):
    path = "/dev/" + d["name"]
    require(not output("wipefs", "--no-act", "--noheadings", "--output", "TYPE", path),
            "Disk signatures present")
    require(not any((Path("/sys/class/block") / d["name"] / "holders").iterdir()), "Disk busy")
    return path


def generation(d):
    return (Path("/sys/class/block") / d["name"] / "diskseq").read_text().strip()


def confirm_drive(d, seq):
    require(generation(d) == seq, "Drive was removed or replaced")


def select_disk():
    candidates = [d for d in disks() if eligible(d)]
    for d in candidates:
        print(f"  {d['name']}   {d['model']}   {d['size'] // GIB} GiB   serial ending {d['serial'][-6:]}")
    require(candidates, f"No empty, non-removable SATA/NVMe drive of at least {MIN_DISK // GIB + 1} GiB with 512-byte sectors.")
    choice = input("Destination name (Enter cancels) > ").strip()
    matches = [d for d in candidates if d["name"] == choice]
    require(len(matches) == 1, "No destination selected")
    blank(matches[0])
    return matches[0]


def partition(path, n):
    return path + ("p" if path[-1].isdigit() else "") + str(n)


def root_room(d):
    """The most the system partition can take: everything but the boot partition and the build area."""
    return min(ROOT_MAX, (d["size"] - ESP - SCRATCH - 4 * MIB) // GIB * GIB)


def root_size(d, choice=None):
    """The system partition for `choice` (bytes, or "min", "default", "max"), clamped to what the disk has."""
    room = root_room(d)
    standard = min(ROOT_DEFAULT, room // GIB * GIB)
    want = {"min": ROOT_MIN, "default": standard, "max": room, None: standard}.get(choice, choice)
    require(isinstance(want, int) and want >= ROOT_MIN, f"The macOS partition needs at least {ROOT_MIN // GIB} GiB")
    require(want <= room, f"This drive has room for at most {room // GIB} GiB of macOS")
    return want // GIB * GIB


def choose_root(d):
    room = root_room(d) // GIB
    print(f"\nHow much of the drive should macOS get? (the rest stays unpartitioned and untouched)")
    print(f"  1  minimum  {ROOT_MIN // GIB} GiB      2  standard  {min(ROOT_DEFAULT // GIB, room)} GiB      3  all that fits  {room} GiB")
    print(f"  or type a size in GiB between {ROOT_MIN // GIB} and {room}")
    answer = input("Size (Enter for standard) > ").strip().lower().removesuffix("gib").removesuffix("g").strip()
    choice = {"": "default", "1": "min", "2": "default", "3": "max"}.get(answer)
    if choice is None:
        require(answer.isdigit(), "Type 1, 2, 3 or a number of GiB")
        choice = int(answer) * GIB
    return root_size(d, choice)


def prepare(d, seq, root):
    require(d in disks() and eligible(d), "Drive changed, cancelled")
    require(ROOT_MIN <= root <= root_room(d), "Unexpected macOS size")
    path = blank(d)
    confirm_drive(d, seq)
    # Reserve the final partitions before building. Keep them unbootable until verification.
    run("sgdisk", "-o", "-n", "1:2048:+200M", "-t", "1:8300",
        "-n", f"2:0:+{root // GIB}G", "-t", "2:8300", "-n", "3:0:0", "-t", "3:8309", path)
    run("udevadm", "settle")
    parts = [partition(path, i) for i in (1, 2, 3)]
    for dev, expected in zip(parts, (ESP, root, None)):
        require(output("lsblk", "-ndo", "PKNAME", dev) == d["name"], "Unexpected partition parent")
        length = int(output("blockdev", "--getsize64", dev))
        require(length == expected if expected else length >= SCRATCH - 4 * GIB, "Unexpected partition size")
    return parts


def copy_verified(image, device, size, used=None):
    """Write `image` to `device` and read it back. With `used`, only that many leading bytes: the engine
    writes the volume front to back, so the rest of the container is free space and is left as it is."""
    require(image.stat().st_size == size, "Unexpected image size")
    require(int(output("blockdev", "--getsize64", device)) == size, "Partition size changed")
    used = size if used is None else used
    require(0 < used <= size, "Unexpected used size")
    with image.open("rb") as src, open(device, "r+b", buffering=0) as dst:
        want = hashlib.sha256()
        left = used
        while left and (data := src.read(min(4 * MIB, left))):
            left -= len(data)
            want.update(data)
            require(dst.write(data) == len(data), "Short write")
        require(not left, "Short image")
        os.fsync(dst.fileno())
    run("blockdev", "--flushbufs", device)
    got = hashlib.sha256()
    with open(device, "rb") as src:
        left = used
        while left and (data := src.read(min(4 * MIB, left))):
            left -= len(data)
            got.update(data)
    require(got.digest() == want.digest(), "Read-back failed")


def populate(efi, apfs, root, out, disk, seq):
    uuid = (out / "volume-uuid").read_text().strip()
    tree = out / "esp"
    args = (tree / "anathema/xargs.txt").read_text().split()
    require(re.fullmatch(r"[0-9A-Fa-f]{8}(-[0-9A-Fa-f]{4}){3}-[0-9A-Fa-f]{12}", uuid)
            and "boot-uuid=" + uuid in args, "Root UUID mismatch")
    for f in ("EFI/BOOT/BOOTX64.EFI", "anathema/xkernel", "anathema/xkc.bin"):
        require((tree / f).stat().st_size, "Incomplete ESP")
    fat = out / "esp.img"
    with fat.open("xb") as f:
        f.truncate(ESP)
    run("mkfs.fat", "-F", "32", "-h", "2048", "-n", "ESP", fat)
    run("mcopy", "-s", "-i", fat, tree / "EFI", tree / "anathema", "::/")
    print("Writing and verifying APFS and EFI. Do not interrupt.")
    confirm_drive(disk, seq)
    used = int((out / "apfs.used").read_text().strip())
    t = time.monotonic()
    copy_verified(out / "apfs.img", apfs, root, used)
    note(f"image write: {used / 1e9:.1f} GB written and read back in {time.monotonic() - t:.0f} s")
    confirm_drive(disk, seq)
    copy_verified(fat, efi, ESP)


def install():
    check_assets()
    require(Path("/run/live/medium/live/filesystem.squashfs").is_file(), "Start from the installer USB")
    require(not Path(MAPPER).exists() and not WORK.is_mount(), "Workspace already in use")
    disk = select_disk()
    seq = generation(disk)
    print("This experimental system relaxes macOS security checks. Use a disposable PC.")
    print("The selected drive will be erased. A failed installation can leave an incomplete partition table.")
    wait_online()
    with tempfile.TemporaryDirectory(dir="/run") as tmp:
        terms = engine("fetch", "--cache", tmp, preview=True)
    run("less", "-E", "-", input=terms, text=True, env=dict(os.environ, LESSSECURE="1"))
    require(input("Type AGREE to accept Apple's displayed license > ") == "AGREE", "License declined")
    with warnings.catch_warnings():
        warnings.simplefilter("error", getpass.GetPassWarning)
        password = getpass.getpass("New password for the anathema account > ")
        require(len(password) >= 4 and password.isprintable(), "Use at least four printable characters")
        require(password == getpass.getpass("Repeat password > "), "Passwords did not match")
    root = choose_root(disk)
    phrase = f"ERASE {disk['name']} {disk['serial'][-6:]}"
    print(f"Erase {disk['model']} ({disk['size'] // GIB} GiB), including all data. macOS gets {root // GIB} GiB.")
    require(input(f"Type {phrase} to begin > ") == phrase, "Cancelled")
    efi, apfs, scratch = prepare(disk, seq, root)
    WORK.mkdir(mode=0o700, exist_ok=True)
    run("cryptsetup", "open", "--type", "plain", "--cipher", "aes-xts-plain64",
        "--key-size", "512", "--key-file", "-", scratch, "ana-build", input=os.urandom(64))
    try:
        run("mkfs.ext4", "-q", "-m", "0", "-E", "nodiscard", MAPPER)
        run("mount", "-o", "nodev,nosuid", MAPPER, WORK)
        try:
            os.environ["TMPDIR"] = str(WORK)
            watch_scratch()
            cache, out = WORK / "cache", WORK / "out"
            digest = hashlib.sha256(terms.encode()).hexdigest()
            note("downloading macOS 27.3")
            seen = engine("fetch", "--cache", cache, "--accept-license", "--license-sha256", digest)
            require(seen == terms, "License changed. Installation stopped.")
            engine("build", "--cache", cache, "--out", out, "--assets", ASSETS, "--installed",
                   "--clang", CLANG, "--size", str(root), "--aot", "all",
                   "--jobs", str(max(2, os.cpu_count() or 2)), "--password-stdin", password=password)
            populate(efi, apfs, root, out, disk, seq)
        finally:
            os.environ.pop("TMPDIR", None)
            run("umount", WORK)
    finally:
        run("cryptsetup", "close", "ana-build")
    confirm_drive(disk, seq)
    run("sgdisk", "-d", "3", "-t", "2:af0a", "-t", "1:ef00", "/dev/" + disk["name"])
    run("sync")
    note(f"done. peak RAM in use {PEAK['used_mib']} MiB, peak scratch {PEAK['scratch_gib']:.1f} GiB of {SCRATCH // GIB}. Shut down, remove the USB and select the new UEFI disk.")


def main():
    check_assets()
    watch_memory()
    print("\nAnathema 27.3 (26C5056a) | Online installer\n")
    print("A dedicated empty SSD is required. Nothing is written until you confirm erasure.")
    while True:
        try:
            print("\n1  Hardware check     2  Configure network     3  Test HTTPS")
            print("4  Install on blank SSD    5  Check Apple package    0  Power off")
            choice = input("Choose > ").strip()
            if choice == "1":
                engine("check")
            elif choice == "2":
                run("nmtui")
            elif choice == "3":
                wait_online()
                run("nmcli", "device", "status")
                run("curl", "--fail", "--silent", "--show-error", "--max-time", "25",
                    "--output", "/dev/null", "https://www.apple.com/")
                print("Apple HTTPS reachable")
            elif choice == "4":
                install()
            elif choice == "5":
                wait_online()
                with tempfile.TemporaryDirectory(dir="/run") as tmp:
                    engine("fetch", "--cache", tmp, preview=True)
                print("27.3 package found. License not accepted. Full download not started.")
            elif choice == "0":
                run("systemctl", "poweroff")
                return
        except (OSError, ValueError, RuntimeError, sp.CalledProcessError, getpass.GetPassWarning, KeyboardInterrupt) as err:
            print("\nStopped.", err)


if __name__ == "__main__":
    if sys.argv[1:] == ["--check-assets"]:
        check_assets()
    else:
        main()
