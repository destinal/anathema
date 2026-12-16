// SPDX-License-Identifier: MIT
// air_intrinsics.cpp: the air.* families of spec 02 §9.1 used by T1: math (precise and fast_ names; Apple's compiler
// emitted fast_ names for our sources even with fast math off, so both get the precise implementation where it
// costs little), integer, conversions, atomics, barriers, SIMD-group and quad-group operations.
#include "internal.h"

#include <llvm/IR/Constants.h>
#include <llvm/IR/Instructions.h>
#include <cmath>

using namespace llvm;

namespace air2spv {

namespace {
enum G : uint32_t {
	Round = 1, RoundEven = 2, Trunc = 3, FAbs = 4, SAbs = 5, FSign = 6, Floor = 8, Ceil = 9, Fract = 10,
	Sin = 13, Cos = 14, Tan = 15, Asin = 16, Acos = 17, Atan = 18, Sinh = 19, Cosh = 20, Tanh = 21, Asinh = 22,
	Acosh = 23, Atanh = 24, Atan2 = 25, Pow = 26, Exp = 27, Log = 28, Exp2 = 29, Log2 = 30, Sqrt = 31,
	InverseSqrt = 32, FMin = 37, UMin = 38, SMin = 39, FMax = 40, UMax = 41, SMax = 42, FClamp = 43, UClamp = 44,
	SClamp = 45, FMix = 46, Step = 48, SmoothStep = 49, Fma = 50, Frexp = 51, Ldexp = 53, Length = 66,
	Distance = 67, Cross = 68, Normalize = 69, FindILsb = 73, FindSMsb = 74, FindUMsb = 75, NMin = 79, NMax = 80,
	NClamp = 81,
};

// memory semantics for an AIR order (0 relaxed, 2 acquire, 3 release, 4 acq_rel, 5 seq_cst) on a storage class
uint32_t semantics(int64_t order, bool workgroup)
{
	uint32_t s = 0;
	switch (order) {
	case 0: return 0;
	case 1: case 2: s = spv::MemorySemanticsAcquireMask; break;
	case 3: s = spv::MemorySemanticsReleaseMask; break;
	default: s = spv::MemorySemanticsAcquireReleaseMask; break;
	}
	return s | (workgroup ? spv::MemorySemanticsWorkgroupMemoryMask : spv::MemorySemanticsUniformMemoryMask);
}
} // namespace

static int64_t constArg(CallInst *ci, unsigned i)
{
	auto *c = dyn_cast<ConstantInt>(ci->getArgOperand(i));
	if (!c)
		throw Unsupported(ci->getCalledFunction()->getName().str() + ": operand " + std::to_string(i) + " must be a constant");
	return c->getSExtValue();
}

// a float constant splatted to t's shape
static Id fconst(Translator &T, Type *t, double v)
{
	Type *st = t->getScalarType();
	APFloat af(v);
	bool lost;
	af.convert(st->getFltSemantics(), APFloat::rmNearestTiesToEven, &lost);
	Id c = T.b.cFloatBits(T.mapType(st), af.bitcastToAPInt().getZExtValue());
	if (auto *vt = dyn_cast<FixedVectorType>(t))
		return T.b.cComposite(T.mapType(t), std::vector<Id>(vt->getNumElements(), c));
	return c;
}

static Id iconst(Translator &T, Type *t, uint64_t v)
{
	Id c = T.b.cInt(T.mapType(t->getScalarType()), v);
	if (auto *vt = dyn_cast<FixedVectorType>(t))
		return T.b.cComposite(T.mapType(t), std::vector<Id>(vt->getNumElements(), c));
	return c;
}

static Type *boolsLike(Type *t)
{
	Type *b = Type::getInt1Ty(t->getContext());
	if (auto *vt = dyn_cast<FixedVectorType>(t))
		return FixedVectorType::get(b, vt->getNumElements());
	return b;
}

Id Translator::airCall(CallInst *ci, const std::string &full)
{
	Type *t = ci->getType();
	auto arg = [&](unsigned i) { return value(ci->getArgOperand(i)); };
	auto ty = [&] { return mapType(t); };
	auto glsl = [&](uint32_t inst, std::vector<uint32_t> ops) {
		std::vector<uint32_t> all{b.glsl450(), inst};
		all.insert(all.end(), ops.begin(), ops.end());
		return b.op(spv::OpExtInst, ty(), all);
	};
	auto sel = [&](Id c, Id x, Id y) { return b.op(spv::OpSelect, ty(), {c, x, y}); };
	auto bt = [&] { return mapType(boolsLike(t)); };

	// name: air.<op>[.<s|u>][.<suffix>...]; "fast_" (and "precise_") prefixes name precision variants
	std::string n = full.substr(4);
	std::string op = n.substr(0, n.find('.'));
	std::string rest = n.find('.') == std::string::npos ? "" : n.substr(n.find('.') + 1);
	bool fast = false;
	if (op.rfind("fast_", 0) == 0) { op = op.substr(5); fast = true; }
	else if (op.rfind("precise_", 0) == 0) op = op.substr(8);
	(void)fast;
	bool sgn = rest.rfind("s.", 0) == 0, uns = rest.rfind("u.", 0) == 0;

	// ---- barriers and fences (02 §9.1; 03 §4) ----
	if (op == "wg") { // air.wg.barrier(mem_flags, order, scope)
		int64_t flags = constArg(ci, 0);
		uint32_t sem = 0;
		if (flags) {
			sem = spv::MemorySemanticsAcquireReleaseMask;
			if (flags & 1) sem |= spv::MemorySemanticsUniformMemoryMask;   // device
			if (flags & 2) sem |= spv::MemorySemanticsWorkgroupMemoryMask; // threadgroup
			if (flags & 4) sem |= spv::MemorySemanticsImageMemoryMask;     // texture
		}
		b.opNoResult(spv::OpControlBarrier, {b.cU32(spv::ScopeWorkgroup), b.cU32((flags & 1) ? spv::ScopeQueueFamily : spv::ScopeWorkgroup), b.cU32(sem)});
		return 0;
	}
	if (op == "simdgroup" || op == "simd_barrier") {
		b.capability(spv::CapabilityGroupNonUniform);
		b.opNoResult(spv::OpControlBarrier, {b.cU32(spv::ScopeSubgroup), b.cU32(spv::ScopeSubgroup),
			b.cU32(spv::MemorySemanticsAcquireReleaseMask | spv::MemorySemanticsWorkgroupMemoryMask | spv::MemorySemanticsUniformMemoryMask)});
		return 0;
	}
	if (op == "atomic" && rest.rfind("fence", 0) == 0) {
		int64_t flags = constArg(ci, 0);
		uint32_t sem = spv::MemorySemanticsAcquireReleaseMask;
		if (flags & 1) sem |= spv::MemorySemanticsUniformMemoryMask;
		if (flags & 2) sem |= spv::MemorySemanticsWorkgroupMemoryMask;
		b.opNoResult(spv::OpMemoryBarrier, {b.cU32(spv::ScopeQueueFamily), b.cU32(sem)});
		return 0;
	}

	// ---- atomics: air.atomic.{global,local}.<op>[.s|.u].<type> ----
	if (op == "atomic") {
		std::string space = rest.substr(0, rest.find('.'));
		std::string r2 = rest.substr(rest.find('.') + 1);
		std::string aop = r2.substr(0, r2.find('.'));
		if (aop == "cmpxchg") aop = "cmpxchg";
		bool asg = r2.find(".s.") != std::string::npos, aun = r2.find(".u.") != std::string::npos;
		bool local = space == "local";
		if (space != "global" && space != "local")
			throw Unsupported("atomic in '" + space + "' memory");
		Value *pv = ci->getArgOperand(0);
		unsigned as = pv->getType()->getPointerAddressSpace();
		Type *vt = aop == "load" ? t : (aop == "store" ? ci->getArgOperand(1)->getType() : (aop == "cmpxchg" ? ci->getArgOperand(2)->getType() : ci->getArgOperand(1)->getType()));
		unsigned w = (unsigned)DL.getTypeStoreSizeInBits(vt);
		bool isFloat = vt->isFloatingPointTy();
		if (w != 32 && !(w == 64 && !local))
			throw Unsupported(full + ": " + std::to_string(w) + "-bit atomics");
		if (w == 64) b.capability(spv::CapabilityInt64Atomics);
		Id st = isFloat ? mapType(vt) : b.tInt(w);
		Id ptr;
		if (as == 3) {
			if (w != 32) throw Unsupported("64-bit threadgroup atomics");
			ptr = wordPtr(3, b.op(spv::OpShiftRightLogical, tU32, {arg(0), b.cU32(2)}));
			if (isFloat) throw Unsupported("float atomics on threadgroup memory");
		} else if (wide(as)) {
			curSlot = slotOf(pv);
			Id a = checked(arg(0), w / 8, aop != "load");
			curSlot = -1;
			ptr = b.op(spv::OpConvertUToPtr, b.tPtr(spv::StorageClassPhysicalStorageBuffer, st), {a});
		} else
			throw Unsupported("atomic on thread memory");
		Id scope = b.cU32(local ? spv::ScopeWorkgroup : spv::ScopeQueueFamily);
		info.usesAtomics = true;
		auto order = [&](unsigned i) { return b.cU32(semantics(constArg(ci, i), local)); };
		Id res = 0;
		auto rmw = [&](spv::Op o) { res = b.op(o, st, {ptr, scope, order(2), arg(1)}); };
		auto body = [&] {
			if (aop == "load") res = b.op(spv::OpAtomicLoad, st, {ptr, scope, order(1)});
			else if (aop == "store") b.opNoResult(spv::OpAtomicStore, {ptr, scope, order(2), arg(1)});
			else if (aop == "xchg") rmw(spv::OpAtomicExchange);
			else if (aop == "add" && isFloat) {
				b.extension("SPV_EXT_shader_atomic_float_add");
				b.capability(spv::CapabilityAtomicFloat32AddEXT);
				rmw(spv::OpAtomicFAddEXT);
			} else if (aop == "add") rmw(spv::OpAtomicIAdd);
			else if (aop == "sub") rmw(spv::OpAtomicISub);
			else if (aop == "and") rmw(spv::OpAtomicAnd);
			else if (aop == "or") rmw(spv::OpAtomicOr);
			else if (aop == "xor") rmw(spv::OpAtomicXor);
			else if (aop == "min") rmw(asg ? spv::OpAtomicSMin : spv::OpAtomicUMin);
			else if (aop == "max") rmw(asg ? spv::OpAtomicSMax : spv::OpAtomicUMax);
			else if (aop == "cmpxchg") {
				// (ptr, expected* (thread), desired, success order, failure order, scope, ...) -> the old value
				Id expected = load(vt, ci->getArgOperand(1)->getType()->getPointerAddressSpace(), arg(1), w / 8);
				uint32_t s1 = semantics(constArg(ci, 3), local), s2 = semantics(constArg(ci, 4), local);
				s2 &= ~(uint32_t)(spv::MemorySemanticsReleaseMask | spv::MemorySemanticsAcquireReleaseMask);
				res = b.op(spv::OpAtomicCompareExchange, st, {ptr, scope, b.cU32(s1), b.cU32(s2), arg(2), expected});
				store(vt, ci->getArgOperand(1)->getType()->getPointerAddressSpace(), arg(1), res, w / 8);
			} else
				throw Unsupported("atomic operation " + full);
		};
		(void)aun;
		if (aop == "load") {
			body();
		} else {
			// out-of-grid invocations do nothing observable; their result is undefined (zero)
			if (predicate && aop != "load") {
				Id doIt = b.newId(), after = b.newId(), before = curLabel;
				b.opNoResult(spv::OpSelectionMerge, {after, spv::SelectionControlMaskNone});
				b.opNoResult(spv::OpBranchConditional, {inactive, after, doIt});
				b.label(doIt);
				curLabel = doIt;
				body();
				Id inside = curLabel;
				b.opNoResult(spv::OpBranch, {after});
				b.label(after);
				curLabel = after;
				if (res)
					res = b.op(spv::OpPhi, st, {res, inside, b.cNull(st), before});
			} else
				body();
		}
		if (res && mapType(t) != st && !t->isVoidTy())
			res = b.op(spv::OpBitcast, mapType(t), {res});
		return t->isVoidTy() ? 0 : res;
	}

	// ---- SIMD-group and quad-group (03 §8): 32-wide; native subgroups only when they are 32 wide ----
	if (op.rfind("simd_", 0) == 0 || op.rfind("quad_", 0) == 0)
		return simdCall(ci, full, op, rest);

	// ---- conversions: air.convert.<d>.<dtype>.<s>.<stype>[.mods] (MSL: float->int saturates, NaN -> 0) ----
	if (op == "convert") {
		std::vector<std::string> parts;
		size_t p = 0;
		while (p <= rest.size()) {
			size_t q = rest.find('.', p);
			parts.push_back(rest.substr(p, q == std::string::npos ? std::string::npos : q - p));
			if (q == std::string::npos) break;
			p = q + 1;
		}
		if (parts.size() < 4)
			throw Unsupported("malformed " + full);
		char d = parts[0][0], s = parts[2][0];
		Type *st = ci->getArgOperand(0)->getType();
		for (size_t i = 4; i < parts.size(); i++)
			if (parts[i] != "rtz" || s != 'f') // float->int truncates anyway; other rounding modes: later
				throw Unsupported(full + ": rounding/saturation modifier '" + parts[i] + "'");
		Instruction::CastOps cop;
		if (s == 'f' && d == 'f')
			cop = t->getScalarSizeInBits() < st->getScalarSizeInBits() ? Instruction::FPTrunc : Instruction::FPExt;
		else if (s == 'f')
			cop = d == 's' ? Instruction::FPToSI : Instruction::FPToUI;
		else if (d == 'f')
			cop = s == 's' ? Instruction::SIToFP : Instruction::UIToFP;
		else
			cop = t->getScalarSizeInBits() < st->getScalarSizeInBits() ? Instruction::Trunc
			      : t->getScalarSizeInBits() == st->getScalarSizeInBits() ? Instruction::BitCast
			      : (s == 's' ? Instruction::SExt : Instruction::ZExt);
		if (cop == Instruction::BitCast)
			return arg(0);
		CastInst *tmp = CastInst::Create(cop, ci->getArgOperand(0), t);
		Id r = castInst(tmp, arg(0));
		tmp->deleteValue();
		return r;
	}

	// ---- integer (02 §9.1) ----
	if (op == "abs" && sgn) return glsl(SAbs, {arg(0)});
	if (op == "min") return glsl(sgn ? SMin : UMin, {arg(0), arg(1)});
	if (op == "max") return glsl(sgn ? SMax : UMax, {arg(0), arg(1)});
	if (op == "clamp" && (sgn || uns)) return glsl(sgn ? SClamp : UClamp, {arg(0), arg(1), arg(2)});
	if (op == "clz") {
		// 31 - FindUMsb for 32-bit; clz(0) = width
		unsigned w = t->getScalarSizeInBits();
		if (w != 32) throw Unsupported(full);
		Id msb = glsl(FindUMsb, {arg(0)}); // -1 for 0
		return b.op(spv::OpISub, ty(), {iconst(*this, t, 31), msb});
	}
	if (op == "ctz") {
		unsigned w = t->getScalarSizeInBits();
		if (w != 32) throw Unsupported(full);
		Id lsb = glsl(FindILsb, {arg(0)});
		return sel(b.op(spv::OpIEqual, bt(), {arg(0), iconst(*this, t, 0)}), iconst(*this, t, 32), lsb);
	}
	if (op == "popcount") return b.op(spv::OpBitCount, ty(), {arg(0)});
	if (op == "reverse_bits") return b.op(spv::OpBitReverse, ty(), {arg(0)});
	if (op == "rotate") {
		unsigned w = t->getScalarSizeInBits();
		Id k = b.op(spv::OpBitwiseAnd, ty(), {arg(1), iconst(*this, t, w - 1)});
		Id l = b.op(spv::OpShiftLeftLogical, ty(), {arg(0), k});
		Id r = b.op(spv::OpShiftRightLogical, ty(), {arg(0), b.op(spv::OpISub, ty(), {iconst(*this, t, w), k})});
		// a shift by the full width is undefined in SPIR-V: k == 0 keeps x
		return sel(b.op(spv::OpIEqual, bt(), {k, iconst(*this, t, 0)}), arg(0), b.op(spv::OpBitwiseOr, ty(), {l, r}));
	}
	if (op == "extract_bits") {
		Id off = arg(1), cnt = arg(2);
		if (ci->getArgOperand(1)->getType()->getScalarSizeInBits() != 32) {
			off = b.op(spv::OpUConvert, tU32, {off});
			cnt = b.op(spv::OpUConvert, tU32, {cnt});
		}
		return b.op(sgn ? spv::OpBitFieldSExtract : spv::OpBitFieldUExtract, ty(), {arg(0), off, cnt});
	}
	if (op == "insert_bits") return b.op(spv::OpBitFieldInsert, ty(), {arg(0), arg(1), arg(2), arg(3)});
	if (op == "mul_hi" || op == "add_sat" || op == "sub_sat" || op == "hadd" || op == "rhadd" || op == "abs_diff" || op == "mad_hi") {
		// in twice the width (64-bit for 32-bit operands)
		unsigned w = t->getScalarSizeInBits();
		if (w > 32) throw Unsupported(full + " on 64-bit integers");
		Type *wt = IntegerType::get(t->getContext(), 2 * w);
		if (auto *vt = dyn_cast<FixedVectorType>(t)) wt = FixedVectorType::get(wt, vt->getNumElements());
		Id W = mapType(wt);
		auto widen = [&](Id x) { return b.op(sgn ? spv::OpSConvert : spv::OpUConvert, W, {x}); };
		Id x = widen(arg(0)), y = widen(arg(1)), r;
		if (op == "mul_hi") r = b.op(sgn ? spv::OpShiftRightArithmetic : spv::OpShiftRightLogical, W, {b.op(spv::OpIMul, W, {x, y}), iconst(*this, wt, w)});
		else if (op == "mad_hi") r = b.op(spv::OpIAdd, W, {b.op(sgn ? spv::OpShiftRightArithmetic : spv::OpShiftRightLogical, W, {b.op(spv::OpIMul, W, {x, y}), iconst(*this, wt, w)}), widen(arg(2))});
		else if (op == "hadd") r = b.op(sgn ? spv::OpShiftRightArithmetic : spv::OpShiftRightLogical, W, {b.op(spv::OpIAdd, W, {x, y}), iconst(*this, wt, 1)});
		else if (op == "rhadd") r = b.op(sgn ? spv::OpShiftRightArithmetic : spv::OpShiftRightLogical, W, {b.op(spv::OpIAdd, W, {b.op(spv::OpIAdd, W, {x, y}), iconst(*this, wt, 1)}), iconst(*this, wt, 1)});
		else if (op == "abs_diff") {
			Id d = b.op(spv::OpISub, W, {x, y});
			Id nd = b.op(spv::OpISub, W, {y, x});
			r = b.op(spv::OpSelect, W, {b.op(sgn ? spv::OpSGreaterThan : spv::OpUGreaterThan, mapType(boolsLike(wt)), {x, y}), d, nd});
		} else {
			// saturating add/sub: clamp the wide result to the narrow range
			r = b.op(op == "add_sat" ? spv::OpIAdd : spv::OpISub, W, {x, y});
			uint64_t lo = sgn ? (uint64_t)-(int64_t)(1ull << (w - 1)) : 0, hi = sgn ? (1ull << (w - 1)) - 1 : (1ull << w) - 1;
			if (sgn) {
				std::vector<uint32_t> a{b.glsl450(), SClamp, r, iconst(*this, wt, lo), iconst(*this, wt, hi)};
				r = b.op(spv::OpExtInst, W, a);
			} else {
				// unsigned sub can go below 0 in the wide type: as signed 64-bit, clamp to [0, max]
				std::vector<uint32_t> a{b.glsl450(), SClamp, r, iconst(*this, wt, 0), iconst(*this, wt, hi)};
				r = b.op(spv::OpExtInst, W, a);
			}
		}
		return b.op(spv::OpUConvert, ty(), {r});
	}

	// ---- float math (02 §9.1; precision: 03 §9) ----
	if (!t->getScalarType()->isFloatingPointTy() && op != "frexp")
		throw Unsupported("AIR intrinsic " + full);
	Type *ft = t;
	auto x = [&] { return arg(0); };
	if (op == "fabs" || op == "abs") return glsl(FAbs, {x()});
	if (op == "sqrt") return glsl(Sqrt, {x()});
	if (op == "rsqrt") return glsl(InverseSqrt, {x()});
	if (op == "floor") return glsl(Floor, {x()});
	if (op == "ceil") return glsl(Ceil, {x()});
	if (op == "trunc") return glsl(Trunc, {x()});
	if (op == "rint") return glsl(RoundEven, {x()});
	if (op == "round") {
		// half-way cases away from zero (MSL), not GLSL's implementation-defined Round
		Id tr = glsl(Trunc, {x()});
		Id diff = glsl(FAbs, {b.op(spv::OpFSub, ty(), {x(), tr})});
		Id up = b.op(spv::OpFOrdGreaterThanEqual, bt(), {diff, fconst(*this, ft, 0.5)});
		return sel(up, b.op(spv::OpFAdd, ty(), {tr, glsl(FSign, {x()})}), tr);
	}
	if (op == "fract") // below 1.0 always: fract(-1e-10) is the largest float below 1 (03-T1-20)
		return glsl(FMin, {b.op(spv::OpFSub, ty(), {x(), glsl(Floor, {x()})}), fconst(*this, ft, std::nextafter(1.0f, 0.0f))});
	if (op == "sign") return glsl(FSign, {x()});
	if (op == "sin") return glsl(Sin, {x()});
	if (op == "cos") return glsl(Cos, {x()});
	if (op == "tan") return glsl(Tan, {x()});
	if (op == "asin") return glsl(Asin, {x()});
	if (op == "acos") return glsl(Acos, {x()});
	if (op == "atan") return glsl(Atan, {x()});
	if (op == "sinh") return glsl(Sinh, {x()});
	if (op == "cosh") return glsl(Cosh, {x()});
	if (op == "tanh") return glsl(Tanh, {x()});
	if (op == "asinh") return glsl(Asinh, {x()});
	if (op == "acosh") return glsl(Acosh, {x()});
	if (op == "atanh") return glsl(Atanh, {x()});
	if (op == "atan2") {
		// atan2(±0, x) pinned by C99 Annex F (03-T1-20): ±π for x < 0 or x = -0, else ±0; lavapipe gave 3π/4
		Id y = arg(0), xx = arg(1), r = glsl(Atan2, {y, xx});
		Type *ity = IntegerType::get(ft->getContext(), ft->getScalarSizeInBits());
		if (auto *vt = dyn_cast<FixedVectorType>(ft)) ity = FixedVectorType::get(ity, vt->getNumElements());
		Id I = mapType(ity);
		Id signX = b.op(spv::OpSLessThan, bt(), {b.op(spv::OpBitcast, I, {xx}), iconst(*this, ity, 0)}); // x < 0 or -0
		Id zeroY = b.op(spv::OpFOrdEqual, bt(), {y, fconst(*this, ft, 0.0)});
		Id sgnBit = iconst(*this, ity, 1ull << (ft->getScalarSizeInBits() - 1));
		auto withSignOfY = [&](Id v) {
			Id vi = b.op(spv::OpBitcast, I, {v}), yi = b.op(spv::OpBitcast, I, {y});
			return b.op(spv::OpBitcast, ty(), {b.op(spv::OpBitwiseOr, I, {vi, b.op(spv::OpBitwiseAnd, I, {yi, sgnBit})})});
		};
		Id special = sel(signX, withSignOfY(fconst(*this, ft, M_PI)), withSignOfY(fconst(*this, ft, 0.0)));
		return sel(zeroY, special, r);
	}
	if (op == "exp") return glsl(Exp, {x()});
	if (op == "exp2") return glsl(Exp2, {x()});
	if (op == "exp10") return glsl(Exp2, {b.op(spv::OpFMul, ty(), {x(), fconst(*this, ft, std::log2(10.0))})});
	if ((op == "log" || op == "log2" || op == "log10") && ft->getScalarType()->isFloatTy() && precise) {
		// drivers' log2 loses hundreds of ULP near 1 (NVIDIA 305, lavapipe 364; MSL allows 3): x = m * 2^e with m in
		// [sqrt(1/2), sqrt(2)), log(m) = 2 atanh(s) with s = (m - 1) / (m + 1), a short odd series (|s| <= 0.1716)
		Type *ity = IntegerType::get(ft->getContext(), 32);
		if (auto *vt = dyn_cast<FixedVectorType>(ft)) ity = FixedVectorType::get(ity, vt->getNumElements());
		Id I = mapType(ity), xv = x();
		Id bits = b.op(spv::OpBitcast, I, {xv});
		// normal inputs only here; zero, negative, inf, NaN and denormals keep the driver's answer below
		Id e = b.op(spv::OpISub, I, {b.op(spv::OpShiftRightLogical, I, {bits, iconst(*this, ity, 23)}), iconst(*this, ity, 127)});
		Id mbits = b.op(spv::OpBitwiseOr, I, {b.op(spv::OpBitwiseAnd, I, {bits, iconst(*this, ity, 0x007fffff)}), iconst(*this, ity, 0x3f800000)});
		Id m = b.op(spv::OpBitcast, ty(), {mbits}); // [1, 2)
		Id big = b.op(spv::OpFOrdGreaterThan, bt(), {m, fconst(*this, ft, 1.41421356)});
		m = sel(big, fop(spv::OpFMul, ty(), {m, fconst(*this, ft, 0.5)}), m);
		e = b.op(spv::OpSelect, I, {big, b.op(spv::OpIAdd, I, {e, iconst(*this, ity, 1)}), e});
		Id f = fop(spv::OpFSub, ty(), {m, fconst(*this, ft, 1.0)});
		Id sv = fop(spv::OpFDiv, ty(), {f, fop(spv::OpFAdd, ty(), {m, fconst(*this, ft, 1.0)})});
		Id s2 = fop(spv::OpFMul, ty(), {sv, sv});
		// 2 atanh(s) = 2s + 2s^3/3 + 2s^5/5 + ... ; Horner in s^2
		Id poly = fconst(*this, ft, 2.0 / 13);
		for (double c : {2.0 / 11, 2.0 / 9, 2.0 / 7, 2.0 / 5, 2.0 / 3})
			poly = glsl(Fma, {poly, s2, fconst(*this, ft, c)});
		// log(m) = 2s + s * s2 * poly
		Id lnm = glsl(Fma, {fop(spv::OpFMul, ty(), {sv, s2}), poly, fop(spv::OpFMul, ty(), {sv, fconst(*this, ft, 2.0)})});
		Id ef = b.op(spv::OpConvertSToF, ty(), {e});
		Id r;
		if (op == "log")
			r = glsl(Fma, {ef, fconst(*this, ft, 0.693145751953125), glsl(Fma, {ef, fconst(*this, ft, 1.428606765330187e-06), lnm})});
		else if (op == "log2")
			r = fop(spv::OpFAdd, ty(), {ef, fop(spv::OpFMul, ty(), {lnm, fconst(*this, ft, 1.4426950408889634)})});
		else
			r = glsl(Fma, {ef, fconst(*this, ft, 0.30102999566398120), fop(spv::OpFMul, ty(), {lnm, fconst(*this, ft, 0.43429448190325182)})});
		Id driver = op == "log" ? glsl(Log, {xv}) : op == "log2" ? glsl(Log2, {xv}) : fop(spv::OpFMul, ty(), {glsl(Log2, {xv}), fconst(*this, ft, std::log10(2.0))});
		Id normal = b.op(spv::OpLogicalAnd, bt(), {b.op(spv::OpFOrdGreaterThanEqual, bt(), {xv, fconst(*this, ft, 1.17549435e-38)}),
		                                         b.op(spv::OpFOrdLessThan, bt(), {xv, fconst(*this, ft, 3.4028234e38)})});
		return sel(normal, r, driver);
	}
	if (op == "log") return glsl(Log, {x()});
	if (op == "log2") return glsl(Log2, {x()});
	if (op == "log10") return b.op(spv::OpFMul, ty(), {glsl(Log2, {x()}), fconst(*this, ft, std::log10(2.0))});
	if (op == "sinpi" || op == "cospi") {
		// exact reduction first: r = x - 2 round(x / 2) in [-1, 1], then into [-1/2, 1/2] by symmetry, so integer
		// and half-integer inputs give exact zeros (sin(pi * x) of a large x was off by whole periods)
		Id xv = x();
		Id half = fop(spv::OpFMul, ty(), {xv, fconst(*this, ft, 0.5)});
		Id r = fop(spv::OpFSub, ty(), {xv, fop(spv::OpFMul, ty(), {glsl(RoundEven, {half}), fconst(*this, ft, 2.0)})});
		if (op == "cospi") // cos(pi r) = sin(pi (1/2 - |r|))
			r = fop(spv::OpFSub, ty(), {fconst(*this, ft, 0.5), glsl(FAbs, {r})});
		Id sg = glsl(FSign, {r});
		Id folded = sel(b.op(spv::OpFOrdGreaterThan, bt(), {glsl(FAbs, {r}), fconst(*this, ft, 0.5)}), fop(spv::OpFSub, ty(), {sg, r}), r);
		return glsl(Sin, {fop(spv::OpFMul, ty(), {folded, fconst(*this, ft, M_PI)})});
	}
	if (op == "tanpi") return glsl(Tan, {b.op(spv::OpFMul, ty(), {x(), fconst(*this, ft, M_PI)})});
	if (op == "pow" || op == "powr") {
		// C99 Annex F pinned cases (03-T1-20): pow(1, y) = 1 and pow(x, 0) = 1 even for NaN; negative x: NaN
		Id p = glsl(Exp2, {b.op(spv::OpFMul, ty(), {arg(1), glsl(Log2, {arg(0)})})});
		Id one = fconst(*this, ft, 1.0);
		Id c = b.op(spv::OpLogicalOr, bt(), {b.op(spv::OpFOrdEqual, bt(), {arg(0), one}), b.op(spv::OpFOrdEqual, bt(), {arg(1), fconst(*this, ft, 0.0)})});
		return sel(c, one, p);
	}
	if (op == "fmin") return glsl(NMin, {arg(0), arg(1)});
	if (op == "fmax") return glsl(NMax, {arg(0), arg(1)});
	if (op == "fmin3") return glsl(NMin, {glsl(NMin, {arg(0), arg(1)}), arg(2)});
	if (op == "fmax3") return glsl(NMax, {glsl(NMax, {arg(0), arg(1)}), arg(2)});
	if (op == "fmedian3") // max(min(a,b), min(max(a,b),c)) with NaN-ignoring min/max (03 §9.4)
		return glsl(NMax, {glsl(NMin, {arg(0), arg(1)}), glsl(NMin, {glsl(NMax, {arg(0), arg(1)}), arg(2)})});
	if (op == "clamp") return glsl(NMin, {glsl(NMax, {arg(0), arg(1)}), arg(2)});
	if (op == "saturate") return glsl(NMin, {glsl(NMax, {x(), fconst(*this, ft, 0.0)}), fconst(*this, ft, 1.0)});
	if (op == "mix") return glsl(FMix, {arg(0), arg(1), arg(2)});
	if (op == "fma" || op == "mad") return glsl(Fma, {arg(0), arg(1), arg(2)});
	if (op == "ldexp" && ft->getScalarType()->isFloatTy()) {
		// x * 2^e as two exact power-of-two factors: GLSL's Ldexp is undefined past the range (lavapipe gave 0
		// for ldexp(1, 128) instead of +inf, 03-T1-20)
		Type *it = ci->getArgOperand(1)->getType();
		Id I = mapType(it);
		auto sclamp = [&](Id v, int64_t lo, int64_t hi) {
			return b.op(spv::OpExtInst, I, {b.glsl450(), SClamp, v, iconst(*this, it, (uint64_t)lo), iconst(*this, it, (uint64_t)hi)});
		};
		Id e = sclamp(arg(1), -300, 300);
		Id e1 = b.op(spv::OpShiftRightArithmetic, I, {e, iconst(*this, it, 1)});
		Id e2 = b.op(spv::OpISub, I, {e, e1});
		auto pow2 = [&](Id k) { // 2^k for k in [-150, 150], clamped to the normal range
			Id kc = sclamp(k, -126, 127);
			Id bits = b.op(spv::OpShiftLeftLogical, I, {b.op(spv::OpIAdd, I, {kc, iconst(*this, it, 127)}), iconst(*this, it, 23)});
			return b.op(spv::OpBitcast, ty(), {bits});
		};
		return fop(spv::OpFMul, ty(), {fop(spv::OpFMul, ty(), {x(), pow2(e1)}), pow2(e2)});
	}
	if (op == "ldexp") return glsl(Ldexp, {x(), arg(1)});
	if (op == "fmod") return b.op(spv::OpFRem, ty(), {arg(0), arg(1)});
	if (op == "copysign") {
		unsigned w = ft->getScalarSizeInBits();
		Type *it = IntegerType::get(ft->getContext(), w);
		if (auto *vt = dyn_cast<FixedVectorType>(ft)) it = FixedVectorType::get(it, vt->getNumElements());
		Id I = mapType(it), sign = iconst(*this, it, 1ull << (w - 1));
		Id a = b.op(spv::OpBitcast, I, {arg(0)}), c = b.op(spv::OpBitcast, I, {arg(1)});
		Id r = b.op(spv::OpBitwiseOr, I, {b.op(spv::OpBitwiseAnd, I, {a, b.op(spv::OpNot, I, {sign})}), b.op(spv::OpBitwiseAnd, I, {c, sign})});
		return b.op(spv::OpBitcast, ty(), {r});
	}
	if (op == "step") return glsl(Step, {arg(0), arg(1)});
	if (op == "smoothstep") return glsl(SmoothStep, {arg(0), arg(1), arg(2)});
	if (op == "dot") return b.op(spv::OpDot, ty(), {arg(0), arg(1)});
	if (op == "length") return glsl(Length, {x()});
	if (op == "distance") return glsl(Distance, {arg(0), arg(1)});
	if (op == "normalize") return glsl(Normalize, {x()});
	if (op == "cross") return glsl(Cross, {arg(0), arg(1)});
	throw Unsupported("AIR intrinsic " + full);
}

} // namespace air2spv
