#!/usr/bin/python3 -I
"""What changed between two runs of fulltrans.py: compare.py RUN_A RUN_B [--exports FILE] [--list] [--only TEXT]

Programs that newly fail or trap first, then what else is worse or better, then the changed programs by cause. --exports: names
the target's libraries export, one per line (strong imports not among them are reported as missing). --list names every
changed program with its first changed functions; look at one with show.sh.
Exit code 1 when something is worse: a new failure, trap or missing import."""
import argparse, collections, json, struct, sys, zlib
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from fulltrans import flat


def load(run):
    return {r["rel"]: r for r in map(json.loads, open(run / "results.jsonl"))}


def funcs(run, rel):
    n = flat(rel)
    if len(n) > 200:
        import hashlib
        n = n[:150] + "-" + hashlib.sha1(rel.encode()).hexdigest()[:12]
    b = zlib.decompress((run / "funcs" / n).read_bytes())
    return {a: (s, h) for a, s, h in struct.iter_unpack("<QI8s", b)}


def delta(x, y):
    """{key: (before, after)} where two count tables differ"""
    x, y = x or {}, y or {}
    return {k: (x.get(k, 0), y.get(k, 0)) for k in sorted(x.keys() | y.keys()) if x.get(k, 0) != y.get(k, 0)}


