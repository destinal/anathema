#!/usr/bin/env python3
"""census.py OUT [--md FILE] [--title T]: group the crashes of one census boot (census_vm.py OUT) by signature.

Sources, all from OUT:
  data/out/sys, data/out/user/*   .ips (JSON), .crash (text), .diag and other report files from DiagnosticReports
  serial.log                      m27aot-crash[...] summaries + their "bt" lines, kernel "crashed: ... corpses", panics
  data/out/log.txt                unified log lines: launchd "Service exited due to", "abnormal code", jetsam
One crash can show up in several sources. Events are joined on (process, pid): a serial line and a report of the same pid
are one crash. The signature of an event is process + exception + first frame (+ arm call site for translated code).

census.py --compare A.json B.json   counts per signature side by side (A = without, B = with).
Writes OUT/census.json (machine readable) and the markdown table to --md (default OUT/census.md).
"""
import argparse, collections, json, re, sys
from pathlib import Path

CRASH = re.compile(r"m27aot-crash\[([^\]:]+?)(?::(\d+))? uid (\d+)(?: #\d+)?\] (\S+?)\((\d+)\) pc (\S+) addr (\S+)(?: arm-lr (\S+))?")
BT = re.compile(r"\[(\d+)\] bt (.*)")
CORPSE = re.compile(r"Process\[(\d+)\] crashed: (.+?)\. Too many corpses")
KCRASH = re.compile(r"Process\[(\d+)\] crashed: ([^.\n]+)")
PANIC = re.compile(r"panic\(cpu")
LAUNCHD = re.compile(r"\[(?:system|gui|user|pid|login|session)/(?:\d+/)?([^\s\[\]:]+)(?: \[(\d+)\])?:\] (.*)")
LAUNCHD_HOW = [(re.compile(r"service has crashed (\d+) times"), "crashed"), (re.compile(r"Service only ran for"), "ran too short (respawn pushed out)"),
               (re.compile(r"exited due to (\S+)"), None), (re.compile(r"exited with abnormal code: (-?\d+)"), "exit")]
WATERMARK = re.compile(r"process (\S+) \[(\d+)\] crossed memory high watermark")
JETSAM = re.compile(r"(?i)jetsam")
# frames every abort or exception passes through; the signature uses the first frame after them
BORING = re.compile(r"(libsystem_kernel\.dylib|libsystem_pthread\.dylib|libsystem_c\.dylib`(abort|__assert_rtn)|libc\+\+abi|"
                    r"libobjc\.A\.dylib`objc_exception_throw|CoreFoundation`(__exceptionPreprocess|-\[NSException raise\]|\+\[NSException raise)|"
                    r"libdispatch\.dylib`_dispatch_assert|libswiftCore\.dylib`_assertionFailure)")
LAYER_HINT = [  # (regex on process or frame text, layer)
    (r"PlugInKit|invalid sandbox or container", "Apple library (container/sandbox state)"),
    (r"^0$|addr 0$", "m27aot translation (jump to 0 / missing import)"),
]


def short(s, n=60):
    s = str(s)
    return s if len(s) <= n else s[:n - 1] + "~"


