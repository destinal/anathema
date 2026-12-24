#!/usr/bin/env python3
"""started-set.py --media ANATHEMA-MEDIA --old DISK OLD.tsv --new DISK NEW.tsv --version V [--absent LIB]... --out DIR

What an update of the whole system brings, all of it read from ONE installation that has started: the list of files, our
changes in the shared cache and in Apple's texts, and the boot files. There is no other way to make these: a set put
together from two builds ended in a restart at every start (the list, the cache and xcp3.bin came from a test image, the
programs from main).

DISK is the raw image (or a view of it) of an installation of the version before / of the new one, its volume M27 on @p2 and
the boot partition at 1 MiB; the .tsv is `anathema-media fsmanifest` of that volume. The new one must have been started: what
the first start removes or writes is not part of the update. LIB: a library Apple has for arm64 only (prepare.rs, absent).

DIR gets parts.json (the signed list), recipe-part.json (how each file is made; kit files under files/ are ours),
own.txt (those), boot/ (the boot files; the collection still has the installation's own list of programs) and
started.json, which system-update.sh --started holds the finished release against."""
import argparse, hashlib, json, os, re, struct, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.join(HERE, "../..")
SYSTEM = ("/System/", "/usr/", "/bin/", "/sbin/", "/Library/LaunchDaemons/", "/Library/LaunchAgents/", "/Library/Preferences/FeatureFlags/", "/Library/Extensions/")
# caches macOS writes, views of other volumes, and the link the installer makes for the Rosetta image
NOT = ("/System/Library/Caches/", "/System/Volumes/", "/System/Cryptexes/Rosetta/")
CACHE = "/System/Library/dyld/dyld_shared_cache_x86_64"
STRINGS = "/System/Library/ExtensionKit/Extensions/SoftwareUpdateSettingsExtension.appex/Contents/Resources/Localizable.loctable"
# Apple's programs the installer keeps under a name of its own
PLACE = {"System/Library/CoreServices/KeyboardSetupAssistant.app/Contents/MacOS/KeyboardSetupAssistant": "System/Library/CoreServices/KeyboardSetupAssistant.app.disabled-by-anathema/Contents/MacOS/KeyboardSetupAssistant",
         "usr/libexec/init_featureflags": "usr/libexec/init_featureflags.real"}
# crates/anathema-update/src/system.rs BOOT_FILES
BOOT = ("EFI/BOOT/BOOTX64.EFI", "anathema/xcp.bin", "anathema/xcp2.bin", "anathema/xcp3.bin", "anathema/xmark.bin", "anathema/xkernel")
KC = "anathema/xkc.bin"
# only macOS itself writes these
TRACES = ("/private/var/db/uuidtext/", "/private/var/db/diagnostics/Persist/")


def no(why): sys.exit(f"started-set.py: {why}")
def sha(b): return hashlib.sha256(b).hexdigest()


def collection(kc):
    """The hash of a kext collection without its list of system programs, and the programs in that list (hex)."""
    at = [m.start() for m in re.finditer(b"AnathemaTCSlot1\0", kc)]
    if len(at) != 1: no("the kext collection has no single place for the list of system programs")
    room, length = struct.unpack_from("<II", kc, at[0] + 16)
    start = at[0] + 24
    t = kc[start:start + length]
    if length < 64 or t[:4] != b"ANTC" or t[-32:] != hashlib.sha256(t[:-32]).digest(): no("the kext collection has no whole list of system programs")
    n = struct.unpack_from("<I", t, 24)[0]
    return sha(kc[:at[0] + 20] + bytes(4 + room) + kc[start + room:]), sorted(t[32 + 22 * i:52 + 22 * i].hex() for i in range(n))


class Disk:
    def __init__(self, media, disk, listing):
        self.media, self.disk, self.files, self.folders, self.started = media, disk, {}, set(), False
        for l in open(listing, encoding="utf-8", errors="surrogateescape"):
            f = l.rstrip("\n").split("\t")
            if len(f) < 5 or not f[0].startswith("/"): continue
            self.started |= f[0].startswith(TRACES)
            if f[1] == "d": self.folders.add(f[0])
            if f[0].startswith(SYSTEM) and not f[0].startswith(NOT) and f[1] != "d": self.files[f[0]] = (f[1], int(f[2], 8), int(f[3]) if f[1] == "f" else 0, f[4])

    def get(self, path, tmp):
        subprocess.run([self.media, "apfs-edit", self.disk + "@p2", "--volume", "M27", "get", path, "--out", tmp], check=True, stdout=subprocess.DEVNULL)
        h = hashlib.sha256()
        with open(tmp, "rb") as f:
            while b := f.read(1 << 22): h.update(b)
        if h.hexdigest() != self.files[path][3]: no(f"{path} of {self.disk} is not the one in its list: two installations?")
        return tmp

    def boot(self, name):
        r = subprocess.run(["mtype", "-i", self.disk + "@@1048576", "::/" + name], capture_output=True)
        return r.stdout if r.returncode == 0 else None


def runs(a, b):
    """Only the bytes that differ, so that no page of Apple's is in the kit."""
    out, at = [], 0
    with open(a, "rb") as f, open(b, "rb") as g:
        while True:
            x, y = f.read(1 << 20), g.read(1 << 20)
            if not x and not y: return out
            for p in range(0, len(x), 4096):
                if x[p:p + 4096] == y[p:p + 4096]: continue
                j = p
                while j < min(p + 4096, len(x)):
                    if x[j] == y[j]: j += 1; continue
                    e = j
                    while e < min(p + 4096, len(x)) and x[e] != y[e]: e += 1
                    out.append({"at": at + j, "new": y[j:e].hex()}); j = e
            at += len(x)


