#!/usr/bin/env python3
"""make-kit.py --new DISK --old DISK [--also DISK]... [--tags FILE] --version V --assets DIR --rt DIR --bin DIR --tools DIR --kdk DIR --source URL
             --notes FILE [--key PEM] (--sums FILE | --test) [--package FILE] [--minutes N] [--jobs N] --out OUT

From one installation of the new version that has started to a signed update of the whole system, OUT/release. Everything
about the system is read from that installation; every program, every other file and the kext collection are made here the
way a Mac makes them and have to be the installation's, or there is no release. A run that is stopped goes on where it was.

  --new      its disk after one start, a login and a shutdown: raw or qcow2 (with the files it stands on). Only read
             The PC or VM it is installed on needs a Wi-Fi card our driver takes and none of a driver on trial
  --old      the disk of a fresh installation of the version before
  --also     a fresh installation of a version before that, which the same update has to fit
  --version  what the new one calls itself (install.json): another number stops the run
  --assets   the installer's assets folder the image was built with (the kexts)
  --rt       the translator's runtime from that image. A folder with rt.manifest must be the commit in install.json
  --bin      for a Mac with Intel: anathema-core of this checkout, m27aot of the tree the image was built from
  --tools    for this machine: anathema-core and anathema-media of this checkout, m27aot as in --bin. On a Mac --bin's will do
  --kdk      the unpacked Kernel Debug Kit (the folder named like the build)
  --source   the address of the InstallAssistant.pkg at Apple; --package is a copy of it, or its SharedSupport.dmg, here
  --tags     output of git tag --list "installer-v*", where the tools run outside a checkout
  --sums     hashes of our files, written where they were built. With --test they are taken from the kit itself: such a
             release is for our own machines and says so; a disk with another number is taken then
  --key      the Ed25519 key. Without it the run ends with OUT/to-sign, a small folder with sign.sh for the computer
             that has the key. OUT and to-sign hold Apple's kexts: only what is in the release folder may go out

Linux needs qemu-storage-daemon for a qcow2 disk, and mtools. About 25 GB for OUT and an hour. OUT/mac.tar is what a Mac needs to make the
programs with --bin's own tools (`sh try.sh` in the unpacked folder): do that before a release for everybody."""
import argparse, hashlib, importlib.util, json, os, re, shlex, shutil, subprocess, sys, tarfile, time

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.join(HERE, "../..")
XKC = "esp:anathema/xkc.bin:kexts"


def no(why): sys.exit(f"make-kit.py: {why}")
def lines(name): return [l.rstrip("\n") for l in open(os.path.join(HERE, name), encoding="utf-8") if l.strip() and not l.startswith("#")]


