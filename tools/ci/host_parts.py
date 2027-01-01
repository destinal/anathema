#!/usr/bin/env python3
"""The updater's and the media tools' tests, which ci.yml runs in jobs of their own side by side.

run PART LOG          run that share and keep cargo's output in LOG
check DIR             DIR holds every share's LOG: red if a test of the unsplit commands ran in none
compare BEFORE AFTER  the same by name between saved outputs of cargo test (AFTER: one or more)
"""
import json, os, re, subprocess, sys
from pathlib import Path

UPDATER = ["--locked", "-p", "anathema-update", "-p", "anathema-driver"]
MEDIA = ["-p", "anathema-media"]
# the first share's test files, about half the time on GitHub's runners; the second takes all others, new ones too
FIRST = ["engine", "again", "later", "e2e"]
PARTS = ["updater-1of2", "updater-2of2", "media"]


def rest():
    meta = json.loads(subprocess.check_output(["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"]))
    names = [t["name"] for p in meta["packages"] if p["name"] in UPDATER
             for t in p["targets"] if "test" in t["kind"]]
    return sorted(set(names) - set(FIRST))


def commands(part):
    if part == "media":
        return [["cargo", "test", *MEDIA]]
    if part == "updater-1of2":
        return [["cargo", "test", *UPDATER, *(a for n in FIRST for a in ("--test", n))]]
    if part == "updater-2of2":
        # a plain `cargo test` also builds the examples and runs the doc tests; naming targets leaves both out
        return [["cargo", "test", *UPDATER, "--lib", "--bins", *(a for n in rest() for a in ("--test", n))],
                ["cargo", "test", *UPDATER, "--doc"],
                ["cargo", "build", *UPDATER, "--examples"]]
    sys.exit(f"no part {part}")


def output(command, log):
    print("+", " ".join(command), flush=True)
    with subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT) as p:
        for line in p.stdout:
            sys.stdout.buffer.write(line)
            sys.stdout.flush()
            log.write(line)
    if p.returncode:
        sys.exit(p.returncode)


def names(text, listed=False):
    """(test binary, test name) -> whether it is marked ignored, from cargo's output."""
    found, binary = {}, None
    line_of = re.compile(r"^(.+): test$" if listed else
                         r".*(?<![\w:])test (\S+(?: - .+? \(line \d+\))?)(?: - should panic| - compile(?: fail)?)? \.\.\. (ignored)?")
    for line in re.sub(r"\x1b\[[0-9;]*m", "", text).splitlines():
        if m := re.search(r"(?:^|\s)Running (.+?) \(\S*?([\w]+)-[0-9a-f]{16}(?:\.exe)?\)", line):
            binary = f"{m[1]} {m[2]}".replace("\\", "/")
        elif m := re.search(r"(?:^|\s)Doc-tests (\S+)$", line):
            binary = f"doc {m[1]}"
        elif m := line_of.match(line):
            found[binary, m[1]] = not listed and bool(m[2])
    return found


def verdict(before, after):
    bad = [f"ran in no part: {b}: {n}" for b, n in sorted(before.keys() - after.keys())]
    bad += [f"ignored {'now' if after[k] else 'before only'}: {k[0]}: {k[1]}"
            for k in sorted(before.keys() & after.keys()) if before[k] != after[k]]
    for line in bad:
        print(line)
    for b, n in sorted(after.keys() - before.keys()):
        print(f"only after: {b}: {n}")
    print(f"tests before {len(before)}, after {len(after)}, ignored {sum(after.values())}: {'FAILED' if bad or not before else 'ok'}")
    sys.exit(1 if bad or not before else 0)


def listed(args):
    def ask(*extra):
        command = ["cargo", "test", *args, "--", "--list", *extra]
        print("+", " ".join(command), flush=True)
        p = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, check=False)
        if p.returncode:
            sys.stdout.buffer.write(p.stdout)
            sys.exit(p.returncode)
        return names(p.stdout.decode(errors="replace"), listed=True)

    everything, ignored = ask(), ask("--ignored")
    return {k: k in ignored for k in everything}


def main(argv):
    if len(argv) == 3 and argv[0] == "run":
        with open(argv[2], "wb") as log:
            for command in commands(argv[1]):
                output(command, log)
    elif len(argv) == 2 and argv[0] == "check":
        after = {}
        for part in PARTS:
            log = Path(argv[1]) / f"{part}.log"
            if not log.is_file():
                sys.exit(f"no log of part {part}")
            ran = names(log.read_text(errors="replace"))
            print(f"{part}: {len(ran)} tests")
            after.update(ran)
        verdict(listed(UPDATER) | listed(MEDIA), after)
    elif len(argv) >= 3 and argv[0] == "compare":
        before, *after = [names(Path(f).read_text(errors="replace")) for f in argv[1:]]
        verdict(before, {k: v for one in after for k, v in one.items()})
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main(sys.argv[1:])
