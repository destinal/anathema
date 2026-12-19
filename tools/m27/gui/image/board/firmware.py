#!/usr/bin/env python3
"""Chooses the firmware of the installer image, and checks that none is missing.

A firmware file is taken when (1) a built network or storage driver declares it (MODULE_FIRMWARE, read with
modinfo, or from the kernel's modules.builtin.modinfo for built-in drivers), (2) linux-firmware has it, and
(3) Ubuntu's linux-firmware packages ship it (board/ubuntu/firmware-files.txt). Nothing else: no GPU, audio or
Bluetooth firmware. Each file comes with the licence WHENCE names for it.

    firmware.py --modules DIR --kernel-build DIR --linux-firmware DIR --ubuntu-list FILE \\
                --base OUT --wifi OUT --report FILE [--check]

  --base   gets lib/firmware for wired network and storage drivers (goes into the EFI program)
  --wifi   gets lib/firmware for the pack beside it on the stick: Wi-Fi, and the few wired and storage drivers
           whose firmware is larger than BIG a driver (data-centre cards: a network boot stays small without them)
  --check  exits 1 if a built driver declares a firmware file that Ubuntu ships and the image does not have,
           unless the driver is a known gap

The measure is the reference: a file no linux-firmware has and Ubuntu does not ship either is not missing (drivers
declare alternatives, older versions and files nobody distributes); it is counted in the report. Known gaps are
listed in GAPS with the reason.
"""
import argparse
import fnmatch
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys

# driver (module name) -> why its firmware is not in the image
GAPS = {
    "b43": "Broadcom's firmware may not be redistributed; the installer fetches it on the user's PC (b43-fwcutter)",
    "b43legacy": "Broadcom's firmware may not be redistributed; the installer fetches it on the user's PC (b43-fwcutter)",
    # in Ubuntu's own firmware packages but in no linux-firmware release; not taken from Ubuntu's packages yet
    "ipw2100": "only in Ubuntu's firmware package, not in linux-firmware (Intel PRO/Wireless 2100, 2003)",
    "ipw2200": "only in Ubuntu's firmware package, not in linux-firmware (Intel PRO/Wireless 2200/2915, 2004)",
    "zd1211rw": "only in Ubuntu's firmware package, not in linux-firmware (ZyDAS ZD1211 USB, 2005)",
    "cassini": "only in Ubuntu's firmware package, not in linux-firmware (Sun Cassini Ethernet)",
}
# a wired or storage driver whose firmware is larger than this goes to the pack on the stick, not into the EFI
BIG = 2 << 20
NET_STORAGE = ("kernel/drivers/net/", "kernel/drivers/staging/", "kernel/drivers/scsi/", "kernel/drivers/ata/", "kernel/drivers/nvme/", "kernel/drivers/message/", "kernel/drivers/mmc/", "kernel/drivers/ufs/", "kernel/drivers/usb/", "kernel/drivers/bcma/", "kernel/drivers/ssb/", "kernel/net/")
WIFI = ("kernel/drivers/net/wireless/", "kernel/drivers/staging/", "kernel/net/wireless/", "kernel/net/mac80211/")


def whence(fw_dir):
    """file -> licence text line, and link -> target, from linux-firmware's WHENCE."""
    licence, links = {}, {}
    files, lic = [], None
    for line in open(os.path.join(fw_dir, "WHENCE"), errors="replace"):
        if line.startswith("-----"):
            for f in files:
                licence[f] = lic or "Redistributable (see WHENCE)"
            files, lic = [], None
            continue
        m = re.match(r"^(?:File|RawFile): *\"?(.+?)\"?\s*$", line)
        if m:
            files.append(m.group(1).replace("\\ ", " "))
            continue
        m = re.match(r"^Link: *(\S+)\s*->\s*(\S+)", line)
        if m:
            links[m.group(1)] = os.path.normpath(os.path.join(os.path.dirname(m.group(1)), m.group(2)))
            files.append(m.group(1))
            continue
        m = re.match(r"^Licen[cs]e: *(.*)$", line)
        if m:
            lic = m.group(1).strip()
    for f in files:
        licence[f] = lic or "Redistributable (see WHENCE)"
    return licence, links


