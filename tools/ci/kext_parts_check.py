#!/usr/bin/env python3
"""kext_parts_check.py DIR: did the parts of tools/ci/kext-host-tests.sh that ran together run everything?

Every part writes the file named by PARTS_LOG; DIR holds those files, in any folders. A part left out of the
matrix in ci.yml, or a list of planted faults that no part or two parts ran, ends with 1."""
import collections
import pathlib
import sys


def check(logs):
    """logs: the text of each part's file. Returns the complaints."""
    parts, lists, ran = collections.Counter(), [], collections.Counter()
    for log in logs:
        names = set()
        for line in log.splitlines():
            kind, _, name = line.partition(" ")
            if kind == "part":
                parts[name] += 1
            elif kind == "list":
                names.add(name)
            elif kind == "ran":
                ran[name] += 1
        if names:
            lists.append(names)
    bad = []
    shares = {tuple(p.split("/")) for p in parts if "/" in p}
    counts = {n for _, n in shares}
    if len(counts) != 1:
        bad.append(f"shares of the lists: {sorted(parts)}, want one count of them")
    else:
        n = int(counts.pop())
        bad += [f"no part {k}/{n}" for k in range(1, n + 1) if not parts[f"{k}/{n}"]]
    bad += [f"no part {p}" for p in ("rest", "tests") if not parts[p]]
    bad += [f"part {p} {c} times" for p, c in parts.items() if c > 1]
    if not lists:
        return bad + ["no part names the lists"]
    every = set().union(*lists)
    if any(names != every for names in lists):
        bad.append("the parts don't agree on which lists there are")
    bad += [f"no part ran: {name}" for name in sorted(every - set(ran))]
    bad += [f"ran {c} times: {name}" for name, c in sorted(ran.items()) if c > 1]
    return bad


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    files = sorted(p for p in pathlib.Path(sys.argv[1]).rglob("*") if p.is_file())
    logs = [p.read_text() for p in files]
    bad = check(logs)
    for line in bad:
        print("kext_parts_check:", line)
    if bad:
        sys.exit(1)
    ran = sum(line.startswith("ran ") for log in logs for line in log.splitlines())
    print(f"kext_parts_check: {len(files)} parts, {ran} lists of planted faults, each run once; the other tests in theirs")


if __name__ == "__main__":
    main()
