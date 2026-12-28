#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
# soft_half.py AIR2SPV VKRUN DEVICE: runs soft_half.ll translated for a device without 16-bit floats and compares every bit
# with numpy (a NaN with any NaN): a float made a half is rounded to the nearest, ties to even, and the subnormal halves stay
# (MSL: a conversion from float to half must not flush them). Inputs: all 65,536 halves, for each two neighbours the tie
# between them and the floats beside it, every float within 2,000 of 2^-14, 32-bit subnormals, random ones.
# It runs twice, the second time with a packHalf2x16 that cuts off instead of rounding: SPIR-V leaves that open, and lavapipe
# does it where it folds the conversion into a texture read. Only values that are halves already may get there.
# Needs llvm-as, spirv-val, spirv-dis, spirv-as. OUT=DIR keeps the files, for a run elsewhere (vkrun -d DEVICE -o GOT case.mf k.spv writes GOT.1);
# CHECK=GOT.1 compares such a result.
import os, re, subprocess, sys, tempfile
import numpy as np

np.seterr(all="ignore")
rng = np.random.default_rng(1)
f32 = lambda b: np.asarray(b, np.uint32).view(np.float32)
bits = lambda f: np.asarray(f, np.float32).view(np.uint32)
halves = np.arange(65536, dtype=np.uint16).view(np.float16).astype(np.float32)
up = halves[:0x7c00]
tie = np.append((up[:-1] + up[1:]) / 2, np.float32(65520))
edge = np.concatenate([tie, f32(bits(tie) - 1), f32(bits(tie) + 1), f32(np.arange(0x38800000 - 2000, 0x38800000 + 2000)),
                       f32([1, 2, 0x7fffff, 0x800000, 0x7f7fffff, 0x7f800000, 0x7fc00000]), np.float32([3.013, 0.1, 5.96e-8, 1e-30])])
u = 2.0 ** -24  # the smallest half
x = np.concatenate([halves, edge, -edge, rng.uniform(-1100, 1100, 20000) * u, rng.uniform(-9, 9, 20000)]).astype(np.float32)
x = np.concatenate([x, rng.permutation(x)])
x = np.append(x[:len(x) // 32 * 32], np.float32(0))
n = len(x) - 1
a, b = x[:-1], x[1:]
to = lambda v: v.astype(np.float16)
h, k = to(a), to(b)
H, K = h.astype(np.float32), k.astype(np.float32)
want = np.stack([h, to(H * 1024), to(H + K), h, k, k, h, k, k, h, h, k, to(H * K), to(H - K), to(H * np.float32(2.0 ** -10)),
                 to((np.arange(n) - 100).astype(np.float32))], axis=1)


def check(path, name):
    got = np.fromfile(path, np.float16).reshape(want.shape)
    bad = (got.view(np.uint16) != want.view(np.uint16)) & ~(np.isnan(got) & np.isnan(want))
    for i, c in np.argwhere(bad)[:4]:
        print(f"  result {c} of {a[i]!r}, {b[i]!r}: got {got[i, c]!r} want {want[i, c]!r}")
    print(f"{'FAIL' if bad.any() else 'PASS'} soft_half, {name}: {bad.sum()} of {bad.size} wrong, by result {bad.sum(0).tolist()}")
    return not bad.any()


def cutting(text):
    """packHalf2x16 of a value whose bits below a half's are 0"""
    v2 = re.search(r"(%\S+) = OpTypeVector %float 2\n", text)[1]
    glsl = r"( *)(%\S+) = OpExtInst (%\S+) (%\S+) PackHalf2x16 (%\S+)"
    uint = re.search(glsl, text)[3]
    text = re.sub(glsl, lambda m: f"{m[1]}{m[2]}_u = OpBitcast %cut_v2 {m[5]}\n{m[2]}_a = OpBitwiseAnd %cut_v2 {m[2]}_u %cut_m\n"
                                  f"{m[2]}_f = OpBitcast {v2} {m[2]}_a\n{m[2]} = OpExtInst {m[3]} {m[4]} PackHalf2x16 {m[2]}_f", text)
    have = re.search(rf"(%\S+) = OpTypeVector {uint} 2\n", text)
    new = f"%cut_c = OpConstant {uint} 4294959104\n%cut_m = OpConstantComposite %cut_v2 %cut_c %cut_c\n"
    at = re.search(r"^.* = OpFunction ", text, re.M).start()
    text = text[:at] + ("" if have else f"%cut_v2 = OpTypeVector {uint} 2\n") + new + text[at:]
    return text.replace("%cut_v2", have[1]) if have else text


if os.environ.get("CHECK"):
    sys.exit(not check(os.environ["CHECK"], sys.argv[1] if len(sys.argv) > 1 else "elsewhere"))
air2spv, vkrun, device = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2]), sys.argv[3]
here = os.path.dirname(os.path.abspath(__file__))
with tempfile.TemporaryDirectory() as t:
    t = os.environ.get("OUT", t)
    p = lambda f: os.path.join(t, f)
    x.tofile(p("in"))
    want.tofile(p("want"))
    open(p("case.mf"), "w").write("kernel soft_half\nmsl none\nthreads %d 1 1\ntg 32 1 1\nbuffer 0 in in\nbuffer 1 out %d want f16 0.0\n" % (n, want.nbytes))
    subprocess.run(["llvm-as", os.path.join(here, "soft_half.ll"), "-o", p("k.air")], check=True)
    subprocess.run([air2spv, p("k.air"), "soft_half", "-o", p("k.spv"), "--subgroup", "32", "--no-float16"], check=True)
    dis = subprocess.run(["spirv-dis", "--no-header", p("k.spv")], check=True, capture_output=True, text=True).stdout
    subprocess.run(["spirv-as", "--target-env", "vulkan1.3", "-", "-o", p("cut.spv")], input=cutting(dis), text=True, check=True)
    ok = True
    for spv, name in (("k.spv", "as it is"), ("cut.spv", "a packHalf2x16 that cuts off")):
        subprocess.run(["spirv-val", "--target-env", "vulkan1.3", p(spv)], check=True)
        r = subprocess.run([vkrun, "-d", device, "-o", p("got"), p("case.mf"), p(spv)], capture_output=True, text=True)
        if not os.path.exists(p("got.1")):
            sys.exit(f"vkrun: {r.returncode} {r.stdout}{r.stderr}")
        ok &= check(p("got.1"), name)
        os.unlink(p("got.1"))
    sys.exit(not ok)
