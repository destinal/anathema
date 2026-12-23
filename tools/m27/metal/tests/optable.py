#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
# optable.py CASESDIR AIRDIR [REFDIR]: one test case per Metal function of the table below, over edge values and random
# inputs. The MSL (for a Mac's own Metal, through harness/mtltest -o) and the AIR (for our translator, through run.py)
# are both written here from the same row, so no compiler output has to be copied from anywhere: the AIR has the
# shape of spec 02 §7 and §9 and is assembled with the host's llvm-as. The expected values are what Apple's Metal gave
# (tests/ref/ops.npz, written by reference.sh on a real Mac); without them a case expects zeros and is only of use for
# making them (--save REFDIR writes them). REFDIR: take the values from an mtltest -o directory instead.
import os, subprocess, sys
import numpy as np

here = os.path.dirname(os.path.abspath(__file__))
MSL = {"f32": "float", "f16": "half", "i8": "char", "u8": "uchar", "i16": "short", "u16": "ushort", "i32": "int", "u32": "uint",
       "i64": "long", "u64": "ulong", "v4f32": "float4", "v2f32": "float2", "v3f32": "float3"}
LL = {"f32": "float", "f16": "half", "v4f32": "<4 x float>", "v2f32": "<2 x float>", "v3f32": "<3 x float>"}
NP = {"f32": np.float32, "f16": np.float16, "i8": np.int8, "u8": np.uint8, "i16": np.int16, "u16": np.uint16, "i32": np.int32,
      "u32": np.uint32, "i64": np.int64, "u64": np.uint64}
ll = lambda t: LL.get(t) or "i" + t[1:]
lanes = lambda t: int(t[1]) if t[0] == "v" else 1
base = lambda t: t[2:] if t[0] == "v" else t
size = lambda t: (4 if lanes(t) == 3 else lanes(t)) * NP[base(t)]().nbytes
suffix = lambda t: t if t[0] == "v" or t[0] == "f" else "i" + t[1:]

OPS = []  # name, MSL expression over a b c d, AIR call name, result type, argument types, tolerance (ULP), input domain


def op(name, msl, air, res, args, tol=0, dom=None, extra=""):
    OPS.append(dict(name=name, msl=msl, air=air, res=res, args=args, tol=tol, dom=dom, extra=extra))


# float math; tolerance: MSL's Table 8.1 bound for precise math on both sides
for f, tol in dict(sin=8, cos=8, tan=12, asin=8, acos=8, atan=10, sinh=8, cosh=8, tanh=10, asinh=8, acosh=8, atanh=10, sinpi=8, cospi=8,
                   tanpi=12, exp=8, exp2=8, exp10=8, log=8, log2=8, log10=8, sqrt=1, rsqrt=2, floor=0, ceil=0, trunc=0, rint=0,
                   round=0, fract=1, fabs=0).items():
    op("f32_" + f, f"precise::{f}(a)", f"air.{f}.f32", "f32", ["f32"], tol, "trig" if f in ("sin", "cos", "tan") else None)
    if f not in ("tanpi", "sinpi", "cospi", "tan"):
        op("f16_" + f, f"{f}(a)", f"air.{f}.f16", "f16", ["f16"], tol and 4, "trig" if f in ("sin", "cos") else None)
