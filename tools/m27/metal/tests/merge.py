#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
# merge.py AIRDIR AIR2SPV: mergeCalls (air2spv/shrink.cpp) takes one copy of a large function where that is smaller, and
# only there: sizes of fixtures/msl/shrink.metal's kernels with it and without (--copy-calls)
import os, subprocess, sys, tempfile

airdir, air2spv = sys.argv[1:3]
bad = 0
with tempfile.TemporaryDirectory() as tmp:
    for kernel, least, most in (("merge_same", 0.0, 0.6), ("merge_modes", 0.9, 1.05)):
        size = []
        for flags in ([], ["--copy-calls"]):
            out = os.path.join(tmp, "x.spv")
            subprocess.run([air2spv, os.path.join(airdir, "shrink.%s.air" % kernel), kernel, "-o", out, *flags], check=True, capture_output=True)
            size.append(os.path.getsize(out) // 4)
        ok = least <= size[0] / size[1] <= most
        bad += not ok
        print("%s %-12s %d words, %d with a copy per call" % ("PASS" if ok else "FAIL", kernel, *size))
sys.exit(bad != 0)
