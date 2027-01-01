#!/usr/bin/env python3
"""python3 tools/release/check-kexts.py --assets DIR COLLECTION FOLDER...: stops (exit 1) unless every kext of ours in a linked
collection is the one in FOLDER (where the kexts were just built, all of them, from the source of this release), and unless every
kext that data/kexts.json ships is in the collection and, with the files it needs beside it, in the assets DIR.

No two of them may have a class of the same name either: linking does not mind, but the kernel loads only the first. AnathemaFB
and AnathemaPlatform once both had an AnathemaBacklight, and no machine had our display driver.

Round u's collection held AnathemaACPIPlatform 1.0.13 while the source was at 1.0.14: nobody had rebuilt it, the parts
folder still had the build of an earlier round. Compared are the name, the version and the program's SHA-256, taken on both
sides without what linking itself fills in: relocated words, the Mach-O header, kmod_info and the trust list's slot.

Rounds w and x had no AnathemaHSW: it was built, but the round before had not had it in its assets, and this check asked only
whether what is linked was built. Its Vulkan driver, which goes in with it, was missing too: no 3D on an HD 4600."""
import argparse, hashlib, json, plistlib, re, struct, sys
from pathlib import Path

OURS = re.compile(r"^(Anathema|Anx|NVClean)")
LIST = Path(__file__).resolve().parents[2] / "crates/anathema-core/data/kexts.json"
SLOT = b"AnathemaTCSlot1\0"
LISTS = {"AnathemaTrackpad"}     # made by anathema-core while it links: only Apple's entries under other numbers, no program and nothing that was built
KMOD = 8 + 4 + 4 + 64 + 64 + 4 + 8 + 8 + 8 + 8 + 8 + 8      # xnu's kmod_info


def program(e):
    """-> (size in memory without __LINKEDIT, [(address, file offset, bytes)], [(address, length) of relocated words])"""
    magic, _, _, _, n, size = struct.unpack_from("<6I", e)
    if magic != 0xFEEDFACF:
        raise ValueError("not a 64-bit Mach-O program")
    segments, words, o = [], [], 32
    for _ in range(n):
        c, s = struct.unpack_from("<II", e, o)
        if c == 0x19 and e[o + 8:o + 24].strip(b"\0") != b"__LINKEDIT":
            segments.append(struct.unpack_from("<4Q", e, o + 24))
        if c == 0xB:
            t = struct.unpack_from("<20I", e, o)
            words = [struct.unpack_from("<iI", e, at + 8 * i) for at, m in ((t[16], t[17]), (t[18], t[19])) for i in range(m)]
        o += s
    skip = [(0, 32 + size)] + [(a, 1 << (i >> 25 & 3)) for a, i in words]
    return max(a + z for a, z, _, _ in segments), [(a, f, fs) for a, _, f, fs in segments], skip


def in_memory(e):
    size, parts, skip = program(e)
    m = bytearray(size)
    for a, f, n in parts:
        m[a:a + n] = e[f:f + n]
    return m, skip


def digest(m, skip):
    m = bytearray(m)
    for a, n in skip:
        m[a:a + n] = bytes(n)
    return hashlib.sha256(m).hexdigest()


def more_to_skip(m, bundle_id):
    """kmod_info and, in AnathemaAMFI, the trust list's place"""
    k = m.find(struct.pack("<i", 1) + b"\xff\xff\xff\xff" + bundle_id.encode() + b"\0")
    r = [(k - 8, KMOD)] if k >= 8 else []
    s = m.find(SLOT)
    return r + ([(s + 20, 4 + struct.unpack_from("<I", m, s + 16)[0])] if s >= 0 else [])


def classes(e):
    """-> the names of the I/O Kit classes a program defines"""
    n, o, r = struct.unpack_from("<I", e, 16)[0], 32, set()
    for _ in range(n):
        c, s = struct.unpack_from("<II", e, o)
        if c == 2:
            at, count, names, _ = struct.unpack_from("<4I", e, o + 8)
            for i in range(count):
                name, kind = struct.unpack_from("<IB", e, at + 16 * i)
                m = re.match(rb"__ZN\d+(\w+)10gMetaClassE\0", e[names + name:names + name + 300]) if kind & 0xE == 0xE else None
                if m:
                    r.add(m[1].decode())
        o += s
    return r


