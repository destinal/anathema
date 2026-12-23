#!/usr/bin/python3 -I
"""Translates every program of a list with one m27aot build and records what came out (README.md).

  fulltrans.py --tool DIR --arm ROOT --out DIR [--targets FILE] [--jobs 6] [--mem MB] [--only TEXT] [--keep]

--tool DIR holds m27aot and rt/ (build.sh makes it); --arm ROOT is the extracted arm64 system. OUT gets results.jsonl (one
line a program), funcs/ (a hash for every translated function) and logs/. Programs already in results.jsonl are skipped,
so a stopped run goes on where it was. The translations themselves are deleted unless --keep.
"""
import argparse, collections, fcntl, hashlib, json, os, re, shutil, struct, subprocess, sys, threading, time, zlib
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import objread

FORMAT = 2   # raise it when inspect() counts or hashes differently: results of two formats cannot be compared
NUMBERS = {   # log line -> what it counts
    r"(\d+) resolved indirect": "resolved_indirect", r"cranelift: \d+ of \d+ units .*?, (\d+) units to C": "units_to_c",
    r"glue made without a C compiler \((\d+) bridges": "bridges", r"bridges, (\d+) generic\)": "generic_bridges",
    r"objc methods, (\d+) entered by signature": "typed_methods", r"(\d+) imports take or return std::string": "string_imports",
    r": (\d+) instructions, ": "instructions", r"instructions, \d+ starts, (\d+) units": "units",
}


def flat(rel):
    return rel.replace("/", "_")


def programs(arm, targets):
    """(rel, bytes) of the targets that exist, and the ones that do not"""
    if targets:
        rels = [l.strip() for l in open(targets) if l.strip() and not l.startswith("#")]
    else:
        rels = sorted(str(p.relative_to(arm)) for p in arm.rglob("*") if p.is_file() and not p.is_symlink())
    have = [(r, (arm / r).stat().st_size) for r in rels if (arm / r).is_file()]
    return have, sorted(set(rels) - {r for r, _ in have})


def inspect(work, out, rec, funcs):
    """hashes and counts from the objects in the work folder"""
    calls, table, glue, data = collections.Counter(), [], [], {}
    for f in sorted(work.glob("*.o")):
        for name, sect, code, rels in objread.Obj(f).pieces():
            if f.name == "clif.o":
                calls.update(t for _, _, t in rels if t.startswith(b"_aot_"))
                if m := re.fullmatch(rb"_U_([0-9a-f]+)", name):
                    table.append((int(m[1], 16), len(code), objread.digest(code, rels)))
                    continue
            glue.append((f.name, name, sect, code, rels))
            # the glue's own data, numbered in the order it was made: named by what it holds or points at
            if re.match(rb"_aotg_", name):
                data[name] = [t for _, _, t in rels] or b"=" + objread.h8(code)
    told = {}

    def tell(n):
        if n not in told:
            v = data.get(n, n)
            told[n] = v if isinstance(v, bytes) else b",".join(map(tell, v))
        return told[n]
    table.sort()
    calls = {k.decode(): n for k, n in calls.items()}
    packed = b"".join(struct.pack("<QI8s", *t) for t in table)
    rec["functions"], rec["code_bytes"] = len(table), sum(t[1] for t in table)
    rec["lift_hash"] = objread.h8(packed).hex()
    rec["runtime_calls"] = dict(sorted(calls.items()))
    rec["traps"] = calls.get("_aot_unsup", 0)
    rec["indirect_sites"] = calls.get("_aot_icall", 0) + calls.get("_aot_icall_sret", 0)
    parts, bridges, typed = collections.defaultdict(list), collections.defaultdict(list), []
    for f, name, sect, code, rels in glue:
        s = name.decode("utf-8", "replace")
        if name in data or s in ("_aot_stubs_lo", "_aot_stubs_hi"):   # counted where it is used; another name of an entry
            continue
        if re.match(r"_[ETS]_", s) and rels:   # the last stub's piece would run on into the padding
            code = code[:rels[-1][0] + 4]
        d = objread.digest(code, [(a, t, tell(n)) for a, t, n in rels])
        if m := re.match(r"_B_(\d+)(.*)", s):
            # by the import it calls, not by its number, so different programs can be compared
            to = [tell(n) for _, _, n in rels]
            callee = next((n.decode("utf-8", "replace") for n in to if not re.match(rb"_aot_|_B_|=|sect:|abs", n)), "?")
            bridges[callee + m[2]].append(d)
        elif m := re.match(r"_(T|TE|E|S)_[0-9a-f]+$", s):
            if m[1] == "T":
                typed.append(s[3:])
            parts["entries by signature" if m[1] in ("T", "TE") else "entry stubs"].append(name + b"\0" + d)
        else:
            key = s.lstrip("_") if s.startswith("_aot_") else sect if f != "clif.o" else "constants"
            parts[key].append((b"" if key == "constants" else name) + b"\0" + d)
    rec["parts"] = {k: objread.h8(*sorted(v)).hex() for k, v in parts.items()}
    rec["bridge_hashes"] = {k: objread.h8(*sorted(v)).hex() for k, v in bridges.items()}
    rec["typed"] = sorted(typed)
    lifts = sorted(work.glob("lift*.c"))
    rec["c_text_hash"] = objread.h8(*(p.read_bytes() for p in lifts)).hex() if lifts else None
    funcs.write_bytes(zlib.compress(packed, 1))
    imps = objread.bound_imports(out)
    rec["imports"] = None if imps is None else sorted({n for n, weak in imps if not weak})


