#!/usr/bin/env python3
"""census_vm.py: one crash-census boot of an installed Anathema disk in a visible QEMU VM.

Boots a fresh qcow2 overlay on the installed disk (the disk itself is only read), logs in, idles, opens Terminal and
runs guest/walk.sh from a small FAT data disk (standard apps), clicks Control Center, Notification Center and the
widgets and takes a screenshot by key. walk.sh itself then idles, runs guest/collect.sh with sudo (crash reports +
unified log lines to the data disk) and shuts the guest down, so nothing typed depends on which window has the focus. Afterwards everything is copied out of the data disk into OUT, next to the serial log,
the screenshots and run.json. census.py turns OUT into the census table.

Start it through the PC's VM slot script (one VM per slot). The overlay, NVRAM copy and data disk are deleted at the end
unless --keep is given.
"""
import argparse, json, os, shutil, socket, subprocess, sys, time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from walkstart import start_walk  # noqa: E402
from frames import changed, continue_button, looks  # noqa: E402

HERE = Path(__file__).resolve().parent
ap = argparse.ArgumentParser()
ap.add_argument("--target", required=True, help="installed disk (raw or qcow2); never written")
ap.add_argument("--password-file", required=True, help="login password of the installed user")
ap.add_argument("--data-template", required=True,
                help="FAT data disk image that is known to auto-mount in the guest; copied, emptied, used")
ap.add_argument("--volume", default="TCCDATA", help="label of the template's FAT volume (mount point name)")
ap.add_argument("--out", required=True, help="output folder (created)")
ap.add_argument("--esp", help="ESP image to boot from instead of the installed disk's own ESP")
ap.add_argument("--name", default="census")
ap.add_argument("--idle1", type=int, default=600, help="seconds of idle desktop before the walk")
ap.add_argument("--idle2", type=int, default=300, help="seconds of idle after the walk")
ap.add_argument("--mem", default="6144")
ap.add_argument("--smp", default="4")
ap.add_argument("--keep", action="store_true", help="keep the overlay and data disk")
ap.add_argument("--gpu", choices=["std", "venus"], default="std",
                help="venus: virtio-gpu with Venus on the host's Intel GPU (Metal on in the guest), the way Anthem runs it")
ap.add_argument("--qemu", default="/home/eduprey/anthem-work/qemu/build/qemu-system-x86_64",
                help="QEMU with virtio-vga-gl and venus (--gpu venus only)")
ap.add_argument("--shutdown-only", action="store_true",
                help="no walk: log in, idle, shut down cleanly (with --keep: a clean base for apfs-edit layers)")
a = ap.parse_args()

out = Path(a.out).resolve()
out.mkdir(parents=True, exist_ok=True)
shots = out / "shots"
shots.mkdir(exist_ok=True)
overlay, data, nvram, sock, frame = out / "overlay.qcow2", out / "data.raw", out / "vars.fd", out / "qmp.sock", out / "frame.ppm"
events = []
t_start = time.monotonic()


def note(msg):
    t = time.monotonic() - t_start
    events.append([round(t), msg])
    print(f"{t:7.0f} s  {msg}", flush=True)


def sh(*cmd, **kw):
    return subprocess.run(list(cmd), check=True, **kw)


# --- disks -----------------------------------------------------------------------------------------------------------
OVMF = [("/usr/share/edk2/x64/OVMF_CODE.4m.fd", "/usr/share/edk2/x64/OVMF_VARS.4m.fd"),
        ("/usr/share/OVMF/OVMF_CODE_4M.fd", "/usr/share/OVMF/OVMF_VARS_4M.fd"),
        ("/usr/share/OVMF/OVMF_CODE.fd", "/usr/share/OVMF/OVMF_VARS.fd")]
code, varsrc = next((c, v) for c, v in OVMF if os.path.exists(c) and os.path.exists(v))
shutil.copyfile(varsrc, nvram)
if overlay.exists():
    overlay.unlink()
