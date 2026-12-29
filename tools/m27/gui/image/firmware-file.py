#!/usr/bin/env python3
"""The firmware every installer drive carries for Wi-Fi, Bluetooth and NVIDIA cards: one file, anathema/macos.firmware.

    firmware-file.py OUT [--have FILE [--only-have]] [--package FILE] [--texts DIR] [--list firmware.json]

What goes in is what crates/anathema-core/data/firmware.json pins: linux-firmware's WHENCE, every licence with its
notices, and the files of every card that is on. NVIDIA's come out of its driver package, unchanged; a card that gets
switched on in the list brings its files along. Every byte is checked against the list's SHA-256. The format is
crates/anathema-mediapack/src/firmware.rs. Beside OUT, OUT.txt holds all licences and notices as one text; --texts
also writes them one by one into DIR, for the drive's LICENSES folder.

--have takes what an earlier OUT already holds (gitlab turns away who asks for all of it twice in an hour).
With --only-have nothing is fetched: a file that FILE lacks is an error (tools/release/check-kit.py).
--package is a copy of NVIDIA's package that is already here (550 MB); without it, and only if --have lacks one of its
files, it is downloaded beside OUT and deleted again.
The result is never committed to git.
"""

import argparse
import hashlib
import json
import os
import shutil
import struct
import subprocess
import sys
import tarfile
import time
import urllib.error
import urllib.request

ALIGN = 4096
INDEX = 64 << 10
MAGIC = b"ANATHEMA-FIRM-1\n"
FIRST, ENTRY = 64, 48
HERE = os.path.dirname(os.path.abspath(__file__))
DATA = os.path.join(HERE, "../../../../crates/anathema-core/data")
LIST = os.path.join(DATA, "firmware.json")


def sha(data):
    return hashlib.sha256(data).hexdigest()


def items(v):
    """(rows to pack, rows that are a licence or a notice), each once by content."""
    on = {f for c in v["cards"] if c.get("on") is not False for f in c["files"]}
    texts = []
    for lic in v["licences"]:
        texts += [lic, *lic.get("notices", [])]
    files = [f for f in v["files"] if f["file"] in on]
    seen, rows = set(), []
    for r in [v["whence"], *texts, *files]:
        if r["sha256"] not in seen:
            seen.add(r["sha256"])
            rows.append(r)
    return rows, texts


def name(row):
    return row.get("path") or row.get("name") or row["file"]


def read_have(path):
    with open(path, "rb") as f:
        head = f.read(INDEX)
        if head[:16] != MAGIC:
            sys.exit(f"firmware-file.py: {path} is not a firmware file")
        out = {}
        for n in range(struct.unpack_from("<I", head, 16)[0]):
            at = FIRST + n * ENTRY
            digest = head[at:at + 32].hex()
            place, size = struct.unpack_from("<QQ", head, at + 32)
            f.seek(place)
            data = f.read(size)
            if sha(data) == digest:
                out[digest] = data
    return out


def download(sources, row):
    why = "no source in the list"
    for wait in (0, 10, 30, 90) if sources else ():
        time.sleep(wait)
        for base in sources:
            url = base.replace("%s", row["path"])
            try:
                with urllib.request.urlopen(urllib.request.Request(url, headers={"User-Agent": "curl"}), timeout=60) as r:
                    data = r.read()
            except (urllib.error.URLError, OSError) as e:
                why = f"{url}: {e}"
                continue
            if sha(data) == row["sha256"]:
                return data
            why = f"{url} is not the file the list pins"
    sys.exit(f"firmware-file.py: {row['path']}: {why}")


