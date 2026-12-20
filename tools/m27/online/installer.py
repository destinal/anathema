#!/usr/bin/env python3
"""Interactive Linux console for installing 27.3 onto one empty, dedicated drive."""
import contextlib
import fcntl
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
import zlib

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
# The build area. With the engine writing the volume straight onto its partition (build --target) the high-water mark of
# a full install is 52.3 GiB (destinal's stat of out + cache + the compression spill; the installer's own sampling saw
# 45.9 GiB in a full run on a 130 GiB virtual disk). 60 GiB keeps about 15% above that. Every install logs its own
# "peak scratch" so this can be checked against real runs.
SCRATCH = 60 * GIB
MIN_DISK = ESP + ROOT_MIN + SCRATCH + 2 * GIB
# The names our partitions carry from the moment they are made. The unfinished-install eraser only recognises these.
PART_NAMES = ("Anathema EFI", "Anathema macOS", "Anathema build")


def gib_up(n):
    """Whole GiB, rounded up: the one number the messages and the README quote for a byte limit."""
    return -(-n // GIB)
WORK = Path("/run/anathema")
MAPPER = "/dev/mapper/ana-build"
CLANG = "/usr/bin/clang-19"
LOG = Path("/run/anathema-install.log")
MEDIUM = Path("/run/live/medium")
LOADER_TEMP = "BOOTX64.LDR"  # what the loader is called on the drive until the install is complete
GUI_LOADER_TEMP = "LOADER-PENDING"  # the same for the graphical installer: the loader's folder, inside `anathema`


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


def external_devices(listing):
    """Ethernet devices NetworkManager only sees as 'connected (externally)', from `nmcli -t -f DEVICE,TYPE,STATE`.
    A NIC the initramfs configured (netboot) comes up like that without DNS."""
    return [dev for dev, kind, state in (line.split(":", 2) for line in listing.splitlines() if line.count(":") >= 2)
            if kind == "ethernet" and "externally" in state]


def reactivate_ethernet():
    try:
        for dev in external_devices(output("nmcli", "-t", "-f", "DEVICE,TYPE,STATE", "device")):
            sp.run(["nmcli", "device", "disconnect", dev], stdout=sp.DEVNULL, stderr=sp.DEVNULL)
            sp.run(["nmcli", "device", "connect", dev], stdout=sp.DEVNULL, stderr=sp.DEVNULL)
    except (OSError, sp.CalledProcessError):
        pass


def device_kinds(listing):
    """Device types NetworkManager knows, from `nmcli -t -f DEVICE,TYPE,STATE device` (loopback and bridges left out)."""
    kinds = []
    for line in listing.splitlines():
        parts = line.split(":")
        if len(parts) >= 2 and parts[1] not in ("loopback", "bridge", "tun", "dummy", ""):
            kinds.append(parts[1])
    return kinds


def adapter_report():
    """What the machine shows about its network adapters, for the screen when no Wi-Fi adapter is found."""
    lines = []
    for title, cmd in (("PCI network adapters", ["lspci", "-nnk"]), ("Radio switches", ["rfkill", "list"]),
                       ("Kernel messages", ["dmesg"])):
        try:
            text = output(*cmd)
        except (OSError, sp.CalledProcessError):
            continue
        keep = []
        if title.startswith("PCI"):
            block = False
            for line in text.splitlines():
                if line and not line[0].isspace():
                    block = any(k in line for k in ("Network controller", "Ethernet controller"))
                if block:
                    keep.append(line.strip())
        elif title.startswith("Kernel"):
            keep = [l for l in text.splitlines() if any(k in l.lower() for k in ("iwlwifi", "rtw", "ath1", "brcm", "mt79", "firmware"))][-12:]
        else:
            keep = text.splitlines()
        if keep:
            lines += [f"-- {title}"] + keep
    return lines


def configure_network():
    """Menu 2. Say it plainly when there is no Wi-Fi adapter, instead of opening an empty form."""
    try:
        kinds = device_kinds(output("nmcli", "-t", "-f", "DEVICE,TYPE,STATE", "device"))
    except (OSError, sp.CalledProcessError):
        kinds = []
    if "wifi" not in kinds:
        print("\nNo Wi-Fi adapter was found on this computer.")
        print("Use a cable, or turn on USB tethering on a phone and plug it in, then choose 2 again.")
        print("If this computer has Wi-Fi, send the lines below to the Anathema team.\n")
        for line in adapter_report():
            print(line)
        note("network: no wifi adapter found" + ("" if "ethernet" in kinds else ", no ethernet either"))
        if "ethernet" not in kinds:
            return
    run("nmtui")


def wait_online(seconds=60):
    """DHCP and Wi-Fi association take a few seconds after the link comes up."""
    reactivate_ethernet()
    if sp.run(["nm-online", "--quiet", "--timeout", str(seconds)]).returncode:
        print("No network connection yet. Use option 2 to connect (Wi-Fi asks for its password there).")


def engine(*args, password=None, preview=False, events=None):
    # Consume the core's JSON stream. Never put account credentials on the command line.
    license_text = None
    # never depend on the translator's default: Cranelift is the backend the installer is built and timed with
    env = dict(os.environ, M27AOT_BACKEND="cranelift", M27AOT_CL_CGLUE="1")
    with sp.Popen([CORE, *args], text=True, stdout=sp.PIPE, stdin=sp.PIPE, env=env) as p:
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
                if events is not None:
                    events.append(event)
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


def live_disk():
    # The disk the installer itself booted from. The USB menus fail closed if it can't tell.
    source = output("findmnt", "--noheadings", "--output", "SOURCE", "/run/live/medium")
    parent = output("lsblk", "--noheadings", "--nodeps", "--output", "PKNAME", source)
    require(parent, "Cannot identify the installer USB")
    return parent


def eligible(d, usb=False, live=None):
    # Menu 4 takes only fixed SATA/NVMe drives, so a stick or an existing OS/data disk is never
    # a candidate there. Menu 6 takes only USB drives (which usually report removable or
    # hotplug), and never the one the installer booted from.
    if usb:
        medium = d["tran"] == "usb" and live is not None and d["name"] != live
    else:
        medium = d["tran"] in ("nvme", "sata", "ata") and not d["rm"] and not d["hotplug"]
    return (d["type"] == "disk" and medium
            and not d["ro"] and d["log-sec"] == 512
            and d["size"] >= MIN_DISK and not d.get("children")
            and not any(d["mountpoints"]) and not d["fstype"] and not d["pttype"]
            and bool((d["serial"] or "").strip())
            and re.fullmatch(r"(sd[a-z]+|nvme\d+n\d+)", d["name"]) is not None)


def disks():
    run("udevadm", "settle")
    fields = "NAME,TYPE,TRAN,SIZE,MODEL,SERIAL,RM,RO,LOG-SEC,MOUNTPOINTS,FSTYPE,PTTYPE,HOTPLUG"
    return json.loads(output("lsblk", "--bytes", "--json", "--output", fields))["blockdevices"]


UNKNOWN_DATA = "contains data we don't recognise, may be encrypted"
EMPTY_TABLE = "still has a partition table, although no partitions are seen on it"


def way_out(usb):
    """For someone who knows that nothing on the refused drive is needed, as after clearing its partitions."""
    wipe = "overwrite the whole drive with zeros on another system"
    if not usb:
        wipe = "use the graphical installer, which can erase an internal drive with data after asking you, or " + wipe
    return ("Check the serial number first: on another system this drive can have another name.\n"
            f"    If nothing on it is needed any more, {wipe}. Everything on it is then lost for good.")


def serial_ending(d):
    """What tells two drives of the same model apart, and stays the same on every system."""
    return f"serial ending {d['serial'].strip()[-6:]}"


def sample_places(size):
    """Where a drive is looked at to tell whether it is empty: its first and last MiB and 16 places between, as in the
    graphical installer."""
    return [0, size - MIB] + [size // 17 * n // MIB * MIB for n in range(1, 17)]


def reads_empty(path):
    """Zeros at every sampled place. A whole-drive VeraCrypt or plain dm-crypt volume, or a drive whose start was damaged,
    has no signature but is full of data. A drive that cannot be read is not called empty."""
    try:
        with open(path, "rb") as f:
            size = f.seek(0, 2)
            for at in sample_places(size) if size >= 4 * MIB else [0]:
                f.seek(at)
                if f.read(MIB) != bytes(MIB):
                    return False
    except OSError:
        return False
    return True


def blank(d):
    path = "/dev/" + d["name"]
    require(not output("wipefs", "--no-act", "--noheadings", "--output", "TYPE", path),
            "Disk signatures present")
    require(reads_empty(path), f"{d['name']} {UNKNOWN_DATA}. Nothing was changed")
    require(not any((Path("/sys/class/block") / d["name"] / "holders").iterdir()), "Disk busy")
    return path


def generation(d):
    return (Path("/sys/class/block") / d["name"] / "diskseq").read_text().strip()


def confirm_drive(d, seq):
    require(generation(d) == seq, "Drive was removed or replaced")


BLKGETDISKSEQ = 0x80081280


def confirm_open(f, seq):
    """confirm_drive() for a drive that is already open: what is written through `f` afterwards goes to the drive that was
    asked here, whatever its name stands for by then."""
    number = bytearray(8)
    fcntl.ioctl(f, BLKGETDISKSEQ, number)
    require(str(int.from_bytes(number, sys.byteorder)) == seq, "Drive was removed or replaced")


@contextlib.contextmanager
def held(d, seq):
    """Keeps the chosen drive open while the commands in the block change it. They open it by name again, and that is safe
    in here: the kernel gives a drive's name (and those of its partitions) to another drive only when nobody has the old
    one open any more. A drive plugged in meanwhile gets another name, so a command finds the chosen drive or none. Only
    open for reading and not exclusively, so partition tools and cryptsetup can claim the drive and re-read its table."""
    with open("/dev/" + d["name"], "rb") as f:
        confirm_open(f, seq)
        yield


def not_offered(d, why, usb):
    print(f"  {d['name']}   {d['model']}   {d['size'] // GIB} GiB   {serial_ending(d)}   Not offered: {why}.\n    {way_out(usb)}")


def select_disk(usb=False):
    live = live_disk() if usb else None
    candidates = []
    for d in disks():
        if not eligible(d, usb, live):
            if d["pttype"] and eligible(dict(d, pttype=None), usb, live):
                not_offered(d, EMPTY_TABLE, usb)
            continue
        # taken before the drive is looked at: one that comes in its place later, also while the list is on the screen,
        # has another one
        seq = generation(d)
        if reads_empty("/dev/" + d["name"]):
            candidates.append((d, seq))
        else:
            not_offered(d, UNKNOWN_DATA, usb)
    for d, _seq in candidates:
        print(f"  {d['name']}   {d['model']}   {d['size'] // GIB} GiB   {serial_ending(d)}")
    need = f"of at least {gib_up(MIN_DISK)} GiB with 512-byte sectors"
    require(candidates, f"No empty USB drive {need}, other than the installer." if usb
            else f"No empty, non-removable SATA/NVMe drive {need}.")
    choice = input("Destination name (Enter cancels) > ").strip()
    matches = [(d, seq) for d, seq in candidates if d["name"] == choice]
    require(len(matches) == 1, "No destination selected")
    blank(matches[0][0])
    return matches[0]


def parse_efi(text):
    """`efibootmgr -v` as (BootOrder list or None when the variable is absent, {number: line} for each Boot#### entry)."""
    order = None
    entries = {}
    for line in text.splitlines():
        m = re.match(r"BootOrder:\s*(.*)$", line)
        if m:
            order = [x for x in m.group(1).strip().split(",") if x]
            continue
        m = re.match(r"Boot([0-9A-Fa-f]{4})\*?\s+(.*)$", line)
        if m:
            entries[m.group(1).upper()] = m.group(2)
    return order, entries


def our_entry(entries, partuuid):
    """The existing entry labelled Anathema that points at this boot partition (its GPT partition GUID), if any."""
    for num, line in entries.items():
        if line.startswith("Anathema") and partuuid and partuuid.lower() in line.lower():
            return num
    return None


def boot_order_with(order, entry):
    """Our entry appended at the END of the boot order. Nothing is moved or removed, ours is never first, an order that
    already lists it is left as it is, and a PC with no BootOrder variable gets none created. None means leave it."""
    if order is None or entry.upper() in (x.upper() for x in order):
        return None
    return order + [entry.upper()]


def boot_entry(device, part=1):
    """Add a UEFI boot entry for the new boot partition (reusing ours if it already exists), make it the next boot (BootNext)
    and append it to the END of BootOrder when the PC has one. Other entries are never moved or removed. Best effort."""
    try:
        try:
            partuuid = output("lsblk", "-no", "PARTUUID", partition(device, part)).strip()
        except (OSError, sp.CalledProcessError):
            partuuid = ""
        current = sp.run(["efibootmgr", "-v"], stdout=sp.PIPE, stderr=sp.DEVNULL, text=True)
        order, entries = parse_efi(current.stdout or "") if current.returncode == 0 else (None, {})
        number = our_entry(entries, partuuid)
        if number is None:
            made = sp.run(["efibootmgr", "--create-only", "--disk", device, "--part", str(part), "--label", "Anathema",
                           "--loader", "\\EFI\\BOOT\\BOOTX64.EFI"], stdout=sp.PIPE, stderr=sp.DEVNULL, text=True)
            entry = re.search(r"^Boot([0-9A-Fa-f]{4})\*? Anathema", made.stdout, re.M)
            if made.returncode or not entry:
                raise OSError("no entry")
            number = entry.group(1).upper()
        if sp.run(["efibootmgr", "--bootnext", number], stdout=sp.DEVNULL, stderr=sp.DEVNULL).returncode:
            raise OSError("no bootnext")
        wanted = boot_order_with(order, number)
        if wanted:
            sp.run(["efibootmgr", "--bootorder", ",".join(wanted)], stdout=sp.DEVNULL, stderr=sp.DEVNULL)
    except OSError:
        print("No UEFI boot entry was added. Pick the new disk in the boot menu.")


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


def prepare(d, seq, root, usb=False):
    live = live_disk() if usb else None
    require(d in disks() and eligible(d, usb, live), "Drive changed, cancelled")
    require(ROOT_MIN <= root <= root_room(d), "Unexpected macOS size")
    path = blank(d)
    # Reserve the final partitions before building. Keep them unbootable until verification.
    with held(d, seq):
        run("sgdisk", "-o", "-n", "1:2048:+200M", "-t", "1:8300", "-c", f"1:{PART_NAMES[0]}",
            "-n", f"2:0:+{root // GIB}G", "-t", "2:8300", "-c", f"2:{PART_NAMES[1]}",
            "-n", "3:0:0", "-t", "3:8309", "-c", f"3:{PART_NAMES[2]}", path)
    run("udevadm", "settle")
    parts = [partition(path, i) for i in (1, 2, 3)]
    for dev, expected in zip(parts, (ESP, root, None)):
        require(output("lsblk", "-ndo", "PKNAME", dev) == d["name"], "Unexpected partition parent")
        length = int(output("blockdev", "--getsize64", dev))
        require(length == expected if expected else length >= SCRATCH - 4 * GIB, "Unexpected partition size")
    return parts


def sysfs(name, field):
    return int((Path("/sys/class/block") / name / field).read_text())


def holders(name):
    return list((Path("/sys/class/block") / name / "holders").iterdir())


def tail_target():
    # The partition after the installer's own one on the stick it booted from. Everything before
    # it, including the installer, is kept; only this last partition is replaced.
    source = output("findmnt", "--noheadings", "--output", "SOURCE", "/run/live/medium")
    live = Path(source).name
    disk = next((d for d in disks() if d["name"] == live_disk()), None)
    require(disk is not None and disk["tran"] == "usb" and not disk["ro"] and disk["log-sec"] == 512
            and bool((disk["serial"] or "").strip()), "The installer disk is not a usable USB drive")
    parts = disk.get("children") or []
    number, end = sysfs(live, "partition"), sysfs(live, "start") + sysfs(live, "size")
    later = [c for c in parts if sysfs(c["name"], "partition") > number]
    require(len(later) == 1, "Expected exactly one partition after the installer partition")
    t = later[0]
    require(sysfs(t["name"], "start") >= end, "The partition overlaps the installer")
    require(not any(t["mountpoints"]) and not t.get("children"), "The partition is in use")
    require(not holders(t["name"]), "The partition is busy")
    require(sysfs(t["name"], "size") * 512 >= MIN_DISK, "The partition is too small")
    return disk, t


def prepare_tail(d, t, seq, root):
    path = "/dev/" + d["name"]
    confirm_drive(d, seq)
    num, start = sysfs(t["name"], "partition"), sysfs(t["name"], "start")
    require(ROOT_MIN <= root <= root_room({"size": sysfs(t["name"], "size") * 512}), "Unexpected macOS size")
    # Replace only the last partition, in the same place. Never zap the partition table.
    run("sgdisk", "-d", str(num), "-n", f"{num}:{start}:+200M", "-t", f"{num}:8300",
        "-n", f"{num + 1}:0:+{root // GIB}G", "-t", f"{num + 1}:8300",
        "-n", f"{num + 2}:0:0", "-t", f"{num + 2}:8309", path)
    run("udevadm", "settle")
    # The installer partition is mounted, so the kernel may not re-read the table by itself.
    sp.run(["partx", "--delete", "--nr", f"{num}:{num}", path], check=False)
    sp.run(["partx", "--add", "--nr", f"{num}:{num + 2}", path], check=False)
    run("udevadm", "settle")
    nums = (num, num + 1, num + 2)
    parts = [partition(path, n) for n in nums]
    for dev, expected in zip(parts, (ESP, root, None)):
        require(output("lsblk", "-ndo", "PKNAME", dev) == d["name"], "Unexpected partition parent")
        length = int(output("blockdev", "--getsize64", dev))
        require(length == expected if expected else length >= SCRATCH - 4 * GIB, "Unexpected partition size")
    return parts, nums


# ---- install beside other systems: only into free space, only adding partitions ----

SECTOR = 512
ALIGN = 2048  # 1 MiB in sectors
# the boot partition, the smallest macOS and the build area have to fit in the space, with a little to spare
MIN_REGION = ESP + ROOT_MIN + SCRATCH + GIB
MIN_DISK_GIB = gib_up(MIN_DISK)      # menus 4 and 6: the smallest blank drive
MIN_REGION_GIB = gib_up(MIN_REGION)  # menu 8: the smallest stretch of free space
# never reused even when empty: boot, Windows reserved and recovery partitions
KEEP_TYPES = {"C12A7328-F81F-11D2-BA4B-00A0C93EC93B", "E3C9E316-0B5C-4DB8-817D-F92DF00215AE",
              "DE94BBA4-06D1-4D40-A16A-BFD50179D6AC", "21686148-6449-6E6F-744E-656564454649"}


def gpt(path):
    """The partition table of `path` as sfdisk reports it, normalised."""
    t = json.loads(output("sfdisk", "--json", path))["partitiontable"]
    require(t["label"] == "gpt" and t.get("sectorsize", 512) == SECTOR, "Only GPT disks with 512-byte sectors are supported here")
    parts = []
    for p in t.get("partitions", []):
        parts.append({"num": int(re.search(r"(\d+)$", p["node"]).group(1)), "start": p["start"], "size": p["size"],
                      "type": p["type"].upper(), "uuid": p.get("uuid", "").upper(), "name": p.get("name", "")})
    return {"first": t["firstlba"], "last": t["lastlba"], "parts": sorted(parts, key=lambda p: p["start"])}


def free_regions(t):
    """Unallocated 1 MiB aligned stretches of the disk that can hold an install."""
    out, cur = [], t["first"]
    for p in t["parts"] + [{"start": t["last"] + 1, "size": 0}]:
        lo, hi = -(-cur // ALIGN) * ALIGN, p["start"] // ALIGN * ALIGN
        if (hi - lo) * SECTOR >= MIN_REGION:
            out.append({"start": lo, "sectors": hi - lo, "partition": None})
        cur = max(cur, p["start"] + p["size"])
    return out


def empty_partitions(t, blank_check):
    """Partitions with no filesystem at all (`blank_check(num)` says so after reading the disk), big enough."""
    return [{"start": p["start"], "sectors": p["size"], "partition": p["num"]} for p in t["parts"]
            if p["type"] not in KEEP_TYPES and p["size"] * SECTOR >= MIN_REGION and blank_check(p["num"])]


def plan_layout(region, root):
    """Boot partition, macOS partition and build partition (start, last sector) inside the region."""
    esp = (region["start"], region["start"] + ESP // SECTOR - 1)
    mac = (esp[1] + 1, esp[1] + root // SECTOR)
    scratch = (mac[1] + 1, region["start"] + region["sectors"] - 1)
    require((scratch[1] - scratch[0] + 1) * SECTOR >= SCRATCH - 4 * MIB, "The free space is too small for the chosen size")
    return esp, mac, scratch


def new_numbers(t, reuse=None):
    used = {p["num"] for p in t["parts"]} - ({reuse} if reuse else set())
    free = [n for n in range(1, 129) if n not in used]
    nums = ([reuse] if reuse else []) + [n for n in free if n != reuse]
    require(len(nums) >= 3, "The partition table has no room for three more entries")
    return tuple(nums[:3])


def unchanged(before, after, removed=None):
    """Every partition that was there is still there, identical, except the one (empty) partition we replace, and the
    usable range of the table (first and last usable LBA) is as it was."""
    now = {p["num"]: p for p in after["parts"]}
    return (before["first"] == after["first"] and before["last"] == after["last"]
            and all(now.get(p["num"]) == p for p in before["parts"] if p["num"] != removed))


def protective_mbr(sector):
    """True for a pure protective MBR: signature 55AA, exactly one partition entry, of type 0xEE, and nothing else
    (a hybrid MBR also lists real partitions, which sgdisk would silently drop when it saves)."""
    if len(sector) != SECTOR or sector[510:512] != b"\x55\xaa":
        return False
    entries = [sector[446 + 16 * i:462 + 16 * i] for i in range(4)]
    return entries[0][4] == 0xEE and all(e == bytes(16) for e in entries[1:])


def read_sector0(path):
    with open(path, "rb") as f:
        return f.read(SECTOR)


def put_back_sector0(path, seq, sector0):
    if read_sector0(path) != sector0:
        # Another drive would differ there too, so this handle is asked as well.
        with open(path, "r+b", buffering=0) as f:
            confirm_open(f, seq)
            f.write(sector0)
            os.fsync(f.fileno())
        require(read_sector0(path) == sector0, "Sector 0 changed and could not be restored. Stopping.")
        note("sector 0 was rewritten by the partition tool and has been restored")


def change_table(d, seq, sector0, *changes):
    """sgdisk on a drive whose sector 0 stays `sector0`, as it was before the install: other systems' boot code, and their
    protective entry byte for byte, also where sgdisk would write another size. sgdisk rewrites it each time it saves, so
    every change of a table that is kept goes through here."""
    path = "/dev/" + d["name"]
    with held(d, seq):
        require(read_sector0(path) == sector0, "Something else changed sector 0 of the drive during the install. "
                "It was left as it is now, and nothing more was changed. Stopping.")
        try:
            run("sgdisk", *changes, path)
        except BaseException as err:  # it may have written before it failed, or before Ctrl-C
            try:
                put_back_sector0(path, seq, sector0)
            except Exception as also:
                raise RuntimeError(f"{str(err) or type(err).__name__} After that, sector 0 could not be checked or put back: {also}") from err
            raise
        put_back_sector0(path, seq, sector0)


def table_problem(path):
    """Why the partition table of this drive must not be changed, or None. sgdisk writes the backup copy of the table to
    the very end of the drive. On a RAID member, or any drive whose table ends earlier, something else may live there."""
    other = set(output("wipefs", "--no-act", "--noheadings", "--output", "TYPE", path).split()) - {"gpt", "PMBR"}
    if other:
        return f"the drive itself carries a signature ({', '.join(sorted(other))}), for example as a member of a RAID"
    with open(path, "rb") as f:
        last = f.seek(0, 2) // SECTOR - 1

        def copy(lba):
            """The header at `lba` and its entries, without the fields that differ between the copies; None if damaged."""
            f.seek(lba * SECTOR)
            h = f.read(SECTOR)
            if len(h) != SECTOR or h[:8] != b"EFI PART":
                return None
            u32, u64 = (lambda at: int.from_bytes(h[at:at + 4], "little")), (lambda at: int.from_bytes(h[at:at + 8], "little"))
            size, length = u32(12), u32(80) * u32(84)
            if not 92 <= size <= SECTOR or not 0 < length <= MIB or u64(24) != lba \
                    or zlib.crc32(h[:16] + bytes(4) + h[20:size]) != u32(16):
                return None
            f.seek(u64(72) * SECTOR)
            entries = f.read(length)
            return (u64(32), h[40:72], h[80:88], entries) if zlib.crc32(entries) == u32(88) else None

        front, back = copy(1), copy(last)
    if front is None:
        return "the partition table is damaged"
    if back is None or front[0] != last:
        return ("the backup of the partition table is not at the end of the drive (a member of a RAID, a copy of a smaller "
                "drive, or damage)")
    if back[0] != 1 or front[1:] != back[1:]:
        return "the two copies of the partition table differ"
    return None


def beside_candidates(disk_list, live=None, blank_check=None):
    """(disk, its generation, table, regions) for each internal GPT disk with usable free space or an empty partition."""
    found = []
    for d in disk_list:
        if not (d["type"] == "disk" and d["tran"] in ("nvme", "sata", "ata") and not d["rm"] and not d["hotplug"]
                and not d["ro"] and d["log-sec"] == 512 and bool((d["serial"] or "").strip())
                and d["pttype"] == "gpt" and d["name"] != live
                and re.fullmatch(r"(sd[a-z]+|nvme\d+n\d+)", d["name"])):
            continue
        # taken now, before anyone chooses: a drive that comes in its place while the list is on the screen has another one
        seq = generation(d)
        t = gpt("/dev/" + d["name"])
        regions = free_regions(t) + (empty_partitions(t, lambda n, d=d: blank_check(d, n)) if blank_check else [])
        if not regions:
            continue
        problem = f"the drive is marked as {d['fstype']}" if d["fstype"] else table_problem("/dev/" + d["name"])
        if problem:
            print(f"  {d['name']}   {d['model']}   {serial_ending(d)}   Not offered: {problem}.")
            continue
        found.append((d, seq, t, regions))
    return found


def partition_is_blank(d, num):
    """No signature, not in use, and it reads as empty: an encrypted volume has no signature either."""
    dev = partition("/dev/" + d["name"], num)
    name = Path(dev).name
    if output("wipefs", "--no-act", "--noheadings", "--output", "TYPE", dev):
        return False
    if (Path("/sys/class/block") / name / "holders").exists() and any((Path("/sys/class/block") / name / "holders").iterdir()):
        return False
    return reads_empty(dev)


def kept_listing(d, t, region):
    kids = {c["name"]: c for c in d.get("children") or []}
    rows = []
    for p in t["parts"]:
        if p["num"] == region["partition"]:
            continue
        c = kids.get(Path(partition("/dev/" + d["name"], p["num"])).name, {})
        rows.append(f"  {p['num']:>3}  {p['size'] * SECTOR // MIB:>8} MiB  {c.get('fstype') or 'no filesystem':<10} "
                    f"{c.get('label') or p['name']}")
    return rows


def prepare_beside(d, seq, region, root):
    """Add our three partitions inside `region`. Existing entries are never rewritten, moved or resized: only
    an empty partition the user picked is replaced. Returns the device names, the numbers used and sector 0 as it was."""
    path = "/dev/" + d["name"]
    confirm_drive(d, seq)
    problem = table_problem(path)
    require(not problem, f"{d['name']} was not touched: {problem}.")
    before = gpt(path)
    mbr = read_sector0(path)
    require(protective_mbr(mbr), "This disk has a hybrid or unusual MBR in sector 0, which would be rewritten. Not touching it.")
    # the chosen space as the table has it now, not as it was listed
    again = free_regions(before) + empty_partitions(before, lambda n: n == region["partition"])
    require(region in again, "The disk changed, cancelled")
    if region["partition"]:
        require(partition_is_blank(d, region["partition"]), "The partition is not empty any more")
    require(ROOT_MIN <= root <= root_room({"size": region["sectors"] * SECTOR}), "Unexpected macOS size")
    esp, mac, scratch = plan_layout(region, root)
    nums = new_numbers(before, region["partition"])
    changes = ["-d", str(region["partition"])] if region["partition"] else []
    for n, (a, b), name in zip(nums, (esp, mac, scratch), PART_NAMES):
        changes += ["-n", f"{n}:{a}:{b}", "-t", f"{n}:8300", "-c", f"{n}:{name}"]
    # The table and the empty partition were read since the check above. On a kernel that cannot say which drive is open,
    # this stops here and not with the table already changed.
    change_table(d, seq, mbr, *changes)
    run("udevadm", "settle")
    sp.run(["partx", "--add", path], check=False, stdout=sp.DEVNULL, stderr=sp.DEVNULL)
    run("udevadm", "settle")
    after = gpt(path)
    require(unchanged(before, after, region["partition"]), "An existing partition changed. Stopping.")
    require({p["num"] for p in after["parts"]} - {p["num"] for p in before["parts"]} - {region["partition"]} == set(nums)
            - ({region["partition"]} if region["partition"] else set()), "Unexpected partition table")
    parts = [partition(path, n) for n in nums]
    for dev, expected in zip(parts, (ESP, root, None)):
        length = int(output("blockdev", "--getsize64", dev))
        require(length == expected if expected else length >= SCRATCH - 4 * GIB, "Unexpected partition size")
    return parts, nums, mbr


def select_beside():
    found = beside_candidates(disks(), live_disk_or_none(), partition_is_blank)
    require(found, f"No internal GPT disk has at least {MIN_REGION_GIB} GiB of free space or an empty partition.")
    options = []
    for d, seq, t, regions in found:
        for r in regions:
            options.append((d, seq, t, r))
    for n, (d, seq, t, r) in enumerate(options, 1):
        what = (f"empty partition {r['partition']}" if r["partition"] else "free space")
        print(f"  {n}  {d['name']}  {d['model']}  {what}, {r['sectors'] * SECTOR // GIB} GiB at sector {r['start']}")
    pick = input("Where to install (number, Enter cancels) > ").strip()
    require(pick.isdigit() and 1 <= int(pick) <= len(options), "Nothing selected")
    d, seq, t, r = options[int(pick) - 1]
    require(protective_mbr(read_sector0("/dev/" + d["name"])),
            f"{d['name']} has a hybrid or unusual MBR in sector 0 (for example for a BIOS-booting Linux). Writing the "
            "partition table would rewrite it, so this disk is not touched.")
    print(f"\nKept exactly as they are on {d['name']}:")
    print("\n".join(kept_listing(d, t, r)) or "  (nothing)")
    return d, seq, r


def live_disk_or_none():
    try:
        return live_disk()
    except (RuntimeError, sp.CalledProcessError, OSError):
        return None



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


def populate(efi, out, disk, seq):
    """The boot partition. The macOS volume is already on its partition: the engine wrote it there (build --target)."""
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
    # Loader last: until the partition table is final nothing on the drive may be bootable, so the loader goes on the
    # drive under a name the firmware does not look for, and install_loader() renames it as the very last step.
    run("mren", "-i", fat, "::EFI/BOOT/BOOTX64.EFI", "::EFI/BOOT/" + LOADER_TEMP)
    print("Writing and verifying the boot partition. Do not interrupt.")
    t = time.monotonic()
    with held(disk, seq):
        copy_verified(fat, efi, ESP)
    note(f"boot partition written and read back in {time.monotonic() - t:.0f} s")
    return hashlib.sha256((tree / "EFI/BOOT/BOOTX64.EFI").read_bytes()).hexdigest()


def install_loader(efi, digest, disk, seq):
    """The last step of an install: the loader gets the name the firmware boots. One directory entry changes; the loader's
    bytes were written and verified long before, and the partition table is final and synced."""
    with held(disk, seq):
        run("mren", "-i", efi, "::EFI/BOOT/" + LOADER_TEMP, "::EFI/BOOT/BOOTX64.EFI")
        run("sync")
    got = sp.run(["mtype", "-i", efi, "::EFI/BOOT/BOOTX64.EFI"], stdout=sp.PIPE, check=True).stdout
    require(hashlib.sha256(got).hexdigest() == digest, "The loader on the boot partition does not match")
    note("boot loader in place")


def install(usb=False, tail=False, beside=False):
    check_assets()
    require(Path("/run/live/medium/live/filesystem.squashfs").is_file(), "Start from the installer USB")
    require(not Path(MAPPER).exists() and not WORK.is_mount(), "Workspace already in use")
    region = None
    if tail:
        disk, target = tail_target()
        seq = generation(disk)
    elif beside:
        disk, seq, region = select_beside()
    else:
        disk, seq = select_disk(usb)
    processor_gate(disk["name"])
    print("This experimental system relaxes macOS security checks. Use a disposable PC.")
    if beside:
        print("Only the chosen free space (or empty partition) is used. Other partitions are not touched.")
    else:
        print("The selected drive will be erased. A failed installation can leave an incomplete partition table.")
    if tail:
        print("EXPERIMENTAL: this mode has not been verified end to end (partition rewrite, GRUB chainload, boot from USB).")
        print(f"Only partition {target['name']} ({target['size'] // GIB} GiB) of the installer USB is erased. "
              "The installer partition is kept. Do not unplug the USB until it finishes.")
    elif usb:
        print("USB target: its whole contents are lost. Do not unplug it or the installer USB until it finishes.")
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
    root = choose_root({"size": sysfs(target["name"], "size") * 512} if tail
                       else {"size": region["sectors"] * SECTOR} if beside else disk)
    if beside:
        phrase = f"INSTALL BESIDE {disk['name']} {disk['serial'][-6:]}"
        print(f"Install into {region['sectors'] * SECTOR // GIB} GiB of {disk['model']}. macOS gets {root // GIB} GiB. "
              "Everything listed above is kept.")
    elif tail:
        phrase = f"ERASE PARTITION {target['name']} {disk['serial'][-6:]}"
        print(f"Erase {target['name']} of {disk['model']}, including all data on it. macOS gets {root // GIB} GiB.")
    else:
        phrase = f"ERASE {'USB ' if usb else ''}{disk['name']} {disk['serial'][-6:]}"
        print(f"Erase {disk['model']} ({disk['size'] // GIB} GiB), including all data. macOS gets {root // GIB} GiB.")
    require(input(f"Type {phrase} to begin > ") == phrase, "Cancelled")
    if beside:
        (efi, apfs, scratch), nums, sector0 = prepare_beside(disk, seq, region, root)
    elif tail:
        (efi, apfs, scratch), nums = prepare_tail(disk, target, seq, root)
    else:
        efi, apfs, scratch = prepare(disk, seq, root, usb)
        nums = (1, 2, 3)
    if not beside:  # beside other systems it is the one from before the first change
        with held(disk, seq):
            sector0 = read_sector0("/dev/" + disk["name"])
    WORK.mkdir(mode=0o700, exist_ok=True)
    with held(disk, seq):
        run("cryptsetup", "open", "--type", "plain", "--cipher", "aes-xts-plain64",
            "--key-size", "512", "--key-file", "-", scratch, "ana-build", input=os.urandom(64))
    try:
        # opening writes nothing, mkfs does: look again. From here to its closing the build area holds the drive as
        # held() does, so the engine can write to its partition by name, hours after the check before it.
        confirm_drive(disk, seq)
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
            # the engine writes the macOS volume straight onto its partition, so check the drive first
            confirm_drive(disk, seq)
            engine("build", "--cache", cache, "--out", out, "--assets", ASSETS, "--installed",
                   "--target", apfs, "--clang", CLANG, "--size", str(root), "--aot", "all",
                   "--jobs", str(max(2, os.cpu_count() or 2)), "--password-stdin", password=password)
            loader = populate(efi, out, disk, seq)
        finally:
            os.environ.pop("TMPDIR", None)
            run("umount", WORK)
    finally:
        run("cryptsetup", "close", "ana-build")
    first, second, last = map(str, nums)
    change_table(disk, seq, sector0, "-d", last, "-t", second + ":af0a", "-t", first + ":ef00")
    run("udevadm", "settle")
    run("sync")
    note("partitions finalized")
    install_loader(efi, loader, disk, seq)
    if not (usb or tail):
        boot_entry("/dev/" + disk["name"], nums[0])
    note(f"done. peak RAM in use {PEAK['used_mib']} MiB, peak scratch {PEAK['scratch_gib']:.1f} GiB of {SCRATCH // GIB}. Shut down, remove the USB and select the new UEFI disk.")
    save_log("done")


def dev_mode():
    """Developer-only menus (the experimental installer-USB mode) show only with anathema.dev on the kernel command line
    or ANATHEMA_DEV=1."""
    try:
        cmdline = Path("/proc/cmdline").read_text().split()
    except OSError:
        cmdline = []
    return "anathema.dev" in cmdline or os.environ.get("ANATHEMA_DEV") == "1"


def save_log(reason, medium=None):
    """Copy the install log to logs/ on the stick's FAT partition with a timestamp, then sync. Best effort: it never
    raises, and says so when the stick cannot be written (a read-only medium, or a stick that is gone)."""
    medium = medium or MEDIUM
    try:
        if not LOG.is_file() or not medium.is_mount():
            return None
        remounted = sp.run(["mount", "-o", "remount,rw", str(medium)], stdout=sp.DEVNULL, stderr=sp.DEVNULL).returncode == 0
        try:
            logs = medium / "logs"
            logs.mkdir(exist_ok=True)
            name = f"anathema-{time.strftime('%Y%m%d-%H%M%S', time.gmtime())}-{reason}.log"
            shutil.copyfile(LOG, logs / name)
            sp.run(["sync"], check=False)
            return logs / name
        finally:
            if remounted:
                sp.run(["mount", "-o", "remount,ro", str(medium)], stdout=sp.DEVNULL, stderr=sp.DEVNULL)
    except OSError as err:
        print(f"The log could not be saved to the stick ({err}).")
        return None


# --- the processor check before anything is erased ----------------------------------------------------------------------
# The core's `check` judges this PC from its shared table (crates/anathema-core/data/compat.json). The installers do not
# keep a second table: they take the table's verdict on the processor. Anything but supported or partial gets a plain
# warning and a typed phrase, and the choice goes in the log, so reports tell us which processors were tried.
CPU_OK = ("supported", "partial")


def processor_gate(disk_name):
    events = []
    print("\nChecking this PC before anything is erased.")
    engine("check", events=events)
    cpu = next((e for e in events if e.get("item") == "cpu"), None)
    if cpu and cpu.get("status") in CPU_OK:
        note(f"processor {cpu['name']}: {cpu['status']}")
        return
    name = cpu["name"] if cpu else "this processor"
    verdict = cpu["status"] if cpu else "not checked"
    detail = (cpu or {}).get("detail", "")
    print(f"\nWARNING: {name} has not been seen to start macOS 27 yet ({verdict}{': ' + detail if detail else ''}).")
    print("The install will most likely finish and then not boot, and the drive you chose is erased either way.")
    print("This is a beta. If you go on anyway, your report helps us learn which processors work.")
    phrase = f"TRY ANYWAY {disk_name}"
    answer = input(f"Type {phrase} to go on, or press Enter to cancel > ")
    note(f"processor {name}: {verdict}" + (f" ({detail})" if detail else "") +
         ("; the user chose to try anyway" if answer == phrase else "; the user cancelled"))
    require(answer == phrase, "Cancelled")


# --- an install that stopped halfway ---------------------------------------------------------------------------------
# prepare() names the three partitions it makes and deletes the build one only when the install is complete, so a drive
# whose whole table is exactly those partitions, build one still there, is an unfinished Anathema install. Only that,
# with no other filesystems on it, is offered for erasing.
UNFINISHED_TYPES = ("0FC63DAF-8483-4772-8E79-3D69D8477DE4", "CA7D7CCB-63ED-4C53-861C-1742536059CC")  # sgdisk 8300, 8309
ALLOWED_SIGNATURES = ({"", "vfat"}, {"", "apfs"}, {""})  # boot partition, macOS partition, build area


FINAL_TYPES = ("C12A7328-F81F-11D2-BA4B-00A0C93EC93B", "7C3457EF-0000-11AA-AA11-00306543ECAC")  # ef00, af0a


def has_final_table(t):
    """Only our boot and macOS partition, typed for their purpose: what a finished install has, and one that was cut
    just before its loader got its name."""
    parts = t["parts"]
    return ([p["name"] for p in parts] == list(PART_NAMES[:2]) and [p["num"] for p in parts] == [1, 2]
            and [p["type"] for p in parts] == list(FINAL_TYPES))


def is_unfinished(t, signatures, waiting=False):
    """`t` is gpt(); `signatures` maps partition number to the set of filesystem types wipefs sees on it. Two states count:
    the three partitions with the build one still there, and the final table with the loader seen `waiting` under its
    temporary name. A final table without that proof is taken for a finished install: somebody's macOS.
    The three partitions need no look at the loader: the build one goes in the same table write that gives the other two
    their types, and macOS does not find its volume on a partition without the APFS type, so it never ran from there."""
    parts = t["parts"]
    if has_final_table(t):
        return waiting and all(signatures.get(n, set()) <= allowed for n, allowed in zip((1, 2), ALLOWED_SIGNATURES))
    if [p["name"] for p in parts] != list(PART_NAMES) or [p["num"] for p in parts] != [1, 2, 3]:
        return False
    if parts[0]["type"] not in UNFINISHED_TYPES or parts[1]["type"] not in UNFINISHED_TYPES or parts[2]["type"] not in UNFINISHED_TYPES:
        return False
    return all(signatures.get(n, set()) <= allowed for n, allowed in zip((1, 2, 3), ALLOWED_SIGNATURES))


def partition_signatures(path):
    kinds = output("wipefs", "--no-act", "--noheadings", "--output", "TYPE", path)
    return {k for k in kinds.split() if k}


def loader_state(dev):
    """"finished" when the loader has the name the firmware boots. "waiting" when our folder is there and the loader is
    seen under the name it keeps until an install's very last step (this installer's, or the graphical one's). None for
    everything else: a boot partition that is damaged, cannot be read or was changed says nothing about the install."""
    def names(folder):
        r = sp.run(["mdir", "-b", "-i", dev, "::/" + folder], stdout=sp.PIPE, stderr=sp.DEVNULL, text=True, errors="replace")
        return {line.strip().rstrip("/").rsplit("/", 1)[-1].upper() for line in r.stdout.splitlines()} if r.returncode == 0 else set()
    root, boot, ours = names(""), names("EFI/BOOT"), names("anathema")
    if "BOOTX64.EFI" in boot:
        return "finished"
    if "XARGS.TXT" in ours and (LOADER_TEMP in boot or (GUI_LOADER_TEMP in ours and "EFI" not in root)):
        return "waiting"
    return None


def unfinished_candidates(disk_list, live=None, table=None, signatures=None, loader=None):
    """Fixed drives (or USB drives other than the installer) that hold nothing but an unfinished install of ours, each
    with its generation from before it was looked at. Says so when one looks like ours but cannot be shown to be unfinished."""
    table, signatures, loader = table or gpt, signatures or partition_signatures, loader or loader_state
    found = []
    for d in disk_list:
        medium_ok = (d["tran"] in ("nvme", "sata", "ata") and not d["rm"] and not d["hotplug"]) or \
                    (d["tran"] == "usb" and live is not None and d["name"] != live)
        if not (d["type"] == "disk" and medium_ok and not d["ro"] and d["log-sec"] == 512
                and bool((d["serial"] or "").strip()) and re.fullmatch(r"(sd[a-z]+|nvme\d+n\d+)", d["name"])
                and d["pttype"] == "gpt" and not d["fstype"] and d["name"] != live):
            continue
        # nothing of it mounted: the build area is closed or released by erase() first
        mounts = [m for c in d.get("children", []) for m in (c.get("mountpoints") or []) if m and not m.startswith("/run/anathema")]
        if mounts:
            continue
        path = "/dev/" + d["name"]
        try:
            seq = generation(d)
            t = table(path)
            sig = {p["num"]: signatures(partition(path, p["num"])) for p in t["parts"]}
            state = loader(partition(path, 1)) if has_final_table(t) else None
        except (RuntimeError, OSError, sp.CalledProcessError, KeyError, ValueError):
            continue
        if is_unfinished(t, sig, state == "waiting"):
            found.append((d, seq))
        elif has_final_table(t) and state is None:
            print(f"  {d['name']}   {d['model']}   {serial_ending(d)}   This looks like a finished install with a damaged boot partition. "
                  "It is not offered, and nothing was changed.")
    return found


def clear_sample_places(path):
    """The drive that was just erased reads as empty from now on. Only its tables and signatures are gone, and what is left
    of the build area would look like someone's data to menus 4 and 6."""
    with open(path, "r+b", buffering=0) as f:
        for at in sample_places(f.seek(0, 2)):
            f.seek(at)
            require(f.write(bytes(MIB)) == MIB, "Short write")
        os.fsync(f.fileno())


def release_build_area():
    """An install that was killed can leave the build area mounted and its encrypted mapping open."""
    if WORK.is_mount():
        run("umount", WORK)
    if Path(MAPPER).exists():
        run("cryptsetup", "close", "ana-build")


def erase_unfinished():
    live = live_disk_or_none()
    found = unfinished_candidates(disks(), live)
    require(found, "No drive with an unfinished Anathema install was found. (Only a drive that holds nothing but our own "
                   "partitions, with the build partition still there or the loader not in place yet, is offered.)")
    for d, _seq in found:
        print(f"  {d['name']}   {d['model']}   {d['size'] // GIB} GiB   serial ending {d['serial'][-6:]}   (unfinished Anathema install)")
    choice = input("Drive to erase (Enter cancels) > ").strip()
    matches = [(d, seq) for d, seq in found if d["name"] == choice]
    require(len(matches) == 1, "No drive selected")
    disk, seq = matches[0]
    phrase = f"ERASE UNFINISHED {disk['name']} {disk['serial'][-6:]}"
    print(f"Erase the unfinished install on {disk['model']} ({disk['size'] // GIB} GiB). Its partitions and all they hold are lost.")
    require(input(f"Type {phrase} to begin > ") == phrase, "Cancelled")
    path = "/dev/" + disk["name"]
    with held(disk, seq):
        # look again right before writing: the table must still be exactly what was offered
        now = gpt(path)
        require(is_unfinished(now, {p["num"]: partition_signatures(partition(path, p["num"])) for p in now["parts"]},
                              has_final_table(now) and loader_state(partition(path, 1)) == "waiting"), "The drive changed, cancelled")
        release_build_area()
        for n in (1, 2, 3):
            sp.run(["wipefs", "--all", "--quiet", partition(path, n)], check=False)
        run("sgdisk", "--zap-all", path)
        run("wipefs", "--all", "--quiet", path)
        clear_sample_places(path)
        run("udevadm", "settle")
        run("sync")
    note(f"erased the unfinished install on {disk['name']}. The drive is blank again: use menu 4 or 6.")


def main():
    check_assets()
    watch_memory()
    print("\nAnathema 27.3 | Online installer\n")
    print("A dedicated empty SSD is required. Nothing is written until you confirm erasure.")
    while True:
        choice = ""
        try:
            print("\n1  Hardware check     2  Configure network     3  Test HTTPS")
            print("4  Install on blank SSD    5  Check Apple package    6  Install on blank USB")
            if dev_mode():
                print("7  Install on this USB's last partition (experimental, developers only)")
            print("8  Install beside other systems, in free space (keeps everything else)")
            print("9  Erase an unfinished Anathema install    0  Power off")
            choice = input("Choose > ").strip()
            if choice == "1":
                engine("check")
            elif choice == "2":
                configure_network()
            elif choice == "3":
                wait_online()
                run("nmcli", "device", "status")
                run("curl", "--fail", "--silent", "--show-error", "--max-time", "25",
                    "--output", "/dev/null", "https://www.apple.com/")
                print("Apple HTTPS reachable")
            elif choice == "4":
                install()
            elif choice == "6":
                install(usb=True)
            elif choice == "7" and dev_mode():
                install(tail=True)
            elif choice == "8":
                install(beside=True)
            elif choice == "9":
                erase_unfinished()
            elif choice == "5":
                wait_online()
                with tempfile.TemporaryDirectory(dir="/run") as tmp:
                    engine("fetch", "--cache", tmp, preview=True)
                print("27.3 package found. License not accepted. Full download not started.")
            elif choice == "0":
                save_log("poweroff")
                # the live medium is read-only and the installer has synced: skip the noisy unmount of it
                run("sync")
                run("systemctl", "poweroff", "--force")
                return
        except (OSError, ValueError, RuntimeError, sp.CalledProcessError, getpass.GetPassWarning, KeyboardInterrupt) as err:
            print("\nStopped.", err)
            note(f"stopped: {err}")
            if choice in ("4", "6", "7", "8", "9"):
                save_log("stopped")


if __name__ == "__main__":
    if sys.argv[1:] == ["--check-assets"]:
        check_assets()
    else:
        main()
