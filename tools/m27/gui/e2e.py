#!/usr/bin/env python3
"""A whole installation in QEMU, as a person does it, and the first start of what it installed.

    e2e.py STICK.img TARGET.raw --license-sha256 HEX --out DIR [--size-gib 200] [--mem 8192] [--smp 8]
           [--visible] [--skip-boot] [--boot-only]

Stage 1 boots the installer's USB stick image, switches its debug port on (a line in the stick copy's
anathema/cmdline.txt, with a token made for this run) and clicks through it by the labels on the screen: check,
license, drive, erase, account. It waits for "Done", saves the stage times, the peaks, the log and a screenshot of
every screen, and switches the guest off. Stage 2 boots the target disk alone, waits for the login window, types
the password and waits for the desktop, taking a screenshot every 15 seconds.

The license: this script never agrees to a text nobody read. --license-sha256 is the digest of Apple's license as
the installer shows it (the License screen and `anathema-installer-debug state` print it) and says that the person
running the test has read and accepted exactly that text. Any other text on the screen stops the run.

What the two stages prove is in the files they leave in DIR: install.json, install.log, shots/*.png, boot/*.png and
boot/serial.log. "login window" and "desktop" are told from the screenshots by simple measures (see `looks_like`);
look at the pictures before saying a system works.

Needs: qemu-system-x86_64 with KVM, OVMF, mtools (to write cmdline.txt into the stick copy). The target is a sparse
file; with discard it holds about 20 GB at the end.
"""
import argparse
import importlib.util
import json
import os
import secrets
import shutil
import socket
import subprocess
import sys
import time
from importlib.machinery import SourceFileLoader
from pathlib import Path

HERE = Path(__file__).resolve().parent
OVMF = [("/usr/share/edk2/x64/OVMF_CODE.4m.fd", "/usr/share/edk2/x64/OVMF_VARS.4m.fd"), ("/usr/share/OVMF/OVMF_CODE_4M.fd", "/usr/share/OVMF/OVMF_VARS_4M.fd"),
        ("/usr/share/OVMF/OVMF_CODE.fd", "/usr/share/OVMF/OVMF_VARS.fd"), ("/usr/share/edk2/ovmf/OVMF_CODE.fd", "/usr/share/edk2/ovmf/OVMF_VARS.fd")]


def client():
    loader = SourceFileLoader("anathema_installer_debug", str(HERE / "anathema-installer-debug"))
    spec = importlib.util.spec_from_loader(loader.name, loader)
    mod = importlib.util.module_from_spec(spec)
    loader.exec_module(mod)
    return mod


class Qmp:
    def __init__(self, path):
        for _ in range(100):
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

    def key(self, code, shift=False):
        ev = lambda k, down: self.cmd("input-send-event", events=[{"type": "key", "data": {"down": down, "key": {"type": "qcode", "data": k}}}])
        # the modifier first and last, a moment apart: sent at the same instant, a guest can miss it
        if shift:
            ev("shift", True); time.sleep(0.06)
        ev(code, True); time.sleep(0.05); ev(code, False); time.sleep(0.05)
        if shift:
            ev("shift", False); time.sleep(0.06)

    def type(self, text):
        names = {" ": "spc", "-": "minus", "=": "equal", ".": "dot", ",": "comma", "/": "slash"}
        shifted = {"_": "minus", "+": "equal", "!": "1", "@": "2", "#": "3", "$": "4", "%": "5"}
        for ch in text:
            if ch in shifted:
                self.key(shifted[ch], True)
            else:
                self.key(names.get(ch, ch.lower()), ch.isupper())

    def click(self, x, y, width, height):
        ax = lambda v, m: int(v / m * 32767)
        self.cmd("input-send-event", events=[{"type": "abs", "data": {"axis": "x", "value": ax(x, width)}}, {"type": "abs", "data": {"axis": "y", "value": ax(y, height)}}])
        time.sleep(0.15)
        for down in (True, False):
            self.cmd("input-send-event", events=[{"type": "btn", "data": {"down": down, "button": "left"}}])
            time.sleep(0.1)

    def shot(self, path, fmt="png"):
        self.cmd("screendump", filename=str(path), format=fmt)
        time.sleep(0.3)


