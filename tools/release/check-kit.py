#!/usr/bin/env python3
"""check-kit.py KIT.tar PARTS.json KC SUMS PREPARE.json [FILE ...]: what system-update.sh asks before a kit is published.

The kit is handed out, so it may hold our own work and nothing else: every file has to be on the list next to this script
(kit-files.txt) and has to be what that list says it is. FILEs are the other files of the release; they need a line in
SUMS too ("sha256  name", as sha256sum writes it, made where the files were built). Then: does the kit make every file of
PARTS.json, and does the Metal layer belong to the kext collection KC? PREPARE.json gets what a Mac needs for it."""
import hashlib, json, os, re, struct, subprocess, sys, tarfile, tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.join(HERE, "../..")
# our changes in Apple's shared cache are a few instructions; more than this is somebody's code
PATCHES = 1024


def no(why):
    sys.exit(f"system-update.sh: {why}")


def sha(data):
    return hashlib.sha256(data).hexdigest()


def identifiers(data):
    """The signing identifiers of a Mach-O file, fat or thin."""
    if data[:4] in (b"\xca\xfe\xba\xbe", b"\xca\xfe\xba\xbf"):
        wide = data[3] == 0xBF
        for i in range(min(struct.unpack_from(">I", data, 4)[0], 16)):
            at, size = struct.unpack_from(">QQ" if wide else ">II", data, 8 + i * (32 if wide else 20) + 8)
            yield from identifiers(data[at:at + size])
        return
    if data[:4] != b"\xcf\xfa\xed\xfe": return
    at = 32
    for _ in range(struct.unpack_from("<I", data, 16)[0]):
        cmd, size = struct.unpack_from("<II", data, at)
        if cmd == 0x1D:
            start = struct.unpack_from("<I", data, at + 8)[0]
            for j in range(struct.unpack_from(">I", data, start + 8)[0]):
                blob = start + struct.unpack_from(">I", data, start + 12 + j * 8 + 4)[0]
                if data[blob:blob + 4] == b"\xfa\xde\x0c\x02":
                    name = blob + struct.unpack_from(">I", data, blob + 20)[0]
                    yield data[name:data.index(b"\0", name)].decode("utf-8", "replace")
        at += max(size, 8)


def translates(data):
    """This m27aot has Cranelift, the backend a Mac without a compiler needs: the places in its source that a panic
    names stay in the program. The trial of make-kit.py on Linux runs another build of it."""
    return b"/cranelift-codegen-" in data


def allowed(mark):
    exact, texts = {}, {}
    for line in open(os.path.join(HERE, "kit-files.txt"), encoding="utf-8"):
        line = line.rstrip("\n")
        if not line or line.startswith("#"): continue
        path, origin = line.replace("{MARK}", mark or "{MARK}").split("\t")
        (texts if path.endswith("/") else exact)[path] = origin.split(" ", 1)
    return exact, texts


def index(data):
    """path: (size, hash) of Apple's files. Nothing but those numbers may be in it."""
    rows = data.decode("utf-8").splitlines()
    start = next((i for i, l in enumerate(rows) if re.fullmatch(r"files \d+", l)), None)
    head = r"anathema file index 1|build \w+|chunks \d+|[0-9\t]+[0-9a-f]{64}(\t\d+\t\d+)?"
    if start is None or not all(re.fullmatch(head, l) for l in rows[:start]): no("files.txt of the kit is not a file index")
    out = {}
    for l in rows[start + 1:]:
        m = re.fullmatch(r"\d+\t(\d+)\t([0-9a-f]{64})\t([^\t]+)", l)
        if not m: no("files.txt of the kit is not a file index")
        out[m[3]] = (int(m[1]), m[2])
    return out


