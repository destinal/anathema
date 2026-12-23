//! Vector instructions as whole-vector operations. clif.rs has a form of every instruction that works lane by lane, and
//! some go to the interpreter (rt/aot_rt.c vsimd); what is here gives the same bits in a few SSE instructions. `whole`
//! says whether it had a form; the others stay as they are.

use super::*;

/// a byte of `perm` that becomes 0
const Z: u8 = 0xff;

/// The interpreted encodings (Insn::VInterp) with a form here.
#[derive(Clone, Copy)]
enum Form {
    /// [SU]Q[R]SHRN, SQ[R]SHRUN, [SU]QXTN, SQXTUN: shift of 0 for the last two; `from_u`, `to_u`: unsigned
    Narrow { size: u8, sh: u8, rnd: bool, from_u: bool, to_u: bool },
    /// SLI, SRI
    Insert { left: bool, size: u8, sh: u8 },
    /// [SU]HADD, [SU]RHADD, [SU]HSUB by opcode
    Halve { op: u32, u: bool, size: u8 },
    /// SQDMULH and SQRDMULH, by element or not (255)
    Mulh { size: u8, rnd: bool, idx: u8 },
    /// SQSHL, UQSHL and SQSHLU by an immediate; `from_u`, `to_u`: unsigned
    ShlSat { size: u8, sh: u8, from_u: bool, to_u: bool },
    /// CLZ, CLS
    Lead { sign: bool, size: u8 },
    /// FADDP
    Pairs { sz: u8 },
}

fn form(w: u32) -> Option<Form> {
    let bits = |hi: u32, lo: u32| w >> lo & ((1 << (hi - lo + 1)) - 1);
    let (q, u, opc5, size) = (bits(30, 30), bits(29, 29) == 1, bits(15, 11), bits(23, 22) as u8);
    if w & 0x9f80_0400 == 0x0f00_0400 && bits(22, 19) != 0 {
        let (es, imm) = (31 - bits(22, 19).leading_zeros(), bits(22, 16));
        let (left, right) = (imm - (8 << es), (16 << es) - imm);
        return match (opc5, u) {
            (0x0a, true) if es < 3 || q == 1 => Some(Form::Insert { left: true, size: es as u8, sh: left as u8 }),
            (0x08, true) if (es < 3 || q == 1) && right < 8 << es => Some(Form::Insert { left: false, size: es as u8, sh: right as u8 }),
            (0x10 | 0x11, true) | (0x12 | 0x13, _) if es < 2 => {
                Some(Form::Narrow { size: es as u8, sh: right as u8, rnd: opc5 & 1 == 1, from_u: u && opc5 >= 0x12, to_u: u })
            }
            (0x0c, true) | (0x0e, _) if es < 3 => Some(Form::ShlSat { size: es as u8, sh: left as u8, from_u: u && opc5 == 0x0e, to_u: u }),
            _ => None,
        };
    }
    if w & 0x9f3e_0c00 == 0x0e20_0800 && size < 3 {
        return match (bits(16, 12), u) {
            (0x04, _) => Some(Form::Lead { sign: !u, size }),
            _ if size == 2 => None,
            (0x12, true) => Some(Form::Narrow { size, sh: 0, rnd: false, from_u: false, to_u: true }),
            (0x14, _) => Some(Form::Narrow { size, sh: 0, rnd: false, from_u: u, to_u: u }),
            _ => None,
        };
    }
    if w & 0x9f20_0400 == 0x0e20_0400 {
        return match (opc5, u) {
            (0 | 2 | 4, _) if size < 3 => Some(Form::Halve { op: opc5, u, size }),
            (0x1a, true) if size < 2 && (size == 0 || q == 1) => Some(Form::Pairs { sz: size }),
            (0x16, _) if size == 1 || size == 2 => Some(Form::Mulh { size, rnd: u, idx: 255 }),
            _ => None,
        };
    }
    if w & 0xbf00_e400 == 0x0f00_c000 && (size == 1 || size == 2) {
        let idx = bits(11, 11) << 2 | bits(21, 20);
        return Some(Form::Mulh { size, rnd: bits(12, 12) == 1, idx: (if size == 1 { idx } else { idx >> 1 }) as u8 });
    }
    None
}

/// Does an interpreted word have a whole-vector form? (Then it's no call, and a unit's registers may stay where they are.)
pub(super) fn has_form(w: u32) -> bool {
    form(w).is_some()
}

