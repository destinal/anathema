#!/usr/bin/env python3
"""started-set.py --media ANATHEMA-MEDIA --old DISK OLD.tsv --new DISK NEW.tsv --version V [--absent LIB]...
               [--also DISK LIST.tsv --from V]... --out DIR

What an update of the whole system brings, all of it read from ONE installation that has started: the list of files, our
changes in the shared cache and in Apple's texts, and the boot files. There is no other way to make these: a set put
together from two builds ended in a restart at every start (the list, the cache and xcp3.bin came from a test image, the
programs from main).

DISK is the raw image (or a view of it) of an installation of the version before / of the new one, its volume M27 on @p2 and
the boot partition at 1 MiB; the .tsv is `anathema-media fsmanifest` of that volume. The new one must have been started: what
the first start removes or writes is not part of the update. LIB: a library Apple has for arm64 only (prepare.rs, absent).
--also: an installation of a version before --old that the same update has to fit; --from is the oldest version of them all.
Only files of ours and translated programs may differ there: the others are made from the file the Mac has.

DIR gets parts.json (the signed list), recipe-part.json (how each file is made; kit files under files/ are ours),
own.txt (those), boot/ (the boot files; the collection still has the installation's own list of programs),
trustcache.bin (that list and the programs that are replaced, which have to run until the restart and again after an
undo) and started.json, which system-update.sh --started holds the finished release against."""
import argparse, hashlib, json, os, plistlib, re, shutil, struct, subprocess, sys, tarfile

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.join(HERE, "../..")
SYSTEM = ("/System/", "/usr/", "/bin/", "/sbin/", "/Library/LaunchDaemons/", "/Library/LaunchAgents/", "/Library/Preferences/FeatureFlags/", "/Library/Extensions/",
          # Apple's programs in /Library; of the last two the updater permits single files (LIBRARY_PROGRAMS in crates/anathema-update/src/system.rs)
          "/Library/Apple/System/", "/Library/Application Support/Script Editor/", "/Library/Image Capture/Support/LegacyDeviceDiscoveryHelpers/")
# caches macOS writes, what it downloads for itself, views of other volumes, and the link the installer makes for the Rosetta image
NOT = ("/System/Library/Caches/", "/System/Library/AssetsV2/", "/System/Volumes/", "/System/Cryptexes/Rosetta/")
# the Metal layer: metal-layer.py puts all of it into the update, and the updater makes its folders, which carry its mark
LAYER = re.compile(r"/(?:System/Library/Extensions/AnathemaMetal-[0-9a-f]{16}\.bundle|Library/Anathema/(?:Metal|Vulkan)-[0-9a-f]{16})/")
LAYER_JOB = "/System/Library/LaunchDaemons/net.summyt.anathema.metalshaders.plist"
# our background jobs, which were in the first folder up to 0.1.3 and are in the second since (OUR_JOBS in
# crates/anathema-update/src/system.rs, the only ones the updater moves; the tests hold the two lists against each other)
OLD_JOBS, JOBS = "/Library/LaunchDaemons/", "/System/Library/LaunchDaemons/"
OUR_JOBS = ("com.anathema.bootfix", "com.anathema.bootlog", "com.anathema.necp", "com.anathema.netdetect",
            "net.summyt.anathema.battery-empty", "net.summyt.anathema.brightness", "net.summyt.anathema.driver", "net.summyt.anathema.login-audio", "net.summyt.anathema.metalshaders", "net.summyt.anathema.sleep-switch", "net.summyt.anathema.updater",
            "net.summyt.anathema.wifi-return")