def one(tool, arm, outdir, rel, size, keep):
    name = flat(rel)
    if len(name) > 200:
        name = name[:150] + "-" + hashlib.sha1(rel.encode()).hexdigest()[:12]
    work, out, log = outdir / "work" / name, outdir / "bin" / name, outdir / "logs" / f"{name}.log"
    shutil.rmtree(work, ignore_errors=True)
    work.mkdir(parents=True)
    src = arm / rel
    m = str(tool / "m27aot")
    env = {k: v for k, v in os.environ.items() if not k.startswith("M27AOT_")}
    env["M27AOT_X86_FMA"] = "0"
    # as anathema-core's one_from() runs it, with the glue the installer makes (no clang)
    cmd = [m, str(src), "-o", str(out), "--work", str(work), "--jobs", "1", "--portable", "--rt-objs", str(tool / "rt"),
           "--name", rel.rsplit("/", 1)[-1], "--backend", "cranelift", "--report", str(work / "report.json")]
    ents = subprocess.run([m, "--dump-ents", str(src)], capture_output=True, env=env).stdout
    if ents:
        (work / "ents").write_bytes(ents)
        cmd += ["--entitlements", str(work / "ents")]
    rec = {"rel": rel, "input_bytes": size}
    t = time.time()
    with open(work / "log", "wb") as f:
        p = subprocess.Popen(cmd, stdout=f, stderr=f, stdin=subprocess.DEVNULL, env=env)
        try:   # short of memory, this goes first, not a test VM beside it
            Path(f"/proc/{p.pid}/oom_score_adj").write_text("1000")
        except OSError:
            pass
        timer = threading.Timer(3600, p.kill)
        timer.start()
        _, status, ru = os.wait4(p.pid, 0)
        timer.cancel()
    rec["exit"] = os.waitstatus_to_exitcode(status)
    rec["seconds"], rec["cpu"], rec["peak_mb"] = round(time.time() - t, 2), round(ru.ru_utime + ru.ru_stime, 2), ru.ru_maxrss // (1 << 20 if sys.platform == "darwin" else 1024)
    text = (work / "log").read_text(errors="replace").replace(str(outdir), "OUT").replace(str(tool), "TOOL").replace(str(arm), "ARM")
    log.write_text(text)
    lines = [l.removeprefix("m27aot: ") for l in text.splitlines()]
    for rx, key in NUMBERS.items():
        x = re.search(rx, text)
        rec[key] = int(x[1]) if x else None
    rec["warnings"] = [l[:400] for l in lines if re.match(r"(warning|note): |.*\(no table entry|unreachable words|dropped ", l)]
    try:
        r = json.loads((work / "report.json").read_text())
        rec["unsupported"], rec["message"] = r["unsupported_as_traps"], r["message"]
    except (OSError, ValueError, KeyError):
        rec["unsupported"], rec["message"] = None, lines[-1][:400] if lines else ""
    if rec["exit"] == 0:
        try:
            rec["output_bytes"] = out.stat().st_size
            inspect(work, out, rec, outdir / "funcs" / name)
        except Exception as e:   # a result nobody can read is a finding, not a reason to stop
            rec["inspect_error"] = f"{type(e).__name__}: {e}"
    shutil.rmtree(work, ignore_errors=True)
    if not keep:
        out.unlink(missing_ok=True)
    return rec


