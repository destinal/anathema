#!/usr/bin/env python3
"""Turns event streams recorded from real `anathema-core` runs into the fake core's recordings.

    make-recordings.py FETCH.events BUILD.events

Input lines are "<unix time> <stdout line>" as written by `anathema-core ... | ts`-style capture. The output
(this folder's *.rec, "<seconds since start>\\t<line>") is what src/bin/anathema-fake-core.rs replays.

What is changed on the way, and why:
  - Apple's licence text is replaced by a placeholder: the real text is Apple's and is shown only when it comes
    from Apple on the user's PC.
  - Paths of the recording machine are replaced by /work/...
  - The translation stage of the recorded build reused earlier results (7 programs). It is replaced by a
    synthetic run of 1,072 programs with the shape of a real one: many small programs, a few very large ones.
"""
import json
import random
import re
import sys

PLACEHOLDER = """SOFTWARE LICENCE AGREEMENT (PLACEHOLDER)

This is stand-in text shown by the installer's fake core, for design work and automated tests. It is not Apple's licence.

On a real installation this window shows the software licence agreement for macOS 27.3 exactly as Apple's servers deliver it, in full, and nothing is downloaded or changed on the PC until you agree to it.

1. General. The real agreement begins by saying what the software is and who licenses it to you. It is several thousand words long, so this window scrolls.

2. Permitted uses and restrictions. This paragraph is here to give the window enough text to scroll through. Lorem ipsum is avoided on purpose: a reader skimming a screenshot should understand what they are looking at.

3. Transfer. The quick brown fox jumps over the lazy dog. Sphinx of black quartz, judge my vow. Pack my box with five dozen liquor jugs.

4. Consent to use of data. The real text explains what diagnostic and usage data the software may collect.

5. Services and third party materials. More stand-in text follows so that the scroll bar has something to do.

6. Termination. This licence is effective until terminated.

7. Disclaimer of warranties. In the real agreement this section is set in capital letters.

8. Limitation of liability. Also in capital letters in the real agreement.

9. Export control. You may not use or otherwise export or re-export the software except as authorised by law.

10. Controlling law and severability. The end of the placeholder is near.

11. Complete agreement; governing language. This is the last paragraph of the placeholder text. If you can read this, scrolling works.
"""


def clean(line):
    line = re.sub(r"/home/[^/\s\"]+/[^\s\"]*/(cache\w*|out|e2e)", r"/work/\1", line)
    line = re.sub(r"/home/[^/\s\"]+", "/work", line)
    return line


def read(path):
    rows = []
    for raw in open(path, errors="replace"):
        raw = raw.rstrip("\n")
        m = re.match(r"^(\d+\.\d+) (.*)$", raw)
        if not m or m.group(2).startswith("exit "):
            continue
        rows.append((float(m.group(1)), clean(m.group(2))))
    t0 = rows[0][0]
    return [(t - t0, line) for t, line in rows]


def event(line):
    try:
        return json.loads(line)
    except ValueError:
        return {}


def write(name, rows):
    with open(name, "w") as f:
        for t, line in rows:
            f.write(f"{t:.3f}\t{line}\n")
    print(f"{name}: {len(rows)} lines, {rows[-1][0]:.0f} s")


def fetch(path):
    rows = read(path)
    preview, full = [], []
    for t, line in rows:
        e = event(line)
        if e.get("event") == "license":
            import hashlib
            e["text"] = PLACEHOLDER
            e["sha256"] = hashlib.sha256(PLACEHOLDER.encode()).hexdigest()
            line = json.dumps(e, separators=(",", ":"))
            preview.append((t, line))
            full.append((t, line))
            continue
        if not full or event(full[-1][1]).get("event") != "license" or preview is None:
            pass
        (full).append((t, line))
        if all(event(l).get("event") != "license" for _, l in preview):
            preview.append((t, line))
    write("fetch-preview.rec", preview)
    write("fetch.rec", full)


def synthetic_aot(t_start, seconds=620.0, total=1072):
    """Completion times for `total` programs over `seconds` on 8 threads: sizes are log-normal, the three
    largest take minutes each (as the dyld-heavy ones do), and work is handed out largest first."""
    rnd = random.Random(27)
    sizes = sorted((rnd.lognormvariate(0, 1.4) for _ in range(total)), reverse=True)
    sizes[0], sizes[1], sizes[2] = sizes[0] * 6, sizes[1] * 4, sizes[2] * 3
    workers = [0.0] * 8
    ends = []
    for s in sizes:
        i = min(range(8), key=lambda k: workers[k])
        workers[i] += s
        ends.append(workers[i])
    scale = seconds / max(ends)
    ends = sorted(e * scale for e in ends)
    rows = [(t_start + 2.8, json.dumps({"event": "log", "level": "info", "text": f"{total} binaries to recompile"}, separators=(",", ":")))]
    last = -1.0
    for n, e in enumerate(ends, 1):
        if e - last >= 0.5 or n == total:
            rows.append((t_start + 3.0 + e, json.dumps({"done": n, "event": "progress", "total": total, "unit": "binaries"}, separators=(",", ":"))))
            last = e
    end = t_start + 3.0 + seconds
    rows.append((end, json.dumps({"event": "log", "level": "info", "text": f"{total} recompiled, 0 left out"}, separators=(",", ":"))))
    return rows, end + 0.3


def build(path):
    rows = read(path)
    out, shift, skipping = [], 0.0, False
    for t, line in rows:
        e = event(line)
        if e.get("event") == "step":
            if e["id"] == "aot":
                out.append((t + shift, line))
                aot, end = synthetic_aot(t + shift)
                out += aot
                skipping = True
                continue
            if skipping:
                skipping = False
                shift = end - t
        if skipping:
            if "importcheck" in line:
                pass
            continue
        out.append((t + shift, line))
    write("build.rec", out)


fetch(sys.argv[1])
build(sys.argv[2])