# macOS's plugin for new accounts and Core Audio's for Bluetooth, which the installer put aside up to 0.1.3 and has left alone
# since. The updater moves each of these two folders in one step and only with exactly these files in it (the same names in
# crates/anathema-update/src/system.rs; the tests hold them against each other)
LAUNCHER_OFF, LAUNCHER = "/System/Library/CoreServices/UAUPlugins.off/MiniLauncherPlugin.bundle", "/System/Library/CoreServices/UAUPlugins/MiniLauncherPlugin.bundle"
BT_SOUND_OFF, BT_SOUND = "/usr/local/disabled/BTAudioHALPlugin.driver", "/System/Library/Audio/Plug-Ins/HAL/BTAudioHALPlugin.driver"
ASIDE = {"launcher": (LAUNCHER_OFF, LAUNCHER), "bt_sound": (BT_SOUND_OFF, BT_SOUND)}  # by their names in parts.json
EMPTY = "_empty"  # after such a name: its folders that lead to no file
# the one link of Apple's that is another one since 0.2.0. No update brings it: the helper sets it at each start, on every
# system (login_picture in crates/anathema-update/src/wallpaper.rs; the names are anathema-rootapply's, the tests compare)
LOGIN_PICTURE, LOGIN_HEIC, LOGIN_JPEG = "/System/Library/CoreServices/DefaultDesktop.heic", "/System/Library/Wallpapers/.default/DefaultAerial.heic", "/System/Library/Wallpapers/.default/DefaultAerial.jpg"
# Keyboard Setup Assistant, which the installer put aside up to 0.1.x. The helper brings it back at its first start, before
# any update of the system (crates/anathema-update/src/keyboard_setup.rs; the names are anathema-rootapply's, the tests compare)
KSA_OFF, KSA = "/System/Library/CoreServices/KeyboardSetupAssistant.app.disabled-by-anathema", "/System/Library/CoreServices/KeyboardSetupAssistant.app"
# what the kernel collection is linked from, for the driver manager. Mostly Apple's, so no kit holds it: each Mac links the
# new collection itself and keeps what it linked. Without them an updated Mac could add no driver any more, and one that a
# person has added would stay off
RECORD = "/Library/Anathema/Drivers/parts/parts.json"
# Apple's Installer Progress job and the start script that has to come with it
PROGRESS, START = "/System/Library/LaunchDaemons/com.apple.InstallerProgress.plist", "/usr/libexec/init_featureflags"
# the files in which the helper of 0.2.0 puts the new place of our root programs at its first start, on every system from
# before it (crates/anathema-update/src/helpers.rs; the tests hold the two against each other)
NAMING = ("usr/libexec/init_featureflags", "Library/LaunchDaemons/com.anathema.bootfix.plist", "System/Library/LaunchDaemons/com.anathema.bootfix.plist",
          "System/Library/LaunchDaemons/com.anathema.btstub.plist", "System/Library/LaunchDaemons/com.anathema.sustub.plist")
OLD_NAME, NEW_NAME = b"/usr/local/sbin/anathema-", b"/Library/Anathema/anathema-"
# the cards' firmware and its licences: the update makes this folder too, and the files travel packed (make-kit.py)
FIRMWARE = ("/Library/Anathema/Firmware/macos.firmware", "/Library/Anathema/Firmware/macos.firmware.txt")
PARTS = ("/Library/Anathema/Drivers/parts/parts.tgz", RECORD)
# where the update leaves programs alone: ours come with the app and its helper (crates/anathema-update/src/helpers.rs), and macOS fills the others
NOT_OURS = ("/Library/Anathema/", "/Library/Audio/Plug-Ins/HAL/AnathemaNoSound.driver/", "/Library/StagedExtensions/", "/Library/Caches/")
# the small pictures of System Settings' Wallpaper page, there since 0.2.0. The updater makes this one folder of Apple's too
# (THUMBNAILS in crates/anathema-update/src/system.rs), and each Mac takes the files from Apple's download as they are
THUMBNAILS = "/System/Library/Desktop Pictures/.thumbnails"
WIFI = "AnxWiFi80211.kext"  # IO80211_DRIVER in crates/anathema-core/src/kc.rs
# macOS's shared cache and the one of its drivers outside the kernel: our changes in both are a few instructions
CACHES = ("/System/Library/dyld/dyld_shared_cache_x86_64", "/System/DriverKit/System/Library/dyld/dyld_shared_cache_x86_64")
STRINGS = "/System/Library/ExtensionKit/Extensions/SoftwareUpdateSettingsExtension.appex/Contents/Resources/Localizable.loctable"
# Apple's programs the installer keeps under a name of its own
PLACE = {"usr/libexec/init_featureflags": "usr/libexec/init_featureflags.real"}
# crates/anathema-update/src/system.rs BOOT_FILES
LOADER, OWN_LOADER = "EFI/BOOT/BOOTX64.EFI", "EFI/Anathema/BOOTX64.EFI"  # as in anathema-xboot/src/update.rs
BOOT = (LOADER, "anathema/xcp.bin", "anathema/xcp2.bin", "anathema/xcp3.bin", "anathema/xmark.bin", "anathema/xkernel")
KC = "anathema/xkc.bin"
# only macOS itself writes these
TRACES = ("/private/var/db/uuidtext/", "/private/var/db/diagnostics/Persist/")


