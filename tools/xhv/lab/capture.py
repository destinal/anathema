#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Screen grabs of the test PC through a USB HDMI capture card (UVC), for the boot loop. Files only: nothing is
shown on this PC's screen. The device is picked by its name, never by number, so a webcam is never grabbed by
mistake.

    capture.py list
    capture.py grab --name "USB Video" OUT.png
"""

import argparse
import glob
import os
import subprocess
import sys

# names that are cameras, not capture cards: refused unless asked for by full name
NOT_CAPTURE = ("webcam", "c270", "camera", "facetime")


def devices():
    out = []
    for d in sorted(glob.glob("/sys/class/video4linux/video*")):
        try:
            name = open(os.path.join(d, "name")).read().strip()
            index = int(open(os.path.join(d, "index")).read().strip() or 0)
        except OSError:
            continue
        out.append(("/dev/" + os.path.basename(d), name, index))
    return out


def find(name):
    """The capture node (index 0: the video stream, not the metadata node) whose name contains `name`."""
    hits = [(dev, n) for dev, n, idx in devices() if idx == 0 and name.lower() in n.lower()]
    if not hits:
        return None
    dev, n = hits[0]
    if any(w in n.lower() for w in NOT_CAPTURE) and name.lower() != n.lower():
        raise SystemExit(f"{dev} ({n}) looks like a camera, not a capture card; give its full name to use it anyway")
    return dev


def grab(dev, path, timeout=15):
    """One frame to `path` (PNG). True on success."""
    r = subprocess.run(["ffmpeg", "-nostdin", "-hide_banner", "-loglevel", "error", "-f", "v4l2", "-i", dev,
                        "-frames:v", "1", "-y", path], timeout=timeout, capture_output=True)
    return r.returncode == 0 and os.path.exists(path)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("cmd", choices=["list", "grab"])
    ap.add_argument("out", nargs="?")
    ap.add_argument("--name", default="")
    a = ap.parse_args()
    if a.cmd == "list":
        for dev, n, idx in devices():
            print(f"{dev}  index {idx}  {n}")
        return
    dev = find(a.name) if a.name else None
    if not dev or not a.out:
        sys.exit("grab needs --name (part of the capture card's name, see list) and OUT.png")
    print("ok" if grab(dev, a.out) else "failed")


if __name__ == "__main__":
    main()