def need_mb(size):
    """memory one translation may take; measured on 26C62 (peak_mb in results.jsonl)"""
    return 60 + size * 36 // (1 << 20)


def available_mb():
    try:
        return int(re.search(r"MemAvailable:\s+(\d+)", open("/proc/meminfo").read())[1]) // 1024
    except (OSError, TypeError):
        return 1 << 20


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--tool", type=Path, required=True)
    ap.add_argument("--arm", type=Path, required=True)
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--targets")
    ap.add_argument("--jobs", type=int, default=6)
    ap.add_argument("--mem", type=int, default=3000, help="MB for all translations together")
    ap.add_argument("--free", type=int, default=800, help="MB that must stay free on the computer when one starts")
    ap.add_argument("--only", help="programs whose path contains this")
    ap.add_argument("--keep", action="store_true")
    a = ap.parse_args()
    a.tool, a.arm, a.out = a.tool.resolve(), a.arm.resolve(), a.out.resolve()
    for d in ("work", "bin", "funcs", "logs"):
        (a.out / d).mkdir(parents=True, exist_ok=True)
    lock = open(a.out / "lock", "w")   # two runs into one folder delete each other's files
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError:
        sys.exit(f"another run is writing to {a.out}")
    have, missing = programs(a.arm, a.targets)
    res = a.out / "results.jsonl"
    done = {json.loads(l)["rel"] for l in open(res)} if res.exists() else set()
    todo = sorted((p for p in have if p[0] not in done and (not a.only or a.only in p[0])), key=lambda p: -p[1])
    # which rt went into the programs: the same for all, so said once
    rt = {f.name: objread.h8(*sorted(n + b"\0" + objread.digest(c, r) for n, _, c, r in objread.Obj(f).pieces())).hex() for f in sorted((a.tool / "rt").glob("*.o"))}
    run = a.out / "run.json"
    if done and json.load(open(run)).get("format") != FORMAT:
        sys.exit(f"{res} was written by another version of this script: remove {a.out} first")
    json.dump({"format": FORMAT, "tool": hashlib.sha256((a.tool / "m27aot").read_bytes()).hexdigest(), "rt": rt, "missing": missing}, open(run, "w"), indent=1)
    print(f"{len(todo)} programs, {len(done)} done before, {len(missing)} not in {a.arm}", flush=True)
    t0, busy, left, cond = time.time(), 0, len(todo), threading.Condition()
    out, killed = open(res, "a"), set()

    def finish(fut, need, rel):
        nonlocal busy, left
        try:
            rec = fut.result()
        except Exception as e:
            rec = {"rel": rel, "exit": None, "message": f"harness: {type(e).__name__}: {e}"}
        if rec["exit"] == -9 and rel not in killed:   # out of memory most likely: once more, at the end
            with cond:
                killed.add(rel)
                todo.append((rel, rec["input_bytes"]))
                busy -= need
                cond.notify_all()
            return
        with cond:
            out.write(json.dumps(rec, sort_keys=True) + "\n")
            out.flush()
            busy, left = busy - need, left - 1
            if left % 100 == 0:
                print(f"{left} left, {time.time() - t0:.0f} s", flush=True)
            cond.notify_all()

    with ProcessPoolExecutor(a.jobs) as ex:
        while left:
            with cond:
                if not todo:
                    cond.wait(3)
                    continue
                # the biggest that still fits; one alone always may
                room = min(a.mem - busy, available_mb() - a.free)
                k = next((i for i, p in enumerate(todo) if need_mb(p[1]) <= room), None)
                if k is None and busy == 0:
                    k = 0 if available_mb() > need_mb(todo[0][1]) else None
                if k is None or len(todo) + a.jobs <= left:
                    cond.wait(3)
                    continue
                rel, size = todo.pop(k)
                need = need_mb(size)
                busy += need
            f = ex.submit(one, a.tool, a.arm, a.out, rel, size, a.keep)
            f.add_done_callback(lambda f, n=need, r=rel: finish(f, n, r))
    print(f"done in {time.time() - t0:.0f} s", flush=True)


if __name__ == "__main__":
    main()