def causes(a, b, d):
    """names for what changed in a program; d gets the numbers"""
    out = set()
    ba, bb = a["bridge_hashes"], b["bridge_hashes"]
    for k in ba.keys() | bb.keys():
        if ba.get(k) != bb.get(k):
            what = "new" if k not in ba else "gone" if k not in bb else "changed"
            out.add(f"bridge {what}: {k}")
    ta, tb = set(a["typed"]), set(b["typed"])
    if tb - ta:
        out.add("methods or blocks now entered by signature")
        d["typed_new"] = sorted(tb - ta)
    if ta - tb:
        out.add("methods or blocks no longer entered by signature")
        d["typed_gone"] = sorted(ta - tb)
    for k, (x, y) in delta(a["runtime_calls"], b["runtime_calls"]).items():
        out.add(f"calls to {k.lstrip('_')}: {'more' if y > x else 'fewer'}")
        d.setdefault("calls", {})[k] = (x, y)
    if a["lift_hash"] != b["lift_hash"] or a["c_text_hash"] != b["c_text_hash"]:
        out.add("lifted code")
    for k in a["parts"].keys() | b["parts"].keys():
        # the function table and the entry stubs name every function: they follow it
        if a["parts"].get(k) != b["parts"].get(k) and not (k == "entries by signature" and ta != tb):
            out.add(f"table: {k}")
    return out


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("a", type=Path)
    ap.add_argument("b", type=Path)
    ap.add_argument("--exports")
    ap.add_argument("--list", action="store_true")
    ap.add_argument("--only", default="")
    o = ap.parse_args()
    A, B = load(o.a), load(o.b)
    ok = lambda r: r["exit"] == 0 and "inspect_error" not in r
    both = [r for r in sorted(A.keys() & B.keys()) if o.only in r]
    bad = 0

    def section(title, rows, worse=False):
        nonlocal bad
        if rows:
            bad |= worse
            print(f"\n{title}: {len(rows)}")
            for r in rows if o.list else rows[:25]:
                print("  " + r)
            if len(rows) > 25 and not o.list:
                print(f"  ... {len(rows) - 25} more (--list)")

    for n, run, R in (("A", o.a, A), ("B", o.b, B)):
        g = [r for r in R.values() if ok(r)]
        s = lambda k: sum(r[k] or 0 for r in g)
        print(f"{n} {run.name}: {len(R)} programs, {len(R) - len(g)} failed, {sum(1 for r in g if r['traps'] or r['unsupported'])} with traps ({s('traps')} sites), "
              f"{s('indirect_sites')} indirect sites, {s('resolved_indirect')} resolved, {sum(len(r['warnings']) for r in g)} warnings, "
              f"{s('functions')} functions, {s('code_bytes') / 1e6:.1f} MB code, {s('cpu') / 60:.0f} CPU min, peak {max((r['peak_mb'] for r in g), default=0)} MB")
    if A.keys() ^ B.keys():
        print(f"only in one run: {len(A.keys() - B.keys())} in A, {len(B.keys() - A.keys())} in B")
    ra, rb = (json.load(open(r / "run.json"))["rt"] for r in (o.a, o.b))
    print("runtime objects that differ: " + (", ".join(k for k in sorted(ra.keys() | rb.keys()) if ra.get(k) != rb.get(k)) or "none"))

    err = lambda r: r.get("inspect_error") or r.get("message") or "?"
    section("NEW FAILURES", [f"{r}: {err(B[r])[:200]}" for r in both if ok(A[r]) and not ok(B[r])], True)
    section("fixed failures", [f"{r}: was {err(A[r])[:160]}" for r in both if not ok(A[r]) and ok(B[r])])
    section("fail in both", [f"{r}: {err(B[r])[:160]}" for r in both if not ok(A[r]) and not ok(B[r])])
    both = [r for r in both if ok(A[r]) and ok(B[r])]
    traps = {r: delta(A[r]["unsupported"], B[r]["unsupported"]) for r in both}
    up = lambda d: any(y > x for x, y in d.values())
    section("NEW TRAPS (instruction: before, after)", [f"{r}: {d}" for r, d in traps.items() if up(d)], True)
    section("fewer traps", [f"{r}: {d}" for r, d in traps.items() if d and not up(d)])
    for key, less_is_good in (("resolved_indirect", False), ("indirect_sites", True)):
        rows = [(r, A[r][key] or 0, B[r][key] or 0) for r in both]
        for t, f in (("worse", lambda x, y: (y > x) == less_is_good and x != y), ("better", lambda x, y: (y > x) != less_is_good and x != y)):
            section(f"{key} {t}", [f"{r}: {x} -> {y}" for r, x, y in rows if f(x, y)])
    section("new warnings", [f"{r}: {w[:220]}" for r in both for w in sorted(set(B[r]["warnings"]) - set(A[r]["warnings"]))])
    section("warnings gone", [f"{r}: {w[:220]}" for r in both for w in sorted(set(A[r]["warnings"]) - set(B[r]["warnings"]))])
    imp = {r: (set(A[r]["imports"] or []), set(B[r]["imports"] or [])) for r in both}
    new = collections.Counter(n for x, y in imp.values() for n in y - x)
    section("imports added (programs)", [f"{n}: {k}" for n, k in new.most_common()])
    section("imports gone (programs)", [f"{n}: {k}" for n, k in collections.Counter(n for x, y in imp.values() for n in x - y).most_common()])
    if o.exports:
        want = set().union(*(x | y for x, y in imp.values()))
        have = want & {l.rstrip("\n") for l in open(o.exports, errors="replace") if l.rstrip("\n") in want}
        miss = lambda k: {r: v[k] - have for r, v in imp.items()}
        ma, mb = miss(0), miss(1)
        print(f"\nstrong imports no library exports: A {sum(map(len, ma.values()))}, B {sum(map(len, mb.values()))}")
        section("NEW MISSING IMPORTS", [f"{r}: {sorted(mb[r] - ma[r])}" for r in both if mb[r] - ma[r]], True)

    # changed programs by cause
    by, combos, rows = collections.defaultdict(list), collections.Counter(), []
    for r in both:
        d = {}
        c = causes(A[r], B[r], d)
        if not c:
            continue
        if "lifted code" in c:
            fa, fb = funcs(o.a, r), funcs(o.b, r)
            ch = sorted(k for k in fa.keys() & fb.keys() if fa[k] != fb[k])
            d["functions"] = (len(ch), len(fb.keys() - fa.keys()), len(fa.keys() - fb.keys()), len(fb))
            d["first"] = [f"{k:x}" for k in ch[:8]]
        for k in c:
            by[k].append(r)
        combos[tuple(sorted(c))] += 1
        rows.append((r, d, sorted(c), B[r]["code_bytes"] - A[r]["code_bytes"]))
    print(f"\nCHANGED: {len(rows)} of {len(both)} programs; {sum(1 for x in rows if 'lifted code' in x[2])} in lifted code "
          f"({sum(x[1].get('functions', (0,))[0] for x in rows)} functions), code size {sum(x[3] for x in rows):+d} bytes")
    section("causes (programs)", [f"{len(v):5} {k}   e.g. {', '.join(x.rsplit('/', 1)[-1] for x in v[:4])}" for k, v in sorted(by.items(), key=lambda t: -len(t[1]))])
    section("same causes together (programs)", [f"{n:5} {' + '.join(k)[:300]}" for k, n in combos.most_common()])
    if o.list:
        section("changed programs", [f"{r}: {d} {c} {z:+d} bytes" for r, d, c, z in rows])
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