impl<'a, 'b, 'c> Fx<'a, 'b, 'c> {
    fn get(&mut self, r: u8, t: Type) -> Value {
        let v = self.vfull(r);
        self.cast(t, v)
    }
    /// c->v[rd] = v, or its lower half and zeros
    fn put(&mut self, rd: u8, q: bool, v: Value) {
        let v = if q { v } else { self.low(v) };
        self.vput(rd, v);
    }
    fn low(&mut self, v: Value) -> Value {
        let v = self.cast(I8X16, v);
        let m = self.vconst([!0, 0]);
        self.b.ins().band(v, m)
    }
    /// every lane of size `size` = x
    fn each(&mut self, size: u8, x: u64) -> Value {
        let bw = 8u32 << size;
        let mut v = x & (!0 >> (64 - bw));
        let mut n = bw;
        while n < 64 {
            v |= v << n;
            n *= 2;
        }
        let v = self.vconst([v, v]);
        self.cast(Self::vty(size), v)
    }
    /// bytes 0-15 of a, 16-31 of b, or Z
    fn perm(&mut self, a: Value, b: Value, m: [u8; 16]) -> Value {
        let (a, b) = (self.cast(I8X16, a), self.cast(I8X16, b));
        if !m.contains(&Z) {
            let k = self.b.func.dfg.immediates.push(m.to_vec().into());
            return self.b.ins().shuffle(a, b, k);
        }
        self.pick(&[a, b], m)
    }
    /// byte i of the result = byte m[i] of all the sources one after another, or 0 for Z
    fn pick(&mut self, from: &[Value], m: [u8; 16]) -> Value {
        let mut r: Option<Value> = None;
        for (k, &v) in from.iter().enumerate() {
            let part = m.map(|x| if x != Z && x as usize / 16 == k { x % 16 } else { 0x80 });
            if part == [0x80; 16] {
                continue;
            }
            let half = |p: &[u8]| u64::from_le_bytes(p.try_into().unwrap());
            let part = self.vconst([half(&part[..8]), half(&part[8..])]);
            let v = self.cast(I8X16, v);
            let p = self.b.ins().x86_pshufb(v, part);
            r = Some(r.map_or(p, |r| self.b.ins().bor(r, p)));
        }
        r.unwrap_or_else(|| self.vconst([0, 0]))
    }
    /// The lanes `lane(i)` of the 16-byte sources one after another, as the bytes of a `pick`
    fn lanes(size: u8, n: usize, lane: impl Fn(usize) -> usize) -> [u8; 16] {
        std::array::from_fn(|k| if k >> size < n { ((lane(k >> size) << size) + (k & ((1 << size) - 1))) as u8 } else { Z })
    }
    /// the lower halves of two vectors
    fn halves(&mut self, lo: Value, hi: Value) -> Value {
        self.perm(lo, hi, std::array::from_fn(|i| if i < 8 { i } else { i + 8 } as u8))
    }
    fn widen(&mut self, v: Value, size: u8, signed: bool, hi: bool) -> Value {
        let v = self.cast(Self::vty(size), v);
        match (signed, hi) {
            (true, false) => self.b.ins().swiden_low(v),
            (true, true) => self.b.ins().swiden_high(v),
            (false, false) => self.b.ins().uwiden_low(v),
            (false, true) => self.b.ins().uwiden_high(v),
        }
    }
    /// a narrowed result in the lower half: the register's lower half and zeros, or its upper half next to what was there
    fn put_narrow(&mut self, rd: u8, hi: bool, v: Value) {
        if hi {
            let d = self.vfull(rd);
            let v = self.halves(d, v);
            self.vput(rd, v);
        } else {
            self.put(rd, false, v);
        }
    }
    /// x >> sh, rounded to nearest, without the carry that adding first could lose
    fn rshr(&mut self, x: Value, size: u8, sh: u8, signed: bool) -> Value {
        let shr = |fx: &mut Self, n: u8| if signed { fx.b.ins().sshr_imm(x, n as i64) } else { fx.b.ins().ushr_imm(x, n as i64) };
        let r = shr(self, sh);
        let half = self.b.ins().ushr_imm(x, sh as i64 - 1);
        let one = self.each(size, 1);
        let half = self.b.ins().band(half, one);
        self.b.ins().iadd(r, half)
    }
    /// `fast`, or what `slow` makes where `odd` is set, out of the way
    fn unless(&mut self, odd: Value, fast: Value, slow: impl FnOnce(&mut Self) -> Value) -> Value {
        let (cold, next) = (self.b.create_block(), self.b.create_block());
        let out = self.b.append_block_param(next, self.b.func.dfg.value_type(fast));
        self.b.ins().brif(odd, cold, &[], next, &[fast.into()]);
        self.b.seal_block(cold);
        self.b.set_cold_block(cold);
        self.b.switch_to_block(cold);
        let r = slow(self);
        self.b.ins().jump(next, &[r.into()]);
        self.b.seal_block(next);
        self.b.switch_to_block(next);
        out
    }

    /// rint_cur for a whole vector: `nearest` would round to even whatever rounding mode the program has set
    fn rint_whole(&mut self, a: Value) -> Value {
        let t = self.b.func.dfg.value_type(a);
        let (it, big, sign) = if t == F32X4 { (I32X4, 0x4b00_0000, 1 << 31) } else { (I64X2, 0x4330_0000_0000_0000, 1 << 63) };
        let half = |v: u64| if t == F32X4 { v | v << 32 } else { v };
        let (big, sign) = (self.vconst([half(big); 2]), self.vconst([half(sign); 2]));
        let (big, sign, bits) = (self.cast(it, big), self.cast(it, sign), self.cast(it, a));
        let sgn = self.b.ins().band(bits, sign);
        let s = self.b.ins().bor(big, sgn);
        let (s, bigf) = (self.cast(t, s), self.cast(t, big));
        let r = self.b.ins().fadd(a, s);
        let r = self.b.ins().fsub(r, s);
        let r = self.b.ins().fabs(r);
        let r = self.cast(it, r);
        let r = self.b.ins().bor(r, sgn);
        // numbers from 2^23 (2^52) on are integers and stay; a NaN takes the sum, which made it a quiet one
        let ax = self.b.ins().fabs(a);
        let large = self.b.ins().fcmp(FloatCC::GreaterThanOrEqual, ax, bigf);
        let large = self.cast(it, large);
        let r = self.b.ins().bitselect(large, bits, r);
        self.cast(t, r)
    }

