#!/usr/bin/python3 -I
"""Compares versions in the output of count.sh (instructions) or guest.sh (nanoseconds): "version round case number checksum".

  report.py FILE... --base OLD --new NEW [--native native] [--same SAME] [--limit 5] [--all]

For every case: the median over the rounds, NEW against OLD as the median of the per-round ratios (what slows the computer for a round slows both), and
the spread of those ratios (half the middle 50%). SAME is OLD a second time under another name: its worst ratio is the noise of this very run. A case fails
if it is slower by more than --limit percent AND by more than three spreads. Exit 1 if any failed, 2 if a test crashed or two versions computed different things.
"""
import argparse, collections, statistics as st, sys
ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
ap.add_argument("files", nargs="+"); ap.add_argument("--base", required=True); ap.add_argument("--new", required=True, action="append")
ap.add_argument("--native", default="native"); ap.add_argument("--same"); ap.add_argument("--limit", type=float, default=5); ap.add_argument("--all", action="store_true")
a = ap.parse_args()
t, sums, broken = collections.defaultdict(dict), collections.defaultdict(lambda: collections.defaultdict(set)), []
for i, f in enumerate(a.files):
    for l in open(f):
        w = l.split()
        if len(w) != 5 or not w[1].isdigit(): continue
        if w[2].endswith("FAILED"): broken.append(" ".join(w[:3])); continue
        t[w[2], w[0]][i, w[1]] = float(w[3]); sums[w[2]][w[0]].add(w[4])
cases = list(dict.fromkeys(c for c, _ in t))
def ratio(c, x, y):   # percent x is slower than y, and how far the rounds scatter
    r = sorted(100 * (t[c, x][k] / t[c, y][k] - 1) for k in t[c, x].keys() & t[c, y].keys() if t[c, y][k] > 0)
    if len(r) < 3: return float("nan"), float("nan")
    q = st.quantiles(r, n=4)
    return st.median(r), (q[2] - q[0]) / 2
med = lambda c, v: st.median(t[c, v].values()) if t.get((c, v)) else float("nan")
bad = []
cols = [a.same] * bool(a.same) + a.new
print(f"{'per operation':22}{a.native:>10}{a.base:>10}{'x native':>9}" + "".join(f"{v + ' vs ' + a.base:>24}" for v in cols))
for c in cases:
    line = f"{c:22}{med(c, a.native):10.1f}{med(c, a.base):10.1f}{med(c, a.base) / med(c, a.native):8.1f}x"
    for v in cols:
        r, s = ratio(c, v, a.base); slow = v in a.new and r > a.limit and r > 3 * s
        line += f"{r:+13.1f}% +-{s:4.1f}{' SLOW' if slow else '     '}"
        if slow: bad.append(c)
    d = {frozenset(sums[c][v]) for v in [a.base] + cols}
    if len(d) > 1: broken.append(f"{c}: different checksums"); line += "  DIFFERENT RESULT"
    print(line)
for v in cols:
    r = [x for x in (ratio(c, v, a.base)[0] for c in cases) if x == x]
    if r: print(f"{v}: all cases together {100 * (st.geometric_mean([1 + x / 100 for x in r]) - 1):+.1f}%, worst {max(r):+.1f}%, best {min(r):+.1f}%")
for b in dict.fromkeys(broken): print("BROKEN", b)
print("slower than the limit:", ", ".join(dict.fromkeys(bad)) or "none")
if not any(ratio(c, v, a.base)[0] == ratio(c, v, a.base)[0] for v in a.new for c in cases): sys.exit("nothing to compare: three rounds of both versions are needed")
sys.exit(2 if broken else 1 if bad else 0)
