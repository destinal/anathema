#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
# refdiff.py REFERENCE OURS [-v] [NAMEPART...]: compares two outputs of harness/mtlref (Apple's Metal, our layer) with the
# tolerance each line carries (REFERENCE: tests/ref/mtlref.txt.gz, from an M5 Pro) and prints one line per difference. Exit
# status 1 when there are any. Plain Python: it also runs on the Mac.
import gzip, math, struct, sys

def load(p):
    d, crash = {}, []
    for l in (gzip.open if p.endswith(".gz") else open)(p, "rt", errors="replace"):
        l = l.rstrip("\n")
        if l.startswith(("CRASH", "HANG")):
            crash.append(l)
        elif l.count("|") >= 2 and l[0] != "#":
            n, t, v = l.split("|", 2)
            d[n] = (t, v)
    return d, crash

PLAIN = {"f32": "f", "f16": "e", "u8": "B", "u16": "H", "u32": "I", "i8": "b", "i16": "h"}
FIELDS = {"p565": ("H", (5, 6, 5)), "p5551": ("H", (1, 5, 5, 5)), "p1555": ("H", (5, 5, 5, 1)), "p4444": ("H", (4, 4, 4, 4)),
          "p10": ("I", (10, 10, 10, 2)), "p11": ("I", (11, 11, 10)), "p9e5": ("I", (9, 9, 9, 5))}

def values(kind, h):
    b = bytes.fromhex(h)
    code, fields = (PLAIN[kind], None) if kind in PLAIN else FIELDS[kind]
    v = struct.unpack("<%d%s" % (len(b) // struct.calcsize(code), code), b)
    if not fields:
        return v
    out = []
    for x in v:
        for n in fields:
            out.append(x & ((1 << n) - 1))
            x >>= n
    return out

def same(a, b, tol, rel):
    return a == b or (a != a and b != b) or abs(a - b) <= tol + rel * abs(a)

args = [a for a in sys.argv[1:] if a != "-v"]
(ref, rc), (our, oc) = load(args[0]), load(args[1])
want = args[2:]
picked = lambda n: not want or any(n.startswith(w) for w in want)
bad = good = 0
for l in rc: print("reference:", l)
for l in oc: print("ours:", l); bad += 1
for n, (t, v) in ref.items():
    if not picked(n): continue
    if n not in our:
        bad += 1; print("MISSING  %s%s" % (n, " (refused by the reference too)" if t == "refused" else "")); continue
    t2, v2 = our[n]
    if v == "not asked":
        continue
    if t == "refused" or t2 == "refused":
        if t == t2: good += 1
        else: bad += 1; print("REFUSED  %s by %s: %s" % (n, "ours" if t2 == "refused" else "the reference", (v2 if t2 == "refused" else v)[:200]))
        continue
    p = t.split(":")
    a, b = values(p[0], v), values(p[0], v2)
    tol, rel = float(p[1]) if len(p) > 1 else 0, float(p[2]) if len(p) > 2 else 0
    if len(a) != len(b): bad += 1; print("LENGTH   %s" % n); continue
    w = [i for i in range(len(a)) if not same(a[i], b[i], tol, rel)]
    if not w: good += 1; continue
    bad += 1
    i = max(w, key=lambda i: abs(a[i] - b[i]) if math.isfinite(a[i] - b[i]) else math.inf)
    print("DIFFERS  %-38s %4d of %4d, first [%d] %.6g want %.6g; worst [%d] %.6g want %.6g" % (n, len(w), len(a), w[0], b[w[0]], a[w[0]], i, b[i], a[i]))
    if "-v" in sys.argv:
        print("   want", " ".join("%.5g" % x for x in a[:64])); print("   ours", " ".join("%.5g" % x for x in b[:64]))
for n in our:
    if n not in ref and our[n][0] != "refused" and picked(n): bad += 1; print("REFUSED  %s by the reference" % n)
print("%d the same, %d different" % (good, bad))
sys.exit(bad > 0)