def no(why): sys.exit(f"started-set.py: {why}")
def sha(b, raw=False): return hashlib.sha256(b).digest() if raw else hashlib.sha256(b).hexdigest()


def renamed(text):
    """The hash such a file has after that; None: it names none of them."""
    return sha(text.replace(OLD_NAME, NEW_NAME)) if OLD_NAME in text else None


def by_helper(q, was, n):
    """Is this change the link the helper sets? Only from Apple's to ours: any other change of it has nobody who makes it."""
    return q == LOGIN_PICTURE and all(x and x[0] == "l" for x in (n, *was)) and n[3] == LOGIN_JPEG and all(x[3] in (LOGIN_HEIC, LOGIN_JPEG) for x in was)


def assistant(before_all, new):
    """Has the versions before as the helper leaves them: that app back in its place. Its files are then compared like any
    others, and a program that is translated anew is a change of the file in its new place."""
    inside = lambda d, at: [q for q in d.files if q.startswith(at + "/")]
    if not inside(new, KSA) or inside(new, KSA_OFF): return
    for d in before_all:
        if inside(d, KSA): continue
        for q in inside(d, KSA_OFF):
            back = KSA + q[len(KSA_OFF):]
            d.files[back] = d.files.pop(q); d.lies[back] = q
        d.folders = {KSA + q[len(KSA_OFF):] if (q + "/").startswith(KSA_OFF + "/") else q for q in d.folders}


def homeless(before_all, new):
    """The folders a version before doesn't have and the updater doesn't make, each with how many new files it would need."""
    out = {}
    for q in new.files:
        d = os.path.dirname(q)
        if q in PARTS + FIRMWARE: continue
        lacks = [b for b in before_all if q not in b.files and d not in b.folders]
        if lacks and not (d == THUMBNAILS and all(os.path.dirname(d) in b.folders for b in lacks)): out[d] = out.get(d, 0) + 1
    return dict(sorted(out.items()))


def apples(q, mode, start):
    """Is this new file one that each Mac takes from Apple's package? Only a picture right in that folder; that it is the one
    in the package shows when the trial makes it, and check-kit.py compares the hashes."""
    return os.path.dirname(q) == THUMBNAILS and mode == 0o644 and (start[4:8] == b"ftyp" or start[:3] == b"\xff\xd8\xff")  # HEIC, JPEG


def another_kind(was, n):
    """Another kind of file or another mode. A link's own mode means nothing to macOS, and it is 755 or 644 by who made it."""
    return was[0] != n[0] or (n[0] != "l" and was[1] != n[1])


def listed(kc):
    """The list of system programs in a kext collection: where its slot is, how big, and the list."""
    at = [m.start() for m in re.finditer(b"AnathemaTCSlot1\0", kc)]
    if len(at) != 1: no("the kext collection has no single place for the list of system programs")
    room, length = struct.unpack_from("<II", kc, at[0] + 16)
    start = at[0] + 24
    t = kc[start:start + length]
    if length < 64 or t[:4] != b"ANTC" or t[-32:] != hashlib.sha256(t[:-32]).digest(): no("the kext collection has no whole list of system programs")
    return at[0], room, t


def collection(kc):
    """The hash of a kext collection without its list of system programs, and the programs in that list (hex)."""
    at, room, t = listed(kc)
    n = struct.unpack_from("<I", t, 24)[0]
    return sha(kc[:at + 20] + bytes(4 + room) + kc[at + 24 + room:]), sorted(t[32 + 22 * i:52 + 22 * i].hex() for i in range(n))