    /// The unsigned conversion from the signed one, `s`. (Cranelift's own takes 2^31 away from every lane, which rounds, so
    /// its result depends on the rounding mode the program has set.)
    fn cvtzu_whole(&mut self, a: Value, s: Value) -> Value {
        let (big, zero, top) = (self.vconst([0x4f00_0000_4f00_0000; 2]), self.vconst([0; 2]), self.vconst([0x8000_0000_8000_0000; 2]));
        let (big, zero, top) = (self.cast(F32X4, big), self.cast(I32X4, zero), self.cast(I32X4, top));
        let low = self.b.ins().smax(s, zero);
        // from 2^31 on the difference is exact
        let d = self.b.ins().fsub(a, big);
        let high = self.b.ins().fcvt_to_sint_sat(I32X4, d);
        let high = self.b.ins().bxor(high, top);
        let large = self.b.ins().fcmp(FloatCC::GreaterThanOrEqual, a, big);
        let large = self.cast(I32X4, large);
        self.b.ins().bitselect(large, high, low)
    }
    /// The larger or smaller lanes of vectors without a NaN. (Cranelift's own ends in x - 0, which is -0 for +0 when the
    /// program has set rounding down.) The two orders give the same but for zeros of different signs: +0 is the larger.
    fn max_whole(&mut self, max: bool, a: Value, b: Value) -> Value {
        let t = self.b.func.dfg.value_type(a);
        let it = if t == F32X4 { I32X4 } else { I64X2 };
        let mut pick = |x: Value, y: Value| {
            let c = self.b.ins().fcmp(if max { FloatCC::LessThan } else { FloatCC::GreaterThan }, x, y);
            let (c, x, y) = (self.cast(it, c), self.cast(it, x), self.cast(it, y));
            self.b.ins().bitselect(c, y, x)
        };
        let (x, y) = (pick(a, b), pick(b, a));
        let r = if max { self.b.ins().band(x, y) } else { self.b.ins().bor(x, y) };
        self.cast(t, r)
    }

    /// Vector FP operations that vfp_whole leaves over. None: lane by lane.
    pub(super) fn fp_whole(&mut self, op: FOp, sz: u8, n: u8, rd: u8, rn: u8, rm: u8, idx: u8) -> Option<()> {
        if n < 2 || idx != 255 || (n as u32) << (sz + 2) < 8 {
            return None;
        }
        let q = (n as u32) << (sz + 2) == 16;
        let vt = if sz == 0 { F32X4 } else { F64X2 };
        let it = if sz == 0 { I32X4 } else { I64X2 };
        // the whole-vector forms of these don't raise what arm64 raises for a NaN (invalid: converting any NaN, yes;
        // the larger or smaller of a number and a quiet NaN, no)
        // What is in the upper half of a register that isn't used raises flags too.
        if self.lf.p.fpflags && (!q || matches!(op, FOp::Cvtzs | FOp::Cvtzu | FOp::Max | FOp::Min | FOp::Maxnm | FOp::Minnm)) {
            return None;
        }
        let r = match op {
            FOp::Eqz | FOp::Gtz | FOp::Gez | FOp::Ltz | FOp::Lez => {
                let a = self.get(rn, vt);
                let z = self.vconst([0, 0]);
                let z = self.cast(vt, z);
                let cc = match op {
                    FOp::Eqz => FloatCC::Equal,
                    FOp::Gtz => FloatCC::GreaterThan,
                    FOp::Gez => FloatCC::GreaterThanOrEqual,
                    FOp::Ltz => FloatCC::LessThan,
                    _ => FloatCC::LessThanOrEqual,
                };
                self.b.ins().fcmp(cc, a, z)
            }
            FOp::Abd => {
                let (a, b) = (self.get(rn, vt), self.get(rm, vt));
                let d = self.b.ins().fsub(a, b);
                self.b.ins().fabs(d)
            }
            FOp::FrintX => {
                let a = self.get(rn, vt);
                self.rint_whole(a)
            }
            FOp::Scvtf | FOp::Ucvtf if sz == 0 => {
                let a = self.get(rn, it);
                if op == FOp::Scvtf { self.b.ins().fcvt_from_sint(vt, a) } else { self.b.ins().fcvt_from_uint(vt, a) }
            }
            FOp::Cvtzs | FOp::Cvtzu if sz == 0 => {
                let a = self.get(rn, vt);
                let r = self.b.ins().fcvt_to_sint_sat(it, a);
                if op == FOp::Cvtzs { r } else { self.cvtzu_whole(a, r) }
            }
            // which NaN comes out differs from the scalar forms', so a NaN goes to those
            FOp::Max | FOp::Min | FOp::Maxnm | FOp::Minnm => {
                let (a, b) = (self.get(rn, vt), self.get(rm, vt));
                let max = matches!(op, FOp::Max | FOp::Maxnm);
                let fast = self.max_whole(max, a, b);
                let odd = self.b.ins().fcmp(FloatCC::Unordered, a, b);
                let odd = self.b.ins().vany_true(odd);
                self.unless(odd, fast, |fx| {
                    let mut r = fast;
                    for i in 0..n {
                        let (x, y) = (fx.b.ins().extractlane(a, i), fx.b.ins().extractlane(b, i));
                        let v = match op {
                            FOp::Max => fx.b.ins().fmax(x, y),
                            FOp::Min => fx.b.ins().fmin(x, y),
                            _ => fx.fmaxnm(x, y, max),
                        };
                        r = fx.b.ins().insertlane(r, v, i);
                    }
                    r
                })
            }
            _ => return None,
        };
        self.put(rd, q, r);
        Some(())
    }