def insertion(a, b):
    """b is a with one piece more: where, and what."""
    if len(b) <= len(a): return None
    i = 0
    while i < len(a) and a[i] == b[i]: i += 1
    return [{"at": i, "new": b[i:i + len(b) - len(a)].hex()}] if a[i:] == b[i + len(b) - len(a):] else None


def main():
    p = argparse.ArgumentParser(); p.add_argument("--media", required=True); p.add_argument("--version", required=True); p.add_argument("--out", required=True)
    p.add_argument("--old", nargs=2, required=True); p.add_argument("--new", nargs=2, required=True); p.add_argument("--absent", action="append", default=[])
    a = p.parse_args(); os.makedirs(os.path.join(a.out, "boot"), exist_ok=True)
    old, new = Disk(a.media, *a.old), Disk(a.media, *a.new)
    if not new.started: no(f"{a.new[0]} has never been started: an update is made only from an installation that has")
    ours = {}
    for l in open(os.path.join(HERE, "kit-files.txt"), encoding="utf-8"):
        m = re.fullmatch(r"files(/.+)\trepo (.+)\n", l)
        if m: ours[m[1]] = sha(open(os.path.join(REPO, m[2]), "rb").read())
    there = {}
    for q, f in old.files.items(): there.setdefault(f[3], q)
    of = {"/" + v: k for k, v in PLACE.items()}
    # a replaced file keeps its owner and mode, and no folder is made: such a change would be lost
    unlike = [q for q in old.files if q in new.files and old.files[q][:2] != new.files[q][:2]]
    if unlike: no("another kind or mode than before: " + ", ".join(unlike[:20]))
    homeless = [q for q in new.files if q not in old.files and os.path.dirname(q) not in old.folders]
    if homeless: no("the version before has no folder for " + ", ".join(homeless[:20]))
    files, translate, patch, insert, copy, strings, own, unknown = [], {}, {}, {}, {}, [], [], []
    tmp = [os.path.join(a.out, n) for n in ("old.tmp", "new.tmp")]
    for q in sorted(set(old.files) | set(new.files)):
        o, n = old.files.get(q), new.files.get(q)
        if o == n or o and n and o[0] == n[0] and o[3] == n[3]: continue
        if "l" in (o and o[0], n and n[0]): unknown.append(q + " (a link)"); continue
        e = {"path": q, "old": [o[3]] if o else []}
        files.append(e)
        if not n: continue
        e["new"] = n[3]
        if not o: e["mode"] = n[1] & 0o755
        if q.startswith(CACHE):
            if not o or o[2] != n[2]: unknown.append(q); continue
            patch[q] = runs(old.get(q, tmp[0]), new.get(q, tmp[1]))
        elif ours.get(q) == n[3]: own.append(q)
        elif n[3] in there and old.files[there[n[3]]][2]: copy[q] = there[n[3]]
        elif q == STRINGS: strings.append(q)
        else:
            y = open(new.get(q, tmp[1]), "rb").read()
            if y[:4] in (b"\xcf\xfa\xed\xfe", b"\xca\xfe\xba\xbe"):
                if not o and e["mode"] != 0o755: no(f"{q} is a new program with mode {e['mode']:o}: launchd would refuse it")
                translate[of.get(q, q[1:])] = n[2]; continue
            i = insertion(open(old.get(q, tmp[0]), "rb").read(), y) if o else None
            if i: insert[q] = i
            else: unknown.append(q)
    for t in tmp:
        if os.path.exists(t): os.remove(t)
    if unknown: no("no way to make " + ", ".join(unknown))
    boot, before = {}, {}
    for f in (*BOOT, KC):
        b, c = new.boot(f), old.boot(f)
        if b is None: no(f"{f} is not on the boot partition of {a.new[0]}")
        if f != KC: boot[f], before[f] = sha(b), c and sha(c)
        open(os.path.join(a.out, "boot", os.path.basename(f)), "wb").write(b)
        if f == KC: bare, programs = collection(b)
    w = lambda name, v: json.dump(v, open(os.path.join(a.out, name), "w"), indent=0, sort_keys=True)
    w("parts.json", {"format": 1, "version": a.version, "files": files, "boot": boot})
    w("recipe-part.json", dict(translate=translate, place={k: v for k, v in PLACE.items() if k in translate}, patch=patch, insert=insert, copy=copy, strings=strings, absent=a.absent))
    w("started.json", {"files": {e["path"]: [e.get("new"), e.get("mode", 0)] for e in files}, "boot": boot, "boot_before": before, "collection": bare, "programs": programs})
    open(os.path.join(a.out, "own.txt"), "w").write("".join(q + "\n" for q in own))
    print(f"{len(files)} files: {len(translate)} translated, {sum(map(len, patch.values()))} runs of bytes in {len(patch)} cache files, {len(insert)} with a switch more, {len(copy)} copied, {len(own)} ours, {len(files) - len([e for e in files if 'new' in e])} gone; boot files that change: {[f for f in BOOT if boot[f] != before[f]]}")


if __name__ == "__main__": main()
