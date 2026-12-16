# SPDX-License-Identifier: MIT
# cases.py: the T1 test cases. Each case names an MSL source of ours (../fixtures/msl), a kernel, a dispatch, its
# inputs and the expected outputs computed here with numpy (the reference semantics of spec 03). gen.py writes each
# case as a manifest (../harness/manifest.h) with its .bin files.
import numpy as np

CASES = []


def case(name, msl, kernel, dispatch, tg, buffers, tgmem=None, note=""):
    CASES.append(dict(name=name, msl=msl, kernel=kernel, dispatch=dispatch, tg=tg, buffers=buffers,
                      tgmem=tgmem or {}, note=note))


def inp(slot, arr):
    return ("in", slot, np.ascontiguousarray(arr))


def out(slot, expect, kind, tol=0.0, size=None):
    return ("out", slot, np.ascontiguousarray(expect), kind, tol, size)


def inout(slot, arr, expect, kind, tol=0.0):
    return ("inout", slot, np.ascontiguousarray(arr), np.ascontiguousarray(expect), kind, tol)


def setbytes(slot, arr):
    return ("bytes", slot, np.ascontiguousarray(arr))


rng = np.random.default_rng(1234)

# M1: vector add
n = 1 << 16
a = rng.standard_normal(n).astype(np.float32)
b = rng.standard_normal(n).astype(np.float32)
case("vadd", "vadd.metal", "vadd", ("threads", n, 1, 1), (256, 1, 1),
     [inp(0, a), inp(1, b), out(2, a + b, "f32")])
# a grid that is not a multiple of the threadgroup: the last group is partial, nothing past the grid is written
m = 1000
case("vadd_partial", "vadd.metal", "vadd", ("threads", m, 1, 1), (64, 1, 1),
     [inp(0, a[:1024]), inp(1, b[:1024]),
      out(2, np.concatenate([a[:m] + b[:m], np.zeros(24, np.float32)]), "f32", size=4096)])