for t in ("f32", "f16"):
    op(t + "_sign", "sign(a)", f"air.sign.{t}", t, [t])
    op(t + "_saturate", "saturate(a)", f"air.saturate.{t}", t, [t], 0, "nonan")
    p = "precise::" if t == "f32" else ""
    k = 1 if t == "f32" else 0.25
    op(t + "_pow", p + "pow(a, b)", f"air.pow.{t}", t, [t, t], 32 * k)
    op(t + "_powr", p + "powr(a, b)", f"air.powr.{t}", t, [t, t], 32 * k, "powr")
    op(t + "_atan2", p + "atan2(a, b)", f"air.atan2.{t}", t, [t, t], 12 * k)
    op(t + "_fmod", p + "fmod(a, b)", f"air.fmod.{t}", t, [t, t], 0)
    op(t + "_fmin", p + "fmin(a, b)", f"air.fmin.{t}", t, [t, t])
    op(t + "_fmax", p + "fmax(a, b)", f"air.fmax.{t}", t, [t, t])
    op(t + "_step", "step(a, b)", f"air.step.{t}", t, [t, t])
    op(t + "_copysign", "copysign(a, b)", f"air.copysign.{t}", t, [t, t], 0, "nonan")
    op(t + "_mix", "mix(a, b, c)", f"air.mix.{t}", t, [t] * 3, 256, "unit") # x + (y - x) * a and x * (1 - a) + y * a differ when they cancel
    op(t + "_clamp", p + "clamp(a, b, c)", f"air.clamp.{t}", t, [t] * 3, 0, "unit")
    op(t + "_fma", "fma(a, b, c)", f"air.fma.{t}", t, [t] * 3, 0, "unit")
    op(t + "_fmin3", p + "fmin3(a, b, c)", f"air.fmin3.{t}", t, [t] * 3, 0, "nonan")
    op(t + "_fmax3", p + "fmax3(a, b, c)", f"air.fmax3.{t}", t, [t] * 3, 0, "nonan")
    op(t + "_fmedian3", p + "fmedian3(a, b, c)", f"air.fmedian3.{t}", t, [t] * 3, 0, "nonan")
op("f32_ldexp", "ldexp(a, b)", "air.ldexp.f32", "f32", ["f32", "i32"], 0, "ldexp")
op("v4_dot", "dot(a, b)", "air.dot.v4f32", "f32", ["v4f32", "v4f32"], 1024, "unit") # the products cancel
op("v4_length", "length(a)", "air.length.v4f32", "f32", ["v4f32"], 8, "unit")
op("v4_normalize", "normalize(a)", "air.normalize.v4f32", "v4f32", ["v4f32"], 8, "unit")
# integers, every width
for t in ("i8", "u8", "i16", "u16", "i32", "u32", "i64", "u64"):
    s, w = ("s" if t[0] == "i" else "u"), int(t[1:])
    if t[0] == "u":
        op(t + "_clz", "clz(a)", f"air.clz.i{w}", t, [t], extra=", i1 false")
        op(t + "_ctz", "ctz(a)", f"air.ctz.i{w}", t, [t], extra=", i1 false")
        op(t + "_popcount", "popcount(a)", f"air.popcount.i{w}", t, [t])
        op(t + "_reverse_bits", "reverse_bits(a)", f"air.reverse_bits.i{w}", t, [t])
        op(t + "_rotate", "rotate(a, b)", f"air.rotate.i{w}", t, [t, t])
    else:
        op(t + "_abs", "abs(a)", f"air.abs.s.i{w}", t, [t])
    for m, a in dict(min="min", max="max", mulhi="mul_hi", addsat="add_sat", subsat="sub_sat", hadd="hadd", rhadd="rhadd",
                     absdiff="abs_diff").items():
        op(f"{t}_{m}", f"{m}(a, b)", f"air.{a}.{s}.i{w}", ("u" + t[1:]) if m == "absdiff" else t, [t, t])
    op(t + "_clamp", "clamp(a, b, c)", f"air.clamp.{s}.i{w}", t, [t] * 3, 0, "clampi")
    for m, a in dict(madhi="mad_hi", madsat="mad_sat", min3="min3", max3="max3", median3="median3").items():
        op(f"{t}_{m}", f"{m}(a, b, c)", f"air.{a}.{s}.i{w}", t, [t] * 3)
    if w <= 32:
        op(t + "_extract_bits", "extract_bits(a, b, c)", f"air.extract_bits.{s}.i{w}", t, [t, "u32", "u32"], 0, "bits%d" % w)
        op(t + "_insert_bits", "insert_bits(a, b, c, d)", f"air.insert_bits.{s}.i{w}", t, [t, t, "u32", "u32"], 0, "bits%d" % w)
        op(t + "_to_f32", "float(a)", f"air.convert.f.f32.{s}.i{w}", "f32", [t], 1)
        op(t + "_from_f32", f"{MSL[t]}(a)", f"air.convert.{s}.i{w}.f.f32", t, ["f32"])
for k, v in dict(unorm4x8="v4f32", snorm4x8="v4f32", unorm2x16="v2f32", snorm2x16="v2f32").items():
    op("unpack_" + k, f"unpack_{k}_to_float(a)", f"air.unpack.{k}.{v}", v, ["u32"], 2)
    op("pack_" + k, f"pack_float_to_{k}(a)", f"air.pack.{k}.{v}", "u32", [v], 0, "pack")


