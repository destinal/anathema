#!/usr/bin/env python3
"""check-released.py PARTS.json --version V [--tags FILE] [--released FILE]: every released version that V replaces,
installed with and without a supported Wi-Fi card, must be taken by this kit. The update refuses a file whose hash it
does not know, so a version or variant left out of the kit only shows on users' PCs."""
import argparse, json, os, re, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
# The installer puts different files in only by this: whether the PC has a supported Wi-Fi card (its collection parts).
# Graphics, processor, sound, laptop, keyboard, region, language and account change none of the files the update checks.
# A new such choice gets a variant here and its rows in released.tsv.
VARIANTS = ("wifi", "no-wifi")


def number(v):
    return tuple(int(x) for x in v.split("."))


def problems(files, rows, tags, version):
    """files: parts.json's files; rows: released.tsv's; tags: the tag names of the repository."""
    had = {e["path"]: set(e["old"]) | {e.get("new")} for e in files if e["old"]}
    listed = {r[0] for r in rows}
    released = {m[1] for m in (re.fullmatch(r"installer-v(\d+\.\d+\.\d+)", t) for t in tags) if m}
    floor = min(map(number, listed))
    due = sorted((v for v in listed | released if floor <= number(v) < number(version)), key=number)
    bad = []
    for v in due:
        for variant in VARIANTS:
            mine = [r for r in rows if r[0] == v and r[1] == variant]
            if not mine:
                bad.append(f"{v} ({variant}): no rows in released.tsv")
            for _, _, path, sha in mine:
                if path not in had:
                    bad.append(f"{v} ({variant}): the kit does not check {path}")
                elif sha not in had[path]:
                    bad.append(f"{v} ({variant}): {path} {sha[:8]} is not among the old files: give an installation of it with --also")
    return bad


def main():
    p = argparse.ArgumentParser()
    p.add_argument("parts"); p.add_argument("--version", required=True); p.add_argument("--tags")
    p.add_argument("--released", default=os.path.join(HERE, "released.tsv"))
    a = p.parse_args()
    rows = [l.split("\t") for l in open(a.released).read().splitlines() if l and not l.startswith("#")]
    if a.tags:
        tags = open(a.tags).read().split()
    else:
        r = subprocess.run(["git", "-C", HERE, "tag", "--list", "installer-v*"], capture_output=True, text=True)
        tags = r.stdout.split()
        if r.returncode or not tags:
            sys.exit("check-released: no release tags here: give --tags FILE (git tag --list 'installer-v*')")
    bad = problems(json.load(open(a.parts))["files"], rows, tags, a.version)
    if bad:
        sys.exit("check-released: released installations this kit would refuse:\n  " + "\n  ".join(bad))
    print("check-released: every released version and variant is taken")


if __name__ == "__main__":
    main()
