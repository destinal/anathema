#!/usr/bin/env python3
"""The Wi-Fi and Bluetooth firmware every installer drive carries: one file, anathema/macos.firmware.

    firmware-file.py OUT [--have FILE] [--texts DIR] [--list firmware.json]

What goes in is what crates/anathema-core/data/firmware.json pins at its linux-firmware tag: WHENCE, every licence that
travels with unchanged files (not the one that is asked, NVIDIA's) with its notices, and the files of every card that
is on, except those that only come in a maker's package. Every byte is checked against the list's SHA-256. The format
is crates/anathema-mediapack/src/firmware.rs. Beside OUT, OUT.txt holds all licences and notices as one text; --texts
also writes them one by one into DIR, for the drive's LICENSES folder.

--have takes what an earlier OUT already holds (gitlab turns away who asks for all of it twice in an hour).
The result is never committed to git.
"""

import argparse
import hashlib
import json
import os
import struct
import sys
import time
import urllib.error
import urllib.request

ALIGN = 4096
INDEX = 64 << 10
MAGIC = b"ANATHEMA-FIRM-1\n"
FIRST, ENTRY = 64, 48
HERE = os.path.dirname(os.path.abspath(__file__))
LIST = os.path.join(HERE, "../../../../crates/anathema-core/data/firmware.json")


def sha(data):
    return hashlib.sha256(data).hexdigest()


def items(v):
    """(rows to pack, rows that are a licence or a notice), each once by content."""
    on = {f for c in v["cards"] if c.get("on") is not False for f in c["files"]}
    texts = []
    for lic in v["licences"]:
        if lic.get("ask") is False:
            texts += [lic, *lic.get("notices", [])]
    files = [f for f in v["files"] if "package" not in f and f["file"] in on]
    seen, rows = set(), []
    for r in [v["whence"], *texts, *files]:
        if r["sha256"] not in seen:
            seen.add(r["sha256"])
            rows.append(r)
    return rows, texts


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
    ap.add_argument("--texts")
    ap.add_argument("--list", default=LIST)
    a = ap.parse_args()
    with open(a.list) as f:
        v = json.load(f)
    rows, texts = items(v)
    have = read_have(a.have) if a.have else {}
    got = {}
    for r in rows:
        data = have.get(r["sha256"]) or download(v["sources"], r)
        if len(data) != r["size"]:
            sys.exit(f"firmware-file.py: {r['path']} has not the size the list says")
        got[r["sha256"]] = data
    out = build([got[r["sha256"]] for r in rows])

    whole = [f"Firmware of Wi-Fi and Bluetooth chips, unchanged from linux-firmware {v['tag']}.\n"
             "Each maker's files are under the maker's licence below. WHENCE of that release says which file is whose.\n".encode()]
    named = set()
    for r in texts:
        if r["sha256"] in named:
            continue
        named.add(r["sha256"])
        whole.append(f"\n\n===== {r['path']} =====\n\n".encode() + got[r["sha256"]])
        if a.texts:
            os.makedirs(a.texts, exist_ok=True)
            write(os.path.join(a.texts, "macos-" + r["path"].removeprefix("LICENSES/").replace("/", "-")), got[r["sha256"]])
    write(a.out + ".txt", b"".join(whole))
    write(a.out, out)
    print(f"{a.out}: {len(rows)} files, {len(out)} bytes, sha256 {sha(out)}")


if __name__ == "__main__":
    main()
