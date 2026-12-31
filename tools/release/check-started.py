#!/usr/bin/env python3
"""check-started.py STARTED.json PARTS.json KC [PATH-ON-THE-BOOT-PARTITION=FILE ...]: is a release what one installation
started with? STARTED.json is from started-set.py. Anything another, missing or too much stops system-update.sh: a mixed set
passes every check of single files and still doesn't start."""
import importlib.util, json, os, sys

spec = importlib.util.spec_from_file_location("started_set", os.path.join(os.path.dirname(os.path.abspath(__file__)), "started-set.py"))
S = importlib.util.module_from_spec(spec); spec.loader.exec_module(S)


def main(started, parts, kc, *brought):
    s, p = json.load(open(started)), json.load(open(parts))
    wrong = []
    have = {}
    for b in brought:
        path, _, file = b.partition("=")
        name = next((f for f in S.BOOT if f.lower() == path.lower()), None)
        if name: have[name] = S.sha(open(file, "rb").read())
        elif path.lower() != S.KC: wrong.append(f"{path} is no boot file the installation started with")
    for f in S.BOOT:
        if f in have and have[f] != s["boot"][f]: wrong.append(f"{f} is not the installation's")
        elif f not in have and s["boot"][f] != s["boot_before"][f]: wrong.append(f"{f} is missing: the installation's is another one than the version before has")
    if p.get("boot") != s["boot"]: wrong.append(f"{parts} does not name the installation's boot files")
    if p.get("settings", []) != s.get("settings", []): wrong.append(f"{parts} does not have the installation's settings")
    for k, (_, on) in S.ASIDE.items():
        if any(p.get(n) != s.get("aside", {}).get(n) for n in (k, k + S.EMPTY)): wrong.append(f"{parts} does not say the same about {on} as the installation")
    wrong += S.layer_wrong(s, (p.get("layer") or {}).get("files", []))
    bare, programs = S.collection(open(kc, "rb").read())
    if bare != s["collection"]: wrong.append("the kext collection is not the installation's")
    lost = set(s["programs"]) - set(programs)
    if lost: wrong.append(f"the list in the kext collection lacks {len(lost)} programs of the installation")
    listed = {f["path"]: [f.get("new"), f.get("mode", 0), f.get("own", False), f.get("was")] for f in p["files"]}
    for q in sorted(set(listed) | set(s["files"])):
        if q not in s["files"]: wrong.append(f"{q} is in the list and is no change of the installation")
        elif q not in listed: wrong.append(f"{q} is another one in the installation and not in the list")
        elif listed[q][0] == s["files"][q][0]:
            if listed[q][2] != s["files"][q][2]: wrong.append(f"{q}: is it on the list of system programs? The installation says something else")
            if listed[q][1] != s["files"][q][1]: wrong.append(f"{q} has mode {listed[q][1]:o} in the list and {s['files'][q][1]:o} in the installation")
            if listed[q][3:] != s["files"][q][3:]: wrong.append(f"{q}: the list has it come from {listed[q][3]}, the installation says something else")
        else: wrong.append(f"{q} is not the installation's")
    if wrong: sys.exit("system-update.sh: this set never started together:\n  " + "\n  ".join(wrong[:20]) + (f"\n  and {len(wrong) - 20} more" if len(wrong) > 20 else ""))


if __name__ == "__main__": main(*sys.argv[1:])