def collection(b):
    """-> {name: (id, version, offset of the program)}"""
    if b[:8] != b"ANAXKC\0\0":
        raise ValueError("not a collection of ours")
    base, _, at, n = struct.unpack_from("<4Q", b, 8)
    r = {}
    for d in plistlib.loads(b[64 + at:64 + at + n].rstrip(b"\0"))["_PrelinkInfoDictionary"]:
        name = Path(d.get("_PrelinkBundlePath", "")).stem
        if name in LISTS and "_PrelinkExecutableLoadAddr" not in d:
            continue
        if OURS.match(name) or d["CFBundleIdentifier"].startswith("net.summyt."):
            r[name] = d["CFBundleIdentifier"], d.get("CFBundleVersion"), d["_PrelinkExecutableLoadAddr"] - base + 64
    return r


def check(b, folders):
    built, faults, owner = {}, [], {}
    for k in sorted(k for f in folders for k in Path(f).glob("*.kext")):
        if k.stem in built:
            faults.append(f"{k.stem}: built twice, in {built[k.stem].parent} and {k.parent}")
        built[k.stem] = k
    linked = collection(b)
    if not linked:
        faults.append("the collection has no kext of ours")
    for name, (bundle_id, version, at) in sorted(linked.items()):
        if name not in built:
            faults.append(f"{name} {version}: in the collection, but not built now")
            continue
        i = plistlib.loads((built[name] / "Contents/Info.plist").read_bytes())
        if (bundle_id, version) != (i["CFBundleIdentifier"], i["CFBundleVersion"]):
            faults.append(f"{name}: the collection has {bundle_id} {version}, just built was {i['CFBundleIdentifier']} {i['CFBundleVersion']}")
            continue
        e = (built[name] / "Contents/MacOS" / i["CFBundleExecutable"]).read_bytes()
        for k in sorted(classes(e)):
            if owner.setdefault(k, name) != name:
                faults.append(f"{name}: its class {k} is in {owner[k]} too, the kernel would refuse to load the second one")
        m, skip = in_memory(e)
        skip += more_to_skip(m, bundle_id)
        if digest(m, skip) != digest(b[at:at + len(m)], skip):
            faults.append(f"{name} {version}: same version, but another program than the one just built")
    return len(linked), faults



def shipped(b, kexts, assets):
    """-> what data/kexts.json (`kexts`) ships and the collection or the assets lack. "carried" is a kext the assets may have
    (AnathemaGbE and AnathemaEM drive the same cards and never go in together): one that is there must be linked."""
    linked, faults = collection(b), []
    has = lambda name: (assets / f"{name}.kext/Contents/Info.plist").is_file()
    for k in kexts:
        name, ship = k["kext"], k["ship"]
        always = ship in ("required", "always")
        if always and not has(name):
            faults.append(f"{name}: ships ({ship}), but is not in the assets")
        if name not in linked and (always or ship == "carried" and has(name)):
            faults.append(f"{name}: ships ({ship}), but is not in the collection")
        if name in linked and ship == "no":
            faults.append(f"{name}: in the collection, but must not ship")
        for f in k.get("beside", []) if always or has(name) else []:
            if not (assets / f).is_file():
                faults.append(f"{name}: {f} is not in the assets, and it does nothing without it")
    known = {k["kext"] for k in kexts}
    return faults + [f"{name}: in the collection, but not in data/kexts.json" for name in sorted(linked) if name not in known]


if __name__ == "__main__":
    a = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    a.add_argument("--assets", type=Path, required=True, help="the folder the installer's parts come from")
    a.add_argument("collection", type=Path)
    a.add_argument("folder", nargs="+")
    o = a.parse_args()
    b = o.collection.read_bytes()
    n, faults = check(b, o.folder)
    faults += shipped(b, json.loads(LIST.read_text())["kexts"], o.assets)
    for f in faults:
        print("STOP", f)
    if faults:
        sys.exit(1)
    print(f"all {n} kexts of ours in the collection are the ones just built, and none that ships is missing")