fmt = "qcow2" if open(a.target, "rb").read(4) == b"QFI\xfb" else "raw"
sh("qemu-img", "create", "-q", "-f", "qcow2", "-F", fmt, "-b", str(Path(a.target).resolve()), str(overlay))
shutil.copyfile(a.data_template, data)
img = f"{data}@@1M"
# empty the copied data disk; mtools lists the root and every entry is removed by its own name
for line in subprocess.run(["mdir", "-b", "-i", img, "::/"], capture_output=True, text=True).stdout.splitlines():
    name = line.strip()
    if name.startswith("::/") and name not in ("::/.", "::/.."):
        subprocess.run(["mdeltree", "-i", img, name], capture_output=True)
        subprocess.run(["mdel", "-i", img, name], capture_output=True)
for f in ("walk.sh", "collect.sh"):
    sh("mcopy", "-o", "-i", img, str(HERE / "guest" / f), f"::/{f}")
password = Path(a.password_file).read_text().strip()
# for walk.sh's `sudo -S -v`; walk.sh deletes it right after
sh("mcopy", "-o", "-i", img, str(Path(a.password_file).resolve()), "::/pw")

espdisk, rootboot = [], ",bootindex=0"
if a.esp:
    espdisk = ["-drive", f"if=none,id=esp,format=raw,readonly=on,file={Path(a.esp).resolve()}",
               "-device", "nvme,serial=CENSUSESP01,drive=esp,bootindex=0"]
    rootboot = ""
if sock.exists():
    sock.unlink()
cmd = ["qemu-system-x86_64", "-name", f"anathema-{a.name}", "-machine", "q35,accel=kvm,sata=off",
       "-cpu", "Haswell-noTSX,stepping=3", "-m", a.mem, "-smp", a.smp, "-vga", "std", "-display", "gtk",
       "-drive", f"if=pflash,format=raw,readonly=on,file={code}", "-drive", f"if=pflash,format=raw,file={nvram}",
       "-qmp", f"unix:{sock},server,nowait", "-serial", f"file:{out / 'serial.log'}",
       "-device", "qemu-xhci,id=xhci", "-device", "usb-kbd,bus=xhci.0", "-device", "usb-tablet,bus=xhci.0",
       "-no-reboot"] + espdisk + [
       "-drive", f"if=none,id=root,format=qcow2,file={overlay},cache=unsafe",
       "-device", f"nvme,serial=CENSUSROOT01,drive=root{rootboot}",
       "-drive", f"if=none,id=data,format=raw,file={data},cache=unsafe", "-device", "nvme,serial=CENSUSDATA01,drive=data",
       "-netdev", "user,id=n0", "-device", "e1000e,netdev=n0", "-device", "virtio-rng-pci"]
env, viewer = dict(os.environ), None
if a.gpu == "venus":
    # the distribution QEMU has no venus: Anthem's build. gtk,gl=on made QMP screendump hang; egl-headless keeps a
    # readable surface and a VNC viewer keeps the VM visible
    cmd[0] = a.qemu
    cmd[cmd.index("-vga") + 1] = "none"
    cmd[cmd.index("-display") + 1] = "egl-headless,rendernode=/dev/dri/renderD128"
    cmd[cmd.index("-machine") + 1] += ",memory-backend=mem"
    cmd += ["-vnc", f"unix:{out / 'vnc.sock'}", "-object", f"memory-backend-memfd,id=mem,size={a.mem}M,share=on",
            "-device", "virtio-vga-gl,id=vgpu,max_outputs=1,xres=1280,yres=800,blob=true,venus=on,hostmem=4G"]
    env["VK_DRIVER_FILES"] = "/usr/share/vulkan/icd.d/intel_icd.json"
proc = subprocess.Popen(cmd, env=env)
note(f"qemu started (display {a.gpu})")
if a.gpu == "venus":
    for _ in range(100):
        if (out / "vnc.sock").exists():
            break
        time.sleep(0.2)
    viewer = subprocess.Popen(["vncviewer", "-Shared", str(out / "vnc.sock")], stdout=subprocess.DEVNULL,
                              stderr=subprocess.DEVNULL)