def sha(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        while b := f.read(1 << 22): h.update(b)
    return h.hexdigest()


def run(what, cmd, log, **k):
    """A command with its output in a file. Its last lines are what a person sees when it fails."""
    with open(log, "ab") as f: r = subprocess.run(cmd, stdout=f, stderr=subprocess.STDOUT, **k).returncode
    if r: no(f"{what} failed ({r}), {log}:\n" + "\n".join(l[:400] for l in open(log, encoding="utf-8", errors="replace").read().splitlines()[-12:]))


class View:
    """A qcow2 disk as one raw file, for as long as this runs."""
    def __init__(self, disk, at):
        self.p, self.raw = None, disk
        with open(disk, "rb") as f:
            if f.read(4) != b"QFI\xfb": return
        if os.path.ismount(at): no(f"{at} is still in use by an earlier run: end its qemu-storage-daemon")
        open(at, "wb").close()
        self.p = subprocess.Popen(["qemu-storage-daemon", "--blockdev", f"driver=file,node-name=f,filename={os.path.abspath(disk)},read-only=on", "--blockdev", "driver=qcow2,node-name=q,file=f,read-only=on",
                                   "--export", f"type=fuse,id=e,node-name=q,mountpoint={at},writable=off"])
        for _ in range(200):
            if os.stat(at).st_size: break
            if self.p.poll() is not None: no(f"{disk} can't be read")
            time.sleep(0.1)
        else: self.close(); no(f"{disk} can't be read")
        self.raw = at

    def close(self):
        if self.p: self.p.terminate(); self.p.wait(); self.p = None


def pack(a, out, download):
    """kit/, kit.tar and parts.json from what started-set.py wrote."""
    kit, st = os.path.join(out, "kit"), a.set
    for d in ("bin", "files", "rt"): os.makedirs(os.path.join(kit, d))
    allowed = dict(l.split("\t") for l in lines("kit-files.txt"))
    for n in ("anathema-core", "m27aot"): shutil.copy(os.path.join(a.bin, n), os.path.join(kit, "bin", n)); os.chmod(os.path.join(kit, "bin", n), 0o755)
    for n in sorted(os.listdir(a.rt)): shutil.copy(os.path.join(a.rt, n), os.path.join(kit, "rt", n))
    kexts = {l.split("/")[1] for l in allowed if l.startswith("assets/")}
    for n in sorted(os.listdir(a.assets)):
        if n in kexts: shutil.copytree(os.path.join(a.assets, n), os.path.join(kit, "assets", n))
        elif n.endswith(".kext"): no(f"{n} is not in kit-files.txt")
    shutil.copy(os.path.join(a.out, "files.txt"), kit)
    shutil.copy(os.path.join(st, "trustcache.bin"), kit)
    for q in open(os.path.join(st, "own.txt"), encoding="utf-8").read().splitlines():
        to = os.path.join(kit, "files" + q); os.makedirs(os.path.dirname(to), exist_ok=True)
        shutil.copy(os.path.join(REPO, allowed["files" + q].removeprefix("repo ")), to)
    for n in os.listdir(os.path.join(st, "firmware")) if os.path.isdir(os.path.join(st, "firmware")) else ():
        to = os.path.join(kit, "files/Library/Anathema/Firmware", n + ".zst"); os.makedirs(os.path.dirname(to), exist_ok=True)
        subprocess.run(["zstd", "-19", "-T4", "-q", os.path.join(st, "firmware", n), "-o", to], check=True)
    json.dump({"format": 1, "source": a.source, "spare": a.spare, "download": download, "minutes": a.minutes, **json.load(open(os.path.join(st, "recipe-part.json")))}, open(os.path.join(kit, "recipe.json"), "w"))
    shutil.copy(os.path.join(st, "parts.json"), out)
    if os.path.isdir(os.path.join(a.assets, "AnathemaMetal.bundle")):
        subprocess.run([sys.executable, "-I", os.path.join(HERE, "metal-layer.py"), a.assets, kit, os.path.join(out, "parts.json"), os.path.join(st, "started.json")], check=True)
    elif json.load(open(os.path.join(st, "started.json")))["layer"]: no(f"{a.new} has a Metal layer and {a.assets} has none")
    for d, _, names in os.walk(kit):
        for n in names:
            # the names of the people and machines that built it
            if m := re.search(rb"/(?:home|Users)/(?!runner/|Shared/)[A-Za-z0-9._-]+/", open(os.path.join(d, n), "rb").read()): no(f"{os.path.relpath(os.path.join(d, n), kit)} holds a private path, {m[0].decode()}: build it with --remap-path-prefix")
    with tarfile.open(os.path.join(out, "kit.tar"), "w", format=tarfile.USTAR_FORMAT) as t:
        def plain(e): e.uid = e.gid = 0; e.uname = e.gname = ""; e.mtime = 0; return e
        t.add(kit, ".", filter=plain)


def tree(a, old, listing, recipe, to):
    """What `prepare` reads of the Mac it runs on, from the disk of the version before: the shared cache, the files that
    are changed or copied, and of each library the first page, for "is there Intel code at this path"."""
    # not each version before has it
    off = "/System/Library/LaunchDaemons/com.apple.InstallerProgress.plist.off"
    named = set(recipe["patch"]) | set(recipe["insert"]) | set(recipe["copy"].values()) | set(recipe["strings"])
    whole, heads = [], []
    for l in open(listing, encoding="utf-8", errors="surrogateescape"):
        p, t, *r = l.rstrip("\n").split("\t")
        if p.startswith("/System/Volumes/") or not p.startswith("/"): continue
        lib = p.startswith(("/usr/lib/", "/System/", "/Library/Apple/")) and (p.endswith(".dylib") or re.search(r"\.framework(/Versions(/[^/]+(/[^/]+)?)?|/[^/]+)?$", p))
        if t == "f" and (p in named or p == off or re.search(r"/Library/dyld/dyld_shared_cache_x86_64[^/]*$", p)): whole.append((p, r[2])); named.discard(p)
        elif t == "d" and lib: os.makedirs(to + p, exist_ok=True)
        elif t == "l" and (lib or p.startswith(("/usr/lib/", "/System/")) and p.count("/") < 6): os.makedirs(os.path.dirname(to + p), exist_ok=True); os.symlink(r[2], to + p)
        elif t == "f" and lib: heads.append(p)
    if named: no(f"{sorted(named)[0]} is not on {a.old}")
    for part, cut in ((whole, None), ([(p, None) for p in heads], 4096)):
        for i in range(0, len(part), 100):
            ops = []
            for p, _ in part[i:i + 100]: os.makedirs(os.path.dirname(to + p), exist_ok=True); ops += ["get", p, "--out", to + p]
            run("reading " + a.old, [os.path.join(a.tools, "anathema-media"), "apfs-edit", old + "@p2", "--volume", "M27", *ops], os.path.join(a.out, "tree.log"))
            for p, want in part[i:i + 100]:
                if cut: os.truncate(to + p, min(cut, os.path.getsize(to + p)))
                elif sha(to + p) != want: no(f"{p} of {a.old} is not the one in its list")


def prepare(a, core, kit, parts, out, keep, system, collection, log):
    """`anathema-core prepare`, as the update's helper calls it."""
    r = subprocess.run(["nice", "-n", "19", core, "prepare", "--kit", kit, "--parts", parts, "--out", out, "--work", keep, "--system", system, "--collection-sha256", collection, "--jobs", str(a.jobs), "--source", a.package or a.source, "--list-wrong"],
                       stdout=open(log, "wb"), stderr=subprocess.STDOUT, env={**os.environ, "TMPDIR": os.path.join(a.out, "tmp")}).returncode
    return r, open(log, encoding="utf-8", errors="replace").read()


TRY = """#!/bin/sh
# Every program of the update, made on this Mac with the tools the update brings. Each has to have the hash in parts.json.
cd "$(dirname "$0")" || exit 1
H=$(shasum -a 256 keep/boot/xkc.bin | cut -d' ' -f1); mkdir -p tmp; s=$(date +%s)
TMPDIR=$PWD/tmp nice -n 5 kit/bin/anathema-core prepare --kit kit --parts programs.json --out "$PWD/out" --work "$PWD/keep" --system "$PWD/system" --jobs "${JOBS:-8}" --collection-sha256 "$H" > try.log 2>&1
r=$?; [ $r = 0 ] || tail -3 try.log; echo "programs made on this Mac: $(find out -type f | wc -l | tr -d ' '), result $r, $(($(date +%s) - s)) s"; exit $r
"""


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    for n in ("new", "old", "version", "assets", "rt", "bin", "tools", "kdk", "source", "notes", "out"): p.add_argument("--" + n, required=True)
    p.add_argument("--also", action="append", default=[]); p.add_argument("--tags"); p.add_argument("--key"); p.add_argument("--package"); p.add_argument("--sums"); p.add_argument("--test", action="store_true"); p.add_argument("--build", default="26C62"); p.add_argument("--macos", default="27.3")
    p.add_argument("--spare", type=int, default=7 << 29); p.add_argument("--minutes", type=int, default=45); p.add_argument("--jobs", type=int, default=os.cpu_count())
    a = p.parse_args()
    if bool(a.sums) == a.test: no("--sums FILE for a release, or --test for one of our own machines")
    for n in ("new", "old", "assets", "rt", "bin", "tools", "kdk", "notes", "out"): setattr(a, n, os.path.abspath(getattr(a, n)))
    a.also = [os.path.abspath(d) for d in a.also]
    a.key = a.key and os.path.abspath(a.key); a.package = a.package and os.path.abspath(a.package); a.sums = a.sums and os.path.abspath(a.sums); a.tags = a.tags and os.path.abspath(a.tags)
    o = lambda n: os.path.join(a.out, n)
    a.set = o("set"); media, core = (os.path.join(a.tools, n) for n in ("anathema-media", "anathema-core"))
    # both cores: --bin's goes to users, --tools' makes the trial
    r = subprocess.run([os.path.join(REPO, "tools/m27/gui/image/no-ready-files.sh"), os.path.join(a.bin, "anathema-core"), core], stderr=subprocess.PIPE, text=True)
    if r.returncode: no(r.stderr.strip())
    # the trial below runs --tools' m27aot and would not notice
    spec = importlib.util.spec_from_file_location("check_kit", os.path.join(HERE, "check-kit.py")); check = importlib.util.module_from_spec(spec); spec.loader.exec_module(check)
    for d in (a.bin, a.tools):
        if not check.translates(open(os.path.join(d, "m27aot"), "rb").read()): no(f"{d}/m27aot can't translate on a Mac: build it with --features cranelift")
    os.makedirs(o("tmp"), exist_ok=True)

    # what a stopped run left counts only for the same input
    mark = lambda f: [f, os.path.getsize(f), os.stat(f).st_mtime_ns]
    given = {"version": a.version, "disks": [mark(d) for d in (a.new, a.old, *a.also)], "files": {n: sha(n) for d in (a.assets, a.rt, a.bin, a.tools) for r, _, f in os.walk(d) for n in sorted(os.path.join(r, x) for x in f)},
             "scripts": {n: sha(os.path.join(HERE, n)) for n in ("make-kit.py", "started-set.py", "metal-layer.py", "settings.txt", "kit-files.txt", "absent.txt")}}
    if not os.path.exists(o("input.json")): json.dump(given, open(o("input.json"), "w"), indent=0)
    elif json.load(open(o("input.json"))) != given: no(f"{a.out} was begun with other files: take an empty folder")

    start = time.time()
    def say(what): print(f"[{int(time.time() - start):5} s] {what}", flush=True)
    def step(name, make):
        """OUT/NAME, a file or folder that is there only when it is whole."""
        if not os.path.exists(o(name)):
            part = o(name + ".part")
            if os.path.isdir(part): shutil.rmtree(part)
            make(part); os.rename(part, o(name))
        return o(name)

    views = []
    try:
        names = ["new", "old", *(f"also{i}" for i in range(len(a.also)))]
        for d, n in zip((a.new, a.old, *a.also), names): views.append(View(d, o(n + ".view")))
        new, old, *also = (v.raw for v in views); number = lambda n: [int(x) for x in info[n]["system"].split(".")]

        info = {}
        for d, n in zip((new, old, *also), names):
            f = o(f"{n}.install.json")
            if not os.path.exists(f): run(f"install.json of --{n}", [media, "apfs-edit", d + "@p2", "--volume", "M27", "get", "/Library/Anathema/install.json", "--out", f], o("read.log"))
            info[n] = json.load(open(f))
        if info["new"]["system"] != a.version: (print if a.test else no)(f"the new installation calls itself {info['new']['system']}, not {a.version}: an image like that must not go out")
        for n in names[1:]:
            if number(n) >= [int(x) for x in a.version.split(".")] or number(n) > number("old"): no(f"the version before is {info['old']['system']}, --also {info[n]['system']}")
        oldest = info[min(names[1:], key=number)]["system"]
        if os.path.exists(os.path.join(a.rt, "rt.manifest")):
            c = re.search(r"^commit (\w{8})", open(os.path.join(a.rt, "rt.manifest")).read(), re.M)
            if c and c[1] != info["new"]["build"]: no(f"--rt is of {c[1]}, the installation of {info['new']['build']}")
        say(f"{info['old']['system']} ({info['old']['build']}) -> {a.version} ({info['new']['build']})")

        # minutes each, and mostly waiting for the disk: side by side
        def listing(n, disk):
            f = open(o(n + ".tsv.part"), "wb")
            return n, subprocess.Popen(["nice", "-n", "19", media, "fsmanifest", disk + "@p2", "--volume", "0"], stdout=f)
        reading = [listing(n, d) for d, n in zip((new, old, *also), names) if not os.path.exists(o(n + ".tsv"))]
        for n, p in reading:
            if p.wait(): no(f"the disk behind {n}.view could not be read")
            os.rename(o(n + ".tsv.part"), o(n + ".tsv"))
        say("the disks are read")

        def the_set(to):
            absent = [x for l in lines("absent.txt") for x in ("--absent", l)]
            run("started-set.py", ["nice", "-n", "19", sys.executable, "-I", os.path.join(HERE, "started-set.py"), "--media", media, "--old", old, o("old.tsv"), "--new", new, o("new.tsv"), "--version", a.version, "--from", oldest, *(x for d, n in zip(also, names[2:]) for x in ("--also", d, o(n + ".tsv"))), *absent, "--out", to], o("set.log"))
        step("set", the_set); recipe = json.load(open(o("set/recipe-part.json"))); say(open(o("set.log")).read().strip().splitlines()[-1])
        # before the long steps: a released version or variant left out here shows only on users' PCs
        if subprocess.run([sys.executable, "-I", os.path.join(HERE, "check-released.py"), o("set/parts.json"), "--version", a.version, *(["--tags", a.tags] if a.tags else [])]).returncode: no("the kit leaves released installations out (above)")
        step("system", lambda to: tree(a, old, o("old.tsv"), recipe, to))
    finally:
        for v in views: v.close()

    def index(to):
        run("kit-index", ["nice", "-n", "19", core, "kit-index", "--source", a.package or a.source, "--build", a.build, "--recipe", o("set/recipe-part.json"), "--out", to], o("index.log"), env={**os.environ, "TMPDIR": o("tmp")})
    step("files.txt", index)
    download = int(re.findall(r"(\d+) bytes to download", open(o("index.log")).read())[-1]) + 85_000_000
    def packed(to): os.makedirs(to); pack(a, to, download)
    step("pack", packed); say(f"the kit is packed; each Mac fetches {download / 1e6:.0f} MB")

    # the trial: with this machine's own build of the two programs, and then everything as on a Mac
    def here(to):
        shutil.copytree(o("pack/kit"), to)
        if sys.platform != "darwin":
            for n in ("anathema-core", "m27aot"): shutil.copy(os.path.join(a.tools, n), os.path.join(to, "bin", n))
    kit = step("trial-kit", here)
    def made(to):
        # what the collection comes out as is known only afterwards: once for its hash, then against it, linked again
        os.makedirs(to); h = "0" * 64
        for i in (1, 2):
            if not os.path.isdir(o("keep/kdk-cache/kdk")): shutil.copytree(a.kdk, o("keep/kdk-cache/kdk/" + os.path.basename(a.kdk)), symlinks=True)
            r, log = prepare(a, os.path.join(kit, "bin/anathema-core"), kit, o("pack/parts.json"), o("made"), o("keep"), o("system"), h, o(f"prepare{i}.log"))
            found = re.findall(r"xkc\.bin: ([0-9a-f]{64})", log)
            if i == 1 and found: h = found[-1]; continue
            if r: no(f"the kit does not make the installation's files, {o(f'prepare{i}.log')} (a program that differs: another m27aot or rt than the installation's, or a library for absent.txt):\n" + "\n".join(l[:300] for l in log.splitlines()[-6:]))
        os.rename(o("keep/boot/xkc.bin"), os.path.join(to, "xkc.bin"))
    step("collection", made)
    files = json.load(open(o("pack/parts.json")))["files"]
    want = {f["path"]: f["new"] for f in files if "new" in f}
    have = {"/" + os.path.relpath(os.path.join(d, n), o("made")): sha(os.path.join(d, n)) for d, _, names in os.walk(o("made")) for n in names}
    if have != want: no(f"{len(want)} files are in the list, {sum(have.get(q) == h for q, h in want.items())} were made")
    say(f"all {len(want)} files and the collection are made and are the installation's")

    def mac(to):
        """For a Mac: the kit with its own tools, Apple's files, and only the programs of the list."""
        at = {"/" + recipe["place"].get(q, q) for q in recipe["translate"]}
        for d in ("keep/boot",): os.makedirs(o(d), exist_ok=True)
        open(o("tmp/programs.json"), "w").write(json.dumps({"files": [f for f in files if f["path"] in at]})); open(o("tmp/try.sh"), "w").write(TRY); open(o("tmp/none"), "w").write("none\n")
        with tarfile.open(to, "w", format=tarfile.PAX_FORMAT) as t:
            for src, n in ((o("pack/kit"), "kit"), (o("keep/originals"), "keep/originals"), (o("system"), "system"), (o("tmp/programs.json"), "programs.json"), (o("tmp/try.sh"), "try.sh"), (o("tmp/none"), "keep/boot/xkc.bin")): t.add(src, n)
    step("mac.tar", mac)

    # what is signed, in one small folder: the key may be on another computer
    started = json.load(open(o("set/started.json"))); boot, before = started["boot"], started["boot_before"]
    changed = [f for f in boot if boot[f] != before[f] and f not in ("EFI/BOOT/BOOTX64.EFI", "anathema/xkernel")]
    def to_sign(to):
        os.makedirs(to)
        for f in (o("set/started.json"), o("pack/parts.json"), o("pack/kit.tar"), o("collection/xkc.bin"), o("set/boot/BOOTX64.EFI"), *(o("set/boot/" + os.path.basename(f)) for f in changed)): shutil.copy(f, to)
        shutil.copy(a.notes, os.path.join(to, "notes.txt"))
        if a.sums: shutil.copy(a.sums, os.path.join(to, "sums"))
        else:
            with open(os.path.join(to, "sums"), "w") as s:
                for d, _, names in sorted(os.walk(o("pack/kit"))):
                    for n in sorted(names): s.write(f"{sha(os.path.join(d, n))}  ./{os.path.relpath(os.path.join(d, n), o('pack/kit'))}\n")
                for f in boot: s.write(f"{sha(o('set/boot/' + os.path.basename(f)))}  {os.path.basename(f)}\n")
        args = ["--notes", "notes.txt", "--macos-version", a.macos, "--macos-build", a.build, "--started", "started.json", "--system", "parts.json", "--kit", "kit.tar", "--sums", "sums"]
        files = [f"xkc.bin={XKC}", "BOOTX64.EFI=esp:EFI/BOOT/BOOTX64.EFI:loader", *(f"{os.path.basename(f)}=esp:{f}:other" for f in changed)]
        test = "" if a.sums else 'echo "TEST: the hashes of our files were taken from the kit itself. Not for other people\'s machines."\n'
        open(os.path.join(to, "sign.sh"), "w").write(f"""#!/bin/bash
# sign.sh CHECKOUT KEY.pem OUT: signs this update with the scripts of the checkout it was made with
set -e; r=$(realpath "$1"); k=$(realpath "$2"); mkdir -p "$3"; o=$(realpath "$3"); cd "$(dirname "$0")"
bash "$r/tools/release/system-update.sh" {shlex.join(args)} {a.version} "$o" "$k" {shlex.join(files)}
{test}""")
    step("to-sign", to_sign)
    if a.key:
        if os.path.isdir(o("release")): shutil.rmtree(o("release"))
        if os.path.exists(o("release.txt")): os.remove(o("release.txt"))
        run("sign.sh", ["bash", o("to-sign/sign.sh"), REPO, a.key, o("release")], o("release.txt")); print(open(o("release.txt")).read(), end="")
    say("done. Before it goes out: OUT/mac.tar on a Mac, then docs/system-release.md, step 3")


if __name__ == "__main__": main()