def parse_ips(path):
    t = path.read_text(errors="replace")
    try:
        h, body = t.split("\n", 1)
        h = json.loads(h)
        j = json.loads(body)
    except Exception:
        return {"kind": "ips?", "proc": path.name.split("-")[0], "pid": None, "exc": "unparsed", "frames": []}
    bug = str(h.get("bug_type"))
    if bug != "309":  # 288 stackshot, 298 jetsam, 210 panic, 211 analytics, ...
        kinds = {"288": "stackshot", "298": "jetsam", "210": "panic", "211": "analytics", "385": "watchdog",
                 "409": "spin", "202": "disk-writes", "142": "cpu-resource", "145": "wakeups", "308": "hang"}
        proc = h.get("name") or h.get("app_name") or j.get("procName") or path.name.split("-")[0]
        reason = j.get("reason") or (j.get("exception") or {}).get("type") or ""
        return {"kind": kinds.get(bug, "bug_type " + bug), "proc": proc, "pid": j.get("pid"), "exc": short(reason, 50),
                "frames": [], "incident": h.get("incident_id")}
    im = j.get("usedImages", [])

    def fr(x):
        i = x.get("imageIndex", -1)
        img = im[i] if 0 <= i < len(im) else {}
        name = img.get("name") or img.get("path", "?").rsplit("/", 1)[-1] or "?"
        sym = x.get("symbol")
        return f"{name}`{sym}+{x.get('symbolLocation', 0)}" if sym else f"{name}+{x.get('imageOffset', 0):x}"
    th = [t for t in j.get("threads", []) if t.get("triggered")]
    frames = [fr(x) for x in th[0]["frames"]] if th else []
    leb = [fr(x) for x in j.get("lastExceptionBacktrace", [])]
    frames = [f for f in (leb or frames) if not BORING.match(f)] or frames
    e = j.get("exception", {})
    exc = e.get("signal") or e.get("type") or "?"
    term = j.get("termination", {})
    asi = j.get("asi") or {}
    why = " ".join(v for vs in asi.values() for v in vs) if isinstance(asi, dict) else ""
    ind = (term.get("indicator") or "")
    return {"kind": "ips", "proc": j.get("procName") or h.get("name"), "pid": j.get("pid"), "exc": exc,
            "frames": frames[:8], "why": short(why or ind, 120), "incident": h.get("incident_id"),
            "path": j.get("procPath")}


def parse_crash_text(path):
    t = path.read_text(errors="replace")
    g = lambda k: (re.search(rf"^{k}:\s*(.*)$", t, re.M) or [None, ""])[1].strip()
    proc = g("Process") or path.name.split("_")[0]
    m = re.match(r"(.*?) \[(\d+)\]", proc)
    pid = int(m.group(2)) if m else None
    proc = m.group(1) if m else proc
    frames = []
    cm = re.search(r"^Thread \d+ Crashed.*?\n((?:\d+ .*\n)+)", t, re.M)
    if cm:
        for line in cm.group(1).splitlines()[:8]:
            p = line.split()
            frames.append(f"{p[1]}`{' '.join(p[3:])}" if len(p) > 3 else line.strip())
    return {"kind": path.suffix.lstrip(".") or "text", "proc": proc, "pid": pid, "exc": g("Exception Type") or g("Event") or "?",
            "frames": frames, "why": short(g("Termination Reason") or g("Application Specific Information"), 120)}


def layer(ev):
    """A first guess at the layer; the census table marks it as a guess until the cause is known."""
    f0 = (ev["frames"] or [""])[0]
    txt = " ".join(ev["frames"][:4]) + " " + ev.get("why", "")
    if ev["kind"] in ("launchd", "jetsam", "corpse-dropped"):
        return "-"
    if "PlugInKit" in txt or "container" in ev.get("why", ""):
        return "Apple library (container/sandbox state)?"
    if ev.get("serial"):
        pc = ev["serial"]["pc"]
        if pc == "0" or ev["serial"]["addr"] == "0" and pc.startswith("0"):
            return "m27aot translation (call to 0)?"
        if pc.startswith("i+"):
            return "m27aot translated code?"
        return "x86 library called from translated code?"
    if f0.startswith("?") or "+0" == f0[-2:]:
        return "?"
    return "native x86 (no m27aot line)?"


