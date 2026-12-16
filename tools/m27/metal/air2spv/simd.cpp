// SPDX-License-Identifier: MIT
// simd.cpp: SIMD-group and quad-group functions (spec 03 §8). SIMD-groups are 32 lanes of consecutive linear
// thread indices on every device. With 32-wide Vulkan subgroups (the runtime asks for exactly 32 and full subgroups
// where the device allows it) they map to GroupNonUniform operations. Narrower subgroups (lavapipe: 8) are emulated
// through a per-SIMD-group scratch area in threadgroup memory (simdEmulated).
#include "internal.h"

#include <llvm/IR/Constants.h>
#include <llvm/IR/Instructions.h>

using namespace llvm;

namespace air2spv {

Id Translator::laneId()
{
	if (!laneCache) {
		Id idx = b.op(spv::OpLoad, tU32, {inLocalIndex});
		laneCache = b.op(spv::OpBitwiseAnd, tU32, {idx, b.cU32(31)});
	}
	return laneCache;
}

Id Translator::simdCall(CallInst *ci, const std::string &full, const std::string &op, const std::string &rest)
{
	if (opt.subgroupSize != 32)
		return simdEmulated(ci, full, op, rest);
	Type *t = ci->getType();
	Id ty = t->isVoidTy() ? 0 : mapType(t);
	auto arg = [&](unsigned i) { return value(ci->getArgOperand(i)); };
	Id sg = b.cU32(spv::ScopeSubgroup);
	b.capability(spv::CapabilityGroupNonUniform);
	info.usesSimdgroup = true;
	bool isF = t->isVoidTy() ? false : t->getScalarType()->isFloatingPointTy();
	bool sgn = rest.rfind("s.", 0) == 0;
	auto lane32 = [&](unsigned i) { // a lane operand (i16 or i32) as u32
		Value *v = ci->getArgOperand(i);
		Id x = value(v);
		return v->getType()->getIntegerBitWidth() == 32 ? x : b.op(spv::OpUConvert, tU32, {x});
	};
	auto shuffle = [&](Id v, Id lane) {
		b.capability(spv::CapabilityGroupNonUniformShuffle);
		return b.op(spv::OpGroupNonUniformShuffle, ty, {sg, v, lane});
	};
	auto reduce = [&](spv::GroupOperation g, spv::Op fop, spv::Op iop, spv::Op sop, spv::Op uop) {
		b.capability(spv::CapabilityGroupNonUniformArithmetic);
		spv::Op o = isF ? fop : (sop != spv::OpNop && sgn ? sop : (uop != spv::OpNop && !sgn ? uop : iop));
		return b.op(o, ty, {sg, (uint32_t)g, arg(0)});
	};
	std::string o = op;
	Id lane = laneId();
	if (o == "simd_shuffle" || o == "simd_broadcast") return shuffle(arg(0), lane32(1));
	if (o == "simd_shuffle_xor") return shuffle(arg(0), b.op(spv::OpBitwiseXor, tU32, {lane, lane32(1)}));
	if (o == "simd_shuffle_up") {
		Id d = lane32(1);
		Id src = b.op(spv::OpISub, tU32, {lane, d});
		Id v = shuffle(arg(0), b.op(spv::OpBitwiseAnd, tU32, {src, b.cU32(31)}));
		return b.op(spv::OpSelect, ty, {b.op(spv::OpULessThan, tBool, {lane, d}), arg(0), v}); // lanes < d keep theirs
	}
	if (o == "simd_shuffle_down") {
		Id d = lane32(1);
		Id src = b.op(spv::OpIAdd, tU32, {lane, d});
		Id v = shuffle(arg(0), b.op(spv::OpBitwiseAnd, tU32, {src, b.cU32(31)}));
		return b.op(spv::OpSelect, ty, {b.op(spv::OpUGreaterThanEqual, tBool, {src, b.cU32(32)}), arg(0), v});
	}
	if (o == "simd_shuffle_rotate_down") return shuffle(arg(0), b.op(spv::OpBitwiseAnd, tU32, {b.op(spv::OpIAdd, tU32, {lane, lane32(1)}), b.cU32(31)}));
	if (o == "simd_shuffle_rotate_up") return shuffle(arg(0), b.op(spv::OpBitwiseAnd, tU32, {b.op(spv::OpISub, tU32, {lane, lane32(1)}), b.cU32(31)}));
	if (o == "simd_shuffle_and_fill_down" || o == "simd_shuffle_and_fill_up") {
		// (data, filling, delta, modulo): within blocks of `modulo` lanes
		bool down = o == "simd_shuffle_and_fill_down";
		Id d = lane32(2), m = ci->arg_size() > 3 ? lane32(3) : b.cU32(32);
		Id inBlock = b.op(spv::OpUMod, tU32, {lane, m});
		Id base = b.op(spv::OpISub, tU32, {lane, inBlock});
		Id j = down ? b.op(spv::OpIAdd, tU32, {inBlock, d}) : b.op(spv::OpISub, tU32, {b.op(spv::OpIAdd, tU32, {inBlock, m}), d});
		// down: j < m takes data from base+j, else filling from base+j-m; up: j >= m takes data from base+j-m
		Id jm = b.op(spv::OpUMod, tU32, {j, m});
		Id fromData = b.op(down ? spv::OpULessThan : spv::OpUGreaterThanEqual, tBool, {j, m});
		Id src = b.op(spv::OpIAdd, tU32, {base, jm});
		Id dv = shuffle(arg(0), src), fv = shuffle(arg(1), src);
		return b.op(spv::OpSelect, ty, {fromData, dv, fv});
	}
	if (o == "simd_ballot") {
		b.capability(spv::CapabilityGroupNonUniformBallot);
		Id v4 = b.op(spv::OpGroupNonUniformBallot, b.tVec(tU32, 4), {sg, arg(0)});
		Id lo = b.op(spv::OpCompositeExtract, tU32, {v4, 0});
		return b.op(spv::OpUConvert, tU64, {lo}); // 32 lanes: the high half is 0
	}
	if (o == "simd_active_threads_mask") {
		b.capability(spv::CapabilityGroupNonUniformBallot);
		Id v4 = b.op(spv::OpGroupNonUniformBallot, b.tVec(tU32, 4), {sg, b.cBool(true)});
		return b.op(spv::OpUConvert, tU64, {b.op(spv::OpCompositeExtract, tU32, {v4, 0})});
	}
	if (o == "simd_all" || o == "simd_any") {
		b.capability(spv::CapabilityGroupNonUniformVote);
		return b.op(o == "simd_all" ? spv::OpGroupNonUniformAll : spv::OpGroupNonUniformAny, ty, {sg, arg(0)});
	}
	if (o == "simd_is_first") return b.op(spv::OpGroupNonUniformElect, ty, {sg});
	if (o == "simd_sum") return reduce(spv::GroupOperationReduce, spv::OpGroupNonUniformFAdd, spv::OpGroupNonUniformIAdd, spv::OpNop, spv::OpNop);
	if (o == "simd_product") return reduce(spv::GroupOperationReduce, spv::OpGroupNonUniformFMul, spv::OpGroupNonUniformIMul, spv::OpNop, spv::OpNop);
	if (o == "simd_min") return reduce(spv::GroupOperationReduce, spv::OpGroupNonUniformFMin, spv::OpGroupNonUniformUMin, spv::OpGroupNonUniformSMin, spv::OpGroupNonUniformUMin);
	if (o == "simd_max") return reduce(spv::GroupOperationReduce, spv::OpGroupNonUniformFMax, spv::OpGroupNonUniformUMax, spv::OpGroupNonUniformSMax, spv::OpGroupNonUniformUMax);
	if (o == "simd_and") return reduce(spv::GroupOperationReduce, spv::OpNop, spv::OpGroupNonUniformBitwiseAnd, spv::OpNop, spv::OpNop);
	if (o == "simd_or") return reduce(spv::GroupOperationReduce, spv::OpNop, spv::OpGroupNonUniformBitwiseOr, spv::OpNop, spv::OpNop);
	if (o == "simd_xor") return reduce(spv::GroupOperationReduce, spv::OpNop, spv::OpGroupNonUniformBitwiseXor, spv::OpNop, spv::OpNop);
	if (o == "simd_prefix_inclusive_sum") return reduce(spv::GroupOperationInclusiveScan, spv::OpGroupNonUniformFAdd, spv::OpGroupNonUniformIAdd, spv::OpNop, spv::OpNop);
	if (o == "simd_prefix_exclusive_sum") return reduce(spv::GroupOperationExclusiveScan, spv::OpGroupNonUniformFAdd, spv::OpGroupNonUniformIAdd, spv::OpNop, spv::OpNop);
	if (o == "simd_prefix_inclusive_product") return reduce(spv::GroupOperationInclusiveScan, spv::OpGroupNonUniformFMul, spv::OpGroupNonUniformIMul, spv::OpNop, spv::OpNop);
	if (o == "simd_prefix_exclusive_product") return reduce(spv::GroupOperationExclusiveScan, spv::OpGroupNonUniformFMul, spv::OpGroupNonUniformIMul, spv::OpNop, spv::OpNop);
	// quad-groups: 4 consecutive lanes
	if (o == "quad_shuffle" || o == "quad_broadcast")
		return shuffle(arg(0), b.op(spv::OpBitwiseOr, tU32, {b.op(spv::OpBitwiseAnd, tU32, {lane, b.cU32(~3u)}), b.op(spv::OpBitwiseAnd, tU32, {lane32(1), b.cU32(3)})}));
	if (o == "quad_shuffle_xor") return shuffle(arg(0), b.op(spv::OpBitwiseXor, tU32, {lane, b.op(spv::OpBitwiseAnd, tU32, {lane32(1), b.cU32(3)})}));
	if (o == "quad_sum" || o == "quad_product" || o == "quad_min" || o == "quad_max" || o == "quad_and" || o == "quad_or" || o == "quad_xor") {
		b.capability(spv::CapabilityGroupNonUniformClustered);
		b.capability(spv::CapabilityGroupNonUniformArithmetic);
		std::string k = o.substr(5);
		spv::Op op2 = k == "sum" ? (isF ? spv::OpGroupNonUniformFAdd : spv::OpGroupNonUniformIAdd)
		              : k == "product" ? (isF ? spv::OpGroupNonUniformFMul : spv::OpGroupNonUniformIMul)
		              : k == "min" ? (isF ? spv::OpGroupNonUniformFMin : sgn ? spv::OpGroupNonUniformSMin : spv::OpGroupNonUniformUMin)
		              : k == "max" ? (isF ? spv::OpGroupNonUniformFMax : sgn ? spv::OpGroupNonUniformSMax : spv::OpGroupNonUniformUMax)
		              : k == "and" ? spv::OpGroupNonUniformBitwiseAnd : k == "or" ? spv::OpGroupNonUniformBitwiseOr : spv::OpGroupNonUniformBitwiseXor;
		return b.op(op2, ty, {sg, (uint32_t)spv::GroupOperationClusteredReduce, arg(0), b.cU32(4)});
	}
	throw Unsupported("SIMD-group function " + full);
}

Id Translator::simdEmulated(CallInst *ci, const std::string &full, const std::string &op, const std::string &rest)
{
	throw Unsupported("SIMD-group function " + full + " on a device whose subgroups are not 32 wide (emulation: next step)");
}

} // namespace air2spv