    fn int_whole(&mut self, op: IOp, size: u8, q: bool, rd: u8, rn: u8, rm: u8) -> bool {
        let vt = Self::vty(size);
        let bytes = |fx: &mut Self, v: Value| fx.cast(vt, v);
        let zero = |fx: &mut Self| {
            let z = fx.vconst([0, 0]);
            bytes(fx, z)
        };
        let small = size < 3;
        let r = match op {
            IOp::Cmge | IOp::Cmhs if small => {
                let (a, b) = (self.get(rn, vt), self.get(rm, vt));
                self.b.ins().icmp(if op == IOp::Cmge { IntCC::SignedGreaterThanOrEqual } else { IntCC::UnsignedGreaterThanOrEqual }, a, b)
            }
            IOp::Eqz | IOp::Gtz | IOp::Ltz | IOp::Gez | IOp::Lez => {
                let (a, z) = (self.get(rn, vt), zero(self));
                match op {
                    IOp::Eqz => self.b.ins().icmp(IntCC::Equal, a, z),
                    IOp::Gtz => self.b.ins().icmp(IntCC::SignedGreaterThan, a, z),
                    IOp::Ltz => self.b.ins().icmp(IntCC::SignedGreaterThan, z, a),
                    IOp::Gez => {
                        let c = self.b.ins().icmp(IntCC::SignedGreaterThan, z, a);
                        self.b.ins().bnot(c)
                    }
                    _ => {
                        let c = self.b.ins().icmp(IntCC::SignedGreaterThan, a, z);
                        self.b.ins().bnot(c)
                    }
                }
            }
            IOp::Cmtst => {
                let (a, b, z) = (self.get(rn, vt), self.get(rm, vt), zero(self));
                let x = self.b.ins().band(a, b);
                let c = self.b.ins().icmp(IntCC::Equal, x, z);
                self.b.ins().bnot(c)
            }
            IOp::Neg | IOp::Abs | IOp::Not => {
                let a = self.get(rn, vt);
                match op {
                    IOp::Neg => self.b.ins().ineg(a),
                    IOp::Abs => self.b.ins().iabs(a),
                    _ => self.b.ins().bnot(a),
                }
            }
            IOp::Cnt if size == 0 => {
                let a = self.get(rn, vt);
                self.b.ins().popcnt(a)
            }
            IOp::Sabd | IOp::Uabd | IOp::Saba | IOp::Uaba if small => {
                let (a, b) = (self.get(rn, vt), self.get(rm, vt));
                let i = self.b.ins();
                let (x, y) = if matches!(op, IOp::Sabd | IOp::Saba) { (i.smax(a, b), self.b.ins().smin(a, b)) } else { (i.umax(a, b), self.b.ins().umin(a, b)) };
                let r = self.b.ins().isub(x, y);
                if matches!(op, IOp::Saba | IOp::Uaba) {
                    let d = self.get(rd, vt);
                    self.b.ins().iadd(d, r)
                } else {
                    r
                }
            }
            IOp::Sqadd | IOp::Uqadd | IOp::Sqsub | IOp::Uqsub if size < 2 => {
                let (a, b) = (self.get(rn, vt), self.get(rm, vt));
                match op {
                    IOp::Sqadd => self.b.ins().sadd_sat(a, b),
                    IOp::Uqadd => self.b.ins().uadd_sat(a, b),
                    IOp::Sqsub => self.b.ins().ssub_sat(a, b),
                    _ => self.b.ins().usub_sat(a, b),
                }
            }
            _ => return false,
        };
        self.put(rd, q, r);
        true
    }