def cdhashes(d):
    """(cdhash, kind) of each code directory of a Mach-O file, fat or thin."""
    if d[:4] == b"\xca\xfe\xba\xbe":
        for i in range(struct.unpack_from(">I", d, 4)[0]):
            a, n = struct.unpack_from(">II", d, 16 + i * 20)
            yield from cdhashes(d[a:a + n])
    if d[:4] != b"\xcf\xfa\xed\xfe": return
    at = 32
    for _ in range(struct.unpack_from("<I", d, 16)[0]):
        c, n = struct.unpack_from("<II", d, at)
        if c == 0x1d:
            s = struct.unpack_from("<I", d, at + 8)[0]
            for j in range(struct.unpack_from(">I", d, s + 8)[0]):
                o = s + struct.unpack_from(">I", d, s + 16 + j * 8)[0]
                if d[o:o + 4] != b"\xfa\xde\x0c\x02": continue
                kind = d[o + 37]
                if kind not in (1, 2): no(f"a code directory of kind {kind}")
                yield (hashlib.sha1 if kind == 1 else hashlib.sha256)(d[o:o + struct.unpack_from(">I", d, o + 4)[0]]).digest()[:20], kind
        at += n


def with_programs(t, more):
    """The list t and these programs as well, laid out as crates/anathema-media/src/trustcache.rs does."""
    have = {t[32 + 22 * i:52 + 22 * i]: (t[52 + 22 * i], t[53 + 22 * i]) for i in range(struct.unpack_from("<I", t, 24)[0])}
    for h, kind in more: have.setdefault(h, (kind, 1))
    o = t[:8] + sha(b"".join(sorted(have)), True)[:16] + struct.pack("<II", len(have), 0) + b"".join(h + bytes(have[h]) for h in sorted(have))
    return o + sha(o, True)


def is_ours(efi):
    """The rule the helper refuses a loader by (is_ours in anathema-xboot/src/update.rs)."""
    return efi[:2] == b"MZ" and b"anathema-xboot: " in efi and "\\anathema\\xkernel".encode("utf-16-le") in efi


class Disk:
    def __init__(self, media, disk, listing):
        self.media, self.disk, self.files, self.folders, self.started, self.prefs, self.layer, self.outside, self.lies = media, disk, {}, set(), False, {}, {}, {}, {}
        for l in open(listing, encoding="utf-8", errors="surrogateescape"):
            f = l.rstrip("\n").split("\t")
            if len(f) < 5 or not f[0].startswith("/"): continue
            self.started |= f[0].startswith(TRACES)
            if f[1] == "d": self.folders.add(f[0])
            if f[0] in RULES: self.prefs[f[0]] = (f[1], int(f[2], 8), f[4]); continue
            if LAYER.match(f[0]):
                if f[1] != "d": self.layer[f[0]] = f[4]
                continue
            if f[0] in PARTS + FIRMWARE or f[0].startswith(SYSTEM) and not f[0].startswith(NOT) and f[1] != "d": self.files[f[0]] = (f[1], int(f[2], 8), int(f[3]) if f[1] == "f" else 0, f[4])
            elif f[1] == "f" and int(f[2], 8) & 0o111 and f[0].startswith("/Library/") and not f[0].startswith(NOT_OURS): self.outside[f[0]] = f[4]

    def get(self, path, tmp):
        subprocess.run([self.media, "apfs-edit", self.disk + "@p2", "--volume", "M27", "get", self.lies.get(path, path), "--out", tmp], check=True, stdout=subprocess.DEVNULL)
        h = hashlib.sha256()
        with open(tmp, "rb") as f:
            while b := f.read(1 << 22): h.update(b)
        if h.hexdigest() != (self.files[path][3] if path in self.files else self.prefs[path][2]): no(f"{path} of {self.disk} is not the one in its list: two installations?")
        return tmp

    def on_esp(self, name):
        r = subprocess.run(["mtype", "-i", self.disk + "@@1048576", "::/" + name], capture_output=True)
        return r.stdout if r.returncode == 0 else None

    def boot(self, name):
        """The loader wherever it is: beside another system EFI/BOOT holds the start menu, and a kit with that as its
        loader is refused by every Mac after an hour of preparing."""
        if name != LOADER: return self.on_esp(name)
        return next((b for b in map(self.on_esp, (LOADER, OWN_LOADER)) if b and is_ours(b)), None)


