#!/usr/bin/env python3
# Checks that a built file carries no byte run of any pinned NVIDIA file: the check for builds we distribute
# (ANV_NO_FIRMWARE=1). Every file on tools/firmware.list that FWDIR holds with its pinned SHA-256 is cut into
# overlapping 32-byte windows (stride 8); windows with fewer than 12 distinct byte values (padding, zero runs, short
# repeats any binary may have) are skipped; any other window found in the binary fails the check.
#
#   tools/check-no-firmware.py BINARY FWDIR [LIST]      exit 0: none found; 1: found (says which file and offset);
#                                                       2: FWDIR holds none of the pinned files (nothing to check with)
# SPDX-License-Identifier: MIT
import hashlib
import os
import sys

W, STRIDE, DISTINCT = 32, 8, 12


def main():
    if len(sys.argv) not in (3, 4):
        sys.exit('usage: check-no-firmware.py BINARY FWDIR [LIST]')
    binary, fwdir = sys.argv[1], sys.argv[2]
    lst = sys.argv[3] if len(sys.argv) == 4 else os.path.join(os.path.dirname(os.path.abspath(__file__)), 'firmware.list')
    blob = open(binary, 'rb').read()
    seen, files, windows = set(), 0, 0
    for line in open(lst):
        f = line.split()
        if len(f) != 4 or line.startswith(('#', 'commit ')):
            continue
        name, _, size, sha = f
        path = os.path.join(fwdir, name)
        if sha in seen or not os.path.isfile(path):
            continue
        data = open(path, 'rb').read()
        if len(data) != int(size) or hashlib.sha256(data).hexdigest() != sha:
            print(f'check-no-firmware: {path} is not the pinned file; not used', file=sys.stderr)
            continue
        seen.add(sha)
        files += 1
        for off in range(0, max(len(data) - W, 0) + 1, STRIDE):
            win = data[off:off + W]
            if len(set(win)) < DISTINCT:
                continue
            windows += 1
            at = blob.find(win)
            if at >= 0:
                print(f'check-no-firmware: {binary} holds bytes of {name} (file offset {off:#x}, binary offset {at:#x})')
                return 1
    if not files:
        print(f'check-no-firmware: no pinned file in {fwdir}: nothing to check with', file=sys.stderr)
        return 2
    print(f'check-no-firmware: {os.path.basename(binary)}: none of {files} distinct pinned files ({windows} windows of '
          f'{W} bytes) found')
    return 0


sys.exit(main())