def licence_files(text, fw_dir):
    """The LICEN[CS]E.* files a WHENCE licence line refers to."""
    out = []
    for name in re.findall(r"(LICEN[CS]E[.\w-]*|GPL-[23]|COPYING\S*)", text):
        name = name.rstrip(".")
        for cand in (name, os.path.join("LICENSES", name)):
            if os.path.isfile(os.path.join(fw_dir, cand)):
                out.append(cand)
    return out


def declared(modules_dir, kernel_build):
    """[(module name, path under the modules dir or 'built-in', [firmware names])] for every driver."""
    out = []
    for d, _, files in os.walk(modules_dir):
        for f in files:
            if not f.endswith((".ko", ".ko.zst", ".ko.xz")):
                continue
            path = os.path.join(d, f)
            fw = subprocess.run(["modinfo", "-F", "firmware", path], capture_output=True, text=True).stdout.split()
            if fw:
                out.append((f.split(".ko")[0].replace("-", "_"), os.path.relpath(path, modules_dir).split("/", 1)[1], fw))
    builtin = os.path.join(kernel_build, "modules.builtin.modinfo")
    if os.path.isfile(builtin):
        per = {}
        for rec in open(builtin, "rb").read().split(b"\0"):
            m = re.match(rb"^([\w-]+)\.firmware=(.+)$", rec)
            if m:
                per.setdefault(m.group(1).decode(), []).append(m.group(2).decode())
        out += [(k.replace("-", "_"), "built-in", v) for k, v in per.items()]
    return out