class Qmp:
    def __init__(self, path):
        for _ in range(300):
            if os.path.exists(path):
                break
            time.sleep(0.1)
        self.s = socket.socket(socket.AF_UNIX)
        self.s.connect(str(path))
        self.f = self.s.makefile("rw")
        self.f.readline()
        self.cmd("qmp_capabilities")

    def cmd(self, name, **args):
        self.f.write(json.dumps({"execute": name, "arguments": args}) + "\n")
        self.f.flush()
        while True:
            r = json.loads(self.f.readline())
            if "return" in r or "error" in r:
                return r

    def ev(self, k, down):
        self.cmd("input-send-event", events=[{"type": "key", "data": {"down": down, "key": {"type": "qcode", "data": k}}}])

    def key(self, code, *mods):
        for m in mods:
            self.ev(m, True); time.sleep(0.08)
        self.ev(code, True); time.sleep(0.06); self.ev(code, False); time.sleep(0.06)
        for m in reversed(mods):
            self.ev(m, False); time.sleep(0.08)

    def type(self, text, delay=0.05):
        names = {" ": "spc", "-": "minus", "=": "equal", ".": "dot", ",": "comma", "/": "slash", "'": "apostrophe"}
        shifted = {"_": "minus", "+": "equal", "!": "1", "@": "2", "#": "3", "$": "4", "%": "5", "&": "7", "*": "8",
                   "(": "9", ")": "0", '"': "apostrophe", ">": "dot", "<": "comma", "|": "backslash", "~": "grave_accent"}
        for ch in text:
            if ch in shifted:
                self.key(shifted[ch], "shift")
            elif ch.isupper():
                self.key(ch.lower(), "shift")
            else:
                self.key(names.get(ch, ch))
            time.sleep(delay)

    def move(self, x, y, w, h):
        ax = lambda v, m: int(v / m * 32767)
        self.cmd("input-send-event", events=[{"type": "abs", "data": {"axis": "x", "value": ax(x, w)}},
                                             {"type": "abs", "data": {"axis": "y", "value": ax(y, h)}}])

    def click(self, x, y, w, h, hold=0.1):
        self.move(x, y, w, h); time.sleep(0.2)
        for down in (True, False):
            self.cmd("input-send-event", events=[{"type": "btn", "data": {"down": down, "button": "left"}}])
            time.sleep(hold)


