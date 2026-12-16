#!/usr/bin/env python3
"""Run one prepared (and, in host mode, translated) app in the test machine and collect what happened.

usage: runapp.py LAB TOKEN [--mode host|guest] [--watch SECS] [--kit DIR] [--no-grant]

env: M (the Anthem machine), ANTHEM_WORK. The machine must be up with its desktop (labvm.sh up).

host mode:  LAB/apps/TOKEN/test/X.app (translate_host.py) goes to the guest as a tar (anthem push drops symlinks).
guest mode: LAB/apps/TOKEN/thin/X.app goes to the guest untranslated; the in-guest daemon (anathema-translated
            --once, from PR #197, with the macOS build of m27aot in --kit) translates it there, and its outputs are
            put in place as the kit's run.sh does. Its reports land in LAB/out/TOKEN/guest-translate/.
Then, as the logged-in user: install, `open`, probes at 15/30/60 s (pids, state, cpu time, the windows the app owns),
Cmd+, after the 30 s probe (a second `open` first when no window is up), permission prompts recorded and
dismissed with Escape (the default "Don't Allow"), a screenshot at each probe, quit (then SIGKILL), new crash reports (user and system),
unified-log errors of the process, the m27aot lines of the serial console since launch, clean up.
Everything goes to LAB/out/TOKEN/run[-guest]/; run.json says what was seen.
"""
import json, os, re, shutil, subprocess, sys, tarfile, time

G = "/Volumes/Scratch/at"   # the guest's scratch volume (persists over resets; root has ~2.5 GB free)


def opt(a, n, d, k=str):
    return k(a[a.index(n) + 1]) if n in a else d


class VM:
    def __init__(self, m):
        self.m = m
        self.serial = os.path.join(os.environ["ANTHEM_WORK"], "machines", m, "run", "serial.log")

    def adb(self, cmd, t=180):
        try:
            r = subprocess.run(["anthem", "adb", self.m, cmd], capture_output=True, text=True, timeout=t)
            out = "\n".join(l for l in (r.stdout + r.stderr).splitlines() if not l.startswith("dyld"))
            return r.returncode, out
        except subprocess.TimeoutExpired:
            return 124, "adb timeout"

    def push(self, local, remote):
        return subprocess.run(["anthem", "push", self.m, local, remote], capture_output=True, text=True).returncode

    def pull(self, remote, local):
        return subprocess.run(["anthem", "pull", self.m, remote, local], capture_output=True, text=True).returncode

    def key(self, *keys):
        k = [{"type": "qcode", "data": x} for x in keys]
        subprocess.run(["anthem", "qmp", self.m, "send-key", json.dumps({"keys": k})], capture_output=True)

    def shot(self, path):
        ppm = path + ".ppm"
        if subprocess.run(["anthem", "screenshot", self.m, ppm], capture_output=True).returncode == 0:
            subprocess.run(["magick", ppm, "-resize", "50%", "-quality", "70", path], capture_output=True)
            os.remove(ppm)

    def serial_size(self):
        try:
            return os.path.getsize(self.serial)
        except OSError:
            return 0

    def serial_since(self, off):
        try:
            with open(self.serial, "rb") as f:
                f.seek(off)
                return f.read().decode("utf-8", "replace")
        except OSError:
            return ""

    def state(self):
        r = subprocess.run(["anthem", "status", self.m], capture_output=True, text=True)
        try:
            return json.loads(r.stdout).get("state")
        except ValueError:
            return "unknown"


def tar_app(src_app, tar):
    with tarfile.open(tar, "w") as t:
        t.add(src_app, arcname=os.path.basename(src_app))


def health(vm):
    rc, out = vm.adb("ps -axo pid=,comm= | grep -E '/(WindowServer|Dock|Finder|loginwindow)$'", t=60)
    procs = {l.split("/")[-1]: l.split()[0] for l in out.splitlines() if l.strip()}
    return {"adb": rc == 0, "procs": procs, "state": vm.state()}


