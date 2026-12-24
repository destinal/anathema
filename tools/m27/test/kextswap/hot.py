#!/usr/bin/env python3
"""hot.py: a changed kext into a running test VM, for any kext of ours (TEST VMs ONLY; README.md).
  hot.py plan DISK PATH...        PATH = a kext's source folder (or a built .kext). Builds it, links it for its slot, links the collections and prints as
                                  its last line how it gets into macOS: `use kc:BASE prep:ID kext:ID:BASE:NEW` (into the running system; prep: unload the place holder once, before the VM is saved) or `boot kc:FILE WHY`
  hot.py into OUT PATH...         the same into a VM that is up (OUT = its folder), whose collection came from `plan`; again and again
  hot.py plan --boot DISK PATH... always the full boot
  hot.py extra                    QEMU's -device options for the standing base (standing.txt): with them one saved VM serves all those drivers
Environment: HOT_DIR (work folder), HOT_TREE (tree of the image: its anathema-core links), HOT_ASSETS (the image's kexts), HOT_CACHE (KDK), SDK."""
import contextlib, fcntl, glob, hashlib, json, os, plistlib, re, shutil, struct, subprocess, sys, time
from pathlib import Path
HERE = Path(__file__).resolve().parent; sys.path.insert(0, str(HERE))
import swap
from kmem import Xkc

AW = Path.home() / "anthem-work"
def env(k, d): return Path(os.environ.get(k) or d)
D = env("HOT_DIR", AW / "kexthot"); TREE = env("HOT_TREE", AW / "wt/kexthot-std"); ASSETS = env("HOT_ASSETS", D / "assets"); CACHE = env("HOT_CACHE", AW / "dmg/cache")
TARGET = env("CARGO_TARGET_DIR", D / "target"); KEXTLD = TARGET / "release/anathema-kextld"; PORTABLE = HERE.parents[1] / "kext/portable/build.sh"
MARK = b"AnathemaTCSlot1\0"
# macOS cannot start without these, so their place cannot be held free until the VM is up
BOOT_ONLY = {"net.summyt.anathema.amfi": "macOS asks it at every program start", "com.apple.security.sandbox": "macOS asks it at every program start",
             "net.summyt.anathema.em": "the VM's own network, and with it ssh, runs over it", "net.summyt.anathema.gbe": "it takes the card the VM's own network runs over",
             "net.summyt.anathema.acpi": "it is the platform: interrupts, PCI, sleep", "net.summyt.anathema.usbmap": "USB starts with it"}

# matches every RTL8125, takes the card while only our place holder is there, gives it six interrupt vectors, refuses it and leaves its MSI-X table empty: a driver
# of ours that starts then gets no interrupt until it is loaded a second time. At a real boot AnathemaRGE is there first. HOT_LEAVE_OUT="" keeps it in.
LEAVE_OUT = os.environ.get("HOT_LEAVE_OUT", "com.apple.driver.AppleEthernetRL")


class Stop(Exception): pass


T0 = time.monotonic()
def say(*a): print(f"[{time.monotonic() - T0:5.1f} s]", *a, flush=True)
def sha(*b): h = hashlib.sha256(); [h.update(x) for x in b]; return h.hexdigest()


@contextlib.contextmanager
def lock(name):
    (D / "lock").mkdir(parents=True, exist_ok=True)
    with open(D / "lock" / name, "w") as f: fcntl.flock(f, fcntl.LOCK_EX); yield


def run(cmd, log, **e):
    """A step whose output is only shown when it fails."""
    with open(log, "w") as f: r = subprocess.run([str(x) for x in cmd], stdout=f, stderr=subprocess.STDOUT, env={**os.environ, **{k: str(v) for k, v in e.items()}, "TMPDIR": str(D / "tmp")})
    if r.returncode: raise Stop(f"{Path(str(cmd[-1])).name} failed ({log}):\n" + "\n".join(Path(log).read_text(errors='replace').splitlines()[-15:]))


