#!/usr/bin/env python3
"""make-kit.py --set DIR --bin DIR --rt DIR --assets DIR --index FILES.txt --source URL --download BYTES [--spare BYTES]
             [--minutes N] --out OUT

OUT/kit.tar and OUT/parts.json for system-update.sh --system --kit, from what started-set.py wrote into --set. Nothing
about the system comes from anywhere else: the list of files, our changes, the list of programs and our own files are
those of the installation that started.

  --bin     anathema-core of this branch and m27aot, both for macOS on Intel. m27aot and --rt have to be built from the
            tree the installation was made with, or no program gets the hash that is in the list
  --assets  the kexts that installation was linked with (the installer's assets folder)
  --index   `anathema-core kit-index --source PACKAGE --build B --recipe recipe-part.json --out FILES.txt`"""
import argparse, json, os, shutil, subprocess, sys, tarfile

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.join(HERE, "../..")


def main():
    p = argparse.ArgumentParser()
    for n in ("set", "bin", "rt", "assets", "index", "source", "out"): p.add_argument("--" + n, required=True)
    p.add_argument("--download", type=int, required=True); p.add_argument("--spare", type=int, default=7 << 29); p.add_argument("--minutes", type=int)
    a = p.parse_args()
    kit = os.path.join(a.out, "kit")
    if os.path.exists(kit): sys.exit(f"make-kit.py: {kit} is there already")
    for d in ("bin", "files"): os.makedirs(os.path.join(kit, d))
    allowed = dict(l.rstrip("\n").split("\t") for l in open(os.path.join(HERE, "kit-files.txt"), encoding="utf-8") if "\t" in l and not l.startswith("#"))
    for n in ("anathema-core", "m27aot"): shutil.copy(os.path.join(a.bin, n), os.path.join(kit, "bin", n)); os.chmod(os.path.join(kit, "bin", n), 0o755)
    os.makedirs(os.path.join(kit, "rt"))
    for n in sorted(os.listdir(a.rt)): shutil.copy(os.path.join(a.rt, n), os.path.join(kit, "rt", n))
    kexts = {l.split("/")[1] for l in allowed if l.startswith("assets/")}
    for n in sorted(os.listdir(a.assets)):
        if n in kexts: shutil.copytree(os.path.join(a.assets, n), os.path.join(kit, "assets", n))
        elif n.endswith(".kext"): sys.exit(f"make-kit.py: {n} is not in kit-files.txt")
    shutil.copy(a.index, os.path.join(kit, "files.txt"))
    shutil.copy(os.path.join(a.set, "trustcache.bin"), kit)
    for q in open(os.path.join(a.set, "own.txt"), encoding="utf-8").read().splitlines():
        to = os.path.join(kit, "files" + q); os.makedirs(os.path.dirname(to), exist_ok=True)
        shutil.copy(os.path.join(REPO, allowed["files" + q].removeprefix("repo ")), to)
    r = {"format": 1, "source": a.source, "spare": a.spare, "download": a.download, **json.load(open(os.path.join(a.set, "recipe-part.json")))}
    if a.minutes: r["minutes"] = a.minutes
    json.dump(r, open(os.path.join(kit, "recipe.json"), "w"))
    shutil.copy(os.path.join(a.set, "parts.json"), a.out)
    if os.path.isdir(os.path.join(a.assets, "AnathemaMetal.bundle")):
        subprocess.run([sys.executable, "-I", os.path.join(HERE, "metal-layer.py"), a.assets, kit, os.path.join(a.out, "parts.json")], check=True)
    with tarfile.open(os.path.join(a.out, "kit.tar"), "w", format=tarfile.USTAR_FORMAT) as t:
        def plain(e): e.uid = e.gid = 0; e.uname = e.gname = ""; e.mtime = 0; return e
        t.add(kit, ".", filter=plain)
    print(f"{len(r['translate'])} programs to translate, {sum(len(d[2]) for d in os.walk(kit))} files, {os.path.getsize(os.path.join(a.out, 'kit.tar'))} bytes")


if __name__ == "__main__": main()