def left_behind(before, new):
    """Programs in /Library that a fresh installation has and an updated one would lack or keep in the old version: the update
    only brings what is in SYSTEM. 0.2.0 was the first to translate those in bundles there."""
    return sorted(q for q in new.outside.keys() | {q for d in before for q in d.outside} if any(d.outside.get(q) != new.outside.get(q) for d in before))


def rules(name=os.path.join(HERE, "settings.txt")):
    """settings.txt: file -> key -> bring, there or once, for what an update brings and what has to be the same in every version."""
    out = {}
    for l in open(name, encoding="utf-8"):
        if l.startswith("#"): continue
        file, key, rule = l.rstrip("\n").split("\t")
        if rule not in ("bring", "there", "once"): continue
        if key == "*": no(f"{file} in settings.txt: {rule} needs the names of the keys")
        out.setdefault(file, {})[key] = rule
    return out


RULES = rules()


def never_started(disks):
    """An update is made only from installations that have started once: macOS takes two of its jobs away then
    (com.apple.postfixsetup.plist, amsdstat.plist). As files of the version before they would refuse the update on every
    Mac, where they are gone."""
    return next((f"{d.disk} has never been started: an update is made only from installations that have" for d in disks if not d.started), None)


def layer_wrong(started, files):
    """What is wrong with these files of an update's Metal layer: they have to be those the installation started with."""
    have, want = {f["path"]: f.get("sha256") or f["link"] for f in files}, started.get("layer", {})
    return [f"{q} of the Metal layer is not the installation's" for q in sorted(set(have) | set(want)) if have.get(q) != want.get(q)]


def parts_wrong(record, bare, kexts):
    """What is wrong with the installation's parts: each updated Mac has to come out with the same ones. KEXTS: the paths in
    the archive. An update has one collection for all PCs, so with the Wi-Fi driver, which an installation leaves out on a
    PC that has no card for it."""
    if record.get("collection") != bare: return "belongs to another kernel collection, or half of the parts is missing"
    if record.get("without_new"): return "knows a second collection: make the installation on a PC without a card for a new driver"
    if not any(f"/{WIFI}/" in k for k in kexts): return f"is of a collection without {WIFI}, an updated PC with a Wi-Fi card would lose its Wi-Fi: make the installation on a PC with a card for it"


def settings(old, new, tmp, also=()):
    """The listed settings that differ, as crates/anathema-update/src/settings.rs takes them."""
    def same(a, b): return json.dumps(a, sort_keys=True) == json.dumps(b, sort_keys=True)  # 1 is not True, 0 not 0.0
    out = []
    for file, keys in sorted(RULES.items()):
        have = []
        for d in (old, new, *also):
            if file in d.prefs and d.prefs[file][0] != "f": no(f"{file} of {d.disk} is not a plain file")
            v = plistlib.load(open(d.get(file, tmp), "rb")) if file in d.prefs else {}
            have.append(v)
            if file.startswith("/Library/Preferences/FeatureFlags/") and set(v) - set(keys): no(f"{sorted(set(v) - set(keys))[0]} in {file} of {d.disk} is not in settings.txt")
        for k, rule in keys.items():
            b = have[1].get(k); was = []
            if rule == "once":
                try: left = [v[k] for v in have if k in v]; differs = any(not same(x, left[0]) for x in left)
                except TypeError: differs = True
                if differs: no(f"{k} in {file} is not the same in every version (" + ", ".join(repr(v.get(k, "gone")) for v in have) + ")")
                continue
            if rule == "there":
                # nobody looks at these on an installed Mac: one that a new version drops would stay there for good
                try: differs = any(k not in v or not same(v[k], have[0].get(k)) for v in have)
                except TypeError: differs = True
                if differs: no(f"{k} in {file} is not the same in every version (" + ", ".join(repr(v.get(k, "gone")) for v in have) + "): settings.txt says there, an updated Mac would keep the old one; make it bring")
                continue
            try:
                for v in (have[0], *have[2:]):
                    if not same(v.get(k), b) and not any(same(v.get(k), x) for x in was): was.append(v.get(k))
                if not was: continue
            except TypeError: no(f"{k} in {file} is of a kind an update can't bring")
            if any(os.path.dirname(file) not in d.folders for d in (old, *also)): no(f"the version before has no folder for {file}")
            mode = next(d for d in (new, old, *also) if file in d.prefs).prefs[file][1]
            if mode not in (0o644, 0o600): no(f"{file} has mode {mode:o}")
            out.append({"file": file, "key": k, "old": was, "new": b, "mode": mode})
    if os.path.exists(tmp): os.remove(tmp)
    return out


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