n = [0]
nudge = [0]
VOID_RC = 3       # no login, no desktop, no Terminal, or nothing collected: census.py says VOID and uses the same code
result = {"name": a.name, "target": str(a.target), "esp": a.esp, "gpu": a.gpu, "idle1": a.idle1, "idle2": a.idle2}
try:
    q = Qmp(sock)

    def shot(label):
        n[0] += 1
        q.cmd("screendump", filename=str(shots / f"{n[0]:02d}-{label}.png"), format="png")
        time.sleep(0.3)

    def idle(seconds, label):
        # the pointer is nudged once a minute so the display neither sleeps nor locks; nothing is clicked
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            time.sleep(min(60, max(0, end - time.monotonic())))
            nudge[0] ^= 1
            q.move(W * 0.45 + nudge[0] * 4, H * 0.55, W, H)
        shot(label)

    # --- login --------------------------------------------------------------------------------------------------------
    typed, desk, m = None, False, None
    steady = 0
    t0 = time.monotonic()
    while time.monotonic() - t0 < 1500 and not desk:
        time.sleep(15)
        q.cmd("screendump", filename=str(frame), format="ppm")
        m = looks(frame)
        if typed is None:
            steady = steady + 1 if 90 < m["brightness"] < 200 and m["colour"] < 12 else 0
            if steady >= 2 or time.monotonic() - t0 > 480:
                q.click(m["w"] * 0.49, m["h"] * 0.8975, m["w"], m["h"])
                q.type(password); q.key("ret")
                typed = time.monotonic()
                note(f"login screen seen, password typed at {typed - t0:.0f} s")
        elif m["top"] > 185 and m["colour"] > 25:
            desk = True
            note(f"desktop seen {time.monotonic() - typed:.0f} s after typing")
        elif time.monotonic() - typed > 300:
            desk = True
            shot("assumed-desktop")
            note("desktop assumed (dark screen)")
    if not desk:
        shot("no-desktop")
        raise SystemExit("the desktop was not reached")
    W, H = m["w"], m["h"]
    result["login_s"] = round(typed - t0)
    shot("desktop")

    # --- idle ---------------------------------------------------------------------------------------------------------
    note(f"idle {a.idle1} s")
    idle(a.idle1, "idle1")

    # --- Terminal through Finder's Go to Folder, then the walk -------------------------------------------------------
    # a click on bare desktop makes Finder the front app; the screen's middle can hold a window restored at login
    # (a Terminal from the boot that made the base: Go to Folder was then typed into its shell)
    q.click(W * 0.75, H * 0.82, W, H); time.sleep(3)
    q.key("g", "meta_l", "shift"); time.sleep(8)
    q.type("/System/Applications/Utilities/Terminal.app", 0.15); time.sleep(4)
    q.key("ret"); time.sleep(12)
    # wait for Terminal to come to the front (the app name next to the Apple menu changes from Finder's) instead
    # of a fixed time: on a loaded host it opened after 45 s and the typed walk line went half to Finder (r3-vga1)
    finder = out / "finder.ppm"
    q.cmd("screendump", filename=str(finder), format="ppm")
    q.key("o", "meta_l")
    t_open = time.monotonic()
    seen = 0
    while time.monotonic() - t_open < 300:
        time.sleep(5)
        q.cmd("screendump", filename=str(frame), format="ppm")
        # only the app name: with the File menu in the box its highlight from Cmd-O passed for Terminal (kpi run 1);
        # twice in a row, so a passing change does not count
        seen = seen + 1 if changed(finder, frame, (0.042, 0.0, 0.074, 0.034)) > 0.05 else 0
        if seen == 2:
            break
    else:
        # typing now would go to whatever is in front, and the report would still look valid
        shot("no-terminal"); raise SystemExit("Terminal never came to the front: no census")
    note(f"Terminal in front after {time.monotonic() - t_open:.0f} s")
    finder.unlink()
    time.sleep(15)
    q.key("ret"); time.sleep(3)
    shot("terminal")
    vol = f"/Volumes/{a.volume}"
    # one line, nothing typed after it: under load the shell can come up after the typing, and a typed `sudo -v`
    # then threw the password and the next line away (sudo flushes the terminal's input before it asks); walk.sh
    # takes the password from the data disk itself
    if a.shutdown_only:
        q.type(f"sudo -S shutdown -h now < {vol}/pw", 0.12); q.key("ret")
        proc.wait(timeout=600)
        raise SystemExit("shut down (--shutdown-only)")
    # began: walk.sh's first program is Finder, so the app name in the menu bar changes from Terminal's; or its mark on the data disk
    term = out / "terminal.ppm"
    q.cmd("screendump", filename=str(term), format="ppm")

    def began():
        q.cmd("screendump", filename=str(frame), format="ppm")
        return changed(term, frame, (0.042, 0.0, 0.074, 0.034)) > 0.05 or \
            subprocess.run(["mdir", "-b", "-i", img, "::/walk.began"], capture_output=True).returncode == 0

    def type_line():
        q.type(f"sh {vol}/walk.sh {a.idle2} &", 0.12); q.key("ret")
    try:
        t_walk = start_walk(type_line, lambda: q.key("u", "ctrl"), began, note)
    except SystemExit:
        shot("no-walk"); raise
    finally:
        term.unlink()
    # walk.sh opens 11 apps at about 45 s each (App Store last, 90 s); Control Center and Notification Center are
    # clicked in between. Whether a panel opened is measured, not assumed: it was "nothing opened" in earlier runs.
    panels = result["panels"] = []

    def panel(label, x, box, wait):
        before = out / "before.ppm"
        q.cmd("screendump", filename=str(before), format="ppm")
        q.click(x, 14, W, H, hold=0.25); time.sleep(wait)
        q.cmd("screendump", filename=str(frame), format="ppm")
        shot(label)
        c = changed(before, frame, box)
        panels.append({"panel": label, "changed": c, "t": round(time.monotonic() - t_walk)})
        note(f"{label}: {c:.3f} of the panel area changed")
        before.unlink()
        q.key("esc"); time.sleep(3)

    time.sleep(max(0, t_walk + 150 - time.monotonic()))      # counted from the typing, as always
    shot("walk-a")
    panel("network", W * 0.823, (0.75, 0.05, 0.99, 0.45), 6)                 # the network item left of Control Center
    time.sleep(10)
    panel("control-center", W * 0.86, (0.9, 0.05, 0.99, 0.45), 6)
    time.sleep(120)
    panel("notification-center", W * 0.934, (0.9, 0.05, 0.99, 0.6), 8)   # clock: Notification Center + widgets
    time.sleep(120)
    panel("control-center-2", W * 0.86, (0.9, 0.05, 0.99, 0.45), 6)
    q.key("3", "meta_l", "shift"); time.sleep(5)                               # a screenshot by key
    note("control center, notification center, screenshot key done")
    # App Store's welcome sheet (walk.sh opens it about 460 s in): click its Continue once it shows; any other
    # welcome sheet looks different (white around its button) and is left alone. One click.
    clicks = result["continue_clicks"] = []
    while time.monotonic() - t_walk < 720 and not clicks:
        time.sleep(4)
        q.cmd("screendump", filename=str(frame), format="ppm")
        b = continue_button(frame)
        if b is None:
            continue
        shot("continue-seen")
        q.click(b[0], b[1], W, H); time.sleep(2)
        q.cmd("screendump", filename=str(frame), format="ppm")
        if continue_button(frame) == b:   # the first click only made the window key
            q.click(b[0], b[1], W, H)
        clicks.append({"x": b[0], "y": b[1], "t": round(time.monotonic() - t_walk)})
        note(f"Continue clicked at {b[0]},{b[1]}")
        time.sleep(8); shot("after-continue"); time.sleep(5)
    # the rest (end of the walk, idle, collection, shutdown) is walk.sh's; only screenshots from here on
    end = time.monotonic() + 300 + a.idle2 + 2400
    k = 0
    while proc.poll() is None and time.monotonic() < end:
        time.sleep(30)
        k += 1
        if k % 10 == 0:
            shot("wait")
    note("guest shut down" if proc.poll() is not None else "guest still running at the time limit")