def inputs(o):
    r = np.random.default_rng(7)
    dom, n = o["dom"], 512
    sp = np.array([0.0, -0.0, 1, -1, .5, -.5, 2, -2, 3, -3, 1e-3, -1e-3, 2.5, -2.5, .49999997, np.inf, -np.inf, np.nan, 100, -100, 1e-10, 60, 7, 1e4, -1e4, 1e10], np.float64)
    res = []
    for k, t in enumerate(o["args"]):
        bt, m = base(t), n * (size(t) // NP[base(t)]().nbytes)
        if bt[0] == "f":
            with np.errstate(all="ignore"):
                v = r.normal(size=m) * 10.0 ** r.integers(-2, 2, m)
                if dom in ("unit", "pack"): v = r.uniform(-2, 2, m)
                elif dom == "trig": v = r.uniform(-300, 300, m)
                elif dom != "nonan" or True:
                    s2 = sp if dom != "nonan" else sp[~np.isnan(sp)]
                    if len(o["args"]) == 1: v[:len(s2)] = s2
                    else: # every pair of edge values
                        q = s2[:20]
                        idx = np.arange(400)
                        v[:400] = q[idx % len(q) if k == 0 else (idx // 20) % len(q) if k == 1 else (idx * 7) % len(q)]
                if dom == "powr": v = np.abs(r.uniform(0.01, 8, m)) if k == 0 else r.uniform(-4, 4, m)
                if dom == "pack": # keep away from rounding ties, which the spec leaves open
                    v = np.round(v * 100) / 100 + 0.0003
                res.append(v.astype(NP[bt]))
        elif dom == "ldexp": res.append(r.integers(-160, 160, m).astype(np.int32))
        elif dom and dom[:4] == "bits" and t == "u32" and k >= len(o["args"]) - 2 and k > 0:
            w = int(dom[4:])
            if k == len(o["args"]) - 2: res.append(r.integers(0, w, m).astype(np.uint32))
            else: res.append((r.integers(0, 1 << 30, m) % (w - res[-1].astype(np.int64) + 1)).astype(np.uint32))
        else:
            ii = np.iinfo(NP[bt])
            v = r.integers(ii.min, ii.max, m, dtype=NP[bt], endpoint=True)
            e = np.array([0, 1, 2, 3, ii.max, ii.max - 1, ii.min, ii.min // 2 if ii.min else 5], NP[bt])
            q = np.arange(64)
            v[:64] = e[q % 8 if k == 0 else q // 8 if k == 1 else (q * 3) % 8]
            res.append(v)
    if dom == "clampi": res[1], res[2] = np.minimum(res[1], res[2]), np.maximum(res[1], res[2])
    return res


def msl(o):
    a = "".join(f"device const {MSL[t]} *{v}_ [[buffer({k})]], " for k, (v, t) in enumerate(zip("abcd", o["args"])))
    d = "".join(f"{MSL[t]} {v} = {v}_[i]; " for v, t in zip("abcd", o["args"]))
    return f"kernel void {o['name']}({a}device {MSL[o['res']]} *out [[buffer({len(o['args'])})]], uint i [[thread_position_in_grid]])\n{{ {d}out[i] = {o['msl']}; }}\n"


def air(o):
    n, args = len(o["args"]), o["args"]
    sig = lambda f: ", ".join(f(k, t) for k, t in enumerate(args + [o["res"]]))
    L = ['target datalayout = "e-p:64:64:64-i1:8:8-i8:8:8-i16:16:16-i32:32:32-i64:64:64-f32:32:32-f64:64:64-v16:16:16-v24:32:32-v32:32:32-v48:64:64-v64:64:64-v96:128:128-v128:128:128-v192:256:256-v256:256:256-v512:512:512-v1024:1024:1024-n8:16:32"',
         'target triple = "air64_v29-apple-macosx27.3.0"',
         f"define void @{o['name']}({sig(lambda k, t: f'ptr addrspace(1) %p{k}')}, i32 %i) {{", "  %x = zext i32 %i to i64"]
    for k, t in enumerate(args):
        L += [f"  %q{k} = getelementptr inbounds {ll(t)}, ptr addrspace(1) %p{k}, i64 %x", f"  %v{k} = load {ll(t)}, ptr addrspace(1) %q{k}, align {size(t)}"]
    L += [f"  %r = tail call {ll(o['res'])} @{o['air']}({', '.join(f'{ll(t)} %v{k}' for k, t in enumerate(args))}{o['extra']})",
          f"  %q{n} = getelementptr inbounds {ll(o['res'])}, ptr addrspace(1) %p{n}, i64 %x",
          f"  store {ll(o['res'])} %r, ptr addrspace(1) %q{n}, align {size(o['res'])}", "  ret void", "}",
          f"declare {ll(o['res'])} @{o['air']}({', '.join(ll(t) for t in args)}{', i1' if o['extra'] else ''})",
          "!air.version = !{!0}", "!air.language_version = !{!1}", "!air.compile_options = !{!2}", "!air.kernel = !{!3}",
          "!0 = !{i32 2, i32 9, i32 0}", '!1 = !{!"Metal", i32 4, i32 0, i32 0}', '!2 = !{!"air.compile.fast_math_disable"}',
          f"!3 = !{{ptr @{o['name']}, !4, !5}}", "!4 = !{}", "!5 = !{" + ", ".join(f"!{6 + k}" for k in range(n + 2)) + "}"]
    for k, t in enumerate(args + [o["res"]]):
        L.append(f'!{6 + k} = !{{i32 {k}, !"air.buffer", !"air.location_index", i32 {k}, i32 1, !"{"air.read" if k < n else "air.read_write"}", !"air.address_space", i32 1, '
                 f'!"air.arg_type_size", i32 {size(t)}, !"air.arg_type_align_size", i32 {size(t)}, !"air.arg_type_name", !"{MSL[t]}", !"air.arg_name", !"p{k}"}}')
    L.append(f'!{7 + n} = !{{i32 {n + 1}, !"air.thread_position_in_grid", !"air.arg_type_name", !"uint", !"air.arg_name", !"i"}}')
    return "\n".join(L) + "\n"


if __name__ == "__main__":
    if sys.argv[1] == "--save":
        os.makedirs(os.path.join(here, "ref"), exist_ok=True)
        np.savez_compressed(os.path.join(here, "ref", "ops.npz"), **{
            o["name"]: np.fromfile(os.path.join(sys.argv[2], f"op_{o['name']}.{len(o['args'])}"), NP[base(o["res"])]) for o in OPS})
        sys.exit()
    cases, airdir = sys.argv[1:3]
    refdir = sys.argv[3] if len(sys.argv) > 3 else None
    npz = os.path.join(here, "ref", "ops.npz")
    ref = {} if refdir or not os.path.exists(npz) else np.load(npz)
    src = "#include <metal_stdlib>\nusing namespace metal;\n" + "".join(msl(o) for o in OPS)
    for o in OPS:
        d, n = os.path.join(cases, "op_" + o["name"]), len(o["args"])
        os.makedirs(d, exist_ok=True)
        os.makedirs(airdir, exist_ok=True)
        open(os.path.join(d, "ops.metal"), "w").write(src)
        L = [f"kernel {o['name']}", "msl ops.metal", "threads 512 1 1", "tg 32 1 1"]
        for k, v in enumerate(inputs(o)):
            v.tofile(os.path.join(d, f"in{k}.bin"))
            L.append(f"buffer {k} in in{k}.bin")
        bt = base(o["res"])
        if refdir: want = open(os.path.join(refdir, f"op_{o['name']}.{n}"), "rb").read()
        elif o["name"] in ref: want = ref[o["name"]].tobytes()
        else: want = bytes(512 * size(o["res"]))
        open(os.path.join(d, "want.bin"), "wb").write(want)
        kind = {"f32": "f32u", "f16": "f16u"}.get(bt) or ({"i32": "i32", "u32": "u32", "i64": "i64", "u64": "u64"}.get(bt, "bytes"))
        L.append(f"buffer {n} out {512 * size(o['res'])} want.bin {kind} {float(o['tol'])!r}")
        open(os.path.join(d, "case.mf"), "w").write("\n".join(L) + "\n")
        r = subprocess.run(["llvm-as", "-o", os.path.join(airdir, f"ops.{o['name']}.air")], input=air(o), text=True, capture_output=True)
        if r.returncode: sys.exit(f"{o['name']}: {r.stderr}")
    print(len(OPS), "cases")