def main():
    ap = argparse.ArgumentParser()
    for a in ("modules", "kernel-build", "linux-firmware", "ubuntu-list", "base", "wifi", "report"):
        ap.add_argument("--" + a, required=True)
    ap.add_argument("--target", help="the base system's root: firmware it already has counts as present")
    ap.add_argument("--extra", help="the folder the build fetched firmware-extra.txt's files into")
    ap.add_argument("--check", action="store_true")
    a = ap.parse_args()
    fw_dir = a.linux_firmware
    licence, links = whence(fw_dir)
    ubuntu = {l.strip() for l in open(a.ubuntu_list) if l.strip() and not l.startswith("#")}
    have = set()
    for d, _, files in os.walk(fw_dir):
        for f in files:
            have.add(os.path.relpath(os.path.join(d, f), fw_dir))
    have |= set(links)

    def resolve(name):
        """The real file behind a name (following WHENCE links), or None."""
        seen = 0
        while name in links and seen < 8:
            name, seen = links[name], seen + 1
        return name if os.path.isfile(os.path.join(fw_dir, name)) else None

    def in_ubuntu(want):
        return bool(fnmatch.filter(ubuntu, want)) if any(c in want for c in "*?[") else want in ubuntu

    report = {"taken": [], "missing": [], "gaps": [], "not_in_ubuntu": [], "nobody_ships": [], "drivers": 0}
    chosen = {}  # name -> (tree, real file, module)
    for module, path, names in sorted(declared(a.modules, a.kernel_build)):
        if path != "built-in" and not path.startswith(NET_STORAGE):
            continue
        report["drivers"] += 1
        tree = "wifi" if path.startswith(WIFI) else "base"
        for want in names:
            # a pattern stands for every file that matches; a plain name for itself
            cands = sorted(fnmatch.filter(have, want)) if any(c in want for c in "*?[") else [want]
            # iwlwifi asks for the newest API it knows; an older one within its range does as well
            m = re.match(r"^(iwlwifi-.+-)(\d+)\.ucode$", want)
            if m and resolve(want) is None:
                older = sorted((int(x.group(1)), n) for n in have if (x := re.match(re.escape(m.group(1)) + r"(\d+)\.ucode$", n)) and int(x.group(1)) < int(m.group(2)))
                if older:
                    cands = [older[-1][1]]
            found = False
            for name in cands:
                real = resolve(name)
                if real is None:
                    continue
                found = True
                if name not in ubuntu and real not in ubuntu:
                    report["not_in_ubuntu"].append({"driver": module, "file": name})
                    continue
                chosen[name] = (tree, real, module)
                # what goes with it: iwlwifi's regulatory data, Broadcom's per-chip settings
                m = re.match(r"^(iwlwifi-.+)-c?\d+\.ucode$", name)
                extras = [m.group(1) + ".pnvm"] if m else []
                if name.startswith("brcm/") and name.endswith(".bin"):
                    extras += [n for n in have if n.startswith(name[:-4] + ".") and n.endswith((".clm_blob", ".txcap_blob"))]
                for e in extras:
                    if resolve(e) and (e in ubuntu or resolve(e) in ubuntu):
                        chosen[e] = (tree, resolve(e), module)
            if not found:
                entry = {"driver": module, "file": want}
                # the base system brings some itself (the regulatory database)
                if a.target and os.path.isfile(os.path.join(a.target, "lib/firmware", want)):
                    continue
                if module in GAPS:
                    report["gaps"].append({**entry, "why": GAPS[module]})
                elif in_ubuntu(want):
                    report["missing"].append(entry)
                else:
                    report["nobody_ships"].append(entry)

    # iwlwifi builds most of its file names while it runs, from the revision of the chip and of the radio it finds:
    # a PC whose chip is revision b0 asks for "iwlwifi-bz-b0-fm-c0-c107.ucode", and no table in the module says so
    # (what the module declares are a few pairings, many of them pre-production revisions nobody ships). What the
    # declared names do tell is which families the driver knows (the first word: bz, gl, sc, sc2, dr, br) and the
    # newest version of each numbering it loads (c107, 100). So: for every such family, every chip-and-radio
    # pairing linux-firmware has gets the newest file the driver can load, and its .pnvm. Ubuntu's list still rules.
    runtime = re.compile(r"^iwlwifi-([a-z0-9]+)-([a-z0-9]+-[a-z0-9]+-[a-z0-9]+)-(c?)(\d+)\.ucode$")
    families, newest = set(), {"c": 0, "": 0}
    for module, path, names in declared(a.modules, a.kernel_build):
        if module != "iwlwifi":
            continue
        for want in names:
            if (m := runtime.match(want)):
                families.add(m.group(1))
                newest[m.group(3)] = max(newest[m.group(3)], int(m.group(4)))
    best = {}  # (stem, numbering) -> (version, name)
    for name in have:
        m = runtime.match(name)
        if not m or m.group(1) not in families or int(m.group(4)) > newest[m.group(3)]:
            continue
        key = (f"iwlwifi-{m.group(1)}-{m.group(2)}", m.group(3))
        if int(m.group(4)) > best.get(key, (0, ""))[0]:
            best[key] = (int(m.group(4)), name)
    report["iwlwifi_runtime_names"] = []
    for (stem, _), (_, name) in sorted(best.items()):
        real = resolve(name)
        if real is None or name in chosen:
            continue
        if name not in ubuntu and real not in ubuntu:
            report["not_in_ubuntu"].append({"driver": "iwlwifi", "file": name})
            continue
        chosen[name] = ("wifi", real, "iwlwifi")
        report["iwlwifi_runtime_names"].append(name)
        pnvm = stem + ".pnvm"
        if resolve(pnvm) and (pnvm in ubuntu or resolve(pnvm) in ubuntu):
            chosen[pnvm] = ("wifi", resolve(pnvm), "iwlwifi")

    # files newer than the pinned linux-firmware release (board/firmware-extra.txt), fetched by the build and checked
    # here once more: only for a driver family that is built, and only if Ubuntu ships the file
    extra = {}
    if a.extra:
        for line in open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "firmware-extra.txt")):
            f = line.split()
            if len(f) != 4 or line.startswith("#"):
                continue
            name, _commit, sha, lic = f
            path = os.path.join(a.extra, os.path.basename(name))
            if not os.path.isfile(path):
                sys.exit(f"firmware: {name} is listed in firmware-extra.txt but was not fetched into {a.extra}")
            if hashlib.sha256(open(path, "rb").read()).hexdigest() != sha:
                sys.exit(f"firmware: {name} in {a.extra} is not the file firmware-extra.txt names (sha256)")
            short = os.path.basename(name)
            m = runtime.match(short)
            if not (m and m.group(1) in families and int(m.group(4)) <= newest[m.group(3)]):
                sys.exit(f"firmware: no built driver asks for {short}: take it out of firmware-extra.txt")
            if short not in ubuntu and name not in ubuntu:
                report["not_in_ubuntu"].append({"driver": "iwlwifi", "file": short})
                continue
            extra[short] = (path, lic)
    report["newer_than_the_release"] = sorted(extra)

    # data-centre cards carry tens of megabytes of firmware: on the stick's pack, not in the network-boot file
    per = {}
    for name, (tree, real, module) in chosen.items():
        if tree == "base":
            per[module] = per.get(module, 0) + os.path.getsize(os.path.join(fw_dir, real))
    moved = sorted(m for m, n in per.items() if n > BIG)
    chosen = {n: ("wifi" if m in moved else t, r, m) for n, (t, r, m) in chosen.items()}
    report["moved_to_pack"] = {m: per[m] for m in moved}

    used_licences = {"base": set(), "wifi": set()}
    for name, (tree, real, module) in sorted(chosen.items()):
        root = a.wifi if tree == "wifi" else a.base
        dst = os.path.join(root, "lib/firmware", name)
        os.makedirs(os.path.dirname(dst), exist_ok=True)
        shutil.copyfile(os.path.join(fw_dir, real), dst)
        lic = licence.get(real) or licence.get(name) or "Redistributable (see WHENCE)"
        used_licences[tree].update(licence_files(lic, fw_dir))
        report["taken"].append({"file": name, "driver": module, "tree": tree, "bytes": os.path.getsize(dst), "licence": lic})
    for short, (path, lic) in sorted(extra.items()):
        dst = os.path.join(a.wifi, "lib/firmware", short)
        shutil.copyfile(path, dst)
        found = licence_files(lic, fw_dir)
        if not found:
            sys.exit(f"firmware: the licence {lic} of {short} is not in this linux-firmware release")
        used_licences["wifi"].update(found)
        report["taken"].append({"file": short, "driver": "iwlwifi", "tree": "wifi", "bytes": os.path.getsize(dst), "licence": f"Redistributable ({lic}); from linux-firmware after the pinned release"})
    # the licence texts travel with the files they cover
    for tree, root in (("base", a.base), ("wifi", a.wifi)):
        dst = os.path.join(root, "lib/firmware/LICENSES")
        os.makedirs(dst, exist_ok=True)
        shutil.copyfile(os.path.join(fw_dir, "WHENCE"), os.path.join(dst, "WHENCE"))
        for l in sorted(used_licences[tree]):
            shutil.copyfile(os.path.join(fw_dir, l), os.path.join(dst, os.path.basename(l)))
    size = lambda t: sum(x["bytes"] for x in report["taken"] if x["tree"] == t)
    report["summary"] = {"drivers_with_firmware": report["drivers"], "files": len(report["taken"]), "base_bytes": size("base"), "wifi_bytes": size("wifi"), "missing": len(report["missing"]), "known_gaps": len(report["gaps"]), "gap_drivers": sorted({g["driver"] for g in report["gaps"]}), "left_out_not_in_ubuntu": len(report["not_in_ubuntu"]), "declared_but_nobody_ships": len(report["nobody_ships"])}
    json.dump(report, open(a.report, "w"), indent=1)
    s = report["summary"]
    print(f"firmware: {s['files']} files for {s['drivers_with_firmware']} drivers; base {s['base_bytes'] / 1e6:.1f} MB, pack {s['wifi_bytes'] / 1e6:.1f} MB; in the pack for their size: {', '.join(moved) or 'none'}")
    print(f"firmware: known gaps: {', '.join(s['gap_drivers'])}; {s['left_out_not_in_ubuntu']} files left out (not in Ubuntu); {s['declared_but_nobody_ships']} declared names that neither linux-firmware nor Ubuntu has; {s['missing']} missing")
    if report["missing"]:
        by = {}
        for m in report["missing"]:
            by.setdefault(m["driver"], []).append(m["file"])
        for d, files in sorted(by.items()):
            print(f"  missing for {d}: {', '.join(files[:6])}{' …' if len(files) > 6 else ''}")
        if a.check:
            sys.exit(1)


main()