def collect(out):
    out = Path(out)
    events = {}   # (proc, pid) -> event
    loose = []    # events without a pid
    reports = []
    roots = [out / "data" / "out" / "sys", out / "data" / "out" / "user"]
    for root in roots:
        if not root.exists():
            continue
        for p in sorted(root.rglob("*")):
            if not p.is_file() or p.name.startswith("._"):
                continue
            if p.suffix == ".ips":
                r = parse_ips(p)
            elif p.suffix in (".crash", ".diag", ".spin", ".hang", ".panic", ".shutdownStall", ".cpu_resource"):
                r = parse_crash_text(p)
            else:
                continue
            r["file"] = str(p.relative_to(out))
            reports.append(r)
    seen_inc = set()
    for r in reports:
        if r.get("incident") and r["incident"] in seen_inc:
            continue
        seen_inc.add(r.get("incident"))
        ev = {"proc": r["proc"], "pid": r["pid"], "kind": r["kind"], "exc": r["exc"], "frames": r["frames"],
              "why": r.get("why", ""), "files": [r["file"]], "serial": None, "launchd": None}
        if r["pid"] is not None:
            k = (r["proc"], int(r["pid"]))
            if k in events:
                events[k]["files"].append(r["file"])
                continue
            events[k] = ev
        else:
            loose.append(ev)
    # serial log
    serial = out / "serial.log"
    lines = serial.read_bytes().decode(errors="replace").replace("\r", "").split("\n") if serial.exists() else []
    panics = []
    corpses = []
    for n, l in enumerate(lines):
        for m in CRASH.finditer(l):
            prog, pid, uid, sig, signo, pc, addr, lr = m.groups()
            bt = ""
            for qline in lines[n + 1:n + 6]:
                z = BT.search(qline)
                if z and (pid is None or z.group(1) == pid):
                    bt = z.group(2)
                    break
            s = {"line": n + 1, "sig": sig, "pc": pc, "addr": addr, "lr": lr or "", "bt": re.findall(r"[cia]\+[0-9a-f]+|\b0\b", bt)[:6], "uid": uid}
            k = (prog, int(pid)) if pid else None
            # report names are the full process name, serial names may be cut; join on pid when the start matches
            hit = None
            if k:
                hit = events.get(k) or next((e for (p2, q2), e in events.items() if q2 == k[1] and (p2 or "").startswith(prog[:15])), None)
                # the kernel's name can differ from the report's altogether (Maps' report, serial "MapsAppKitBundle",
                # one pid in r3-venus1): a report of the same pid with no serial line yet is the same crash
                if not hit:
                    same = [e for (_, q2), e in events.items() if q2 == k[1] and not e.get("serial") and e["kind"] != "corpse-dropped"]
                    hit = same[0] if len(same) == 1 else None
            if hit:
                hit["serial"] = s
            else:
                ev = {"proc": prog, "pid": int(pid) if pid else None, "kind": "serial", "exc": sig, "frames": [], "why": "",
                      "files": [], "serial": s, "launchd": None}
                if k:
                    events[k] = ev
                else:
                    loose.append(ev)
        m = CORPSE.search(l)
        if m:
            corpses.append((int(m.group(1)), m.group(2), n + 1))
        if PANIC.search(l):
            panics.append(n + 1)
    # unified log
    logf = out / "data" / "out" / "log.txt"
    exits = []
    if logf.exists():
        for l in logf.read_text(errors="replace").splitlines():
            m = LAUNCHD.search(l)
            if m and "launchd[" in l:
                name, pid, msg = m.groups()
                for rx, how in LAUNCHD_HOW:
                    z = rx.search(msg)
                    if z:
                        h = how if how and how != "exit" else (f"exit {z.group(1)}" if how == "exit" else z.group(1))
                        exits.append({"svc": re.sub(r"\.[0-9A-F]{8}-[0-9A-F-]{27}$", ".<uuid>", name),
                                      "pid": int(pid) if pid else None, "how": h})
                        break
                continue
            w = WATERMARK.search(l)
            if w:
                exits.append({"svc": w.group(1), "pid": int(w.group(2)), "how": "EXC_RESOURCE memory high watermark"})
            elif JETSAM.search(l) and "memorystatus" in l:
                exits.append({"svc": "jetsam", "pid": None, "how": short(l[l.find("memorystatus"):], 80)})
    for x in exits:
        if x["pid"] is None:
            continue
        hit = next((e for (p2, q2), e in events.items() if q2 == x["pid"]), None)
        if hit:
            hit["launchd"] = x
    # kernel-dropped reports (too many corpses): a crash that has no report and maybe no serial line
    for pid, name, ln in corpses:
        if not any(q2 == pid for (_, q2) in events):
            events[(name, pid)] = {"proc": name, "pid": pid, "kind": "corpse-dropped", "exc": "?", "frames": [], "why": "",
                                   "files": [], "serial": None, "launchd": None, "line": ln}
    allev = list(events.values()) + loose
    return allev, exits, panics, reports