    fn interpreted_whole(&mut self, f: Form, w: u32) {
        let (rd, rn, rm, q) = ((w & 31) as u8, (w >> 5 & 31) as u8, (w >> 16 & 31) as u8, w >> 30 & 1 == 1);
        match f {
            Form::Narrow { size, sh, rnd, from_u, to_u } => {
                let wide = Self::vty(size + 1);
                let mut x = self.get(rn, wide);
                if sh > 0 {
                    x = match (rnd, from_u) {
                        (true, _) => self.rshr(x, size + 1, sh, !from_u),
                        (false, true) => self.b.ins().ushr_imm(x, sh as i64),
                        _ => self.b.ins().sshr_imm(x, sh as i64),
                    };
                }
                if from_u {
                    // packus takes its operand as signed
                    let most = self.each(size + 1, (1 << (8 << size)) - 1);
                    x = self.b.ins().umin(x, most);
                }
                let r = if to_u { self.b.ins().unarrow(x, x) } else { self.b.ins().snarrow(x, x) };
                self.put_narrow(rd, q, r);
            }
            Form::Insert { left, size, sh } => {
                let vt = Self::vty(size);
                let (a, d) = (self.get(rn, vt), self.get(rd, vt));
                let all = !0u64 >> (64 - (8 << size));
                let (x, mine) = if left { (self.b.ins().ishl_imm(a, sh as i64), all << sh & all) } else { (self.b.ins().ushr_imm(a, sh as i64), all >> sh) };
                let mine = self.each(size, mine);
                let keep = self.b.ins().band_not(d, mine);
                let r = self.b.ins().bor(x, keep);
                self.put(rd, q, r);
            }
            // a + b = 2 (a & b) + (a ^ b) = 2 (a | b) - (a ^ b), a - b = (a ^ b) - 2 (~a & b)
            Form::Halve { op, u, size } => {
                let vt = Self::vty(size);
                let (a, b) = (self.get(rn, vt), self.get(rm, vt));
                let x = self.b.ins().bxor(a, b);
                let h = if u { self.b.ins().ushr_imm(x, 1) } else { self.b.ins().sshr_imm(x, 1) };
                let r = match op {
                    0 => {
                        let c = self.b.ins().band(a, b);
                        self.b.ins().iadd(c, h)
                    }
                    2 => {
                        let c = self.b.ins().bor(a, b);
                        self.b.ins().isub(c, h)
                    }
                    _ => {
                        let c = self.b.ins().band_not(b, a);
                        self.b.ins().isub(h, c)
                    }
                };
                self.put(rd, q, r);
            }
            Form::Mulh { size, rnd, idx } => {
                let vt = Self::vty(size);
                let a = self.get(rn, vt);
                let b = if idx == 255 { self.get(rm, vt) } else { self.splat_lane(if size == 1 { rm & 15 } else { rm }, size, idx) };
                let r = if size == 1 && rnd {
                    self.b.ins().sqmul_round_sat(a, b)
                } else {
                    // the doubled product's upper half: the product shifted by one bit less
                    let bits = 8 << size;
                    let mut half = |fx: &mut Self, hi: bool| {
                        let (x, y) = (fx.widen(a, size, true, hi), fx.widen(b, size, true, hi));
                        let p = fx.b.ins().imul(x, y);
                        if !rnd {
                            return p;
                        }
                        let k = fx.each(size + 1, 1 << (bits - 2));
                        fx.b.ins().iadd(p, k)
                    };
                    let (lo, hi) = (half(self, false), half(self, true));
                    if size == 1 {
                        let (lo, hi) = (self.b.ins().sshr_imm(lo, 15), self.b.ins().sshr_imm(hi, 15));
                        self.b.ins().snarrow(lo, hi)
                    } else {
                        let (lo, hi) = (self.b.ins().ushr_imm(lo, 31), self.b.ins().ushr_imm(hi, 31));
                        let r = self.perm(lo, hi, Self::lanes(2, 4, |i| 2 * i));
                        let r = self.cast(vt, r);
                        // -1 times -1 is the only product that doesn't fit; what is there now is the smallest number
                        let least = self.each(2, 1 << 31);
                        let both = self.b.ins().icmp(IntCC::Equal, a, b);
                        let min = self.b.ins().icmp(IntCC::Equal, a, least);
                        let odd = self.b.ins().band(both, min);
                        self.b.ins().bxor(r, odd)
                    }
                };
                self.put(rd, q, r);
            }
            Form::ShlSat { size, sh, from_u, to_u } => {
                let vt = Self::vty(size);
                let mut x = self.get(rn, vt);
                let bits = 8u32 << size;
                let most = (1u64 << (if to_u { bits } else { bits - 1 })) - 1;
                let z = self.each(size, 0);
                let k = self.each(size, most >> sh);
                // too large: more than fits, which becomes the largest; the numbers left over are shifted
                let r = if from_u {
                    let ok = self.b.ins().umin(x, k);
                    let ok = self.b.ins().icmp(IntCC::Equal, ok, x);
                    let over = self.b.ins().bnot(ok);
                    let v = self.b.ins().ishl_imm(x, sh as i64);
                    self.b.ins().bor(v, over)
                } else {
                    let m = self.each(size, most);
                    if to_u {
                        x = self.b.ins().smax(x, z);
                    }
                    // (for SQSHLU with no shift every number from 0 on fits; `k` is then -1 as a signed number)
                    let v = self.b.ins().ishl_imm(x, sh as i64);
                    if to_u && sh == 0 {
                        v
                    } else {
                        let over = self.b.ins().icmp(IntCC::SignedGreaterThan, x, k);
                        let v = self.b.ins().bitselect(over, m, v);
                        if to_u {
                            v
                        } else {
                            let least = self.each(size, 1 << (bits - 1));
                            let low = self.b.ins().sshr_imm(least, sh as i64);
                            let under = self.b.ins().icmp(IntCC::SignedGreaterThan, low, x);
                            self.b.ins().bitselect(under, least, v)
                        }
                    }
                };
                self.put(rd, q, r);
            }
            Form::Lead { sign, size } => {
                let vt = Self::vty(size);
                let bits = 8u64 << size;
                let mut x = self.get(rn, vt);
                if sign {
                    let s = self.b.ins().sshr_imm(x, 1);
                    x = self.b.ins().bxor(x, s);
                }
                // every bit below the highest one set, then count the ones
                for k in [1, 2, 4, 8, 16].into_iter().take_while(|&k| k < bits) {
                    let s = self.b.ins().ushr_imm(x, k as i64);
                    x = self.b.ins().bor(x, s);
                }
                let x = self.cast(I8X16, x);
                let mut n = self.b.ins().popcnt(x);
                n = self.cast(vt, n);
                for k in [8, 16].into_iter().take_while(|&k| k < bits) {
                    let s = self.b.ins().ushr_imm(n, k as i64);
                    n = self.b.ins().iadd(n, s);
                }
                let m = self.each(size, 63);
                let n = self.b.ins().band(n, m);
                let all = self.each(size, if sign { bits - 1 } else { bits });
                let r = self.b.ins().isub(all, n);
                self.put(rd, q, r);
            }
            Form::Pairs { sz } => {
                let vt = if sz == 0 { F32X4 } else { F64X2 };
                let (even, odd) = self.pairs(rn, rm, sz + 2, q);
                let (even, odd) = (self.cast(vt, even), self.cast(vt, odd));
                let r = self.b.ins().fadd(even, odd);
                self.put(rd, q, r);
            }
        }
    }
    fn splat_lane(&mut self, r: u8, size: u8, idx: u8) -> Value {
        let v = self.vfull(r);
        let v = self.perm(v, v, Self::lanes(size, 16 >> size, |_| idx as usize));
        self.cast(Self::vty(size), v)
    }
    /// the even and the odd lanes of rn and rm one after the other (their lower halves: in the lower half)
    fn pairs(&mut self, rn: u8, rm: u8, size: u8, q: bool) -> (Value, Value) {
        let (a, b) = (self.vfull(rn), self.vfull(rm));
        let n = 16usize >> size;
        let of = |o: usize| Self::lanes(size, n, |i| if q { 2 * i + o } else if n == 2 { n * (i % 2) } else { (2 * i + o) % (n / 2) + (i % (n / 2) / (n / 4)) * n });
        (self.perm(a, b, of(0)), self.perm(a, b, of(1)))
    }

