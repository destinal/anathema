#!/usr/bin/env python3
"""The reference for the installer image's hardware coverage: what an Ubuntu live USB can drive.

The owner's rule: the installer should boot and get online on what Ubuntu's live image does. So the set of
Ethernet, Wi-Fi, USB network, storage and input drivers is taken from the *generic* kernel configuration of the
current Ubuntu LTS and of the latest Ubuntu release, and the firmware is limited to files Ubuntu's linux-firmware
packages ship. This script fetches both from Ubuntu's archive and writes, into board/ubuntu/:

    reference.json        which Ubuntu versions, packages and checksums the set was taken from, and when
    firmware-files.txt    every path under /lib/firmware that Ubuntu's linux-firmware packages ship
  and, with --configs DIR, the two kernel configs (not kept in the repository; gen-drivers-fragment.py reads them)

    ubuntu-reference.py refresh --configs DIR      look up the newest packages and take everything from them
    ubuntu-reference.py configs --configs DIR      fetch the configs reference.json names again (checked by hash)

Needs: python3, ar (binutils), tar with zstd.
"""
import datetime
import gzip
import hashlib
import io
import json
import lzma
import os
import re
import subprocess
import sys
import tempfile
import urllib.request

ARCHIVE = "http://archive.ubuntu.com/ubuntu"
HERE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "ubuntu")
# (release, codename): the LTS first, then the latest release
RELEASES = [("26.04 LTS", "resolute"), ("26.10", "stonking")]


def get(url):
    req = urllib.request.Request(url, headers={"User-Agent": "anathema-image-build"})
    with urllib.request.urlopen(req, timeout=120) as r:
        return r.read()


def packages(codename):
    """Package stanzas of main for a release, its updates pocket last (so the newest version wins)."""
    out = []
    for pocket in (codename, codename + "-updates"):
        text = lzma.decompress(get(f"{ARCHIVE}/dists/{pocket}/main/binary-amd64/Packages.xz")).decode()
        for stanza in text.split("\n\n"):
            f = dict(re.findall(r"^([A-Za-z0-9-]+): (.*)$", stanza, re.M))
            if f.get("Package"):
                out.append(f)
    return out


def version_key(v):
    return [int(x) for x in re.findall(r"\d+", v)]


def newest_buildinfo(pkgs):
    cands = [p for p in pkgs if re.fullmatch(r"linux-buildinfo-[0-9.]+-\d+-generic", p["Package"])]
    return max(cands, key=lambda p: version_key(p["Version"]))


def config_from_deb(deb):
    with tempfile.TemporaryDirectory() as tmp:
        path = os.path.join(tmp, "p.deb")
        open(path, "wb").write(deb)
        subprocess.run(["ar", "x", path], cwd=tmp, check=True)
        data = next(f for f in os.listdir(tmp) if f.startswith("data.tar"))
        names = subprocess.run(["tar", "-tf", data], cwd=tmp, check=True, capture_output=True, text=True).stdout.split()
        cfg = next(n for n in names if n.endswith("/config"))
        return subprocess.run(["tar", "-xOf", data, cfg], cwd=tmp, check=True, capture_output=True).stdout


def fetch_config(entry, out_dir):
    deb = get(f"{ARCHIVE}/{entry['file']}")
    # the archive's index gives SHA-256 for older releases and SHA-512 for newer ones
    algo = "sha512" if "sha512" in entry else "sha256"
    got = hashlib.new(algo, deb).hexdigest()
    if got != entry[algo]:
        sys.exit(f"{entry['file']}: {algo} {got}, expected {entry[algo]}")
    cfg = config_from_deb(deb)
    path = os.path.join(out_dir, f"config-{entry['release'].split()[0]}")
    open(path, "wb").write(cfg)
    print(f"{path}: Ubuntu {entry['release']}, kernel {entry['kernel']}, {cfg.count(b'=m')} modules")


def firmware_files(codename):
    """Paths under lib/firmware that packages named linux-firmware* ship, from the archive's Contents index."""
    files = set()
    for pocket in (codename, codename + "-updates"):
        try:
            raw = get(f"{ARCHIVE}/dists/{pocket}/Contents-amd64.gz")
        except Exception as e:
            print(f"no Contents for {pocket}: {e}", file=sys.stderr)
            continue
        for line in gzip.GzipFile(fileobj=io.BytesIO(raw)):
            if not (line.startswith(b"usr/lib/firmware/") or line.startswith(b"lib/firmware/")):
                continue
            path, _, owners = line.decode(errors="replace").rstrip("\n").rpartition(" ")
            path = path.strip()
            if not any(o.rsplit("/", 1)[-1].startswith("linux-firmware") for o in owners.split(",")):
                continue
            path = re.sub(r"^(usr/)?lib/firmware/", "", path)
            # Ubuntu ships the files compressed; the name a driver asks for has no suffix
            files.add(re.sub(r"\.(zst|xz)$", "", path))
    return files


def main():
    mode = sys.argv[1] if len(sys.argv) > 1 else ""
    cfg_dir = sys.argv[sys.argv.index("--configs") + 1] if "--configs" in sys.argv else None
    ref_path = os.path.join(HERE, "reference.json")
    if mode == "configs":
        ref = json.load(open(ref_path))
        os.makedirs(cfg_dir, exist_ok=True)
        for k in ref["kernels"]:
            fetch_config(k, cfg_dir)
        return
    if mode != "refresh":
        sys.exit(__doc__)
    os.makedirs(HERE, exist_ok=True)
    ref = {"source": ARCHIVE, "taken": datetime.date.today().isoformat(), "kernels": [], "firmware": []}
    fw = set()
    for release, codename in RELEASES:
        pkgs = packages(codename)
        b = newest_buildinfo(pkgs)
        entry = {"release": release, "codename": codename, "kernel": b["Version"], "package": b["Package"], "file": b["Filename"]}
        if "SHA512" in b:
            entry["sha512"] = b["SHA512"]
        else:
            entry["sha256"] = b["SHA256"]
        ref["kernels"].append(entry)
        lf = max((p for p in pkgs if p["Package"] == "linux-firmware"), key=lambda p: version_key(p["Version"]))
        files = firmware_files(codename)
        ref["firmware"].append({"release": release, "codename": codename, "linux-firmware": lf["Version"], "files": len(files)})
        fw |= files
        print(f"Ubuntu {release}: kernel {b['Version']}, linux-firmware {lf['Version']} ({len(files)} files)")
        if cfg_dir:
            os.makedirs(cfg_dir, exist_ok=True)
            fetch_config(entry, cfg_dir)
    json.dump(ref, open(ref_path, "w"), indent=2)
    open(ref_path, "a").write("\n")
    with open(os.path.join(HERE, "firmware-files.txt"), "w") as f:
        f.write("# Paths under /lib/firmware shipped by Ubuntu's linux-firmware packages (see reference.json).\n")
        f.write("# Generated by ubuntu-reference.py. The image takes a firmware file only if it is in this list.\n")
        for p in sorted(fw):
            f.write(p + "\n")
    print(f"{len(fw)} firmware paths in all")


main()