# ---- one kext: built as always, then its objects linked once more for the slot ---------------------------------------------------------
class Kext:
    def __init__(self, path):
        self.path = p = Path(os.path.realpath(path)); self.link = None
        if (p / "Contents/Info.plist").is_file(): self.bundle = p
        elif (p / "build.sh").is_file(): self.build()
        else: raise Stop(f"{path}: neither a kext's source folder (build.sh) nor a .kext")
        self.info = plistlib.loads((self.bundle / "Contents/Info.plist").read_bytes()); self.bid = self.info["CFBundleIdentifier"]
        self.exe = self.bundle / "Contents/MacOS" / self.info["CFBundleExecutable"]; self.raw = self.exe.read_bytes()

    def build(self):
        """In a copy, so that the worker's own build products stay what they are. KEXTLD is a wrapper that also notes the objects."""
        src, name = self.path, self.path.name; w = D / "build" / f"{name}-{sha(str(src).encode())[:8]}"; w.mkdir(parents=True, exist_ok=True); (D / "tmp").mkdir(exist_ok=True); args = w / "link.args"; args.unlink(missing_ok=True)
        with lock(w.name):
            root = src.parent if (src.parent / "portable/build.sh").is_file() else src
            subprocess.run(["rsync", "-a", "--delete", "--exclude=.git", "--exclude=*.kext/", "--exclude=*.o", f"{root}/", f"{w}/src/"], check=True); there = w / "src" / src.relative_to(root)
            own = "ANATHEMA_KEXTLD" in (there / "build.sh").read_text()          # NVClean brings its own compiler settings
            run(["nice", "-n", "39", "bash", *([there / "build.sh"] if own else [PORTABLE, there])], w / "build.log", KEXTLD=HERE / "kextld-note", ANATHEMA_KEXTLD=HERE / "kextld-note", HOT_KEXTLD=KEXTLD, HOT_ARGS=args, PATH=f"{HERE}/cc:{os.environ['PATH']}")
            made = [Path(x) for x in glob.glob(f"{there}/*.kext")] or ([Path(os.environ["NVC_WORK"]) / "NVClean.kext"] if name == "NVClean" and os.environ.get("NVC_WORK") else [])
            if len(made) != 1 or not args.is_file(): raise Stop(f"{name}: want one .kext and one link step from its build.sh, got {made}, see {w}/build.log")
            self.bundle, self.link = made[0], args.read_text().split("\0")[:-1]
        say(f"{name} built")

    def sizes(self):
        """{segment: bytes} of the usual build."""
        r, o = {}, 32
        for _ in range(struct.unpack_from("<I", self.raw, 16)[0]):
            c, s = struct.unpack_from("<II", self.raw, o)
            if c == 0x19 and (n := self.raw[o + 8:o + 24].rstrip(b"\0").decode()) != "__LINKEDIT": r[n] = struct.unpack_from("<Q", self.raw, o + 32)[0]
            o += s
        return r

    def key(self):
        """What the kernel reads once at boot: with other values the base needs another boot. The version is only a text."""
        return json.dumps({k: v for k, v in self.info.items() if k not in ("CFBundleVersion", "CFBundleShortVersionString", "CFBundleName", "CFBundleGetInfoString", "NSHumanReadableCopyright")}, sort_keys=True, default=repr)

    def slot(self):
        """Room for the driver to grow, the same for every build until it is too small."""
        f = D / "slots" / f"{self.bid}-{sha(self.key().encode())[:8]}.json"; need = self.sizes(); f.parent.mkdir(exist_ok=True)
        with contextlib.suppress(OSError, ValueError):
            have = json.loads(f.read_text())
            if set(have) == set(need) and all(need[k] <= have[k] for k in need): return have
            say(f"the slot is too small now: {self.bid} needs {need}, it has {have}; a bigger one and a new base")
        have = {k: (v + max(v // 2, 0x10000) + 0xffff) & ~0xffff for k, v in need.items()}; f.write_text(json.dumps(have)); return have

    def put(self, folder, exe):
        """The bundle in FOLDER with this executable; Info.plist as it is (the linker adds the two keys, in the collection only)."""
        b = folder / f"{self.bid}.kext/Contents"; (b / "MacOS").mkdir(parents=True, exist_ok=True); (b / "Info.plist").write_bytes((self.bundle / "Contents/Info.plist").read_bytes()); shutil.copy(exe, b / "MacOS" / self.info["CFBundleExecutable"])


def slot_arg(s): return ",".join(f"{k}={v:#x}" for k, v in s.items())


def stub(k, slot):
    f = D / "stub" / f"{k.bid}-{sha(slot_arg(slot).encode())[:8]}"; f.parent.mkdir(exist_ok=True)
    if not f.is_file(): run(["bash", PORTABLE, HERE / "Stub"], f"{f}.log", BID=k.bid, OUT=f, KEXTLD=KEXTLD, ANATHEMA_KEXTLD_SLOT=slot_arg(slot), PATH=f"{HERE}/cc:{os.environ['PATH']}")
    return f


# ---- collections ----------------------------------------------------------------------------------------------------------------------
def trust_list(disk):
    """The list of the image's own collection: the disk may hold retranslated programs, which are only in there."""
    sys.path.insert(0, str(AW / "fleet/warm")); import start, warm
    c = json.dumps(warm.chain(os.path.realpath(disk))); f = D / "trust" / sha(c.encode())[:16]; f.parent.mkdir(exist_ok=True)
    if not f.is_file():
        with start.view(os.path.realpath(disk)) as (d, off): kc = subprocess.run(["mtype", "-i", f"{d}@@{off}", "::/anathema/xkc.bin"], capture_output=True, check=True).stdout
        i = kc.find(MARK); n, = struct.unpack_from("<I", kc, i + len(MARK) + 4); l = kc[i + len(MARK) + 8:i + len(MARK) + 8 + n]
        if i < 0 or kc.find(MARK, i + 1) >= 0 or l[:4] != b"ANTC" or hashlib.sha256(l[:-32]).digest() != l[-32:]: raise Stop(f"{disk}: no trust list in its collection")
        f.write_bytes(l)
    return f.read_bytes()


def linker():
    """The test program of the image's own tree that links a collection (kc::tests::hot_collection)."""
    t = [x for x in glob.glob(f"{TARGET}/release/deps/anathema_core-*") if os.access(x, os.X_OK) and not x.endswith(".d")]
    if not t: raise Stop(f"no linker: CARGO_TARGET_DIR={TARGET} cargo test --release -p anathema-core --lib --no-run in {TREE}")
    return max(t, key=os.path.getmtime)


def collection(out, trust, fill, leave=""):
    """OUT/xkc.bin with the kexts that fill(folder) puts there, without the Apple drivers in LEAVE."""
    x = out / "xkc.bin"         # beside it xkc.names, which anathema-kcslot needs to link one kext anew
    if x.is_file(): os.utime(x); return x
    w = out.with_name(out.name + f".{os.getpid()}"); (w / "kexts").mkdir(parents=True); fill(w / "kexts"); (w / "trustcache.bin").write_bytes(trust)
    kept = D / "kept"; first = lock("kept") if not (kept / "ready").is_file() else contextlib.nullcontext()       # the KDK's kexts, copied and patched once
    with first: run(["nice", "-n", "5", linker(), "--exact", "kc::tests::hot_collection", "--ignored", "--nocapture"], w / "log", HOT_CACHE=CACHE, HOT_OUT=w, HOT_ASSETS=ASSETS, HOT_KEXTS=w / "kexts", HOT_KEPT=kept, HOT_LEAVE_OUT=leave)
    log = (w / "log").read_text(errors="replace")
    if "test result: ok. 1 passed" not in log: raise Stop(f"nothing was linked: {w}/log")
    lost = [l.strip() for l in log.partition("UNRESOLVED")[2].splitlines()[1:] if "net.summyt" in l]
    if lost: raise Stop("the kernel has no such symbols:\n  " + "\n  ".join(lost))
    shutil.rmtree(w / "kexts"); (w / "xkernel").unlink(missing_ok=True)
    with contextlib.suppress(OSError): os.rename(w, out); return x
    shutil.rmtree(w); return x             # another run made the same meanwhile


def prune(folder, keep):
    """Collections nobody used for two hours, beyond the newest KEEP. One run at a time."""
    with lock("prune"):
        have = sorted(((x / "xkc.bin").stat().st_mtime, x) for x in folder.glob("*") if (x / "xkc.bin").is_file())
        for t, d in have[:-keep]:
            if time.time() - t > 7200: shutil.rmtree(d, ignore_errors=True)


def standing_lines(): return [l.split(None, 1) for l in (HERE / "standing.txt").read_text().splitlines() if l and not l.startswith("#")]


def extra():
    r = ["-L /usr/share/qemu"]
    for n, (_, d) in enumerate(standing_lines(), 1):
        w = d.split()
        if w[:2] == ["rp", "nic"]: r.append(f"-netdev user,id=hn{n},net=10.0.{20 + n}.0/24 -device pcie-root-port,id=hp{n},chassis={40 + n},slot={40 + n} -device {w[2]},id=hd{n},netdev=hn{n},mac=52:54:00:12:35:{n:02x},bus=hp{n}")
        elif d != "-": r.append(d)
    return " ".join(r)


def standing():
    """{bundle id: Kext} of standing.txt from this tree: built once, their place holders stand in the base."""
    f = D / "standing" / sha((HERE / "standing.txt").read_bytes())[:12]
    with lock("standing"):
        if not (f / "ok").is_file():
            for name in [n for n, _ in standing_lines() if n != "-"]: b = Kext(HERE.parents[1] / "kext" / name).bundle; shutil.copytree(b, f / b.name, dirs_exist_ok=True)
            (f / "ok").touch()
    a = [Kext(b) for b in sorted(f.glob("*.kext"))]; return {k.bid: k for k in a}


def refuse(a, why): return next((f"{k.bid}: {w}" for k in a if (w := why(k))), None)


def plan(disk, paths, boot=False):
    a = [Kext(p) for p in paths]; trust = trust_list(disk); D.joinpath("new").mkdir(exist_ok=True); D.joinpath("base").mkdir(exist_ok=True)
    why = "asked for" if boot else refuse(a, lambda k: BOOT_ONLY.get(k.bid)) or refuse(a, lambda k: "a built .kext cannot be linked for a slot any more: give its source folder" if not k.link else None)
    tool = sha(b"" if why else LEAVE_OUT.encode(), Path(linker()).read_bytes(), *(x.read_bytes() for x in sorted(ASSETS.glob("*.kext/Contents/MacOS/*"))))
    if why:
        n = D / "new" / ("boot-" + sha(trust, tool.encode(), *(k.raw + k.key().encode() for k in a))[:16])
        x = collection(n, trust, lambda f: [k.put(f, k.exe) for k in a]); say("collection linked"); prune(D / "new", 40); return f"boot kc:{x} {why}"
    slots = {k.bid: k.slot() for k in a}; exe = {}
    for k in a:
        exe[k.bid] = e = D / "tmp" / f"{k.bid}.{os.getpid()}"
        run([KEXTLD, "-o", e, *k.link], D / "tmp" / f"{k.bid}.log", ANATHEMA_KEXTLD_SLOT=slot_arg(slots[k.bid]))
    full = {} if os.environ.get("HOT_OWN_BASE") else standing(); own = [k.bid for k in a if k.bid not in full or full[k.bid].key() != k.key() or full[k.bid].slot() != slots[k.bid]]
    if own: say(f"a base of its own for {', '.join(own)}: not in standing.txt, or another Info.plist or slot than there"); full = {}
    a += [k for b, k in full.items() if b not in slots]; slots.update({k.bid: k.slot() for k in a})
    base = D / "base" / (("standing" if full else "+".join(sorted(k.bid.rsplit(".", 1)[-1] for k in a))) + "-" + sha(trust, tool.encode(), *(k.key().encode() + slot_arg(slots[k.bid]).encode() for k in sorted(a, key=lambda k: k.bid)))[:12])
    with lock(base.name): b = collection(base, trust, lambda f: [k.put(f, stub(k, slots[k.bid])) for k in a], LEAVE_OUT)
    r, old = [], b
    for k in [k for k in a if k.bid in exe]:       # one after the other: each step differs from the one before in one kext only
        n = D / "new" / sha(str(old).encode(), k.bid.encode(), exe[k.bid].read_bytes())[:16]; x = n / "xkc.bin"
        if not x.is_file():
            n.mkdir(exist_ok=True); t = n / f"xkc.{os.getpid()}"
            run([TARGET / "release/anathema-kcslot", old, base / "xkc.names", k.bid, exe[k.bid], t], n / "log"); os.replace(t, x)
        os.utime(x); swap.Swap(old, x, k.bid); r.append(f"kext:{k.bid}:{old}:{x}"); old = x
    for e in exe.values(): e.unlink()
    say("linked into its slot"); prune(D / "new", 40); prune(D / "base", 30); return f"use kc:{b} prep:{','.join(sorted(k.bid for k in a))} " + " ".join(r)


def into(out, paths):
    """The VM in OUT holds the collection that OUT/hot.json names (at first the one it was started with)."""
    sys.path.insert(0, str(AW / "fleet/warm")); import warm
    from live import SwapVm
    out = Path(os.path.realpath(out)); now = json.loads((out / "hot.json").read_text()); l = plan(now["disk"], paths).split()
    if l[0] != "use": raise Stop(" ".join(l[2:]) + ": it needs a new VM")
    if l[1] != f"kc:{now['base']}": raise Stop("this build has another Info.plist or no longer fits the slot: it needs a new VM (the usual command makes one)")
    v = warm.Vm(out).attach()
    for i in l[3:]:
        _, bid, _, new = i.split(":"); a, b = Xkc(now["now"].get(bid, now["base"])).slot(bid), Xkc(new).slot(bid)
        if a.img == b.img: say(f"{bid} is this build already"); continue
        sw = swap.Swap.of(a, b, bid); SwapVm(v, bid).swap(sw); now["now"][bid] = new; (out / "hot.json").write_text(json.dumps(now))
    say("it runs")


def main():
    if sys.argv[1:] == ["extra"]: print(extra()); return 0
    a = sys.argv[1:]; boot = "--boot" in a; a = [x for x in a if x != "--boot"]
    if len(a) < 3 or a[0] not in ("plan", "into"): sys.exit(__doc__)
    try:
        if a[0] == "plan": print(plan(a[1], a[2:], boot), flush=True)
        else: into(a[1], a[2:])
    except (Stop, swap.Refused, RuntimeError, OSError, subprocess.CalledProcessError) as e: print(f"hot.py: {e}", file=sys.stderr); return 4
    return 0


if __name__ == "__main__": sys.exit(main())
