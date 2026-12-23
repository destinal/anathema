#!/usr/bin/env python3
"""Download Realtek's RTL8852CE Wi-Fi firmware from linux-firmware (pinned release, checked hashes).

The blob is Realtek's, redistributable with its licence (LICENCE.rtlwifi_firmware.txt), so it is fetched at build time
and never committed. The licence text has to go with anything that contains it.

usage: fetch_firmware_rtw89.py OUTDIR
"""
import hashlib
import os
import sys
import urllib.request

BASE = "https://gitlab.com/kernel-firmware/linux-firmware/-/raw/20261124/"
FILES = {
    "LICENSES/LICENCE.rtlwifi_firmware.txt": "licence",
    "rtw89/rtw8852c_fw-2.bin": "RTL8852CE firmware",
}
HASHES = {
    "LICENCE.rtlwifi_firmware.txt": "a61351665b4f264f6c631364f85b907d8f8f41f8b369533ef4021765f9f3b62e",
    "rtw8852c_fw-2.bin": "b370e235c09816cde0ef466729a2c7b89fd8056a2a3fad8d1c1261026a57425f",
}


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    out = sys.argv[1]
    os.makedirs(out, exist_ok=True)
    for src in FILES:
        name = os.path.basename(src)
        path = os.path.join(out, name)
        if os.path.exists(path):
            with open(path, "rb") as f:
                if sha256(f.read()) == HASHES[name]:
                    print("ok      ", name)
                    continue
        with urllib.request.urlopen(BASE + src, timeout=120) as r:
            data = r.read()
        if sha256(data) != HASHES[name]:
            sys.exit(f"{name}: hash mismatch, not saved")
        with open(path + ".part", "wb") as f:
            f.write(data)
        os.replace(path + ".part", path)
        print("fetched ", name)


if __name__ == "__main__":
    main()