def union(each):
    """One patch for every released cache of one size: each byte that differs in any of them is written, so all become the new one."""
    byte = {r["at"] + i: v for l in each for r in l for i, v in enumerate(bytes.fromhex(r["new"]))}
    out = []
    for at in sorted(byte):
        if out and out[-1][0] + len(out[-1][1]) == at: out[-1][1].append(byte[at])
        else: out.append((at, bytearray([byte[at]])))
    return [{"at": at, "new": v.hex()} for at, v in out]


def insertion(a, b):
    """b is a with one piece more: where, and what."""
    if len(b) <= len(a): return None
    i = 0
    while i < len(a) and a[i] == b[i]: i += 1
    return [{"at": i, "new": b[i:i + len(b) - len(a)].hex()}] if a[i:] == b[i + len(b) - len(a):] else None


def moved(files):
    """Each of our jobs that is gone from the old folder and new in the new one, as one entry: the updater moves it in one
    step, so that a power cut never leaves launchd two of a job or none."""
    at = {e["path"]: e for e in files}
    pairs = {JOBS + j + ".plist": OLD_JOBS + j + ".plist" for j in OUR_JOBS}
    pairs = {q: o for q, o in pairs.items() if "new" in at.get(q, {}) and not at[q]["old"] and o in at and "new" not in at[o]}
    one = lambda e: {"path": e["path"], "was": pairs[e["path"]], "old": at[pairs[e["path"]]]["old"], "new": e["new"]}
    return [one(e) if e["path"] in pairs else e for e in files if e["path"] not in pairs.values()]


def aside(before_all, new, off, on):
    """The files of such a plugin (place in it -> hash) and its folders that lead to none of them, when the new
    version has it in its place and every version before the very same, aside or there already, one of them aside; they are
    then no files of the list any more. The updater leaves one that is in its place alone. Anything else stays in all of
    them and is refused there. The updater refuses every folder it isn't told of, and Bluetooth's has 43 empty ones."""
    inside = lambda d, at: {q[len(at) + 1:]: f for q, f in d.files.items() if q.startswith(at + "/")}
    folders = lambda d, at: {q[len(at) + 1:] for q in d.folders if q.startswith(at + "/")}
    want, there = inside(new, on), folders(new, on)
    if not want or inside(new, off) or any(f[0] != "f" for f in want.values()): return {}, []
    same = lambda d, at, other: inside(d, at) == want and folders(d, at) == there and not inside(d, other) and other not in d.folders
    at = [off if same(d, off, on) else on if same(d, on, off) else None for d in before_all]
    if None in at or off not in at: return {}, []
    for d, at in ((new, on), *zip(before_all, at)):
        for r in want: del d.files[f"{at}/{r}"]
    return {r: f[3] for r, f in sorted(want.items())}, sorted(d for d in there if not any(r.startswith(d + "/") for r in want))


def comebacks(plugins):
    return [f"{on} comes back from {os.path.dirname(off)}, {len(plugins[k])} files, {len(plugins.get(k + EMPTY, []))} empty folders" for k, (off, on) in ASIDE.items() if k in plugins]