def firmware(have):
    """The makers' files for cards, unchanged, with every licence: what firmware-file.py makes of them has to be the same again."""
    with tempfile.TemporaryDirectory() as d:
        for n in ("macos.firmware", "macos.firmware.txt"):
            z = have.get(f"files/Library/Anathema/Firmware/{n}.zst")
            if not z: no(f"the firmware in the kit comes without {n}")
            r = subprocess.run(["zstd", "-dcq"], input=z, stdout=subprocess.PIPE)
            if r.returncode: no(f"{n} in the kit is damaged")
            with open(os.path.join(d, n), "wb") as f: f.write(r.stdout)
        out = os.path.join(d, "again")
        r = subprocess.run([sys.executable, "-I", os.path.join(REPO, "tools/m27/gui/image/firmware-file.py"), out, "--have", os.path.join(d, "macos.firmware"), "--only-have"], stdout=subprocess.DEVNULL)
        if r.returncode or any(open(out + e, "rb").read() != open(os.path.join(d, "macos.firmware" + e), "rb").read() for e in ("", ".txt")):
            no("the firmware in the kit is not what crates/anathema-core/data/firmware.json lists")


def main(kit, listed, collection, sums, dest, *others):
    listed = json.load(open(listed, encoding="utf-8"))
    layer = listed.get("layer") or {"mark": None, "files": []}
    built = {}
    for l in open(sums, encoding="utf-8"):
        m = re.fullmatch(r"([0-9a-f]{64}) [ *](?:\./)?(.+)\n?", l)
        if not m: no(f"{sums} is not a list of hashes")
        built[m[2]] = m[1]
    for path in others:
        if built.get(os.path.basename(path)) != sha(open(path, "rb").read()): no(f"{path} is not one of the files in {sums}: where does it come from?")

    exact, texts = allowed(layer["mark"])
    have = {}
    with tarfile.open(kit, "r:") as t:
        for e in t:
            n = os.path.normpath(e.name)
            if e.isdir(): continue
            if not e.isfile() or n.startswith(("/", "..")): no(f"{e.name} in the kit is neither a file nor a folder below it")
            if n in have: no(f"{n} is in the kit twice")
            data = t.extractfile(e).read()
            if n.endswith("xkc.bin"): no(f"{n} in the kit: a kext collection holds Apple's kexts")
            text = next((o for d, o in texts.items() if n.startswith(d)), None)
            origin = exact.get(n) or text
            if not origin: no(f"{n} in the kit is not on the list of what a kit may hold (tools/release/kit-files.txt)")
            if n not in exact:
                try: data.decode("utf-8")
                except UnicodeDecodeError: data = b"\0"
                if b"\0" in data: no(f"{n} in the kit is not a text")
            kind, of = origin
            if kind == "repo" and data != open(os.path.join(REPO, of), "rb").read(): no(f"{n} in the kit is not {of} of this checkout")
            if kind == "built" and built.get(n) != sha(data): no(f"{n} in the kit is not what the build of {of} made: its hash is not in {sums}")
            # who built it, where: nothing for other people
            m = re.search(rb"/(?:home|Users)/(?!Shared/)[A-Za-z0-9._-]+/", data)
            if m: no(f"{n} in the kit names a home folder: {m.group().decode()}")
            try: apple = [i for i in identifiers(data) if i.startswith("com.apple.")]
            except (struct.error, IndexError, ValueError): no(f"{n} in the kit is a damaged program")
            if apple: no(f"{n} in the kit is Apple's {apple[0]}")
            have[n] = data
    for n in ("bin/anathema-core", "bin/m27aot", "recipe.json", "files.txt", "trustcache.bin"):
        if n not in have: no(f"no {n} in the kit")
    if not translates(have["bin/m27aot"]): no("bin/m27aot in the kit can't translate on a Mac: build it with --features cranelift")

    if any(n.startswith("files/Library/Anathema/Firmware/") for n in have): firmware(have)
    size = index(have["files.txt"])
    r = json.loads(have["recipe.json"])
    if set(r) - {"format", "source", "spare", "download", "minutes", "translate", "place", "patch", "insert", "copy", "absent", "strings", "link", "apple"}: no("recipe.json of the kit holds more than a recipe")
    if not re.fullmatch(r"https?://[a-z0-9.-]+\.apple\.com/[!-~]*", r["source"]): no(f"the kit fetches from {r['source']}, not from Apple")
    if sum(len(x["new"]) // 2 for k in ("patch", "insert") for l in r.get(k, {}).values() for x in l) > PATCHES: no("the patches in recipe.json are too long to be ours")
    t = have["trustcache.bin"]
    # a header, then hash (20), kind and flags of each program, then the hash of it all (crates/anathema-media/src/trustcache.rs)
    if len(t) < 64 or t[:8] != b"ANTC\1\0\0\0" or len(t) != 64 + 22 * struct.unpack_from("<I", t, 24)[0] or t[-32:] != hashlib.sha256(t[:-32]).digest(): no("trustcache.bin of the kit is not a list of programs")

    place = r.get("place", {})
    # Apple's, made from the one each Mac has under the second name
    progress = "/System/Library/LaunchDaemons/com.apple.InstallerProgress.plist"
    makes = {f["path"] for f in listed["files"] if f["path"] in (progress, progress + ".off")} | {"/" + place.get(p, p) for p in r["translate"]} | set(r["patch"]) | set(r.get("insert", {})) | set(r["copy"]) | set(r.get("strings", [])) | set(r.get("link", [])) | {"/" + p for p in r.get("apple", [])}
    # the second look: whatever its name in the kit, it is not a file of Apple's nor one the Mac is to make
    theirs = {h for _, h in size.values()} | {h for f in listed["files"] if f["path"] in makes for h in [f.get("new"), *f.get("old", [])] if h}
    for n, data in have.items():
        if sha(data) in theirs: no(f"{n} in the kit is a file of Apple's")
    missing = [f["path"] for f in listed["files"] if f.get("new") and f["path"] not in makes and "files" + f["path"] not in have and "files" + f["path"] + ".zst" not in have]
    if missing: no(f"nothing in the kit makes {', '.join(missing[:5])}" + (f" and {len(missing) - 5} more" if len(missing) > 5 else ""))

    # only what we hand out ourselves may go without the list of system programs
    strays = [f["path"] for f in listed["files"] if f.get("own") and "files" + f["path"] not in have]
    if strays: no(f"{strays[0]} is called our own program and is not in the kit")

    # AnathemaAccel draws in software when the folders with its own mark are missing (crates/anathema-update/src/layer.rs)
    marks = {m.decode() for m in re.findall(rb"/System/Library/Extensions/AnathemaMetal-([0-9a-f]{16})\.bundle/", open(collection, "rb").read())}
    if marks != {layer["mark"]} - {None}: no(f"the kext collection wants the Metal layer {' '.join(sorted(marks)) or 'none'}, the update brings {layer['mark'] or 'none'}")
    brought = {n[5:]: sha(d) for n, d in have.items() if n.startswith("layer/")}
    if brought != {f["path"]: f["sha256"] for f in layer["files"] if f.get("sha256")}: no("the files in layer/ of the kit are not those of the list")

    taken = r.get("apple", [])
    unknown = [p for p in (*r["translate"], *taken) if p not in size]
    if unknown: no(f"files.txt of the kit does not know {unknown[0]}")
    wrong = [f["path"] for f in listed["files"] if f["path"][1:] in taken and f.get("new") != size[f["path"][1:]][1]]
    if wrong: no(f"{wrong[0]} is another one than Apple's: a Mac could not take it from Apple's package")
    as_they_are = sum(size[p][0] for p in taken)
    originals = sum(size[p][0] for p in r["translate"]) + as_they_are
    if r["download"] < originals / 4: no("the download in recipe.json is too small to be measured")
    out = {"download": r["download"], "room": originals + sum(r["translate"].values()) + as_they_are + r["spare"]}
    if r.get("minutes"): out["minutes"] = r["minutes"]
    json.dump(out, open(dest, "w"))


if __name__ == "__main__":
    main(*sys.argv[1:])
