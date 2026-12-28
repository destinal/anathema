#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
# soft_half.py AIR2SPV VKRUN DEVICE: runs soft_half.ll translated for a device without 16-bit floats and compares every
# bit with numpy: a float made a half is rounded to the nearest even one, and the subnormal halves stay (MSL: a
# conversion from float to half must not flush them). Needs llvm-as and spirv-val. OUT=DIR keeps the files, for a run
# elsewhere (vkrun -d DEVICE case.mf k.spv).
import os, subprocess, sys, tempfile
import numpy as np

air2spv, vkrun, device = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2]), sys.argv[3]
here, u = os.path.dirname(os.path.abspath(__file__)), 2.0 ** -24  # u: the smallest half
x = [5.96e-8, u, u / 2, np.nextafter(np.float32(u / 2), np.float32(1)), 1.5 * u, 2.5 * u, 3 * u, 511.5 * u, 1022.5 * u, 1023 * u, 1023.5 * u,
     1023.49 * u, 1024 * u, 1025 * u, 0.0, 1.0, 1 + 2 ** -11, 1 + 3 * 2 ** -11, 65504, 65519, 65520, 1e9, 1e-30, 0.1, 3.14159]
rng = np.random.default_rng(1)
x = np.array(x + [-v for v in x] + list(rng.uniform(-1024, 1024, 60) * u) + list(rng.uniform(-9, 9, 18)) + [0], np.float32)
n = 128
assert len(x) == n + 1
with np.errstate(all="ignore"):
    a, b = x[:-1], x[1:]
    h, k = a.astype(np.float16), b.astype(np.float16)
    s = (h.astype(np.float32) + k.astype(np.float32)).astype(np.float16)
    want = np.stack([h, (h.astype(np.float32) * 1024).astype(np.float16), s, h, k, k, h, k, k, h, h, k], axis=1)
want[np.isnan(want)] = np.nan
with tempfile.TemporaryDirectory() as t:
    t = os.environ.get("OUT", t)
    p = lambda f: os.path.join(t, f)
    x.tofile(p("in")); want.tofile(p("want"))
    open(p("case.mf"), "w").write("kernel soft_half\nmsl none\nthreads %d 1 1\ntg 32 1 1\nbuffer 0 in in\nbuffer 1 out %d want f16 0.0\n" % (n, want.nbytes))
    subprocess.run(["llvm-as", os.path.join(here, "soft_half.ll"), "-o", p("k.air")], check=True)
    subprocess.run([air2spv, p("k.air"), "soft_half", "-o", p("k.spv"), "--subgroup", "32", "--no-float16"], check=True)
    subprocess.run(["spirv-val", "--target-env", "vulkan1.3", p("k.spv")], check=True)
    sys.exit(subprocess.run([vkrun, "-d", device, p("case.mf"), p("k.spv")]).returncode)
