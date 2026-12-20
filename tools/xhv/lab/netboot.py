#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Lab network boot: the test PC's firmware loads xboot from this PC over PXE, xboot then fetches its payload
(kernel, KC, boot args, patch files, hypervisor settings) over TFTP and uses it only if the manifest is signed by
the lab key. The macOS system volume stays on the stick. Lab only; nothing here is on by default anywhere.

    netboot.py keygen                    the lab ed25519 key (LAB/keys/netboot.pem, never commit it)
    netboot.py pubkey                    its public half, as XHV_NETBOOT_PUBKEY for the xboot build
    netboot.py publish --loader EFI (--esp DIR | --img STICK.img) [--add NAME=PATH ...]
                                         fill LAB/tftp: BOOTX64.EFI, xhv/anathema/..., the signed manifest
    netboot.py conf --mac MAC --iface IF [--addr IP]
                                         write LAB/netboot/dnsmasq.conf (proxy DHCP + TFTP for that MAC only)
    netboot.py serve [--mac MAC] --iface IF [--http-port 8090]   (MAC default: power.py's saved one)
                                         conf, then run dnsmasq in the foreground (needs root for ports 67/69/4011:
                                         it is started with sudo and drops to your user right after binding). While it
                                         runs, an nftables table `xhvlab` lets only the test PC's MAC reach UDP
                                         67/69/4011 and the lab HTTP port on IF; it is deleted when serve stops.
    netboot.py serve --mac MAC --iface IF --private 10.77.0.0/24
                                         option B: IF is a USB Ethernet adapter cabled straight to the test PC; dnsmasq
                                         is a full DHCP server for that link only (test PC at .10, no router, no DNS)
    netboot.py learn --iface IF          log PXE requests without answering anyone, to find the test PC's MAC

  Disk imager (lab only, see DESIGN.md 4):
    netboot.py image --mode stick --img DISK.img --disk-bytes N [--options "$(livedrive.py options --via serial)"]
                                               write a finished live image to the allow-listed USB stick and boot it
                                               once (BootNext); --options reach its systemd by an EFI variable
    netboot.py image --mode eficlean           remove that boot entry and that variable
    netboot.py imager-build --server IP:PORT   build LAB/tftp/imager.efi (this PC's kernel + an initramfs with the
                                         imager as /init, as one EFI file through systemd's stub)
    netboot.py allow SERIAL               the ONE disk serial the imager may write (LAB/imager/allow.txt)
    netboot.py image --mode inventory     arm a one-shot imaging boot that only lists the disks
    netboot.py image --mode write --img DISK.img   arm a one-shot boot that writes DISK.img to the allowed disk
    (run imagesrv.py alongside serve; the imager's first manifest fetch puts BOOTX64.EFI back to xboot)

  Register traces (lab only): the same netbooted image in "trace" mode, nothing written to any disk
    netboot.py trace --nvidia KO_DIR --firmware FW_DIR [--lspci 10de:] [--idle 10]
                                         mmiotrace of NVIDIA's open modules: load nvidia, nvidia-modeset,
                                         nvidia-drm (modeset=1 fbdev=1: lights the display), idle, unload;
                                         trace, lspci -vvvxxxx before/after and dmesg go to imagesrv's traces dir
    netboot.py trace --modules snd_hda_intel --lspci 8086:2668   the same pipeline with any host module (QEMU test)

dnsmasq runs in proxy mode: it never hands out an address (the LAN's router keeps doing that), answers only the
test PC's MAC (`dhcp-ignore=tag:!lab`), serves no DNS (port=0) and changes nothing in this PC's network setup.
"""

import argparse
import datetime
import glob
import re
import hashlib
import struct
import os
import shutil
import subprocess
import sys
import tempfile

MAGIC = "xhv-netboot-manifest 1"
MANIFEST_IMAGER = "xhv-imager-manifest 1"
# payload files taken from the stick's \anathema: the loader's inputs, not its logs or one-shot test files
SKIP = ("boot.log", "kernel-prev.log", "update.log", "report.txt", "hwdump.txt", "usbmap-report.txt")


def lab_dir(a):
    return os.path.abspath(os.path.expanduser(a.lab or os.environ.get("XHV_LAB") or "~/xhv-lab"))


def key_path(lab):
    return os.path.join(lab, "keys", "netboot.pem")


def pubkey_hex(lab):
    der = subprocess.run(["openssl", "pkey", "-in", key_path(lab), "-pubout", "-outform", "DER"],
                         check=True, capture_output=True).stdout
    return der[-32:].hex()


def keygen(lab):
    p = key_path(lab)
    if os.path.exists(p):
        sys.exit(f"{p} exists; not replacing the lab key")
    os.makedirs(os.path.dirname(p), mode=0o700, exist_ok=True)
    old = os.umask(0o077)
    try:
        subprocess.run(["openssl", "genpkey", "-algorithm", "ed25519", "-out", p], check=True)
    finally:
        os.umask(old)
    print(pubkey_hex(lab))


def wanted(name):
    low = name.lower()
    return name.startswith("x") and "try" not in low and low not in SKIP or low == "usbmap.txt"


def collect_esp(esp):
    """{manifest name: path} for the payload files in an ESP directory."""
    out = {}
    d = os.path.join(esp, "anathema")
    for n in sorted(os.listdir(d)):
        p = os.path.join(d, n)
        if os.path.isfile(p) and wanted(n):
            out[f"anathema/{n}"] = p
    return out


def publish(lab, a):
    tftp = os.path.join(lab, "tftp")
    tmp = None
    if a.disk_esp:
        # an installed PC: xboot-debug finds the disk's own ESP (the FAT volume holding anathema\xkernel) and reads
        # kernel, kext collection and boot args from it; the manifest carries only the debug files (--add)
        files = {}
    elif a.img:
        tmp = tempfile.mkdtemp(dir=lab)
        subprocess.run(["mcopy", "-s", "-n", "-i", a.img, "::/anathema", tmp], check=True)
        files = collect_esp(tmp)
    else:
        files = collect_esp(a.esp)
    for add in a.add or []:
        name, path = add.split("=", 1)
        files[name] = path
    xhv = os.path.join(tftp, "xhv")
    shutil.rmtree(xhv, ignore_errors=True)
    os.makedirs(os.path.join(xhv, "anathema"), exist_ok=True)
    lines = [MAGIC, f"# {len(files)} files"]
    for name, path in sorted(files.items()):
        data = open(path, "rb").read()
        dst = os.path.join(xhv, name)
        os.makedirs(os.path.dirname(dst), exist_ok=True)
        open(dst, "wb").write(data)
        lines.append(f"{hashlib.sha512(data).hexdigest()} {len(data)} {name}")
    man = os.path.join(xhv, "manifest.txt")
    open(man, "w").write("\n".join(lines) + "\n")
    subprocess.run(["openssl", "pkeyutl", "-sign", "-inkey", key_path(lab), "-rawin", "-in", man,
                    "-out", os.path.join(xhv, "manifest.sig")], check=True)
    shutil.copyfile(a.loader, os.path.join(tftp, "BOOTX64.EFI"))
    if tmp:
        shutil.rmtree(tmp)
    print(f"published {len(files)} files + BOOTX64.EFI in {tftp}")
    for l in lines[2:]:
        print("  " + l.split(" ", 1)[1])


def conf(lab, a, learn=False):
    d = os.path.join(lab, "netboot")
    os.makedirs(d, exist_ok=True)
    tftp = os.path.join(lab, "tftp")
    user = a.user or os.environ.get("SUDO_USER") or os.environ.get("USER")
    if a.private:
        net = a.private.split("/")[0].rsplit(".", 1)[0]
        rng = f"{net}.100,{net}.150,255.255.255.0,12h"
    else:
        rng = f"{a.addr},proxy" if a.addr else f"{iface_addr(a.iface)},proxy"
    c = [
        "# written by netboot.py: proxy DHCP + TFTP for ONE machine; never a DHCP server for the LAN",
        "port=0",
        f"interface={a.iface}",
        "bind-dynamic",
        f"dhcp-range={rng}",
        "log-dhcp",
        f"log-facility={os.path.join(d, 'dnsmasq.log')}",
        f"dhcp-leasefile={os.path.join(d, 'leases')}",
        f"pid-file={os.path.join(d, 'dnsmasq.pid')}",
        f"user={user}",
    ]
    if learn:
        c += ["# learn: answer nobody, only log who asks", "dhcp-ignore=tag:!nobody-here"]
    else:
        mac = a.mac.lower()
        if a.private:
            net = a.private.split("/")[0].rsplit(".", 1)[0]
            c += [
                "# option B: full DHCP on a cable to the test PC only; no gateway, no DNS server handed out",
                f"dhcp-host={mac},{net}.10,set:lab",
                "dhcp-option=option:router",
                "dhcp-option=option:dns-server",
                "dhcp-boot=tag:lab,BOOTX64.EFI",
            ]
        c += [
            f"dhcp-host={mac},set:lab" if not a.private else "# (host entry above)",
            "dhcp-ignore=tag:!lab",
            # X86-64_EFI = client arch 7 (UEFI x64), what the XPS 8700's PXE sends
            'pxe-service=tag:lab,X86-64_EFI,"Anathema lab",BOOTX64.EFI',
            # legacy (CSM) clients: syslinux's lpxelinux (dnsmasq adds the .0); only present while dos-arm has put it in
            # LAB/tftp, else "not found" and the PC moves on to its next boot device
            'pxe-service=tag:lab,x86PC,"Anathema lab DOS",lpxelinux',
            "enable-tftp",
            f"tftp-root={tftp}",
            "tftp-no-blocksize" if a.no_blocksize else "# tftp block size option allowed",
        ]
    p = os.path.join(d, "dnsmasq.conf")
    open(p, "w").write("\n".join(c) + "\n")
    return p


FW_TABLE = "xhvlab"


def firewall(sudo, iface, mac, http_port, on):
    """Only the test PC's MAC may reach the lab's DHCP-proxy, TFTP and HTTP ports on IFACE, while serve runs. Our own
    table, so nothing else in this PC's rules changes; deleted on stop. (TFTP data comes back to ports the server
    picks at random; those are not touched.)"""
    if not on:
        subprocess.run(sudo + ["nft", "delete", "table", "inet", FW_TABLE], check=False)
        print(f"firewall: table inet {FW_TABLE} removed", flush=True)
        return
    rules = f"""
table inet {FW_TABLE} {{
    chain input {{
        type filter hook input priority filter - 1; policy accept;
        iifname "{iface}" udp dport {{ 67, 69, 4011 }} ether saddr != {mac.lower()} drop
        iifname "{iface}" tcp dport {http_port} ether saddr != {mac.lower()} drop
    }}
}}
"""
    subprocess.run(sudo + ["nft", "delete", "table", "inet", FW_TABLE], check=False, stderr=subprocess.DEVNULL)
    subprocess.run(sudo + ["nft", "-f", "-"], input=rules.encode(), check=True)
    print(f"firewall: table inet {FW_TABLE}: on {iface} only {mac} reaches udp 67/69/4011 and tcp {http_port}", flush=True)


def sign(lab, path):
    subprocess.run(["openssl", "pkeyutl", "-sign", "-inkey", key_path(lab), "-rawin", "-in", path,
                    "-out", path[:-4] + ".sig"], check=True)


# roots of the imager's module set: Ethernet chips of desktop PCs, VMs, NVMe and USB disks; their deps come along
# Loaded before the modalias pass: PHY drivers some NIC drivers need already loaded when they probe (r8169 refuses a
# Realtek PHY without realtek.ko), and the lab's FTDI null-modem cable (ftdi_sio binds whenever the adapter enumerates,
# which can be after the last modalias round)
# and the thermal sensors for stress mode (coretemp per core, the package zone; Dell's SMM fan driver only binds on
# machines its own DMI list names, so on others it fails harmlessly)
# USB disks are often still enumerating when the modalias rounds end: their drivers are loaded up front too
IMAGER_PRELOAD = ["realtek", "ftdi_sio", "coretemp", "x86_pkg_temp_thermal", "dell_smm_hwmon", "usb_storage", "uas", "sd_mod"]
IMAGER_MODULES = IMAGER_PRELOAD + ["e1000e", "e1000", "igb", "igc", "r8169", "alx", "atl1c", "atl1e", "tg3", "sky2", "bnx2", "virtio_net",
                  "nvme", "usb_storage", "uas", "ahci", "sd_mod", "virtio_blk", "xhci_pci", "ehci_pci", "virtio_pci"]


def cpio_newc(entries):
    """entries: (name, mode, data or None for a directory). A minimal newc archive."""
    out = bytearray()
    ino = 1
    for name, mode, data in entries + [("TRAILER!!!", 0, b"")]:
        data = data or b""
        nb = name.encode() + b"\0"
        hdr = "070701" + "".join(f"{v:08x}" for v in (ino, mode, 0, 0, 1, 0, len(data), 0, 0, 0, 0, len(nb), 0))
        out += hdr.encode() + nb
        out += b"\0" * (-len(out) % 4)
        out += data
        out += b"\0" * (-len(out) % 4)
        ino += 1
    return bytes(out)


def imager_build(lab, a):
    here = os.path.dirname(os.path.abspath(__file__))
    crate = os.path.join(here, "..", "imager")
    tgt = os.path.join(lab, "imager", "target")
    env = dict(os.environ, XHV_NETBOOT_PUBKEY=pubkey_hex(lab), CARGO_TARGET_DIR=tgt)
    subprocess.run(["nice", "-n", "15", "cargo", "build", "-j4", "--release", "--target", "x86_64-unknown-linux-musl"],
                   cwd=crate, env=env, check=True)
    init = open(os.path.join(tgt, "x86_64-unknown-linux-musl", "release", "xhv-imager"), "rb").read()
    kpath = a.kernel or f"/usr/lib/modules/{os.uname().release}/vmlinuz"
    kver = os.path.basename(os.path.dirname(kpath))
    mdir = os.path.dirname(kpath)
    dep = {}
    for l in open(os.path.join(mdir, "modules.dep")):
        m, d = l.split(":", 1)
        dep[os.path.basename(m).split(".ko")[0].replace("-", "_")] = (m, [os.path.basename(x).split(".ko")[0].replace("-", "_") for x in d.split()])
    want, todo = set(), [m for m in IMAGER_MODULES if m in dep]
    while todo:
        m = todo.pop()
        if m not in want:
            want.add(m)
            todo += dep[m][1]
    entries = [("dev", 0o40755, None), ("proc", 0o40755, None), ("sys", 0o40755, None), ("tmp", 0o40755, None),
               ("init", 0o100755, init), ("lib", 0o40755, None), ("lib/modules", 0o40755, None),
               (f"lib/modules/{kver}", 0o40755, None)]
    dirs = set()
    deplines, size = [], 0
    for m in sorted(want):
        rel = dep[m][0]
        parts = rel.split("/")[:-1]
        for i in range(1, len(parts) + 1):
            d = "/".join(parts[:i])
            if d not in dirs:
                dirs.add(d)
                entries.append((f"lib/modules/{kver}/{d}", 0o40755, None))
        data = open(os.path.join(mdir, rel), "rb").read()
        size += len(data)
        entries.append((f"lib/modules/{kver}/{rel}", 0o100644, data))
        deplines.append(f"{rel}: " + " ".join(dep[d][0] for d in dep[m][1]))
    aliases = [l for l in open(os.path.join(mdir, "modules.alias")) if l.split()[-1].replace("-", "_") in want]
    # NIC firmware the module set may ask for (Realtek RTL8111/8168 patches; the kernel reads .zst itself)
    fwdirs = set()
    for fw in sorted(glob.glob("/usr/lib/firmware/rtl_nic/*")):
        if "lib/firmware/rtl_nic" not in fwdirs:
            entries += [("lib/firmware", 0o40755, None), ("lib/firmware/rtl_nic", 0o40755, None)]
            fwdirs.add("lib/firmware/rtl_nic")
        entries.append((f"lib/firmware/rtl_nic/{os.path.basename(fw)}", 0o100644, open(fw, "rb").read()))
    entries.append((f"lib/modules/{kver}/modules.dep", 0o100644, ("\n".join(deplines) + "\n").encode()))
    entries.append((f"lib/modules/{kver}/modules.alias", 0o100644, "".join(aliases).encode()))
    entries.append((f"lib/modules/{kver}/xhv-preload", 0o100644, ("\n".join(m for m in IMAGER_PRELOAD if m in want) + "\n").encode()))
    work = os.path.join(lab, "imager", "uki")
    os.makedirs(work, exist_ok=True)
    open(os.path.join(work, "initrd"), "wb").write(cpio_newc(entries))
    # the screen last, so it is /dev/console; a large built-in font so a photo of the screen is readable
    open(os.path.join(work, "cmdline"), "w").write(
        f"console=ttyS0,115200 console=ttyUSB0,115200 console=tty0 fbcon=font:TER16x32 loglevel=4 iomem=relaxed xhv.server={a.server} panic=10{' ' + a.append if a.append else ''}\0")
    open(os.path.join(work, "osrel"), "w").write('NAME="xhv imager"\nID=xhv-imager\n')
    shutil.copyfile(kpath, os.path.join(work, "linux"))
    out = os.path.join(lab, "tftp", "imager.efi")
    make_uki(work, a.stub, out)
    print(f"{out}: {os.path.getsize(out)} bytes (kernel {kver}, {len(want)} modules, {size} bytes of them, server {a.server})")


def make_uki(work, stub, out):
    """systemd-stub + WORK/{osrel,cmdline,initrd,linux} -> one EFI program the firmware's PXE can start."""
    stub = stub or "/usr/lib/systemd/boot/efi/linuxx64.efi.stub"
    d = open(stub, "rb").read()
    pe = struct.unpack_from("<I", d, 0x3c)[0]
    nsec, optsz = struct.unpack_from("<HH", d, pe + 6)[0], struct.unpack_from("<H", d, pe + 20)[0]
    image_base = struct.unpack_from("<Q", d, pe + 24 + 24)[0]
    end = 0
    for i in range(nsec):
        sh = pe + 24 + optsz + 40 * i
        vs, va = struct.unpack_from("<II", d, sh + 8)
        end = max(end, va + vs)
    cmd = ["objcopy"]
    at = (end + 0xfff) & ~0xfff
    for sec in ("osrel", "cmdline", "initrd", "linux"):
        f = os.path.join(work, sec)
        cmd += [f"--add-section", f".{sec}={f}", "--change-section-vma", f".{sec}={image_base + at:#x}"]
        at = (at + os.path.getsize(f) + 0xfff) & ~0xfff
    os.makedirs(os.path.dirname(out), exist_ok=True)
    subprocess.run(cmd + [stub, out], check=True)


def efi_arm(lab, a):
    """Serves one plain EFI program (kernel+initrd behind its own stub, e.g. the graphical installer) as BOOTX64.EFI for
    exactly one complete TFTP transfer; imagesrv.py's watcher removes it then, so the PC's next PXE attempt falls
    through to its disk."""
    data = open(a.efi, "rb").read()
    if data[:2] != b"MZ":
        sys.exit(f"{a.efi} is not a PE/EFI file")
    got = hashlib.sha256(data).hexdigest()
    if a.sha256 and got != a.sha256.lower():
        sys.exit(f"sha256 mismatch: {got}, expected {a.sha256}")
    if len(data) > 1468 * 65535:
        sys.exit(f"{len(data)} bytes: more than TFTP can send at block size 1468 without block-number rollover")
    nb = os.path.join(lab, "netboot")
    for other in ("imaging-armed", "live-armed"):
        if os.path.exists(os.path.join(nb, other)):
            sys.exit(f"{other} is set; let that one-shot run or remove it first")
    tftp = os.path.join(lab, "tftp")
    boot = os.path.join(tftp, "BOOTX64.EFI")
    if os.path.exists(boot) and not os.path.exists(os.path.join(nb, "efi-armed")):
        shutil.copyfile(boot, os.path.join(tftp, "before-efi.efi"))
    tmp = boot + ".new"
    open(tmp, "wb").write(data)
    os.replace(tmp, boot)
    log = os.path.join(nb, "dnsmasq.log")
    pos = os.path.getsize(log) if os.path.exists(log) else 0
    open(os.path.join(nb, "efi-armed"), "w").write(f"{datetime.datetime.now():%Y%m%d-%H%M%S} {pos}\n")
    print(f"armed: next PXE boot gets {a.efi} as BOOTX64.EFI ({len(data)} bytes, sha256 {got}); one-shot ends at the "
          "first complete TFTP transfer (imagesrv.py must be running)")


def dos_arm(lab, a):
    """Legacy-BIOS netboot of a DOS hard-disk image (e.g. FreeDOS with a firmware flasher), unchanged: syslinux's
    lpxelinux.0 (TFTP) fetches memdisk, which boots --img from RAM as a writable hard disk (memdisk harddisk raw);
    the image itself comes over HTTP from imagesrv (/live/NAME). One shot: once the image has been served whole,
    imagesrv removes lpxelinux.0, so the PC's next legacy PXE attempt fails over to its next boot device."""
    sl = a.syslinux
    files = {"lpxelinux.0": "bios/core/lpxelinux.0", "ldlinux.c32": "bios/com32/elflink/ldlinux/ldlinux.c32",
             "memdisk": "bios/memdisk/memdisk"}
    for f in files.values():
        if not os.path.isfile(os.path.join(sl, f)):
            sys.exit(f"{sl}/{f} missing (--syslinux: an unpacked syslinux 6.03 release)")
    data = open(a.img, "rb").read()
    if data[510:512] != b"\x55\xaa":
        sys.exit(f"{a.img}: no MBR boot signature")
    name = re.sub(r"[^A-Za-z0-9._-]", "_", os.path.basename(a.img))
    tftp = os.path.join(lab, "tftp")
    for dst, src in files.items():
        if dst != "lpxelinux.0":
            shutil.copyfile(os.path.join(sl, src), os.path.join(tftp, dst))
    os.makedirs(os.path.join(tftp, "pxelinux.cfg"), exist_ok=True)
    open(os.path.join(tftp, "pxelinux.cfg", "default"), "w").write(
        f"DEFAULT dos\nPROMPT 0\nTIMEOUT 0\nLABEL dos\n  KERNEL memdisk\n"
        f"  INITRD http://{a.server}/live/{name}\n  APPEND harddisk raw\n")
    os.makedirs(os.path.join(lab, "live"), exist_ok=True)
    open(os.path.join(lab, "live", name), "wb").write(data)
    open(os.path.join(lab, "netboot", "dos-armed"), "w").write(f"{datetime.datetime.now():%Y%m%d-%H%M%S} {name}\n")
    shutil.copyfile(os.path.join(sl, files["lpxelinux.0"]), os.path.join(tftp, "lpxelinux.0"))
    print(f"armed: the next LEGACY PXE boot runs memdisk with {name} ({len(data)} bytes, sha256 "
          f"{hashlib.sha256(data).hexdigest()}) from http://{a.server}/live/{name}; UEFI clients are unaffected")


def legacy_imager_arm(lab, a):
    """The imager for a PC in legacy (CSM) boot: lpxelinux boots its kernel + initrd + command line (from the last
    imager-build, LAB/imager/uki), so an armed `image` manifest runs on such a PC too. --then-chain-mbr SIG: once
    the imager fetches its manifest, the pxelinux config switches to chain-loading the disk with that MBR
    signature (the stick the imager is writing), one shot: lpxelinux.0 goes away once chain.c32 has been sent."""
    sl = a.syslinux
    uki = os.path.join(lab, "imager", "uki")
    tftp = os.path.join(lab, "tftp")
    for f in ("linux", "initrd", "cmdline"):
        if not os.path.isfile(os.path.join(uki, f)):
            sys.exit(f"{uki}/{f} missing: netboot.py imager-build first")
    shutil.copyfile(os.path.join(uki, "linux"), os.path.join(tftp, "imager-linux"))
    shutil.copyfile(os.path.join(uki, "initrd"), os.path.join(tftp, "imager-initrd"))
    cmdline = open(os.path.join(uki, "cmdline")).read().rstrip("\0").strip()
    for name, rel in (("ldlinux.c32", "bios/com32/elflink/ldlinux/ldlinux.c32"), ("chain.c32", "bios/com32/chain/chain.c32"),
                      ("libcom32.c32", "bios/com32/lib/libcom32.c32"), ("libutil.c32", "bios/com32/libutil/libutil.c32")):
        shutil.copyfile(os.path.join(sl, rel), os.path.join(tftp, name))
    cfg = os.path.join(tftp, "pxelinux.cfg")
    os.makedirs(cfg, exist_ok=True)
    open(os.path.join(cfg, "default"), "w").write(
        f"DEFAULT imager\nPROMPT 0\nTIMEOUT 0\nLABEL imager\n  KERNEL imager-linux\n  INITRD imager-initrd\n  APPEND {cmdline}\n")
    nxt = os.path.join(cfg, "next")
    if a.then_chain_mbr:
        open(nxt, "w").write(f"DEFAULT disk\nPROMPT 0\nTIMEOUT 0\nLABEL disk\n  COM32 chain.c32\n  APPEND mbr:{a.then_chain_mbr}\n")
    elif os.path.exists(nxt):
        os.unlink(nxt)
    shutil.copyfile(os.path.join(sl, "bios/core/lpxelinux.0"), os.path.join(tftp, "lpxelinux.0"))
    print(f"armed (legacy): the next legacy PXE boot runs the imager's own Linux; then "
          f"{'chain-loads the disk with MBR signature ' + a.then_chain_mbr if a.then_chain_mbr else 'nothing more'}")


def live_arm(lab, a):
    """Netboots a Debian live-boot image (e.g. the online installer) unchanged: its own kernel and initrd wrapped
    with systemd-stub for PXE, its squashfs fetched over HTTP by live-boot (fetch=). One shot: once the squashfs
    has been served, imagesrv removes BOOTX64.EFI, so the PC's next PXE attempt fails over to its disk."""
    src = a.live
    for f in ("vmlinuz", "initrd.img", "filesystem.squashfs"):
        if not os.path.isfile(os.path.join(src, f)):
            sys.exit(f"{src}/{f} missing (extract live/ from the image's FAT partition)")
    work = os.path.join(lab, "live", "uki")
    os.makedirs(work, exist_ok=True)
    shutil.copyfile(os.path.join(src, "vmlinuz"), os.path.join(work, "linux"))
    shutil.copyfile(os.path.join(src, "initrd.img"), os.path.join(work, "initrd"))
    # the image's own GRUB entry, plus only where the squashfs comes from
    cmdline = f"boot=live noswap quiet console=tty0 fetch=http://{a.server}/live/filesystem.squashfs {a.append or ''}".strip()
    open(os.path.join(work, "cmdline"), "w").write(cmdline + "\0")
    open(os.path.join(work, "osrel"), "w").write('NAME="lab live netboot"\nID=xhv-live\n')
    tftp = os.path.join(lab, "tftp")
    out = os.path.join(tftp, "live.efi")
    make_uki(work, a.stub, out)
    dst = os.path.join(lab, "live", "filesystem.squashfs")
    subprocess.run(["cp", "--reflink=auto", os.path.join(src, "filesystem.squashfs"), dst], check=True)
    if os.path.exists(os.path.join(lab, "netboot", "imaging-armed")):
        sys.exit("an imager one-shot is armed; let it run or remove it first")
    if os.path.exists(os.path.join(tftp, "BOOTX64.EFI")) and not os.path.exists(os.path.join(lab, "netboot", "live-armed")):
        shutil.copyfile(os.path.join(tftp, "BOOTX64.EFI"), os.path.join(tftp, "before-live.efi"))
    shutil.copyfile(out, os.path.join(tftp, "BOOTX64.EFI"))
    open(os.path.join(lab, "netboot", "live-armed"), "w").write(datetime.datetime.now().strftime("%Y%m%d-%H%M%S") + "\n")
    sq = hashlib.sha256(open(dst, "rb").read()).hexdigest()
    print(f"armed: next PXE boot runs {out} ({os.path.getsize(out)} bytes); cmdline: {cmdline}")
    print(f"squashfs {os.path.getsize(dst)} bytes sha256 {sq}; imagesrv.py serves it at /live/filesystem.squashfs")


def file_hashes(path, chunk):
    h = hashlib.sha512()
    ch = bytearray()
    with open(path, "rb") as f:
        while True:
            b = f.read(chunk)
            if not b:
                break
            h.update(b)
            ch += hashlib.sha512(b).digest()
    return h.hexdigest(), bytes(ch)


def save_pxe_default(tftp):
    """Keeps what PXE served before a one-shot, for imagesrv to restore; none (e.g. after a live one-shot) means
    "fall through to disk" again afterwards."""
    prev, keep = os.path.join(tftp, "BOOTX64.EFI"), os.path.join(tftp, "xboot.efi")
    if os.path.exists(prev):
        shutil.copyfile(prev, keep)
    elif os.path.exists(keep):
        os.unlink(keep)


def image(lab, a):
    d = os.path.join(lab, "imager")
    os.makedirs(d, exist_ok=True)
    stamp = datetime.datetime.now().strftime("%Y%m%d-%H%M%S")
    lines = [MANIFEST_IMAGER, f"id {stamp}", f"mode {a.mode}"]
    if a.mode == "biosdisk":
        lines += biosdisk_build(lab, a)
    if a.mode == "stress":
        for k, v in (("idle", a.stress_idle), ("cpu", a.stress_cpu), ("mem", a.stress_mem), ("cool", a.stress_cool),
                     ("margin", a.stress_margin)):
            lines.append(f"stress {k} {v}")
        if a.no_sensor_ok:
            lines.append("stress no_sensor_ok 1")
    if a.mode == "wipe":
        try:
            allow = open(os.path.join(d, "allow.txt")).read().split()[0]
        except (OSError, IndexError):
            sys.exit("no allow-listed disk: `netboot.py allow SERIAL` first (the serial the owner picked)")
        if not a.disk_bytes:
            sys.exit("--disk-bytes N (the allow-listed disk's exact size, from its inventory report) is required for wipe")
        lines += [f"allow {allow}", f"disk_bytes {a.disk_bytes}"]
    if a.mode == "stick":
        # a finished image onto the allow-listed USB stick, then one firmware boot of it (BootNext); --options goes to
        # the stick's systemd through the SystemdOptions EFI variable, so neither the image nor its GRUB is touched
        if not (a.img and a.disk_bytes):
            sys.exit("--mode stick needs --img DISK.img and --disk-bytes N")
        a.head_img = a.img
        lines += [l for l in biosdisk_build(lab, a) if not l.startswith("update ")]
        if a.options:
            lines.append(f"options {a.options}")
        if a.load_options_file:
            # from a file, so a token in it is on no command line; it goes into the one-time boot entry
            lines.append("load_options " + open(a.load_options_file).read().strip())
    if a.mode == "inventory" and a.clock:
        lines.append("clock 1")
    if a.mode == "inventory" and a.save_mib:
        lines += ["allow " + open(os.path.join(d, "allow.txt")).read().split()[0], f"save {a.save_mib << 20}"]
    if a.mode == "write":
        try:
            allow = open(os.path.join(d, "allow.txt")).read().split()[0]
        except (OSError, IndexError):
            sys.exit("no allow-listed disk: `netboot.py allow SERIAL` first (the serial the owner picked)")
        if not a.img:
            sys.exit("--img DISK.img is required for write")
        name = os.path.basename(a.img)
        dst = os.path.join(lab, "images", name)
        os.makedirs(os.path.dirname(dst), exist_ok=True)
        if not os.path.exists(dst) or not os.path.samefile(a.img, dst):
            subprocess.run(["cp", "--reflink=auto", a.img, dst], check=True)
        chunk = a.chunk << 20
        full, chunks = file_hashes(dst, chunk)
        open(os.path.join(d, "chunks.bin"), "wb").write(chunks)
        lines += [f"allow {allow}", f"image {name}", f"size {os.path.getsize(dst)}", f"chunk {chunk}",
                  f"image_sha512 {full}", f"chunks_sha512 {hashlib.sha512(chunks).hexdigest()}"]
        if a.save_mib:
            lines.append(f"save {a.save_mib << 20}")
    man = os.path.join(d, "manifest.txt")
    if os.path.exists(man):
        os.chmod(man, 0o600)
    with open(os.open(man, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600), "w") as f:
        f.write("\n".join(lines) + "\n")
    sign(lab, man)
    lines = ["load_options (not shown)" if l.startswith("load_options ") else l for l in lines]
    if a.no_arm:
        print(f"manifest {stamp} ({a.mode}) written and signed, NOT armed (BOOTX64.EFI unchanged)")
        print("\n".join(lines[1:]))
        return
    tftp = os.path.join(lab, "tftp")
    if not os.path.exists(os.path.join(tftp, "imager.efi")):
        sys.exit("build the imager first: netboot.py imager-build --server IP:PORT")
    flag = os.path.join(lab, "netboot", "imaging-armed")
    if not os.path.exists(flag):
        save_pxe_default(tftp)
    shutil.copyfile(os.path.join(tftp, "imager.efi"), os.path.join(tftp, "BOOTX64.EFI"))
    os.makedirs(os.path.dirname(flag), exist_ok=True)
    open(flag, "w").write(stamp + "\n")
    print(f"armed: the next network boot runs the imager ({a.mode}, manifest {stamp}); imagesrv.py must be running")
    print("\n".join(lines[1:]))


def biosdisk_build(lab, a):
    """The firmware-update stick for `--mode biosdisk`: an MBR with one FAT32 partition (type 0x0c, label BIOSUPDATE)
    holding --exe at its root, for the allow-listed USB disk of --disk-bytes. Written as a head image (MBR +
    partition); the imager zeroes the stick's first and last MiB first (old GPTs), the rest is not written. The file's SHA-256 is checked before it goes in
    and again when read back out of the finished FAT image."""
    if a.head_img:
        # a finished disk image (e.g. the lab's FreeDOS disk with the flasher on it), written as it is
        if not a.disk_bytes:
            sys.exit("biosdisk --head-img needs --disk-bytes N")
        try:
            allow = open(os.path.join(lab, "imager", "allow.txt")).read().split()[0]
        except (OSError, IndexError):
            sys.exit("no allow-listed disk: `netboot.py allow SERIAL` first")
        head = os.path.join(lab, "images", "biosdisk-head.img")
        shutil.copyfile(a.head_img, head)
        chunk = a.chunk << 20
        full, chunks = file_hashes(head, chunk)
        open(os.path.join(lab, "imager", "chunks.bin"), "wb").write(chunks)
        print(f"biosdisk: head image {a.head_img} ({os.path.getsize(head)} bytes, sha512 {full[:16]}...)")
        return [f"allow {allow}", f"disk_bytes {a.disk_bytes}", f"product {a.product}",
                f"update {os.path.basename(a.head_img)} {a.update_version}",
                f"image {os.path.basename(head)}", f"size {os.path.getsize(head)}", f"chunk {chunk}",
                f"image_sha512 {full}", f"chunks_sha512 {hashlib.sha512(chunks).hexdigest()}"]
    if not (a.exe and a.exe_sha256 and a.disk_bytes):
        sys.exit("biosdisk needs --exe FILE --exe-sha256 HEX --disk-bytes N")
    data = open(a.exe, "rb").read()
    got = hashlib.sha256(data).hexdigest()
    if got != a.exe_sha256.lower():
        sys.exit(f"{a.exe}: sha256 {got}, expected {a.exe_sha256}")
    try:
        allow = open(os.path.join(lab, "imager", "allow.txt")).read().split()[0]
    except (OSError, IndexError):
        sys.exit("no allow-listed disk: `netboot.py allow SERIAL` first")
    name = os.path.basename(a.exe)
    part_bytes = a.part_mib << 20
    start = 1 << 20
    if start + part_bytes + (2 << 20) > a.disk_bytes:
        sys.exit("disk too small for the partition")
    work = os.path.join(lab, "images", "biosdisk-work")
    shutil.rmtree(work, ignore_errors=True)
    os.makedirs(work)
    raw, fat = os.path.join(work, "disk.raw"), os.path.join(work, "fat.img")
    with open(raw, "wb") as f:
        f.truncate(a.disk_bytes)
    # MBR with one FAT32 (LBA) partition, type 0x0c: what firmware USB browsers handle most reliably
    script = f"label: dos\nstart={start // 512}, size={part_bytes // 512}, type=c\n"
    subprocess.run(["sfdisk", "-q", raw], input=script.encode(), check=True)
    with open(fat, "wb") as f:
        f.truncate(part_bytes)
    subprocess.run(["mkfs.fat", "-F", "32", "-n", "BIOSUPDATE", fat], check=True, stdout=subprocess.DEVNULL)
    subprocess.run(["mcopy", "-i", fat, a.exe, f"::/{name}"], check=True)
    back = subprocess.run(["mcopy", "-n", "-i", fat, f"::/{name}", "-"], check=True, capture_output=True).stdout
    if hashlib.sha256(back).hexdigest() != got:
        sys.exit("the file read back out of the FAT image differs")
    with open(raw, "r+b") as out, open(fat, "rb") as f:
        out.seek(start)
        shutil.copyfileobj(f, out, 4 << 20)
    head = os.path.join(lab, "images", "biosdisk-head.img")
    with open(raw, "rb") as f, open(head, "wb") as out:
        left = start + part_bytes
        while left:
            b = f.read(min(left, 4 << 20))
            out.write(b)
            left -= len(b)
    shutil.rmtree(work)
    chunk = a.chunk << 20
    full, chunks = file_hashes(head, chunk)
    open(os.path.join(lab, "imager", "chunks.bin"), "wb").write(chunks)
    print(f"biosdisk: {name} sha256 {got} in FAT32 BIOSUPDATE ({a.part_mib} MiB, MBR type 0x0c); head "
          f"{os.path.getsize(head)} bytes for a {a.disk_bytes}-byte USB disk")
    return [f"allow {allow}", f"disk_bytes {a.disk_bytes}", f"product {a.product}", f"update {name} {a.update_version}",
            f"image {os.path.basename(head)}", f"size {os.path.getsize(head)}", f"chunk {chunk}",
            f"image_sha512 {full}", f"chunks_sha512 {hashlib.sha512(chunks).hexdigest()}"]


def files_entry(lab, src, dest, lines):
    """Stages `src` for imagesrv (/imager/files/NAME) and adds the manifest line that fetches it to `dest`."""
    d = os.path.join(lab, "imager", "files")
    os.makedirs(d, exist_ok=True)
    name = re.sub(r"[^A-Za-z0-9._+-]", "_", dest.strip("/"))
    data = open(src, "rb").read()
    open(os.path.join(d, name), "wb").write(data)
    lines.append(f"fetch {hashlib.sha512(data).hexdigest()} {len(data)} /imager/files/{name} {dest}")


def host_module_order(names, exclude):
    """Host modules (paths relative to the modules dir) for `names` with their dependencies, dependencies first."""
    kdir = f"/usr/lib/modules/{os.uname().release}"
    dep = {}
    for l in open(os.path.join(kdir, "modules.dep")):
        m, d = l.split(":", 1)
        dep[os.path.basename(m).split(".ko")[0].replace("-", "_")] = (m, [os.path.basename(x).split(".ko")[0].replace("-", "_") for x in d.split()])
    builtin = {os.path.basename(l.strip()).split(".ko")[0].replace("-", "_") for l in open(os.path.join(kdir, "modules.builtin"))}
    order, seen = [], set()

    def visit(n):
        n = n.replace("-", "_")
        if n in seen or n in builtin or n in exclude or n not in dep:
            return
        seen.add(n)
        for x in reversed(dep[n][1]):
            visit(x)
        order.append((n, os.path.join(kdir, dep[n][0])))

    for n in names:
        visit(n)
    return order


def boot_set():
    kdir = f"/usr/lib/modules/{os.uname().release}"
    dep = {}
    for l in open(os.path.join(kdir, "modules.dep")):
        m, d = l.split(":", 1)
        dep[os.path.basename(m).split(".ko")[0].replace("-", "_")] = [os.path.basename(x).split(".ko")[0].replace("-", "_") for x in d.split()]
    want, todo = set(), [m for m in IMAGER_MODULES if m in dep]
    while todo:
        m = todo.pop()
        if m not in want:
            want.add(m)
            todo += dep[m]
    return want


def trace(lab, a):
    d = os.path.join(lab, "imager")
    shutil.rmtree(os.path.join(d, "files"), ignore_errors=True)
    stamp = datetime.datetime.now().strftime("%Y%m%d-%H%M%S")
    lines = [MANIFEST_IMAGER, f"id trace-{stamp}", "mode trace"]
    # lspci and what it links, from this PC
    lspci = shutil.which("lspci")
    files_entry(lab, lspci, "/usr/bin/lspci", lines)
    for l in subprocess.run(["ldd", lspci], capture_output=True, text=True).stdout.splitlines():
        m = re.search(r"(/\S+)", l)
        if not m or "vdso" in l:
            continue
        path = os.path.realpath(m.group(1))
        dest = "/lib64/ld-linux-x86-64.so.2" if "ld-linux" in l else "/usr/lib/" + os.path.basename(m.group(1))
        files_entry(lab, path, dest, lines)
    for ids in ("/usr/share/hwdata/pci.ids", "/usr/share/misc/pci.ids"):
        if os.path.exists(ids):
            files_entry(lab, ids, "/usr/share/hwdata/pci.ids", lines)
            break
    loads, unloads = [], []
    host = list(a.modules.split(",")) if a.modules else []
    if a.nvidia:
        for dep in ("video", "drm_display_helper", "drm_ttm_helper"):
            host.append(dep)
    for name, path in host_module_order(host, boot_set()):
        dest = f"/trace/{os.path.basename(path)}"
        files_entry(lab, path, dest, lines)
        loads.append(f"step load {dest}")
        if name in (a.modules or "").replace("-", "_").split(","):
            unloads.insert(0, f"step unload {name}")
    if a.nvidia:
        ver = "620.70.06"
        for fw in sorted(os.listdir(a.firmware)):
            files_entry(lab, os.path.join(a.firmware, fw), f"/lib/firmware/nvidia/{ver}/{fw}", lines)
        params = {"nvidia": "", "nvidia-modeset": "", "nvidia-drm": "modeset=1 fbdev=1"}
        for m in ("nvidia", "nvidia-modeset", "nvidia-drm"):
            files_entry(lab, os.path.join(a.nvidia, f"{m}.ko"), f"/trace/{m}.ko", lines)
            loads.append(f"step load /trace/{m}.ko {params[m]}".rstrip())
        unloads = ["step unload nvidia_drm", "step unload nvidia_modeset", "step unload nvidia"]
    ven = a.lspci or ("10de:" if a.nvidia else "")
    sel = ["-d", ven] if ven else []
    steps = [f"step lspci before -vvvxxxx {' '.join(sel)}".rstrip(), "step tracer on"] + loads
    steps += [f"step idle {a.idle:g}", f"step lspci loaded -vvvxxxx {' '.join(sel)}".rstrip()] + unloads
    steps += ["step idle 2", "step tracer off", "step dmesg"]
    lines += steps
    man = os.path.join(d, "manifest.txt")
    open(man, "w").write("\n".join(lines) + "\n")
    sign(lab, man)
    if a.dry:
        print(f"prepared (not armed): {man}")
    else:
        arm(lab, f"trace-{stamp}")
    print("\n".join(l for l in lines if l.startswith("step")))


def arm(lab, stamp):
    tftp = os.path.join(lab, "tftp")
    if not os.path.exists(os.path.join(tftp, "imager.efi")):
        sys.exit("build the imager first: netboot.py imager-build --server IP:PORT")
    flag = os.path.join(lab, "netboot", "imaging-armed")
    if not os.path.exists(flag):
        save_pxe_default(tftp)
    shutil.copyfile(os.path.join(tftp, "imager.efi"), os.path.join(tftp, "BOOTX64.EFI"))
    os.makedirs(os.path.dirname(flag), exist_ok=True)
    open(flag, "w").write(stamp + "\n")
    print(f"armed: the next network boot runs the lab image ({stamp}); imagesrv.py must be running")


def iface_addr(iface):
    out = subprocess.run(["ip", "-4", "-o", "addr", "show", "dev", iface], capture_output=True, text=True).stdout
    for tok in out.split():
        if "/" in tok and tok[0].isdigit():
            return tok.split("/")[0]
    sys.exit(f"{iface} has no IPv4 address")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--lab")
    ap.add_argument("cmd")
    ap.add_argument("serial", nargs="?")
    ap.add_argument("--server")
    ap.add_argument("--kernel")
    ap.add_argument("--stub")
    ap.add_argument("--disk-esp", action="store_true", help="publish: boot files come from the PC's own ESP; only --add files are served")
    ap.add_argument("--then-chain-mbr", help="legacy-imager-arm: after the imager, chain-load the disk with this MBR signature")
    ap.add_argument("--syslinux", help="dos-arm: an unpacked syslinux 6.03 release directory")
    ap.add_argument("--efi", help="efi-arm: the EFI program to serve once as BOOTX64.EFI")
    ap.add_argument("--sha256", help="efi-arm: expected sha256 of --efi")
    ap.add_argument("--live", help="live-arm: directory with the live image's vmlinuz, initrd.img, filesystem.squashfs")
    ap.add_argument("--append", help="live-arm: extra kernel arguments")
    ap.add_argument("--mode", choices=["inventory", "write", "wipe", "stress", "biosdisk", "stick", "eficlean"], default="inventory")
    ap.add_argument("--no-arm", action="store_true", help="image: write and sign the manifest only; BOOTX64.EFI unchanged")
    ap.add_argument("--clock", action="store_true", help="image --mode inventory: also measure the processor's real clock; build the "
                    "imager with --append 'cpufreq.off=1 msr.allow_writes=on' for it")
    ap.add_argument("--save-mib", type=int, default=0, help="image --mode inventory or write: first copy the disk's first N MiB to "
                    "LAB/traces/save-ID/diskhead.txt (raw bytes)")
    ap.add_argument("--options", help="image --mode stick: systemd options for the stick's system (livedrive.py options)")
    ap.add_argument("--load-options-file", help="image --mode stick: file with load options for the one-time boot entry")
    ap.add_argument("--exe", help="image --mode biosdisk: the firmware update file")
    ap.add_argument("--head-img", help="image --mode biosdisk: write this finished disk image instead of building one")
    ap.add_argument("--exe-sha256", help="image --mode biosdisk: its published SHA-256")
    ap.add_argument("--product", default="XPS 8700", help="image --mode biosdisk: SMBIOS product_name it must run on")
    ap.add_argument("--update-version", default="?", help="image --mode biosdisk: the file's version, e.g. A14")
    ap.add_argument("--part-mib", type=int, default=1024, help="image --mode biosdisk: partition size")
    ap.add_argument("--stress-idle", type=int, default=60, help="image --mode stress: seconds idle first")
    ap.add_argument("--stress-cpu", type=int, default=900, help="image --mode stress: seconds of CPU load")
    ap.add_argument("--stress-mem", type=int, default=300, help="image --mode stress: seconds of CPU + memory load")
    ap.add_argument("--stress-cool", type=int, default=180, help="image --mode stress: seconds of cool-down reporting")
    ap.add_argument("--stress-margin", type=int, default=10, help="image --mode stress: stop the load at critical minus this")
    ap.add_argument("--no-sensor-ok", action="store_true", help="image --mode stress: load even without sensors (netlab only)")
    ap.add_argument("--disk-bytes", type=int, help="image --mode wipe: exact size of the allow-listed disk")
    ap.add_argument("--chunk", type=int, default=4, help="MiB")
    ap.add_argument("--nvidia", help="directory with the built nvidia.ko, nvidia-modeset.ko, nvidia-drm.ko")
    ap.add_argument("--firmware", help="directory with gsp_*.bin / ucodes_*.bin of the same driver version")
    ap.add_argument("--modules", help="host kernel modules to trace instead (comma list)")
    ap.add_argument("--lspci", help="lspci -d selector, e.g. 10de:")
    ap.add_argument("--idle", type=float, default=10)
    ap.add_argument("--dry", action="store_true", help="trace: prepare and sign, do not arm the one-shot")
    ap.add_argument("--loader")
    ap.add_argument("--esp")
    ap.add_argument("--img")
    ap.add_argument("--add", action="append")
    ap.add_argument("--mac")
    ap.add_argument("--iface")
    ap.add_argument("--addr", help="this PC's address on the test PC's LAN (default: the interface's)")
    ap.add_argument("--user", help="user dnsmasq drops to (default: you)")
    ap.add_argument("--no-blocksize", action="store_true")
    ap.add_argument("--private", help="option B: a private /24 on a dedicated adapter, e.g. 10.77.0.0/24")
    ap.add_argument("--http-port", type=int, default=8090)
    ap.add_argument("--no-firewall", action="store_true", help="test rigs (namespaces) only")
    ap.add_argument("--sudo", default="sudo", help="'' when already root (e.g. in a test namespace)")
    a = ap.parse_args()
    lab = lab_dir(a)
    if a.cmd == "keygen":
        keygen(lab)
    elif a.cmd == "pubkey":
        print(pubkey_hex(lab))
    elif a.cmd == "imager-build":
        if not a.server:
            sys.exit("--server IP:PORT of imagesrv.py as the test PC reaches it")
        imager_build(lab, a)
    elif a.cmd == "allow":
        if not a.serial:
            sys.exit("allow SERIAL")
        os.makedirs(os.path.join(lab, "imager"), exist_ok=True)
        open(os.path.join(lab, "imager", "allow.txt"), "w").write(f"{a.serial}\n# set {datetime.datetime.now():%Y-%m-%d %H:%M}\n")
        print(f"allow-listed for writing: {a.serial} (every other disk stays read-only)")
    elif a.cmd == "image":
        image(lab, a)
    elif a.cmd == "efi-arm":
        if not a.efi:
            sys.exit("efi-arm needs --efi FILE [--sha256 HEX]")
        efi_arm(lab, a)
    elif a.cmd == "dos-arm":
        if not (a.img and a.server and a.syslinux):
            sys.exit("dos-arm needs --img DISK.img --server IP:PORT --syslinux DIR")
        dos_arm(lab, a)
    elif a.cmd == "legacy-imager-arm":
        if not a.syslinux:
            sys.exit("legacy-imager-arm needs --syslinux DIR [--then-chain-mbr 0xSIG]")
        legacy_imager_arm(lab, a)
    elif a.cmd == "live-arm":
        if not a.live or not a.server:
            sys.exit("live-arm needs --live DIR (vmlinuz, initrd.img, filesystem.squashfs) and --server IP:PORT")
        live_arm(lab, a)
    elif a.cmd == "trace":
        if not (a.nvidia or a.modules):
            sys.exit("trace needs --nvidia KO_DIR --firmware FW_DIR, or --modules LIST")
        trace(lab, a)
    elif a.cmd == "publish":
        if not a.loader or not (a.esp or a.img or a.disk_esp):
            sys.exit("publish needs --loader and one of --esp, --img, --disk-esp")
        publish(lab, a)
    elif a.cmd in ("conf", "serve", "learn"):
        if a.cmd != "learn" and not a.mac:
            # the test PC's MAC as power.py remembers it (LAB/power.json), so it never has to be typed or committed
            try:
                import json
                a.mac = json.load(open(os.path.join(lab, "power.json"))).get("mac")
            except (OSError, ValueError):
                pass
        if a.cmd != "learn" and not a.mac:
            sys.exit("--mac of the test PC is required (netboot.py learn finds it)")
        if not a.iface:
            sys.exit("--iface is required")
        p = conf(lab, a, learn=a.cmd == "learn")
        print(f"wrote {p}")
        if a.cmd != "conf":
            sudo = [a.sudo] if a.sudo else []
            fw = a.cmd == "serve" and not a.no_firewall
            if fw:
                firewall(sudo, a.iface, a.mac, a.http_port, True)
            cmd = sudo + ["dnsmasq", f"--conf-file={p}", "--keep-in-foreground"]
            print("$ " + " ".join(cmd), flush=True)
            try:
                subprocess.run(cmd)
            except KeyboardInterrupt:
                pass
            finally:
                if fw:
                    firewall(sudo, a.iface, a.mac, a.http_port, False)
    else:
        sys.exit(f"unknown command {a.cmd}")


if __name__ == "__main__":
    main()