def signature(ev):
    s = ev.get("serial")
    if s:
        return f"{ev['proc']} | {s['sig']} | pc {s['pc']} lr {s['lr'] or '-'}"
    f = [x for x in ev["frames"][:2]]
    return f"{ev['proc']} | {ev['exc']} | {' < '.join(f) if f else ev['kind']}"


VOID_RC = 3


def opened(out):
    """(planned, tried, [not opened]) of the app walk: planned is what walk.sh of this very run lists, tried what its log says."""
    d = Path(out) / "data"
    try:
        plan = re.findall(r'^app ("[^"]+"|\S+)', (d / "walk.sh").read_text(errors="replace"), re.M)
        log = (d / "walk.txt").read_text(errors="replace")
    except OSError:
        return None
    return len(plan), len(re.findall(r"^\S+ open (?!failed)", log, re.M)), re.findall(r"^\S+ open failed (.+)$", log, re.M)


def void(out):
    """Why this run says nothing about crashes, or None. walk.sh writes done.txt as its last step, so without it the guest
    never logged in, never opened Terminal, hung or died: the few crashes seen until then are no census, and none is no zero."""
    out = Path(out)
    if (out / "data" / "out" / "done.txt").exists():
        w = opened(out)
        # an app that was tried and did not open is a result; one that was never tried makes "no crash" meaningless
        return f"only {w[1]} of {w[0]} apps were opened" if w and w[1] < w[0] else None
    try:
        run = json.loads((out / "run.json").read_text())
    except (OSError, ValueError):
        return "no run.json: the VM run itself failed"
    if run.get("error"):
        return f"the run ended early: {run['error']}"
    return "the guest never finished the walk and the collection" if "login_s" in run else "no login"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("out", nargs="?")
    ap.add_argument("--md")
    ap.add_argument("--title", default="")
    ap.add_argument("--compare", nargs=2)
    a = ap.parse_args()
    if a.compare:
        A, B = (json.loads(Path(p).read_text()) for p in a.compare)
        bad = [f"{p}: VOID: {why}" for p, j in zip(a.compare, (A, B)) if (why := j.get("void") or void(Path(p).parent))]
        if bad:
            print("\n".join(bad))
            sys.exit(VOID_RC)
        ca = {g["sig"]: g["count"] for g in A["groups"]}
        cb = {g["sig"]: g["count"] for g in B["groups"]}
        print(f"| signature | {Path(a.compare[0]).parent.name} | {Path(a.compare[1]).parent.name} |\n|---|---|---|")
        for k in sorted(set(ca) | set(cb), key=lambda k: -(ca.get(k, 0) + cb.get(k, 0))):
            print(f"| {k} | {ca.get(k, 0)} | {cb.get(k, 0)} |")
        print(f"| **total crashes** | {A['total']} | {B['total']} |")
        return
    out = Path(a.out)
    evs, exits, panics, reports = collect(out)
    groups = collections.OrderedDict()
    for ev in evs:
        k = signature(ev)
        g = groups.setdefault(k, {"sig": k, "proc": ev["proc"], "count": 0, "kinds": collections.Counter(), "first": "",
                                  "layer": layer(ev), "files": [], "lines": []})
        g["count"] += 1
        kind = ev["kind"] if ev["kind"] != "serial" else "serial only"
        if ev.get("serial") and ev["kind"] not in ("serial",):
            kind += "+serial"
        g["kinds"][kind] += 1
        if not g["first"]:
            g["first"] = (ev["frames"] or [""])[0] or (" < ".join(ev["serial"]["bt"][:3]) if ev.get("serial") else "")
        if ev["files"] and len(g["files"]) < 2:
            g["files"].append(ev["files"][0])
        if ev.get("serial") and len(g["lines"]) < 2:
            g["lines"].append(ev["serial"]["line"])
    order = sorted(groups.values(), key=lambda g: (-g["count"], g["sig"]))
    crash_total = sum(g["count"] for g in order if not any(k in ("stackshot", "analytics", "disk-writes", "cpu-resource", "wakeups") for k in g["kinds"]))
    why = void(out)
    js = {"title": a.title, "void": why, "total": None if why else crash_total, "seen": crash_total, "panics": len(panics), "reports": len(reports),
          "groups": [{**g, "kinds": dict(g["kinds"])} for g in order],
          "launchd": collections.Counter(f"{x['svc']} {x['how']}" for x in exits).most_common()}
    (out / "census.json").write_text(json.dumps(js, indent=1))
    if why:      # no table: it would look like a census with few crashes. census.json has what was seen
        Path(a.md or out / "census.md").write_text(f"# Crash census {a.title}".rstrip() + f"\n\n**VOID, not a result**: {why}. Seen until then: {crash_total} crashes.\n")
        print(f"VOID: {why} ({crash_total} crashes seen until then) -> {a.md or out / 'census.md'}")
        sys.exit(VOID_RC)
    md = [f"# Crash census {a.title}".rstrip(), "",
          f"Crashes (events, joined on process+pid): **{crash_total}** in {len(order)} signatures. Report files: {len(reports)}. "
          f"Panics: {len(panics)}. Source folder: `{out.name}`.", "",
          "| # | signature | process | count | report kind | first frame | likely layer (guess) | pointer |",
          "|---|---|---|---|---|---|---|---|"]
    for i, g in enumerate(order, 1):
        ptr = ", ".join(g["files"][:1] + [f"serial:{x}" for x in g["lines"][:1]])
        kinds = ", ".join(f"{k} {v}" for k, v in g["kinds"].most_common())
        md.append(f"| {i} | `{short(g['sig'], 90)}` | {g['proc']} | {g['count']} | {kinds} | `{short(g['first'], 60)}` | {g['layer']} | {ptr} |")
    # what the walk could and could not exercise (census_vm.py run.json, walk.sh walk.txt)
    run = json.loads((out / "run.json").read_text()) if (out / "run.json").exists() else {}
    walk = (out / "data" / "walk.txt").read_text(errors="replace").splitlines() if (out / "data" / "walk.txt").exists() else []
    md += ["", "## Walk", ""]
    md += [f"- panel {p['panel']}: {p['changed']:.3f} of its area changed after the click" for p in run.get("panels", [])]
    md.append(f"- Continue clicks on welcome sheets: {len(run.get('continue_clicks', []))}")
    if w := opened(out):
        md.append(f"- apps: {w[1]} of {w[0]} tried" + (f", NOT opened: {'; '.join(w[2])}" if w[2] else ", all opened"))
    md += [f"- walk: {x}" for x in walk if "failed" in x or "screencapture" in x]
    md += ["", "## launchd exits and jetsam (unified log)", "", "| service + how | count |", "|---|---|"]
    for k, v in js["launchd"][:40]:
        md.append(f"| `{k}` | {v} |")
    Path(a.md or out / "census.md").write_text("\n".join(md) + "\n")
    print(f"{crash_total} crashes, {len(order)} signatures, {len(reports)} reports, {len(panics)} panics -> {a.md or out / 'census.md'}")


if __name__ == "__main__":
    main()