def guest_translate(vm, lab, token, meta, kit, out):
    """the in-guest daemon flow; returns the guest path of the translated app (or None)"""
    gm, app = f"{G}/gm", meta["app"]
    vm.adb(f"rm -rf {gm}; mkdir -p {gm}/Apps {G}/kit")
    rc, _ = vm.adb(f"test -x {G}/kit/m27aot && test -x {G}/kit/anathema-translated && test -f {G}/kit/rt/aot_rt.c.o")
    if rc != 0:
        ktar = os.path.join(lab, "tmp", "kit.tar")
        with tarfile.open(ktar, "w") as t:
            for n in ("anathema-translated", "m27aot", "rt"):
                t.add(os.path.join(kit, n), arcname=n)
        vm.push(ktar, f"{G}/kit.tar"); os.remove(ktar)
        vm.adb(f"cd {G}/kit && tar xf {G}/kit.tar && rm {G}/kit.tar")
    tar = os.path.join(lab, "tmp", token + ".tar")
    tar_app(os.path.join(lab, "apps", token, "thin", app), tar)
    vm.push(tar, f"{gm}/a.tar"); os.remove(tar)
    t0 = time.time()
    rc, log = vm.adb(f"cd {gm}/Apps && tar xf ../a.tar && rm ../a.tar && "
                     f"{G}/kit/anathema-translated --state {gm}/state --translator {G}/kit/m27aot --watch {gm}/Apps --once 2>&1",
                     t=7200)
    secs = round(time.time() - t0, 1)
    d = os.path.join(out, "guest-translate"); shutil.rmtree(d, ignore_errors=True); os.makedirs(d)
    open(os.path.join(d, "daemon.txt"), "w").write(log)
    vm.pull(f"{gm}/state/logs", d)
    vm.pull(f"{gm}/state/manifest.tsv", d)
    # put the ready outputs in place, as the kit's run.sh does
    rc2, inst = vm.adb(
        f"cd {gm} && awk -F'\\t' '$5==\"ready\"{{print $1\"\\t\"$6}}' state/manifest.tsv | "
        f"while IFS=\"$(printf '\\t')\" read -r f o; do cp \"$o\" \"$f\" && echo \"installed $f\"; done")
    open(os.path.join(d, "install.txt"), "w").write(inst)
    json.dump({"rc": rc, "secs": secs}, open(os.path.join(d, "summary.json"), "w"))
    return f"{gm}/Apps/{app}"


