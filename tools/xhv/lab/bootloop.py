#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Boot loop harness: power on -> watch the serial link for milestones -> on a timeout, cycle and try again.

    bootloop.py --link com1 --tries 5 [--upload stage1.efi] [--until kernel] [--reason "hv bring-up"]

Each try: tell serlog a new boot starts, switch the power on (power.py, or --on-cmd/--off-cmd for a VM), follow
the raw link (LAB/logs/serial/LINK/link.sock), and match milestones in order, each with its own timeout counted
from the previous one. With --upload, when stage0 says hello the image is sent with xconsole's `load` (stage0
speaks the console protocol), so a new stage1 boots without rewriting the stick. A try ends at --until (success)
or at a timeout (power off, next try). A try in which nothing at all arrived counts as silent; 3 silent tries in a
row stop the loop (exit 3) and must be reported to the coordinator before anything else is switched on.
Results: LAB/logs/bootloop.jsonl.
"""

import argparse
import datetime
import json
import os
import re
import socket
import subprocess
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import capture  # noqa: E402

HERE = os.path.dirname(os.path.abspath(__file__))
XCONSOLE = os.path.join(HERE, "..", "..", "xconsole", "xconsole.py")

# (name, pattern, timeout from the previous milestone, optional)
MILESTONES = [
    ("stage0", rb"anathema-stage0: hello", 90, True),
    ("xboot", rb"anathema-xboot: start", 60, False),
    ("ebs", rb"anathema-xboot: exiting boot services", 240, False),
    ("hv", rb"xhv: launching the guest", 30, True),
    ("kernel", rb"Darwin Kernel Version|xnu-", 60, False),
    ("launchd", rb"launchd", 120, True),
    ("userspace", rb"hello from launchd|loginwindow|WindowServer", 300, True),
]
FATAL = rb"panic\(|xhv: (triple fault|guest stopped)|MACH Reboot|Debugger called"


def lab_dir(a):
    return os.path.abspath(os.path.expanduser(a.lab or os.environ.get("XHV_LAB") or "~/xhv-lab"))


def now():
    return datetime.datetime.now().astimezone().isoformat(timespec="seconds")


def ctl(lab, link, req):
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.connect(os.path.join(lab, "logs", "serial", link, "ctl.sock"))
    s.sendall(req.encode())
    return json.loads(s.makefile().readline())


def run(cmd):
    print(f"bootloop: $ {cmd}", flush=True)
    return subprocess.run(cmd, shell=True).returncode


def plug_watts(lab):
    p = os.path.join(HERE, "power.py")
    out = subprocess.run([sys.executable, p, "--lab", lab, "power"], capture_output=True, text=True).stdout
    m = re.search(r"watts=([0-9.]+)", out)
    return float(m.group(1)) if m else None


def power(a, lab, on, reason):
    """The lab's power scheme (XPS 8700, AC recovery off, Wake-on-LAN on): off = a 5 s mains cut that leaves the
    relay on (the PC then sits in standby), on = Wake-on-LAN, judged by the plug's power reading; when WoL does not
    bring it up, one more 5 s cut re-arms the NIC and WoL is tried again. --no-wake: plain relay on/off."""
    if on and a.on_cmd:
        return run(a.on_cmd)
    if not on and a.off_cmd:
        return run(a.off_cmd)
    p = os.path.join(HERE, "power.py")
    pw = lambda *args: subprocess.run([sys.executable, p, "--lab", lab, "--reason", reason, *args]).returncode
    if not on:
        return pw("--off-secs", f"{a.off_secs:g}", "poweroff") if not a.no_wake else pw("off")
    if a.no_wake:
        return pw("on")
    for attempt in range(2):
        if attempt:
            print("bootloop: no rise in power after WoL; a 5 s mains cut, then WoL again", flush=True)
            # the PC never started (no power rise), so this cut is not one during POST
            pw("--force", "--off-secs", f"{a.off_secs:g}", "poweroff")
            time.sleep(3)
        pw("wake")
        for _ in range(a.wake_wait // 3):
            time.sleep(3)
            w = plug_watts(lab)
            if w is not None and w >= a.wake_watts:
                print(f"bootloop: on by WoL ({w:.0f} W)", flush=True)
                return 0
    print("bootloop: the PC did not come on (WoL twice, one mains cut between)", flush=True)
    return 1


def silent(lab, n=None):
    p = os.path.join(lab, "state", "silent-boots")
    if n is None:
        try:
            return int(open(p).read().strip() or 0)
        except (OSError, ValueError):
            return 0
    os.makedirs(os.path.dirname(p), exist_ok=True)
    open(p, "w").write(f"{n}\n")


def upload(a, lab, sock_path):
    print(f"bootloop: uploading {a.upload}", flush=True)
    return subprocess.run([sys.executable, XCONSOLE, "--dev", sock_path, "load", a.upload], timeout=a.upload_timeout).returncode


def one_try(a, lab, k, until):
    d = os.path.join(lab, "logs", "serial", a.link)
    rep = ctl(lab, a.link, f"newboot bootloop try {k}: {a.reason}")
    res = {"time": now(), "try": k, "reason": a.reason, "log": rep.get("file"), "reached": [], "bytes": 0, "shots": []}
    cam = capture.find(a.capture) if a.capture else None
    last_shot = [time.monotonic()]

    def shot(tag):
        if not cam:
            return
        path = rep["file"][:-4] + f"-{tag}.png"
        try:
            if capture.grab(cam, path):
                res["shots"].append(path)
        except Exception:
            pass
        last_shot[0] = time.monotonic()
    # follow the boot's log file (serlog writes every byte there), so nothing is missed while xconsole has the link
    logf = open(rep["file"], "rb")
    if power(a, lab, True, f"bootloop try {k}: {a.reason}") != 0:
        res["result"] = "power on failed"
        return res
    buf = b""
    idx = 0
    t_last = time.monotonic()
    uploaded = False
    while True:
        data = logf.read()
        if not data:
            time.sleep(0.3)
        else:
            # count device bytes only, not serlog's own "====" lines
            res["bytes"] += sum(len(l) for l in data.split(b"\n") if l and b"] ====" not in l and b"] [+" in l)
            buf = (buf + data)[-262144:]
        if cam and time.monotonic() - last_shot[0] > a.capture_every:
            shot(f"{int(time.monotonic() - t_last)}s-after-{res['reached'][-1][0] if res['reached'] else 'power-on'}")
        m = re.search(FATAL, buf)
        if m:
            res["result"] = "fatal: " + m.group(0).decode(errors="replace")
            shot("fatal")
            break
        # match the next milestone; an optional one may be passed over by a later one
        progressed = True
        while progressed and idx < len(MILESTONES):
            progressed = False
            for j in range(idx, len(MILESTONES)):
                name, pat, _t, _opt = MILESTONES[j]
                mm = re.search(pat, buf)
                if mm:
                    res["reached"].append([name, round(time.monotonic() - t_last, 1)])
                    print(f"bootloop: try {k}: {name}", flush=True)
                    shot(name)
                    buf = buf[mm.end():]
                    idx = j + 1
                    t_last = time.monotonic()
                    progressed = True
                    if name == "stage0" and a.upload and not uploaded:
                        uploaded = True
                        res["upload"] = upload(a, lab, os.path.join(d, "link.sock"))
                        t_last = time.monotonic()
                    break
                if not MILESTONES[j][3]:
                    break
        if until in [r[0] for r in res["reached"]]:
            res["result"] = "ok"
            break
        if idx >= len(MILESTONES):
            res["result"] = "ok"
            break
        if time.monotonic() - t_last > MILESTONES[idx][2]:
            res["result"] = f"timeout waiting for {MILESTONES[idx][0]}"
            shot("timeout")
            break
    logf.close()
    return res


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--lab")
    ap.add_argument("--link", default="com1")
    ap.add_argument("--tries", type=int, default=3)
    ap.add_argument("--until", default="userspace", help="milestone that ends a try successfully")
    ap.add_argument("--upload", help="EFI image to send when stage0 says hello")
    ap.add_argument("--upload-timeout", type=int, default=900)
    ap.add_argument("--reason", default="boot loop")
    ap.add_argument("--off-secs", type=float, default=120, help="mains cut of a poweroff (60 s was too short on the Dell right after a shutdown)")
    ap.add_argument("--keep-on", action="store_true", help="leave the machine running after a successful try")
    ap.add_argument("--on-cmd", help="instead of power.py on (e.g. a VM start)")
    ap.add_argument("--off-cmd", help="instead of power.py off")
    ap.add_argument("--no-wake", action="store_true", help="plain relay on/off instead of poweroff + Wake-on-LAN")
    ap.add_argument("--wake-wait", type=int, default=30, help="seconds to see the plug's power rise after WoL (seen: 10-25 s)")
    ap.add_argument("--wake-watts", type=float, default=30, help="power draw that means the PC is on (idle off ~1-3 W)")
    ap.add_argument("--capture", help="part of the HDMI capture card's name (capture.py list): screen grabs per try")
    ap.add_argument("--capture-every", type=float, default=30, help="seconds between grabs between milestones")
    a = ap.parse_args()
    lab = lab_dir(a)
    held = os.path.join(lab, "state", "power-hold")
    if os.path.exists(held) and not (a.on_cmd or a.off_cmd):
        sys.exit(f"refused: power actions are held ({open(held).read().strip()}); `power.py release` first")
    os.makedirs(os.path.join(lab, "logs"), exist_ok=True)
    for k in range(1, a.tries + 1):
        if silent(lab) >= 3:
            print("bootloop: STOP: 3 boots in a row with nothing on serial. Tell the coordinator.", flush=True)
            sys.exit(3)
        res = one_try(a, lab, k, a.until)
        silent(lab, silent(lab) + 1 if res["bytes"] == 0 else 0)
        res["silent_in_a_row"] = silent(lab)
        with open(os.path.join(lab, "logs", "bootloop.jsonl"), "a") as f:
            f.write(json.dumps(res) + "\n")
        print(f"bootloop: try {k}: {res['result']} (reached {[r[0] for r in res['reached']]}, {res['bytes']} bytes)", flush=True)
        if res["result"] == "ok" and a.keep_on:
            return
        power(a, lab, False, f"bootloop try {k} ended: {res['result']}")
        if res["result"] == "ok":
            return
        time.sleep(a.off_secs)
    sys.exit(1)


if __name__ == "__main__":
    main()