def ppm(path):
    """(width, height, bytes) of a binary PPM as QEMU writes it."""
    d = Path(path).read_bytes()
    parts, pos = [], 0
    while len(parts) < 4:
        end = pos
        while d[end:end + 1] not in (b" ", b"\n", b"\t"):
            end += 1
        if d[pos:pos + 1] == b"#":
            end = d.index(b"\n", pos)
        else:
            parts.append(d[pos:end])
        pos = end + 1
    return int(parts[1]), int(parts[2]), d[pos:]


def looks_like(path):
    """Measures of a screen picture: its mean brightness, how colourful it is, and the brightness of its top rows.
    The start-up screens are dark; the login window is a mid grey picture with little colour in it; the desktop has a
    light menu bar across the top and a colourful wallpaper under it."""
    w, h, px = ppm(path)
    step = max(1, (w * h) // 20000)
    n = bright = colour = 0
    for i in range(0, w * h, step):
        r, g, b = px[3 * i], px[3 * i + 1], px[3 * i + 2]
        bright += r + g + b
        colour += max(r, g, b) - min(r, g, b)
        n += 1
    top = [px[3 * (y * w + x) + c] for y in range(4, 20, 4) for x in range(w // 4, 3 * w // 4, 16) for c in range(3)]
    return {"brightness": bright / (3 * n), "colour": colour / n, "top": sum(top) / len(top), "size": (w, h)}


def qemu(args, name, out, disk_args, visible, mem, smp, cpu):
    code, vars_ = args.ovmf_code, args.ovmf_vars
    nvram = out / f"{name}-vars.fd"
    shutil.copyfile(vars_, nvram)
    cmd = [os.getenv("QEMU", "qemu-system-x86_64"), "-name", f"anathema-gui-e2e-{name}", "-machine", "q35,accel=kvm" + (",sata=off" if name == "boot" else ""), "-cpu", cpu,
           "-m", str(mem), "-smp", str(smp), "-vga", "std", "-display", "gtk,grab-on-hover=off" if visible else "none",
           "-drive", f"if=pflash,format=raw,readonly=on,file={code}", "-drive", f"if=pflash,format=raw,file={nvram}",
           "-qmp", f"unix:{out / (name + '-qmp.sock')},server,nowait", "-serial", f"file:{out / name / 'serial.log'}",
           "-device", "qemu-xhci,id=xhci", "-device", "usb-kbd,bus=xhci.0", "-device", "usb-tablet,bus=xhci.0", "-no-reboot"] + disk_args
    (out / name).mkdir(parents=True, exist_ok=True)
    sock = out / (name + "-qmp.sock")
    if sock.exists():
        sock.unlink()
    return subprocess.Popen(cmd)


def install(a, out):
    dbg = client()
    token = secrets.token_urlsafe(18)
    password = "e2e-" + secrets.token_hex(5)
    pw = out / "password"
    pw.touch(mode=0o600)
    pw.write_text(password + "\n")
    stick = out / "stick.img"
    shutil.copyfile(a.image, stick)
    line = out / "cmdline.txt"
    line.write_text(f"anathema.debug=7000,{token}\r\n")
    # the stick's one partition starts at 1 MiB (image/mkimage.py)
    subprocess.run(["mcopy", "-o", "-i", f"{stick}@@1048576", str(line), "::anathema/cmdline.txt"], check=True, env={**os.environ, "MTOOLS_SKIP_CHECK": "1"})
    line.unlink()
    with open(a.target, "xb") as f:
        f.truncate(a.size_gib << 30)
    port = a.port
    disks = ["-drive", f"if=none,id=stick,readonly=on,format=raw,file={stick}", "-device", "usb-storage,bus=xhci.0,drive=stick,bootindex=0",
             "-drive", f"if=none,id=target,format=raw,file={a.target},discard=unmap,detect-zeroes=unmap,cache=none,aio=native", "-device", "nvme,serial=ANATHEMAE2E01,drive=target",
             "-netdev", f"user,id=n0,hostfwd=tcp:127.0.0.1:{port}-:7000", "-device", "e1000e,netdev=n0", "-device", "virtio-rng-pci"]
    shots = out / "shots"
    shots.mkdir(exist_ok=True)
    t_power = time.monotonic()
    proc = qemu(a, "install", out, disks, a.visible, a.mem, a.smp, "host")
    result = {"ok": False}
    try:
        d = None
        for _ in range(180):
            try:
                d = dbg.Debug("127.0.0.1", port, token)
                break
            except OSError:
                if proc.poll() is not None:
                    raise SystemExit("QEMU ended before the installer answered")
                time.sleep(1)
        if d is None:
            raise SystemExit("the installer's debug port did not answer within 3 minutes")
        result["seconds to the installer"] = round(time.monotonic() - t_power, 1)
        n = [0]

        def shot(name):
            n[0] += 1
            d.screenshot(str(shots / f"{n[0]:02d}-{name}.png"))

        st = d.wait(test=lambda s: s["network"]["phase"] == "Online" and s["network"]["apple"] == "Ok", timeout=120)
        result["versions"] = st.get("versions")
        result["translator"] = st["translator"]
        if st["translator"]["backend"] != "cranelift":
            raise SystemExit(f"the translator is not Cranelift: {st['translator']}")
        shot("welcome")
        d.click("Begin")
        d.wait(test=lambda s: s["ui"]["screen"] == "ThisPc" and s["hardware"]["done"])
        shot("check")
        d.click("Next")
        st = d.wait(test=lambda s: s["ui"]["screen"] == "Licence" and s["licence"]["status"] == "ready", timeout=120)
        shot("license")
        if st["licence"]["sha256"] != a.license_sha256.lower():
            raise SystemExit(f"the license on the screen has sha256 {st['licence']['sha256']}, not the one given: read it, and pass its digest only if you accept it")
        d.click("Agree")
        st = d.wait(test=lambda s: s["ui"]["screen"] == "Disk" and len(s["disks"]) > 0)
        usable = [x for x in st["disks"] if x["refusal"] is None]
        if len(usable) != 1 or usable[0]["serial"] != "ANATHEMAE2E01":
            raise SystemExit(f"expected exactly the test drive to be offered: {[(x['id'], x['serial'], x['refusal']) for x in st['disks']]}")
        if not any(x["refusal"] == "BootMedium" for x in st["disks"]):
            raise SystemExit("the installer's own stick is not recognised as its boot medium")
        shot("drive")
        d.click("Install…")
        time.sleep(2.6)  # the answer that erases is not taken sooner than this
        shot("erase")
        d.click("Erase and install")
        d.wait(test=lambda s: s["ui"]["screen"] == "Account")
        d.click("Full name"); d.type("Ada Lovelace")
        d.click("Password"); d.type(password)
        d.click("Repeat password"); d.type(password)
        time.sleep(1)
        shot("account")
        d.click("Install")
        d.wait(test=lambda s: s["ui"]["screen"] == "Install")
        last = 0
        while True:
            st = d.state()
            i = st["install"]
            if st["ui"]["screen"] == "Done" or i["phase"] in ("Done", "Failed", "Stopped") or i["failure"]:
                break
            if time.monotonic() - last > 300:
                last = time.monotonic()
                shot("install")
            if proc.poll() is not None:
                raise SystemExit("QEMU ended during the installation")
            time.sleep(10)
        shot("end")
        log = d.call("logs", since=0)["lines"]
        (out / "install.log").write_text("".join(f"{l['t']:9.1f} {l['source']:9} {l['level']:5} {l['text']}\n" for l in log))
        if password in (out / "install.log").read_text():
            raise SystemExit("the account password is in the installer's log")
        result.update({"ok": i["phase"] == "Done", "phase": i["phase"], "failure": i["failure"], "seconds": round(i["elapsed"], 1), "peak_ram_mib": i["peak_ram_mib"],
                       "peak_build_area_mib": i["peak_scratch_mib"], "stages": [{k: s[k] for k in ("id", "title", "state", "secs", "done", "total", "unit")} for s in i["stages"]],
                       "user": i["user"]})
        if result["ok"]:
            d.click("Shut down", kind="button")
            try:
                proc.wait(timeout=60)
            except subprocess.TimeoutExpired:
                pass
    finally:
        if proc.poll() is None:
            proc.terminate()
            proc.wait()
        (out / "install.json").write_text(json.dumps(result, indent=1) + "\n")
    print(json.dumps(result, indent=1))
    if not result["ok"]:
        raise SystemExit("the installation did not finish")
    return result


def boot(a, out):
    password = (out / "password").read_text().strip()
    disks = ["-drive", f"if=none,id=target,format=raw,file={a.target},discard=unmap,cache=none,aio=native", "-device", "nvme,serial=ANATHEMAE2E01,drive=target,bootindex=0",
             "-netdev", "user,id=n0", "-device", "e1000e,netdev=n0"]
    bdir = out / "boot"
    bdir.mkdir(exist_ok=True)
    # the machine the project's QEMU runs use for macOS
    proc = qemu(a, "boot", out, disks, a.visible, a.boot_mem, a.boot_smp, os.getenv("CPU", "Haswell-noTSX,stepping=3"))
    result = {"login_window_s": None, "desktop_s": None}
    t0 = time.monotonic()
    try:
        q = Qmp(out / "boot-qmp.sock")
        frame = bdir / "frame.ppm"
        n, steady, typed = 0, 0, None
        while time.monotonic() - t0 < a.seconds and proc.poll() is None:
            time.sleep(15)
            n += 1
            t = int(time.monotonic() - t0)
            q.shot(frame, "ppm")
            m = looks_like(frame)
            q.shot(bdir / f"{n:03d}-{t}s.png")
            print(f"{t:5d} s  brightness {m['brightness']:.0f}  colour {m['colour']:.0f}  top {m['top']:.0f}", flush=True)
            if typed is None:
                # a mid grey, nearly colourless picture twice in a row: the login window, waiting
                steady = steady + 1 if 90 < m["brightness"] < 200 and m["colour"] < 12 else 0
                if steady >= 2:
                    result["login_window_s"] = t
                    w, h = m["size"]
                    q.click(w * 0.49, h * 0.8975, w, h)  # the password field
                    q.type(password)
                    q.key("ret")
                    typed = time.monotonic()
            elif m["top"] > 185 and m["colour"] > 25:
                # a light bar across the top and a colourful picture under it: the desktop with its menu bar
                result["desktop_s"] = t
                time.sleep(20)
                q.shot(bdir / "desktop.png")
                break
        log = (bdir / "serial.log").read_bytes() if (bdir / "serial.log").exists() else b""
        result["serial"] = {"cluster_pageout": log.count(b"cluster_pageout"), "crashed": log.count(b"crashed:"), "panic": log.count(b"panic(cpu")}
    finally:
        if proc.poll() is None:
            proc.terminate()
            proc.wait()
        frame = bdir / "frame.ppm"
        if frame.exists():
            frame.unlink()
        (out / "boot.json").write_text(json.dumps(result, indent=1) + "\n")
    print(json.dumps(result, indent=1))
    if result["desktop_s"] is None:
        raise SystemExit("the desktop was not recognised: look at the screenshots in " + str(bdir))
    return result


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("image", type=Path, help="the installer's USB stick image")
    ap.add_argument("target", type=Path, help="the disk to install to: a new sparse file")
    ap.add_argument("--license-sha256", help="the digest of the license text you have read and accept")
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--size-gib", type=int, default=200)
    ap.add_argument("--mem", type=int, default=8192)
    ap.add_argument("--smp", type=int, default=8)
    ap.add_argument("--boot-mem", type=int, default=8192)
    ap.add_argument("--boot-smp", type=int, default=4)
    ap.add_argument("--seconds", type=int, default=900, help="how long the first start may take")
    ap.add_argument("--port", type=int, default=47411, help="local port forwarded to the installer's debug port")
    ap.add_argument("--visible", action="store_true", help="show the guest in a window (it takes no keyboard or mouse unless clicked)")
    ap.add_argument("--skip-boot", action="store_true")
    ap.add_argument("--boot-only", action="store_true", help="the target is already installed (DIR/password has its password)")
    ap.add_argument("--no-slot-check", action="store_true", help="start although another QEMU is running")
    ap.add_argument("--ovmf-code")
    ap.add_argument("--ovmf-vars")
    a = ap.parse_args()
    if not a.ovmf_code:
        found = next(((c, v) for c, v in OVMF if os.path.exists(c) and os.path.exists(v)), None)
        if not found:
            raise SystemExit("OVMF not found: pass --ovmf-code and --ovmf-vars")
        a.ovmf_code, a.ovmf_vars = found
    if not a.no_slot_check and subprocess.run(["pgrep", "-f", "^qemu-system"], stdout=subprocess.DEVNULL).returncode != 1:
        raise SystemExit("another QEMU is running (one VM at a time on a shared machine; --no-slot-check if you hold a slot)")
    a.out.mkdir(parents=True, exist_ok=True)
    if not a.boot_only:
        if not a.license_sha256:
            raise SystemExit("--license-sha256 is needed: see the top of this file")
        install(a, a.out)
    if not a.skip_boot:
        boot(a, a.out)


if __name__ == "__main__":
    main()
