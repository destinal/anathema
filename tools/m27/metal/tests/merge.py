#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
# merge.py AIRDIR AIR2SPV: mergeCalls (air2spv/shrink.cpp) takes one copy of a large function where that is smaller, and
# only there: sizes of fixtures/msl/shrink.metal's kernels with it and without (--copy-calls). And the same shader is
# the same code every time: caches and shipped lists are found by it (merge_two
# came out steady before that was fixed too: larger shaders, with calls inside calls, show it more easily)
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
    code = set()
    for _ in range(40):
        subprocess.run([air2spv, os.path.join(airdir, "shrink.merge_two.air"), "merge_two", "-o", out], check=True, capture_output=True)
        code.add(open(out, "rb").read())
    bad += len(code) != 1
    print("%s merge_two    %d different translations of 40" % ("PASS" if len(code) == 1 else "FAIL", len(code)))
sys.exit(bad != 0)