except (OSError, SystemExit) as e:
    # QEMU gone (QMP closed) or no desktop: still copy out what the data disk has and clean up below
    note(f"run ended early: {e!r}")
    result["error"] = repr(e)
finally:
    if proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(timeout=30)
        except Exception:
            proc.kill()
    if viewer is not None and viewer.poll() is None:
        viewer.terminate()
    note("qemu ended")

# --- copy the data disk out --------------------------------------------------------------------------------------------
dd = out / "data"
if dd.exists():
    shutil.rmtree(dd)   # an earlier run's done.txt would make this one look complete
dd.mkdir()
cp = subprocess.run(["mcopy", "-s", "-n", "-i", img, "::/", str(dd)], capture_output=True, text=True)
result["mcopy_rc"] = cp.returncode
if (dd / "pw").exists():   # walk.sh deletes it; a run that never got there leaves it
    (dd / "pw").unlink()
    subprocess.run(["mdel", "-i", img, "::/pw"], capture_output=True)
result["events"] = events
result["collected"] = (dd / "out" / "done.txt").exists()
(out / "run.json").write_text(json.dumps(result, indent=1))
if not a.keep:
    for p in (overlay, data, nvram, frame, sock, out / "vnc.sock"):
        if p.exists():
            p.unlink()
print("census_vm.py done:", out, "collected" if result["collected"] else "NOT collected", flush=True)
if a.shutdown_only:
    sys.exit(0 if "(--shutdown-only)" in result.get("error", "") else VOID_RC)
if not result["collected"]:
    print("VOID:", result.get("error", "the guest never finished the walk and the collection"), flush=True)
    sys.exit(VOID_RC)