    /// The instruction in whole vectors; false: no form for it here.
    pub(super) fn whole(&mut self, ins: &Insn) -> bool {
        use Insn::*;
        match *ins {
            VInterp { word } => match form(word).filter(|_| !self.n.fpsr) {
                Some(f) => self.interpreted_whole(f, word),
                None => return false,
            },
            VInt { op, size, q, rd, rn, rm } => return self.int_whole(op, size, q, rd, rn, rm),
            VMulE { op, size, q, rd, rn, rm, idx } if size < 3 => {
                let vt = Self::vty(size);
                let a = self.get(rn, vt);
                let e = self.splat_lane(rm, size, idx);
                let p = self.b.ins().imul(a, e);
                let r = match op {
                    IOp::Mla | IOp::Mls => {
                        let d = self.get(rd, vt);
                        if op == IOp::Mla { self.b.ins().iadd(d, p) } else { self.b.ins().isub(d, p) }
                    }
                    _ => p,
                };
                self.put(rd, q, r);
            }
            VShr { signed, rnd: true, acc, size, q, sh, rd, rn } if (sh as u32) < 8 << size => {
                let vt = Self::vty(size);
                let a = self.get(rn, vt);
                let mut r = self.rshr(a, size, sh, signed);
                if acc {
                    let d = self.get(rd, vt);
                    r = self.b.ins().iadd(d, r);
                }
                self.put(rd, q, r);
            }
            Xtn { hi, size, sh, rnd, rd, rn } => {
                let mut x = self.get(rn, Self::vty(size + 1));
                if rnd {
                    // the carry out of the lane is above the bits that stay
                    let half = self.each(size + 1, 1 << (sh - 1));
                    x = self.b.ins().iadd(x, half);
                }
                if sh > 0 {
                    x = self.b.ins().ushr_imm(x, sh as i64);
                }
                let n = 8usize >> size;
                if hi {
                    let d = self.vfull(rd);
                    let r = self.perm(d, x, Self::lanes(size, 2 * n, |i| if i < n { i } else { 2 * i }));
                    self.vput(rd, r);
                } else {
                    let r = self.perm(x, x, Self::lanes(size, n, |i| 2 * i));
                    self.vput(rd, r);
                }
            }
            Shll { signed, hi, size, sh, rd, rn } => {
                let a = self.vfull(rn);
                let w = self.widen(a, size, signed, hi);
                let r = if sh == 0 { w } else { self.b.ins().ishl_imm(w, sh as i64) };
                self.vput(rd, r);
            }
            VLong { op: op @ (4 | 6), u, hi, size, rd, rn, rm, .. } => {
                let wide = Self::vty(size + 1);
                let (a, b) = (self.get(rn, wide), self.get(rm, wide));
                let mut r = if op == 4 { self.b.ins().iadd(a, b) } else { self.b.ins().isub(a, b) };
                if u {
                    let half = self.each(size + 1, 1 << ((8 << size) - 1));
                    r = self.b.ins().iadd(r, half);
                }
                let n = 8usize >> size;
                let d = if hi { self.vfull(rd) } else { r };
                let m = Self::lanes(size, if hi { 2 * n } else { n }, |i| if !hi { 2 * i + 1 } else if i < n { i } else { 2 * i + 1 });
                let r = self.perm(d, r, m);
                self.vput(rd, r);
            }
            VLong { op, u, hi, size, rd, rn, rm, idx } => {
                let wide = Self::vty(size + 1);
                let a = if op == 1 || op == 3 {
                    self.get(rn, wide)
                } else {
                    let a = self.vfull(rn);
                    self.widen(a, size, !u, hi)
                };
                let b = if idx != 255 { self.splat_lane(rm, size, idx) } else { self.vfull(rm) };
                let b = self.widen(b, size, !u, hi);
                let r = match op {
                    0 | 1 => self.b.ins().iadd(a, b),
                    2 | 3 => self.b.ins().isub(a, b),
                    5 | 7 => {
                        let d = self.b.ins().isub(a, b);
                        self.b.ins().iabs(d)
                    }
                    _ => self.b.ins().imul(a, b),
                };
                let r = match op {
                    5 | 8 | 10 => {
                        let d = self.get(rd, wide);
                        if op == 10 { self.b.ins().isub(d, r) } else { self.b.ins().iadd(d, r) }
                    }
                    _ => r,
                };
                self.vput(rd, r);
            }
            VPerm { op, size, q, rd, rn, rm } => {
                let (a, b) = (self.vfull(rn), self.vfull(rm));
                let all = 16usize >> size; // lanes of a register, the first of rm's
                let n = if q { all } else { all / 2 };
                let odd = (op >= 5) as usize;
                let zip = !matches!(op, 1 | 2 | 5 | 6);
                let m = Self::lanes(size, if zip { all } else { n }, |i| match op {
                    1 | 5 => (if i < n / 2 { 2 * i } else { 2 * (i - n / 2) + all }) + odd,
                    2 | 6 => (i & !1) + odd + i % 2 * all,
                    // (of the lower halves: the rest of the register is cut off below)
                    _ => (odd * n / 2 + i / 2) % all + i % 2 * all,
                });
                let r = self.perm(a, b, m);
                self.put(rd, q, r);
            }
            VExt { q, imm, rd, rn, rm } => {
                let (a, b) = (self.vfull(rn), self.vfull(rm));
                let r = if q {
                    self.perm(a, b, std::array::from_fn(|i| i as u8 + imm))
                } else {
                    self.perm(a, b, std::array::from_fn(|i| if i > 7 { Z } else if i as u8 + imm < 8 { i as u8 + imm } else { i as u8 + imm + 8 }))
                };
                self.vput(rd, r);
            }
            VRev { cbytes, size, q, rd, rn } => {
                let a = self.vfull(rn);
                let last = (cbytes as usize >> size) - 1;
                let r = self.perm(a, a, Self::lanes(size, 16 >> size, |i| i ^ last));
                self.put(rd, q, r);
            }
            Across { op, size, q, rd, rn } if size < 3 => {
                let mut size = size;
                let mut x = self.get(rn, Self::vty(size));
                let mut n = (if q { 16u32 } else { 8 }) >> size;
                if op == 5 || op == 6 {
                    // the sum in lanes of twice the width
                    let lo = self.widen(x, size, op == 5, false);
                    x = lo;
                    if q {
                        let x0 = self.get(rn, Self::vty(size));
                        let hi = self.widen(x0, size, op == 5, true);
                        x = self.b.ins().iadd(lo, hi);
                    }
                    size += 1;
                    n = 8 >> (size - 1);
                }
                while n > 1 {
                    n /= 2;
                    let half = self.perm(x, x, Self::lanes(size, 16 >> size, |i| (i + n as usize) % (16 >> size)));
                    let half = self.cast(Self::vty(size), half);
                    x = match op {
                        0 => self.b.ins().umax(x, half),
                        1 => self.b.ins().umin(x, half),
                        2 => self.b.ins().smax(x, half),
                        3 => self.b.ins().smin(x, half),
                        _ => self.b.ins().iadd(x, half),
                    };
                }
                let r = self.b.ins().extractlane(x, 0);
                self.vset(rd, r);
            }
            VPairI { op, size, q, rd, rn, rm } if size < 3 || op == 0 => {
                let vt = Self::vty(size);
                let r = if op == 0 && q && (size == 1 || size == 2) {
                    let (a, b) = (self.get(rn, vt), self.get(rm, vt));
                    self.b.ins().iadd_pairwise(a, b)
                } else {
                    let (x, y) = self.pairs(rn, rm, size, q);
                    let (x, y) = (self.cast(vt, x), self.cast(vt, y));
                    match op {
                        0 => self.b.ins().iadd(x, y),
                        1 => self.b.ins().smax(x, y),
                        2 => self.b.ins().umax(x, y),
                        3 => self.b.ins().smin(x, y),
                        _ => self.b.ins().umin(x, y),
                    }
                };
                self.put(rd, q, r);
            }
            AddLp { u, acc, size, q, rd, rn } => {
                let wide = Self::vty(size + 1);
                let bw = 8i64 << size;
                let a = self.get(rn, wide);
                let up = self.b.ins().ishl_imm(a, bw);
                let (x, y) = if u {
                    (self.b.ins().ushr_imm(up, bw), self.b.ins().ushr_imm(a, bw))
                } else {
                    (self.b.ins().sshr_imm(up, bw), self.b.ins().sshr_imm(a, bw))
                };
                let mut r = self.b.ins().iadd(x, y);
                if acc {
                    let d = self.get(rd, wide);
                    r = self.b.ins().iadd(d, r);
                }
                self.put(rd, q, r);
            }
            // bytes in lanes of 16 bits: pmaddwd multiplies them and adds two neighbours in 32
            Dot { u, q, rd, rn, rm, idx } => {
                let a = self.get(rn, I16X8);
                let b = if idx == 255 { self.get(rm, I16X8) } else { self.splat_lane(rm, 2, idx) };
                let b = self.cast(I16X8, b);
                let mut r = self.get(rd, I32X4);
                for odd in [false, true] {
                    let [x, y] = [a, b].map(|v| {
                        let v = if odd { v } else { self.b.ins().ishl_imm(v, 8) };
                        if u { self.b.ins().ushr_imm(v, 8) } else { self.b.ins().sshr_imm(v, 8) }
                    });
                    let [lo, hi] = [false, true].map(|h| {
                        let (x, y) = (self.widen(x, 1, true, h), self.widen(y, 1, true, h));
                        self.b.ins().imul(x, y)
                    });
                    let p = self.b.ins().iadd_pairwise(lo, hi); // together one pmaddwd
                    r = self.b.ins().iadd(r, p);
                }
                self.put(rd, q, r);
            }
            Fcvtn { hi, rd, rn } => {
                let a = self.get(rn, F64X2);
                let r = self.b.ins().fvdemote(a);
                self.put_narrow(rd, hi, r);
            }
            Fcvtl { hi, rd, rn } => {
                let mut a = self.vfull(rn);
                if hi {
                    a = self.perm(a, a, std::array::from_fn(|i| 8 + i as u8 % 8));
                }
                let a = self.cast(F32X4, a);
                let r = self.b.ins().fvpromote_low(a);
                self.vput(rd, r);
            }
            Tbl { q, len, tbx, rd, rn, rm } => {
                let idx = self.vfull(rm);
                let mut r: Option<Value> = None;
                for k in 0..len {
                    // pshufb with an index past 15 gives 0 (`swizzle`), so each table part answers for its own indexes
                    let t = self.vfull((rn + k) % 32);
                    let from = if k == 0 { idx } else { let o = self.each(0, 16 * k as u64); self.b.ins().isub(idx, o) };
                    let p = self.b.ins().swizzle(t, from);
                    r = Some(r.map_or(p, |r| self.b.ins().bor(r, p)));
                }
                let mut r = r.unwrap();
                if tbx {
                    let end = self.each(0, 16 * len as u64);
                    let hit = self.b.ins().icmp(IntCC::UnsignedLessThan, idx, end);
                    let d = self.vfull(rd);
                    r = self.b.ins().bitselect(hit, r, d);
                }
                self.put(rd, q, r);
            }
            LdRep { selem: 1, size, q, rt, rn, wb } => {
                let a = self.x(rn);
                let t = [I8, I16, I32, I64][size as usize];
                let v = self.b.ins().load(t, guest(), a, 0);
                let v = self.b.ins().splat(Self::vty(size), v);
                self.put(rt, q, v);
                self.wb_reg(rn, a, wb, 1 << size);
            }
            LdMul { store, selem, rpt, size, q, rt, rn, wb } => self.structs(store, selem as usize, rpt, size, q, rt, rn, wb),
            _ => return false,
        }
        true
    }