def file_sha(path):
    with open(path, "rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def unpack(run, package, rows, licence):
    """The members `rows` of a maker's package, out of the .run itself: nothing in it is executed."""
    if file_sha(run) != package["sha256"]:
        sys.exit(f"firmware-file.py: {run} is not the package the list pins")
    want, got = {r["member"]: r["sha256"] for r in rows}, {}
    with open(run, "rb") as f:
        os.lseek(f.fileno(), package["payload"], os.SEEK_SET)
        z = subprocess.Popen(["zstd", "-dc"], stdin=f, stdout=subprocess.PIPE)
        with tarfile.open(fileobj=z.stdout, mode="r|") as tar:
            for m in tar:
                path = m.name.removeprefix("./").split("/", 1)[-1] if m.name.startswith("NVIDIA-") else m.name.removeprefix("./")
                if m.isfile() and (path in want or path == "LICENSE"):
                    got[path] = tar.extractfile(m).read()
                if len(got) == len(want) + 1:
                    break
        z.stdout.close()
        z.wait()
    if sha(got.get("LICENSE", b"")) != licence:
        sys.exit(f"firmware-file.py: {run} has another licence than the list pins")
    for member, digest in want.items():
        if sha(got.get(member, b"")) != digest:
            sys.exit(f"firmware-file.py: {run}: {member} is not the file the list pins")
    return {digest: got[member] for member, digest in want.items()}


def from_package(package, rows, licence, here, out):
    if here:
        return unpack(here, package, rows, licence)
    part = out + ".package"
    try:
        for url in package["sources"]:
            try:
                with urllib.request.urlopen(urllib.request.Request(url, headers={"User-Agent": "curl"}), timeout=60) as r, open(part, "wb") as f:
                    shutil.copyfileobj(r, f, 1 << 20)
                if file_sha(part) == package["sha256"]:
                    return unpack(part, package, rows, licence)
                why = "not the package the list pins"
            except (urllib.error.URLError, OSError) as e:
                why = e
            print(f"firmware-file.py: {url}: {why}", file=sys.stderr)
        sys.exit(f"firmware-file.py: {package['file']} could not be downloaded")
    finally:
        if os.path.exists(part):
            os.remove(part)


def build(files):
    if FIRST + len(files) * ENTRY > INDEX:
        sys.exit("firmware-file.py: too many files for the format")
    head, body = bytearray(INDEX), bytearray()
    head[:16] = MAGIC
    struct.pack_into("<I", head, 16, len(files))
    for n, data in enumerate(files):
        at = FIRST + n * ENTRY
        head[at:at + 32] = hashlib.sha256(data).digest()
        struct.pack_into("<QQ", head, at + 32, INDEX + len(body), len(data))
        body += data + bytes(-len(data) % ALIGN)
    head[32:64] = hashlib.sha256(head).digest()
    return bytes(head + body)


def write(path, data):
    with open(path + ".part", "wb") as f:
        f.write(data)
    os.replace(path + ".part", path)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("out")
    ap.add_argument("--have")
    ap.add_argument("--only-have", action="store_true")
    ap.add_argument("--package")
    ap.add_argument("--texts")
    ap.add_argument("--list", default=LIST)
    a = ap.parse_args()
    with open(a.list) as f:
        v = json.load(f)
    rows, texts = items(v)
    have = read_have(a.have) if a.have else {}
    for r in v["licences"]:
        if r.get("embedded"):
            with open(os.path.join(DATA, r["name"]), "rb") as f:
                text = f.read()
            have[sha(text)] = text
    if a.only_have and (lacks := [name(r) for r in rows if r["sha256"] not in have]):
        sys.exit(f"firmware-file.py: {a.have} lacks {', '.join(lacks[:5])}")
    pinned = {name(r): r["sha256"] for r in v["licences"]}
    for p in v.get("packages", []):
        packed = [r for r in rows if r.get("package") == p["name"] and r["sha256"] not in have]
        if packed:
            have |= from_package(p, packed, pinned[packed[0]["licence"]], a.package, a.out)
    got = {}
    for r in rows:
        data = have.get(r["sha256"]) or download(v["sources"], r)
        if sha(data) != r["sha256"] or len(data) != r.get("size", len(data)):
            sys.exit(f"firmware-file.py: {name(r)} is not the file the list pins")
        got[r["sha256"]] = data
    out = build([got[r["sha256"]] for r in rows])

    packed = [r for r in rows if r.get("package")]
    whole = [f"Firmware of Wi-Fi and Bluetooth chips, unchanged from linux-firmware {v['tag']}.\n"
             "Each maker's files are under the maker's licence below. WHENCE of that release says which file is whose.\n".encode()]
    for p in v.get("packages", []):
        files = [r["file"] for r in packed if r["package"] == p["name"]]
        if files:
            lic = next(r["licence"] for r in packed if r["package"] == p["name"])
            whole.append(f"\nFirmware of NVIDIA graphics cards ({', '.join(files)}), unchanged from {p['file']},\nunder {lic} below.\n".encode())
    named = set()
    for r in texts:
        if r["sha256"] in named:
            continue
        named.add(r["sha256"])
        whole.append(f"\n\n===== {name(r)} =====\n\n".encode() + got[r["sha256"]])
        if a.texts:
            os.makedirs(a.texts, exist_ok=True)
            write(os.path.join(a.texts, "macos-" + name(r).removeprefix("LICENSES/").replace("/", "-")), got[r["sha256"]])
    write(a.out + ".txt", b"".join(whole))
    write(a.out, out)
    print(f"{a.out}: {len(rows)} files, {len(out)} bytes, sha256 {sha(out)}")


if __name__ == "__main__":
    main()
