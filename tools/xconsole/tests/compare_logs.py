#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
#
# Compares the loader's part of two QEMU serial logs (from its banner to the jump into the kernel), with the values
# that change from boot to boot masked: addresses the firmware hands out, measured clock rates, timings. Used to show
# that a loader with the console `off` (or listening and never woken) prepares the same boot as upstream's.
#
#   compare_logs.py A.log B.log

import difflib
import re
import sys

START = "anathema-xboot: native x86_64 macOS kernel loader"
END = "anathema-xboot: kernel copied, jumping"


def loader_part(path):
    text = open(path, "rb").read().decode("utf-8", "replace").replace("\r", "")
    # the last complete loader run in the log
    end = text.rfind(END)
    start = text.rfind(START, 0, end)
    if start < 0 or end < 0:
        raise SystemExit(f"{path}: no complete loader run")
    lines = text[start:end + len(END)].split("\n")
    out = []
    for l in lines:
        l = re.sub(r"\x1b\[[0-9;=?]*[a-zA-Z]", "", l)            # firmware terminal escapes
        l = re.sub(r"0x[0-9a-f]{6,}", "0x…", l)                  # addresses
        l = re.sub(r"\b\d+ (ms|MHz|kHz|Hz)\b", r"N \1", l)        # measured rates and times
        l = re.sub(r"FSBFrequency \d+", "FSBFrequency N", l)
        l = re.sub(r"(ratio) \d+", r"\1 N", l)
        out.append(l.rstrip())
    return out


def main():
    a, b = loader_part(sys.argv[1]), loader_part(sys.argv[2])
    diff = list(difflib.unified_diff(a, b, sys.argv[1], sys.argv[2], lineterm="", n=0))
    print(f"{len(a)} and {len(b)} lines")
    print("\n".join(diff) if diff else "identical after masking")
    return 0 if not diff else 1


if __name__ == "__main__":
    sys.exit(main())