    /// LD1 to LD4 and ST1 to ST4 of whole registers: the same bytes of memory in pieces of 16 (the last may be 8), taken apart or put together here
    #[allow(clippy::too_many_arguments)]
    fn structs(&mut self, store: bool, selem: usize, rpt: u8, size: u8, q: bool, rt: u8, rn: u8, wb: Option<u8>) {
        let regs = selem * rpt as usize;
        let reg = |k: usize| ((rt as usize + k) % 32) as u8;
        let each = if q { 16 } else { 8 };
        let total = regs * each;
        let a = self.x(rn);
        let n = each >> size; // elements of a register
        // the piece that holds register r's element e, for registers next to each other (rpt) or interleaved (selem)
        let place = |r: usize, e: usize| if selem == 1 { r * n + e } else { e * selem + r };
        if store {
            let from: Vec<Value> = (0..regs).map(|k| self.vfull(reg(k))).collect();
            for at in (0..total).step_by(16) {
                let len = (total - at).min(16);
                // byte k of this piece: which register, which of its bytes
                let m: [(usize, u8); 16] = std::array::from_fn(|k| {
                    let el = (at + k) >> size;
                    let (r, e) = if selem == 1 { (el / n, el % n) } else { (el % selem, el / selem) };
                    (r, ((e << size) + (k & ((1 << size) - 1))) as u8)
                });
                let v = self.gather(&from, m, len);
                if len == 16 {
                    self.b.ins().store(guest(), v, a, at as i32);
                } else {
                    let v = self.cast(F64X2, v);
                    let v = self.b.ins().extractlane(v, 0);
                    self.b.ins().store(guest(), v, a, at as i32);
                }
            }
        } else {
            let mut from = vec![];
            for at in (0..total).step_by(16) {
                from.push(if total - at >= 16 {
                    self.b.ins().load(I8X16, guest(), a, at as i32)
                } else {
                    let v = self.b.ins().load(F64, guest(), a, at as i32);
                    let v = self.b.ins().scalar_to_vector(F64X2, v);
                    self.cast(I8X16, v)
                });
            }
            let vals: Vec<Value> = (0..regs)
                .map(|r| {
                    let m = std::array::from_fn(|k| {
                        let b = (place(r, k >> size) << size) + (k & ((1 << size) - 1));
                        (b / 16, (b % 16) as u8)
                    });
                    self.gather(&from, m, each)
                })
                .collect();
            for (r, v) in vals.into_iter().enumerate() {
                self.vput(reg(r), v);
            }
        }
        self.wb_reg(rn, a, wb, total as i64);
    }
    /// byte k < len of the result = byte m[k].1 of from[m[k].0]; the others 0
    fn gather(&mut self, from: &[Value], m: [(usize, u8); 16], len: usize) -> Value {
        let mut used: Vec<usize> = m[..len].iter().map(|x| x.0).collect();
        used.sort();
        used.dedup();
        if used.len() == 1 && len == 16 && m.iter().enumerate().all(|(k, x)| x.1 as usize == k) {
            return from[used[0]];
        }
        let m = std::array::from_fn(|k| if k < len { (used.iter().position(|&u| u == m[k].0).unwrap() * 16) as u8 + m[k].1 } else { Z });
        let from: Vec<Value> = used.iter().map(|&u| from[u]).collect();
        if from.len() <= 2 {
            return self.perm(from[0], from[from.len() - 1], m);
        }
        self.pick(&from, m)
    }
}