def main(a):
    lab, token = a[0], a[1]
    mode, watch, kit = opt(a, "--mode", "host"), opt(a, "--watch", 60, int), opt(a, "--kit", os.path.join(lab, "kit"))
    vm = VM(os.environ["M"])
    out = os.path.join(lab, "out", token)
    meta = json.load(open(os.path.join(out, "meta.json")))
    res = os.path.join(out, "run" if mode == "host" else "run-guest")
    shutil.rmtree(res, ignore_errors=True); os.makedirs(res)
    app, exe, bid = meta["app"], os.path.basename(meta["exe"]), meta.get("bundle_id") or ""
    gres = f"{G}/res/{token}"
    run = {"token": token, "mode": mode, "started": int(time.time()), "health_before": health(vm)}
    vm.push(os.path.join(os.path.dirname(os.path.abspath(__file__)), "guest", "at.sh"), f"{G}/at.sh")
    vm.push(os.path.join(os.path.dirname(os.path.abspath(__file__)), "guest", "wins.js"), f"{G}/wins.js")
    vm.adb(f"rm -rf {gres} {G}/in; mkdir -p {gres} {G}/in")
    if mode == "host":
        tar = os.path.join(lab, "tmp", token + ".tar")
        tar_app(os.path.join(lab, "apps", token, "test", app), tar)
        vm.push(tar, f"{G}/in/a.tar"); os.remove(tar)
        vm.adb(f"cd {G}/in && tar xf a.tar && rm a.tar")
        src = f"{G}/in/{app}"
    else:
        src = guest_translate(vm, lab, token, meta, kit, out)
    size_mb = sum(m["size"] for m in meta["machos"]) / 1e6
    dest = "/Applications" if size_mb < 800 else f"{G}/Applications"
    gapp = f"{dest}/{app}"
    q = lambda s: "'" + s.replace("'", "'\\''") + "'"
    at = f"sh {G}/at.sh"
    run["install"] = vm.adb(f"{at} install {q(src)} {dest}")[1]
    # what the app says it may ask for (Info.plist usage descriptions); the test machine grants the common privacy
    # permissions up front (TEST ONLY), so an app is seen doing its job instead of waiting at a prompt
    try:
        import plistlib
        with open(os.path.join(lab, "apps", token, "thin", app, "Contents", "Info.plist"), "rb") as f:
            run["usage_keys"] = sorted(k for k in plistlib.load(f) if k.endswith("UsageDescription"))
    except Exception:
        run["usage_keys"] = []
    if bid and "--no-grant" not in a:
        run["granted"] = vm.adb(f"{at} grant {q(bid)}")[1]
    off = vm.serial_size()
    run["launch"] = vm.adb(f"{at} launch {q(gapp)} {q(exe)} {gres}")[1]
    since = (run["launch"].splitlines() or [""])[-1].strip()
    t0 = time.time()
    probes, prompts = {}, []

    def visible_window(txt):  # an ordinary window of the app, on screen
        return any(l.split("\t")[2:3] == ["0"] and (l.split("\t") + ["1"])[5] == "1"
                   for l in txt.splitlines() if l.startswith("win "))

    def dismiss_prompts(tag, txt):
        # permission prompts (local network, accessibility, ...) and alerts: recorded, a screenshot, then Escape,
        # which picks the default "Don't Allow" / cancel; none of the apps tested so far need one to start
        found = [l for l in txt.splitlines() if l.startswith("prompt ") or
                 (l.startswith("win ") and l.split("\t")[2:3] == ["8"] and (l.split("\t") + ["1"])[5] == "1")]
        if found:
            prompts.append({"at": tag, "windows": found})
            vm.shot(os.path.join(res, f"s{tag}-prompt.jpg"))
            vm.key("esc")
            time.sleep(2)

    for tag in (15, 30, 60):
        if tag > watch:
            break
        time.sleep(max(0, t0 + tag - time.time()))
        vm.key("shift")  # wakes the display for the screenshot; harmless to the app
        probes[tag] = vm.adb(f"{at} probe {q(gapp)} {q(exe)} {gres} {tag}")[1]
        vm.shot(os.path.join(res, f"s{tag}.jpg"))
        dismiss_prompts(tag, probes[tag])
        if tag == 30:
            if not visible_window(probes[tag]) and re.search(r"^pids \d", probes[tag], re.M):
                # no window yet: open it again (menu-bar apps usually show their settings), then look again
                run["reopen"] = vm.adb(f"{at} reopen {q(gapp)}")[1]
                time.sleep(5)
                probes[35] = vm.adb(f"{at} probe {q(gapp)} {q(exe)} {gres} 35")[1]
                vm.shot(os.path.join(res, "s35-reopen.jpg"))
                dismiss_prompts(35, probes[35])
            vm.key("meta_l", "comma")
            time.sleep(4)
            vm.shot(os.path.join(res, "s30-settings.jpg"))
    run["probes"], run["prompts"] = probes, prompts
    run["quit"] = vm.adb(f"{at} quit {q(gapp)} {q(exe)} {q(bid)} {gres}")[1]
    run["tcc_after"] = vm.adb(f"{at} tccrows {q(bid)}")[1] if bid else ""
    run["logs"] = vm.adb(f"{at} logs {q(exe)} {q(since)} {gres} {q(bid)}", t=300)[1]
    vm.pull(gres, res)
    inner = os.path.join(res, token)
    if os.path.isdir(inner):
        for n in os.listdir(inner):
            shutil.move(os.path.join(inner, n), os.path.join(res, n))
        os.rmdir(inner)
    ser = vm.serial_since(off)
    keep = [l for l in ser.splitlines() if "m27aot" in l or re.match(r"\s*\[\d+\] (bt|sym|exception|note|msg) ", l)
            or exe in l]
    pan = re.search(r"^panic\(cpu.*$", ser, re.M)
    if pan or "MACH Reboot" in ser:
        # the run is void: the guest went down (seen once from host CPU starvation: an RWLock timeout)
        run["guest_panic"] = pan.group(0)[:300] if pan else "MACH Reboot"
        open(os.path.join(res, "serial-panic.txt"), "w").write(ser[max(0, ser.find("Debugger called")):][:20000])
    open(os.path.join(res, "serial.txt"), "w").write("\n".join(keep[-400:]) + "\n")
    run["clean"] = vm.adb(f"{at} clean {q(gapp)} {q(bid)} {q(os.path.splitext(app)[0])}; rm -rf {gres} {G}/in {G}/gm")[1]
    run["health_after"] = health(vm)
    run["ended"] = int(time.time())
    json.dump(run, open(os.path.join(res, "run.json"), "w"), indent=1)
    print(f"{token}: ran ({mode}), {run['quit'].strip()}{' GUEST PANIC' if run.get('guest_panic') else ''}")
    return 3 if run.get("guest_panic") else 0


if __name__ == "__main__":
    if len(sys.argv) < 3:
        print(__doc__, file=sys.stderr); sys.exit(2)
    sys.exit(main(sys.argv[1:]))
