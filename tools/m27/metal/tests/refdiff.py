#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
# refdiff.py REFERENCE OURS [-v] [NAMEPART...]: compares two outputs of harness/mtlref (Apple's Metal, our layer) with the
# tolerance each line carries (REFERENCE: tests/ref/mtlref.txt.gz, from an M5 Pro) and prints one line per difference. Exit status 1 when there are any.
import gzip, sys
import numpy as np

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

def small(bits, m):  # 10/11-bit unsigned floats
    e, f = bits >> m, bits & ((1 << m) - 1)
    return np.where(e == 0, f / 2.0 ** (14 + m), np.where(e == 31, np.inf, 2.0 ** (e.astype(float) - 15) * (1 + f / 2.0 ** m)))

def values(t, h):
    b = bytes.fromhex(h)
    k = t.split(":")[0]
    if k in ("f32", "f16", "u8", "u16", "u32", "i8", "i16"):
        return np.frombuffer(b, {"f32": "<f4", "f16": "<f2", "u8": "u1", "u16": "<u2", "u32": "<u4", "i8": "i1", "i16": "<i2"}[k]).astype(float)
    if k == "p565":
        a = np.frombuffer(b, "<u2").astype(int); f = [(0, 5), (5, 6), (11, 5)]
    elif k in ("p5551", "p1555"):
        a = np.frombuffer(b, "<u2").astype(int); f = [(0, 1), (1, 5), (6, 5), (11, 5)] if k == "p5551" else [(0, 5), (5, 5), (10, 5), (15, 1)]
    elif k == "p4444":
        a = np.frombuffer(b, "<u2").astype(int); f = [(0, 4), (4, 4), (8, 4), (12, 4)]
    elif k == "p10":
        a = np.frombuffer(b, "<u4").astype(int); f = [(0, 10), (10, 10), (20, 10), (30, 2)]
    elif k in ("p11", "p9e5"):
        a = np.frombuffer(b, "<u4").astype(int); f = [(0, 11), (11, 11), (22, 10)] if k == "p11" else [(0, 9), (9, 9), (18, 9), (27, 5)]
    return np.stack([(a >> s) & ((1 << n) - 1) for s, n in f], 1).reshape(-1).astype(float)

args = [a for a in sys.argv[1:] if a != "-v"]
(ref, rc), (our, oc) = load(args[0]), load(args[1])
want = args[2:]
bad = same = 0
for l in rc: print("reference:", l)
for l in oc: print("ours:", l); bad += 1
for n, (t, v) in ref.items():
    if want and not any(n.startswith(w) for w in want): continue
    if n not in our:
        bad += 1; print("MISSING  %s%s" % (n, " (refused by the reference too)" if t == "refused" else "")); continue
    t2, v2 = our[n]
    if t == "refused" or t2 == "refused":
        if t == t2: same += 1
        else: bad += 1; print("REFUSED  %s by %s: %s" % (n, "ours" if t2 == "refused" else "the reference", (v2 if t2 == "refused" else v)[:200]))
        continue
    a, b = values(t, v), values(t, v2)
    p = t.split(":")
    tol, rel = float(p[1]) if len(p) > 1 else 0, float(p[2]) if len(p) > 2 else 0
    if len(a) != len(b): bad += 1; print("LENGTH   %s" % n); continue
    with np.errstate(all="ignore"):
        ok = (a == b) | (np.isnan(a) & np.isnan(b)) | (np.abs(a - b) <= tol + rel * np.abs(a))
    if ok.all(): same += 1; continue
    bad += 1
    w = np.flatnonzero(~ok)
    i = w[np.nanargmax(np.nan_to_num(np.abs(a[w] - b[w]), nan=1e30, posinf=1e30))]
    print("DIFFERS  %-38s %4d of %4d, first [%d] %.6g want %.6g; worst [%d] %.6g want %.6g" % (n, len(w), len(a), w[0], b[w[0]], a[w[0]], i, b[i], a[i]))
    if "-v" in sys.argv:
        print("   want", " ".join("%.5g" % x for x in a[:64])); print("   ours", " ".join("%.5g" % x for x in b[:64]))
for n in our:
    if n not in ref and our[n][0] != "refused" and (not want or any(n.startswith(w) for w in want)): bad += 1; print("REFUSED  %s by the reference" % n)
print("%d the same, %d different" % (same, bad))
sys.exit(bad > 0)
