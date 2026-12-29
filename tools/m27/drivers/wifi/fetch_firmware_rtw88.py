#!/usr/bin/env python3
"""Download the firmware of Realtek's Wi-Fi 5 cards from linux-firmware (pinned release, checked hashes): RTL8821CE,
RTL8822BE, RTL8822CE, RTL8723DE and RTL8723BE.

The blobs are Realtek's, redistributable with their licence (LICENCE.rtlwifi_firmware.txt), so they are fetched at build
time and never committed. The licence text has to go with anything that contains them.

usage: fetch_firmware_rtw88.py OUTDIR
"""
import hashlib
import os
import sys
import urllib.request

BASE = "https://gitlab.com/kernel-firmware/linux-firmware/-/raw/20261124/"
FILES = {
    "LICENSES/LICENCE.rtlwifi_firmware.txt": "licence",
    "rtlwifi/rtl8723befw_36.bin": "RTL8723BE firmware",
    "rtw88/rtw8723d_fw.bin": "RTL8723DE firmware",
    "rtw88/rtw8821c_fw.bin": "RTL8821CE firmware",
    "rtw88/rtw8822b_fw.bin": "RTL8822BE firmware",
    "rtw88/rtw8822c_fw.bin": "RTL8822CE firmware",
}
HASHES = {
    "LICENCE.rtlwifi_firmware.txt": "a61351665b4f264f6c631364f85b907d8f8f41f8b369533ef4021765f9f3b62e",
    "rtl8723befw_36.bin": "adba42ade555a5e4383373b76706443f27bf0f006fbc296a640c7155192febf2",
    "rtw8723d_fw.bin": "9c64e079815a333a3f7b731be7cc0be65206ebc883891659dc8ff5ed36a5e2f5",
    "rtw8821c_fw.bin": "2ef409bc418549fcf294061dd0cae1fc22fd9da79b60524950b25de18732f3f0",
    "rtw8822b_fw.bin": "a72da690597bfa99d8eb6fc2ab090d18d8ad92ac2befd35db1c9e3662d8d8418",
    "rtw8822c_fw.bin": "3deecb31210986d98cdbfb000391e08d602a6eee4ffc883969faa2b907ab03ba",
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