def main():
    p = argparse.ArgumentParser(); p.add_argument("--media", required=True); p.add_argument("--version", required=True); p.add_argument("--out", required=True)
    p.add_argument("--old", nargs=2, required=True); p.add_argument("--new", nargs=2, required=True); p.add_argument("--absent", action="append", default=[])
    p.add_argument("--also", nargs=2, action="append", default=[]); p.add_argument("--from", dest="oldest", default="0.1.2")
    a = p.parse_args(); os.makedirs(os.path.join(a.out, "boot"), exist_ok=True)
    old, new = Disk(a.media, *a.old), Disk(a.media, *a.new); also = [Disk(a.media, *d) for d in a.also]; before_all = (old, *also)
    if why := never_started((new, *before_all)): no(why)
    if left := left_behind(before_all, new): no("the update would not bring these programs, which a fresh installation has: " + ", ".join(left))
    kc = new.boot(KC)
    if kc is None: no(f"{KC} is not on the boot partition of {a.new[0]}")
    bare, programs = collection(kc)
    on_it = lambda b: any(h.hex() in known for h, _ in cdhashes(b))
    known = set(programs)
    if any(q in new.files for q in PARTS):
        rec = json.load(open(new.get(RECORD, os.path.join(a.out, "new.tmp")), "rb")) if all(q in new.files for q in PARTS) else {}
        kexts = tarfile.open(new.get(PARTS[0], os.path.join(a.out, "new.tmp"))).getnames() if rec else []
        if why := parts_wrong(rec, bare, kexts): no(f"{RECORD} of {a.new[0]} {why}")
    elif any(q in d.files for d in before_all for q in PARTS): no(f"{a.new[0]} has no {RECORD}, the version before has")
    ours = {}
    for l in open(os.path.join(HERE, "kit-files.txt"), encoding="utf-8"):
        m = re.fullmatch(r"files(/.+)\trepo (.+)\n", l)
        if m: ours[m[1]] = open(os.path.join(REPO, m[2]), "rb").read()
    there = {}
    for q, f in old.files.items(): there.setdefault(f[3], q)
    of = {"/" + v: k for k, v in PLACE.items()}
    plugins = {}
    for k, places in ASIDE.items():
        inside, empty = aside(before_all, new, *places)
        if inside: plugins[k] = inside
        if empty: plugins[k + EMPTY] = empty
    assistant(before_all, new)
    # a replaced file keeps its owner and mode, and no folder is made: such a change would be lost
    unlike = [q for d in before_all for q in d.files if q in new.files and another_kind(d.files[q], new.files[q])]
    if unlike: no("another kind or mode than before: " + ", ".join(unlike[:20]))
    if lost := homeless(before_all, new): no("the version before lacks folders the updater does not make: " + ", ".join(f"{d} ({n} files)" for d, n in lost.items()))
    files, translate, patch, insert, copy, strings, link, apple, own, unknown, replaced = [], {}, {}, {}, {}, [], [], [], [], [], set()
    tmp = [os.path.join(a.out, n) for n in ("old.tmp", "new.tmp")]
    for q in sorted(set(new.files).union(*(d.files for d in before_all))):
        o, n = old.files.get(q), new.files.get(q); was = [d.files.get(q) for d in before_all]
        if all(x == n or x and n and x[0] == n[0] and x[3] == n[3] for x in was): continue
        if by_helper(q, was, n): continue
        if "l" in (n and n[0], *(x and x[0] for x in was)): unknown.append(q + " (a link)"); continue
        if len({x is None for x in was}) > 1: unknown.append(q + " (not in every version before)"); continue
        e = {"path": q, "old": list(dict.fromkeys(x[3] for x in was if x))}
        # the updater's helper has been there before any update of the system
        if q[1:] in NAMING:
            e["old"] += [h for d, x in zip(before_all, was) if x and (h := renamed(open(d.get(q, tmp[0]), "rb").read())) and h not in e["old"]]
        files.append(e)
        mine = n and q in ours and sha(ours[q]) == n[3]
        # our own programs run in the installation without the rights that being on its list gives: here too, old and new
        if mine and any(cdhashes(ours[q])) and not on_it(ours[q]): e["own"] = True
        if o and not q.startswith(CACHES) and "own" not in e:
            for d in before_all:
                if d.files[q][2]: replaced |= set(cdhashes(open(d.get(q, tmp[0]), "rb").read()))
        if not n: continue
        e["new"] = n[3]
        if not o: e["mode"] = n[1] & 0o755
        if q == LAYER_JOB: continue
        if q in PARTS: link.append(q); continue
        if q in FIRMWARE:
            to = os.path.join(a.out, "firmware", os.path.basename(q)); os.makedirs(os.path.dirname(to), exist_ok=True)
            shutil.copy(new.get(q, tmp[1]), to); continue
        if q == PROGRESS:
            # each Mac makes it from the one that was switched off, which goes (progress.rs in crates/anathema-rootapply)
            if o or not all(PROGRESS + ".off" in d.files for d in before_all) or PROGRESS + ".off" in new.files or START not in new.files: unknown.append(q)
            continue
        if q.startswith(CACHES):
            if not o or any(x[2] != n[2] for x in was): unknown.append(q); continue
            patch[q] = union([runs(d.get(q, tmp[0]), new.get(q, tmp[1])) for d in {d.files[q][3]: d for d in before_all}.values()])
        elif mine: own.append(q)
        elif len(e["old"]) > 1 and open(new.get(q, tmp[1]), "rb").read(4) not in (b"\xcf\xfa\xed\xfe", b"\xca\xfe\xba\xbe"): unknown.append(q + " (another one in each version before)")
        elif n[3] in there and old.files[there[n[3]]][2] and all((d.files.get(there[n[3]]) or [0] * 4)[3] == n[3] for d in also): copy[q] = there[n[3]]
        elif q == STRINGS: strings.append(q)
        else:
            y = open(new.get(q, tmp[1]), "rb").read()
            if y[:4] in (b"\xcf\xfa\xed\xfe", b"\xca\xfe\xba\xbe"):
                if not o and e["mode"] != 0o755: no(f"{q} is a new program with mode {e['mode']:o}: launchd would refuse it")
                if not on_it(y): no(f"{q} is not on the installation's list of system programs")
                translate[of.get(q, q[1:])] = n[2]; continue
            if not o and apples(q, n[1], y[:8]): apple.append(q[1:]); continue
            i = insertion(open(old.get(q, tmp[0]), "rb").read(), y) if o else None
            if i: insert[q] = i
            else: unknown.append(q)
    for t in tmp:
        if os.path.exists(t): os.remove(t)
    files = moved(files)
    # anything else of ours in the old folder would be listed in Settings and could be switched off there
    if left := [e["path"] for e in files if "new" in e and e["path"].startswith(OLD_JOBS)]: no("a job in the old place: " + ", ".join(left))
    if unknown: no("no way to make " + ", ".join(unknown))
    boot, before = {}, {}
    for f in (*BOOT, KC):
        b, c = new.boot(f), old.boot(f)
        if f != KC and any(d.boot(f) != c for d in also): c = b"several"
        if b is None: no(f"{f} is not on the boot partition of {a.new[0]}")
        if f != KC: boot[f], before[f] = sha(b), c and sha(c)
        open(os.path.join(a.out, "boot", os.path.basename(f)), "wb").write(b)
        if f == KC:
            t = with_programs(listed(b)[2], replaced)
            open(os.path.join(a.out, "trustcache.bin"), "wb").write(t)
    w = lambda name, v: json.dump(v, open(os.path.join(a.out, name), "w"), indent=0, sort_keys=True)
    prefs = settings(old, new, tmp[0], also)
    w("parts.json", {"format": 1, "version": a.version, "files": files, "boot": boot, "settings": prefs, **plugins})
    w("recipe-part.json", dict(translate=translate, place={k: v for k, v in PLACE.items() if k in translate}, patch=patch, insert=insert, copy=copy, strings=strings, link=link, apple=apple, absent=a.absent))
    w("started.json", {"from": a.oldest, "files": {e["path"]: [e.get("new"), e.get("mode", 0), e.get("own", False), e.get("was")] for e in files}, "boot": boot, "boot_before": before, "collection": bare, "programs": programs, "settings": prefs, "aside": plugins, "layer": new.layer})
    open(os.path.join(a.out, "own.txt"), "w").write("".join(q + "\n" for q in own))
    for s in prefs: print(f"setting {s['key']} of {s['file']}: {' or '.join(map(str, s['old']))} -> {s['new']}")
    for line in comebacks(plugins): print(line)
    print(f"{len(files)} files: {len(translate)} translated, {sum(map(len, patch.values()))} runs of bytes in {len(patch)} cache files, {len(insert)} with a switch more, {len(copy)} copied, {len(apple)} Apple's as they are, {len(own)} ours, {len(files) - len([e for e in files if 'new' in e])} gone; {len(programs)} programs on its list, {struct.unpack_from('<I', t, 24)[0]} with the replaced ones; boot files that change: {[f for f in BOOT if boot[f] != before[f]]}")


if __name__ == "__main__": main()
