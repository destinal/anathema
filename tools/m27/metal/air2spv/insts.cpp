// SPDX-License-Identifier: MIT
// insts.cpp: LLVM instructions to SPIR-V, and memory access (spec 03 §2, §3, §5).
#include "internal.h"
#include <set>

#include <llvm/IR/Constants.h>
#include <llvm/IR/GetElementPtrTypeIterator.h>
#include <llvm/IR/Instructions.h>
#include <llvm/IR/IntrinsicInst.h>
#include <llvm/IR/Operator.h>
#include <algorithm>
#include <cmath>
#include "abi.h"

using namespace llvm;

namespace air2spv {

static bool isBoolish(Type *t) { return t->getScalarType()->isIntegerTy(1); }

// integers of a width SPIR-V has no type for (i3, i24...): carried zero-extended in 32 or 64 bits
static bool isOdd(Type *t)
{
	if (!t->getScalarType()->isIntegerTy()) return false;
	unsigned w = t->getScalarSizeInBits();
	return w != 1 && w != 8 && w != 16 && w != 32 && w != 64;
}
static unsigned carrier(unsigned w) { return w <= 8 ? (w == 8 ? 8 : 32) : w <= 16 ? (w == 16 ? 16 : 32) : w <= 32 ? 32 : 64; }

Id Translator::maskOdd(Id v, Type *t)
{
	unsigned w = t->getScalarSizeInBits();
	Id m = b.cInt(b.tInt(carrier(w)), (1ull << w) - 1);
	if (auto *vt = dyn_cast<FixedVectorType>(t))
		m = b.cComposite(mapType(t), std::vector<Id>(vt->getNumElements(), m));
	return b.op(spv::OpBitwiseAnd, mapType(t), {v, m});
}

Id Translator::sextOdd(Id v, Type *t)
{
	unsigned w = t->getScalarSizeInBits(), c = carrier(w);
	Id sh = b.cInt(b.tInt(c), c - w);
	if (auto *vt = dyn_cast<FixedVectorType>(t))
		sh = b.cComposite(mapType(t), std::vector<Id>(vt->getNumElements(), sh));
	return b.op(spv::OpShiftRightArithmetic, mapType(t), {b.op(spv::OpShiftLeftLogical, mapType(t), {v, sh}), sh});
}

// ---- memory ------------------------------------------------------------------------------------------------

// i16 (or its vector) for half (or its vector)
static Type *halfBits(Type *t)
{
	Type *i16 = Type::getInt16Ty(t->getContext());
	auto *vt = dyn_cast<FixedVectorType>(t);
	return vt ? (Type *)FixedVectorType::get(i16, vt->getNumElements()) : i16;
}

Id Translator::floatConst(Type *st, APFloat v)
{
	bool lost;
	v.convert(st->getFltSemantics(), APFloat::rmNearestTiesToEven, &lost);
	if (softHalf(st))
		v.convert(APFloat::IEEEsingle(), APFloat::rmNearestTiesToEven, &lost);
	return b.cFloatBits(mapType(st), v.bitcastToAPInt().getZExtValue());
}

// `like`'s shape with components of type et
static Type *shaped(Type *like, Type *et)
{
	auto *vt = dyn_cast<FixedVectorType>(like);
	return vt ? (Type *)FixedVectorType::get(et, vt->getNumElements()) : et;
}

Id Translator::roundBrain(Type *t, Id v)
{
	Type *it = shaped(t, Type::getInt32Ty(t->getContext()));
	Id u = mapType(it);
	auto all = [&](uint32_t x) {
		auto *vt = dyn_cast<FixedVectorType>(t);
		return vt ? b.cComposite(u, std::vector<Id>(vt->getNumElements(), b.cU32(x))) : b.cU32(x);
	};
	Id x = b.op(spv::OpBitcast, u, {v});
	Id odd = b.op(spv::OpBitwiseAnd, u, {b.op(spv::OpShiftRightLogical, u, {x, all(16)}), all(1)});
	Id r = b.op(spv::OpIAdd, u, {b.op(spv::OpIAdd, u, {x, all(0x7fff)}), odd});
	Id nan = b.op(spv::OpUGreaterThan, mapType(CmpInst::makeCmpResultType(it)), {b.op(spv::OpBitwiseAnd, u, {x, all(0x7fffffff)}), all(0x7f800000)});
	r = b.op(spv::OpSelect, u, {nan, b.op(spv::OpBitwiseOr, u, {x, all(0x400000)}), r});
	return b.op(spv::OpBitcast, mapType(t), {b.op(spv::OpBitwiseAnd, u, {r, all(0xffff0000)})});
}

Id Translator::bitcast(Id v, Type *from, Type *to)
{
	if (brain(from) && brain(to))
		return v;
	if (brain(from) || brain(to)) { // its bits are a float's upper half
		Type *t = brain(from) ? from : to, *i16 = shaped(t, Type::getInt16Ty(t->getContext()));
		Id u = mapType(shaped(t, Type::getInt32Ty(t->getContext())));
		auto *vt = dyn_cast<FixedVectorType>(t);
		Id sixteen = vt ? b.cComposite(u, std::vector<Id>(vt->getNumElements(), b.cU32(16))) : b.cU32(16);
		if (brain(from)) {
			v = b.op(spv::OpUConvert, mapType(i16), {b.op(spv::OpShiftRightLogical, u, {b.op(spv::OpBitcast, u, {v}), sixteen})});
			return i16 == to ? v : bitcast(v, i16, to);
		}
		if (i16 != from) v = bitcast(v, from, i16);
		return b.op(spv::OpBitcast, mapType(to), {b.op(spv::OpShiftLeftLogical, u, {b.op(spv::OpUConvert, u, {v}), sixteen})});
	}
	// a soft half's bits: packHalf2x16 of (x, 0), and back, element by element
	auto each = [&](Type *t, Id x, Id rt, auto fn) {
		auto *vt = dyn_cast<FixedVectorType>(t);
		if (!vt)
			return fn(x);
		std::vector<uint32_t> parts;
		for (unsigned i = 0; i < vt->getNumElements(); i++)
			parts.push_back(fn(b.op(spv::OpCompositeExtract, mapType(vt->getElementType()), {x, i})));
		return b.op(spv::OpCompositeConstruct, rt, parts);
	};
	Id f32 = b.tFloat(32), v2 = b.tVec(f32, 2);
	if (softHalf(from) && softHalf(to))
		return v;
	if (softHalf(from)) {
		Type *it = halfBits(from);
		v = each(from, v, mapType(it), [&](Id x) {
			Id p = b.op(spv::OpExtInst, tU32, {b.glsl450(), 58 /* PackHalf2x16 */, b.op(spv::OpCompositeConstruct, v2, {x, b.cFloatBits(f32, 0)})});
			return b.op(spv::OpUConvert, b.tInt(16), {p});
		});
		return it == to ? v : b.op(spv::OpBitcast, mapType(to), {v});
	}
	if (softHalf(to)) {
		Type *it = halfBits(to);
		if (it != from)
			v = b.op(spv::OpBitcast, mapType(it), {v});
		return each(it, v, mapType(to), [&](Id x) {
			Id u = b.op(spv::OpExtInst, v2, {b.glsl450(), 62 /* UnpackHalf2x16 */, b.op(spv::OpUConvert, tU32, {x})});
			return b.op(spv::OpCompositeExtract, f32, {u, 0});
		});
	}
	return b.op(spv::OpBitcast, mapType(to), {v});
}

Id Translator::wordPtr(unsigned as, Id idx)
{
	// out-of-range indices are clamped (spec 03 §3.3, §5.4: never corrupt other memory or fault)
	if (as == 3) {
		Id last = b.cSpecOp(tU32, spv::OpISub, {tgWords, b.cU32(1)});
		idx = b.op(spv::OpExtInst, tU32, {b.glsl450(), 38 /* UMin */, idx, last});
		return b.op(spv::OpAccessChain, b.tPtr(spv::StorageClassWorkgroup, tU32), {tgVar, idx});
	}
	if (!privVar)
		throw Unsupported("thread memory access with no stack");
	idx = b.op(spv::OpExtInst, tU32, {b.glsl450(), 38, idx, b.cU32(privWords - 1)});
	return b.op(spv::OpAccessChain, b.tPtr(spv::StorageClassFunction, tU32), {privVar, idx});
}

// a pointer to threadgroup or thread memory is a 32-bit offset here, but takes the 8 bytes in memory that AIR gives a pointer
// (llama.cpp's matrix kernels keep an array of them)
bool Translator::narrowPointer(Type *t)
{
	return t->isPointerTy() && !wide(t->getPointerAddressSpace());
}

// a scalar or vector of the stored width, from the word array at a byte offset (spec 03 §2.4)
Id Translator::loadWords(Type *t, unsigned as, Id off)
{
	if (auto *vt = dyn_cast<FixedVectorType>(t)) {
		Type *et = vt->getElementType();
		uint64_t es = DL.getTypeStoreSize(et);
		std::vector<uint32_t> parts;
		for (unsigned i = 0; i < vt->getNumElements(); i++)
			parts.push_back(loadWords(et, as, b.op(spv::OpIAdd, tU32, {off, b.cU32((uint32_t)(i * es))})));
		return b.op(spv::OpCompositeConstruct, mapType(t), parts);
	}
	if (auto *st = dyn_cast<StructType>(t)) {
		const StructLayout *sl = DL.getStructLayout(st);
		std::vector<uint32_t> parts;
		for (unsigned i = 0; i < st->getNumElements(); i++)
			parts.push_back(loadWords(st->getElementType(i), as,
			                          b.op(spv::OpIAdd, tU32, {off, b.cU32((uint32_t)sl->getElementOffset(i))})));
		return b.op(spv::OpCompositeConstruct, mapType(t), parts);
	}
	if (auto *at = dyn_cast<ArrayType>(t)) {
		uint64_t es = DL.getTypeAllocSize(at->getElementType());
		std::vector<uint32_t> parts;
		for (uint64_t i = 0; i < at->getNumElements(); i++)
			parts.push_back(loadWords(at->getElementType(), as, b.op(spv::OpIAdd, tU32, {off, b.cU32((uint32_t)(i * es))})));
		return b.op(spv::OpCompositeConstruct, mapType(t), parts);
	}
	if (narrowPointer(t))
		return b.op(spv::OpUConvert, tU32, {loadWords(Type::getInt64Ty(t->getContext()), as, off)});
	unsigned bits = (unsigned)DL.getTypeStoreSizeInBits(t);
	Id idx = b.op(spv::OpShiftRightLogical, tU32, {off, b.cU32(2)});
	Id w = b.op(spv::OpLoad, tU32, {wordPtr(as, idx)});
	Id raw; // the value's bits as an integer of its store width
	if (bits == 32)
		raw = w;
	else if (bits == 64) {
		Id hi = b.op(spv::OpLoad, tU32, {wordPtr(as, b.op(spv::OpIAdd, tU32, {idx, b.cU32(1)}))});
		raw = b.op(spv::OpBitcast, tU64, {b.op(spv::OpCompositeConstruct, b.tVec(tU32, 2), {w, hi})});
	} else if (bits == 8 || bits == 16) {
		Id sh = b.op(spv::OpShiftLeftLogical, tU32, {b.op(spv::OpBitwiseAnd, tU32, {off, b.cU32(3)}), b.cU32(3)});
		Id part = b.op(spv::OpShiftRightLogical, tU32, {w, sh});
		raw = b.op(spv::OpUConvert, b.tInt(bits), {part});
	} else
		throw Unsupported("memory access of " + typeName(t));
	if (t->isIntegerTy(1))
		return b.op(spv::OpINotEqual, tBool, {raw, b.cInt(b.tInt(8), 0)});
	Id ty = mapType(t);
	if (softHalf(t))
		return bitcast(raw, Type::getInt16Ty(t->getContext()), t);
	return ty == b.tInt(bits) ? raw : b.op(spv::OpBitcast, ty, {raw});
}

void Translator::storeWords(Type *t, unsigned as, Id off, Id v)
{
	if (auto *vt = dyn_cast<FixedVectorType>(t)) {
		Type *et = vt->getElementType();
		uint64_t es = DL.getTypeStoreSize(et);
		for (unsigned i = 0; i < vt->getNumElements(); i++)
			storeWords(et, as, b.op(spv::OpIAdd, tU32, {off, b.cU32((uint32_t)(i * es))}),
			           b.op(spv::OpCompositeExtract, mapType(et), {v, i}));
		return;
	}
	if (auto *st = dyn_cast<StructType>(t)) {
		const StructLayout *sl = DL.getStructLayout(st);
		for (unsigned i = 0; i < st->getNumElements(); i++)
			storeWords(st->getElementType(i), as, b.op(spv::OpIAdd, tU32, {off, b.cU32((uint32_t)sl->getElementOffset(i))}),
			           b.op(spv::OpCompositeExtract, mapType(st->getElementType(i)), {v, i}));
		return;
	}
	if (auto *at = dyn_cast<ArrayType>(t)) {
		uint64_t es = DL.getTypeAllocSize(at->getElementType());
		for (uint64_t i = 0; i < at->getNumElements(); i++)
			storeWords(at->getElementType(), as, b.op(spv::OpIAdd, tU32, {off, b.cU32((uint32_t)(i * es))}),
			           b.op(spv::OpCompositeExtract, mapType(at->getElementType()), {v, (uint32_t)i}));
		return;
	}
	if (narrowPointer(t)) {
		storeWords(Type::getInt64Ty(t->getContext()), as, off, b.op(spv::OpUConvert, tU64, {v}));
		return;
	}
	unsigned bits = (unsigned)DL.getTypeStoreSizeInBits(t);
	Id raw = v;
	if (t->isIntegerTy(1))
		raw = b.op(spv::OpSelect, b.tInt(8), {v, b.cInt(b.tInt(8), 1), b.cInt(b.tInt(8), 0)});
	else if (softHalf(t))
		raw = bitcast(v, t, Type::getInt16Ty(t->getContext()));
	else if (mapType(t) != b.tInt(bits))
		raw = b.op(spv::OpBitcast, b.tInt(bits), {v});
	Id idx = b.op(spv::OpShiftRightLogical, tU32, {off, b.cU32(2)});
	if (bits == 32) {
		b.opNoResult(spv::OpStore, {wordPtr(as, idx), raw});
	} else if (bits == 64) {
		Id pair = b.op(spv::OpBitcast, b.tVec(tU32, 2), {raw});
		b.opNoResult(spv::OpStore, {wordPtr(as, idx), b.op(spv::OpCompositeExtract, tU32, {pair, 0})});
		b.opNoResult(spv::OpStore, {wordPtr(as, b.op(spv::OpIAdd, tU32, {idx, b.cU32(1)})), b.op(spv::OpCompositeExtract, tU32, {pair, 1})});
	} else if (bits == 8 || bits == 16) {
		Id sh = b.op(spv::OpShiftLeftLogical, tU32, {b.op(spv::OpBitwiseAnd, tU32, {off, b.cU32(3)}), b.cU32(3)});
		Id mask = b.op(spv::OpShiftLeftLogical, tU32, {b.cU32(bits == 8 ? 0xffu : 0xffffu), sh});
		Id bitsv = b.op(spv::OpShiftLeftLogical, tU32, {b.op(spv::OpUConvert, tU32, {raw}), sh});
		Id p = wordPtr(as, idx);
		if (as == 3) {
			// other threads may write the neighbouring bytes: two relaxed atomics (spec 03 §2.5)
			Id scope = b.cU32(spv::ScopeWorkgroup), sem = b.cU32(0);
			b.op(spv::OpAtomicAnd, tU32, {p, scope, sem, b.op(spv::OpNot, tU32, {mask})});
			b.op(spv::OpAtomicOr, tU32, {p, scope, sem, bitsv});
		} else {
			Id w = b.op(spv::OpLoad, tU32, {p});
			w = b.op(spv::OpBitwiseOr, tU32, {b.op(spv::OpBitwiseAnd, tU32, {w, b.op(spv::OpNot, tU32, {mask})}), bitsv});
			b.opNoResult(spv::OpStore, {p, w});
		}
	} else
		throw Unsupported("memory access of " + typeName(t));
}

// the bound buffer argument a pointer comes from, through GEPs, casts, selects and phis that all agree (-1: none, not
// checked); kConstSlot for the program's own constant data. An undefined value is no address, only a path that never uses
// it (mergeCalls leaves such), and a null pointer (a table that a function constant left out) is outside every buffer:
// they have no say, and where there is nothing else no access is in range (kNullSlot).
// The whole web of phis is looked at for each pointer: one inside a cycle depends on all of the cycle's others
int Translator::slotOf(const Value *ptr)
{
	auto it = slotCache.find(ptr);
	if (it != slotCache.end())
		return it->second;
	int r = -2;
	std::set<const Value *> seen{ptr};
	std::vector<const Value *> work{ptr};
	auto from = [&](const Value *v) {
		if (seen.insert(v).second)
			work.push_back(v);
	};
	while (!work.empty() && r != -1) {
		const Value *p = work.back();
		work.pop_back();
		int slot = -1;
		if (isa<UndefValue>(p) || isa<ConstantPointerNull>(p))
			continue;
		if (auto *g = dyn_cast<GEPOperator>(p)) {
			from(g->getPointerOperand());
			continue;
		}
		if (unsigned op = Operator::getOpcode(p); op == Instruction::BitCast || op == Instruction::AddrSpaceCast) {
			from(cast<Operator>(p)->getOperand(0));
			continue;
		}
		if (auto *sl = dyn_cast<SelectInst>(p)) {
			from(sl->getTrueValue());
			from(sl->getFalseValue());
			continue;
		}
		if (auto *phi = dyn_cast<PHINode>(p)) {
			for (const Value *in : phi->incoming_values())
				from(in);
			continue;
		}
		if (auto *a = dyn_cast<Argument>(p)) {
			const ArgRole &role = roles[a->getArgNo()];
			if ((role.role == "air.buffer" || role.role == "air.indirect_buffer") && role.has("air.location_index")) {
				auto *c = dyn_cast<ConstantAsMetadata>(role.keys.at("air.location_index")[0]);
				uint32_t n = c ? (uint32_t)cast<ConstantInt>(c->getValue())->getZExtValue() : ~0u;
				if (slotBaseLen.count(n))
					slot = (int)n;
			}
		}
		if (auto *g = dyn_cast<GlobalVariable>(p); g && constGlobalOff.count(g) && slotBaseLen.count(kConstSlot))
			slot = kConstSlot;
		r = r == -2 || r == slot ? slot : -1;
	}
	if (r == -2)
		r = opt.boundsChecks ? (int)kNullSlot : -1;
	return slotCache[ptr] = r;
}

// addr + off, remembering an offset from a buffer argument's start that is known now (inRange needs one compare for it)
Id Translator::addOff(Id addr, uint64_t off)
{
	if (!off)
		return addr;
	Id r = b.op(spv::OpIAdd, tU64, {addr, b.cU64(off)});
	auto k = knownOff.find(addr);
	if (k != knownOff.end())
		knownOff[r] = k->second + off;
	return r;
}

// whether `size` bytes at addr lie inside the buffer the access comes from (0: unchecked). Wrap-free:
// len >= size && off <= len - size (03 §3.8)
Id Translator::inRange(Id addr, uint64_t size)
{
	if (curSlot == (int)kNullSlot) {
		info.checkedAccesses++;
		return b.cBool(false);
	}
	if (curSlot < 0 || !slotBaseLen.count((uint32_t)curSlot)) {
		info.uncheckedAccesses++;
		return 0;
	}
	info.checkedAccesses++;
	auto &sl = slotBaseLen.at((uint32_t)curSlot);
	auto k = knownOff.find(addr);
	if (curSlot == (int)kConstSlot && k != knownOff.end() && k->second + size <= info.constantData.size())
		return 0; // checked here and now
	if (k != knownOff.end() && k->second < 1u << 31) // the same test with the offset known: one compare
		return b.op(spv::OpUGreaterThanEqual, tBool, {sl.len32, b.cU32((uint32_t)(k->second + size))});
	Id off = b.op(spv::OpISub, tU64, {addr, sl.base});
	Id fits = b.op(spv::OpUGreaterThanEqual, tBool, {sl.len, b.cU64(size)});
	Id inside = b.op(spv::OpULessThanEqual, tBool, {off, b.op(spv::OpISub, tU64, {sl.len, b.cU64(size)})});
	return b.op(spv::OpLogicalAnd, tBool, {fits, inside});
}

// Options::nullGuard: an address out of the program's memory (an argument buffer's entry nobody set) that is no buffer: near 0
Id Translator::guarded(Id addr, uint64_t size, bool isStore)
{
	if (!opt.nullGuard || curSlot != -1 || size > 64)
		return addr;
	Id ok = b.op(spv::OpUGreaterThanEqual, tBool, {addr, b.cU64(1 << 16)});
	return b.op(spv::OpSelect, tU64, {ok, addr, isStore ? b.op(spv::OpIAdd, tU64, {argsAddr, b.cU64(ANA_ARGS_OFF_SINK)}) : zerosAddr});
}

// atomics, and loads of vertex and fragment functions: an address that is safe to access `size` bytes at: itself when
// inside its buffer, else the argument block's zero (loads) or sink (stores) area
Id Translator::checked(Id addr, uint64_t size, bool isStore, Id *inside)
{
	Id ok = size > 64 ? 0 : inRange(addr, size);
	if (inside)
		*inside = ok;
	if (!ok)
		return guarded(addr, size, isStore);
	return b.op(spv::OpSelect, tU64, {ok, addr, isStore ? b.op(spv::OpIAdd, tU64, {argsAddr, b.cU64(ANA_ARGS_OFF_SINK)}) : zerosAddr});
}

// AIR's alignment as an Aligned operand: LLVM says 2^32 for a null pointer, which does not fit
static uint32_t alignedOperand(uint64_t align)
{
	return (uint32_t)std::clamp<uint64_t>(align, 1, 1u << 16);
}

// an access whose components are wider than its alignment goes in pieces of this many bytes; 0: whole
unsigned Translator::pieceOf(unsigned scalarBits, uint64_t align)
{
	const unsigned n = alignedOperand(align);
	if (n >= scalarBits / 8)
		return 0;
	b.capability(n == 1 ? spv::CapabilityStorageBuffer8BitAccess : n == 2 ? spv::CapabilityStorageBuffer16BitAccess : spv::CapabilityShader);
	return n;
}

// kernels on cards that end the program's channel or read the wrong bytes when a vector isn't aligned to its size (Options::splitUnaligned): whether
// the address keeps the alignment the code promises; 0: nothing to ask. unit: the bytes a piece has when it doesn't. The constant
// address space keeps its promise by Metal's own rule for bind offsets (Metal Feature Set Tables, "minimum constant buffer offset alignment")
Id Translator::keepsAlign(Type *t, unsigned as, Id addr, uint64_t align, unsigned &unit)
{
	const uint64_t size = DL.getTypeStoreSize(t);
	unit = std::min<unsigned>(4, (unsigned)DL.getTypeStoreSize(t->getScalarType()));
	const uint64_t need = std::min<uint64_t>({align, opt.splitUnaligned, PowerOf2Ceil(size)});
	if (stage != Stage::Kernel || as == 2 || t->isPtrOrPtrVectorTy() || need <= unit)
		return 0;
	return b.op(spv::OpIEqual, tBool, {b.op(spv::OpBitwiseAnd, tU32, {b.op(spv::OpUConvert, tU32, {addr}), b.cU32((uint32_t)need - 1)}), b.cU32(0)});
}

// device/constant memory: typed PhysicalStorageBuffer access at the address; aggregates are split
Id Translator::load(Type *t, unsigned as, Id addr, uint64_t align)
{
	if (!wide(as))
		return loadWords(t, as, addr);
	if (narrowPointer(t))
		return b.op(spv::OpUConvert, tU32, {load(Type::getInt64Ty(t->getContext()), as, addr, align)});
	if (softHalf(t))
		return bitcast(load(halfBits(t), as, addr, align), halfBits(t), t);
	if (auto *st = dyn_cast<StructType>(t)) {
		const StructLayout *sl = DL.getStructLayout(st);
		std::vector<uint32_t> parts;
		for (unsigned i = 0; i < st->getNumElements(); i++) {
			uint64_t o = sl->getElementOffset(i);
			parts.push_back(load(st->getElementType(i), as, addOff(addr, o),
			                     MinAlign(align, o)));
		}
		return b.op(spv::OpCompositeConstruct, mapType(t), parts);
	}
	if (auto *at = dyn_cast<ArrayType>(t)) {
		uint64_t es = DL.getTypeAllocSize(at->getElementType());
		std::vector<uint32_t> parts;
		for (uint64_t i = 0; i < at->getNumElements(); i++)
			parts.push_back(load(at->getElementType(), as, addOff(addr, i * es), MinAlign(align, i * es)));
		return b.op(spv::OpCompositeConstruct, mapType(t), parts);
	}
	if (isBoolish(t)) {
		// bool is one byte in memory (spec 03 §2.7)
		Type *bt = t->isVectorTy() ? (Type *)FixedVectorType::get(Type::getInt8Ty(t->getContext()), cast<FixedVectorType>(t)->getNumElements())
		                           : Type::getInt8Ty(t->getContext());
		Id v = load(bt, as, addr, align);
		return b.op(spv::OpINotEqual, mapType(t), {v, b.cNull(mapType(bt))});
	}
	unsigned es = (unsigned)DL.getTypeStoreSizeInBits(t->getScalarType());
	if (es == 8) b.capability(spv::CapabilityStorageBuffer8BitAccess);
	if (es == 16) b.capability(spv::CapabilityStorageBuffer16BitAccess);
	Id ty = mapType(t);
	bool select = stage != Stage::Kernel && DL.getTypeStoreSize(t) <= 64 && !opt.branchChecks;
	if (select)
		addr = checked(addr, DL.getTypeStoreSize(t), false);
	Id ok = select ? 0 : inRange(addr, DL.getTypeStoreSize(t));
	if (!select && !ok)
		addr = guarded(addr, DL.getTypeStoreSize(t), false);
	auto loadAs = [&](uint64_t align) {
		if (const unsigned piece = pieceOf(es, align)) { // Vulkan wants every access aligned to its component (VUID 06314): two uchar4 behind a half, say
			auto *vt = dyn_cast<FixedVectorType>(t);
			const Id it = b.tInt(es), pt = b.tInt(piece * 8), ptr = b.tPtr(spv::StorageClassPhysicalStorageBuffer, pt), et = mapType(t->getScalarType());
			std::vector<uint32_t> parts;
			for (unsigned i = 0; i < (vt ? vt->getNumElements() : 1); i++) {
				Id x = 0;
				for (unsigned k = 0; k < es / 8; k += piece) {
					Id y = b.op(spv::OpLoad, pt, {b.op(spv::OpConvertUToPtr, ptr, {addOff(addr, i * es / 8 + k)}), spv::MemoryAccessAlignedMask, piece});
					y = b.op(spv::OpUConvert, it, {y});
					x = k ? b.op(spv::OpBitwiseOr, it, {x, b.op(spv::OpShiftLeftLogical, it, {y, b.cU32(k * 8)})}) : y;
				}
				parts.push_back(et == it ? x : b.op(spv::OpBitcast, et, {x}));
			}
			return vt ? b.op(spv::OpCompositeConstruct, ty, parts) : parts[0];
		}
		Id p = b.op(spv::OpConvertUToPtr, b.tPtr(spv::StorageClassPhysicalStorageBuffer, ty), {addr});
		return b.op(spv::OpLoad, ty, {p, spv::MemoryAccessAlignedMask, alignedOperand(align)});
	};
	auto doLoad = [&]() -> Id {
		unsigned unit;
		const Id whole = keepsAlign(t, as, addr, align, unit);
		if (!whole) return loadAs(align);
		Id yes = b.newId(), no = b.newId(), done = b.newId();
		b.opNoResult(spv::OpSelectionMerge, {done, spv::SelectionControlMaskNone});
		b.opNoResult(spv::OpBranchConditional, {whole, yes, no});
		b.label(yes);
		Id v = loadAs(align);
		b.opNoResult(spv::OpBranch, {done});
		b.label(no);
		Id w = loadAs(unit);
		b.opNoResult(spv::OpBranch, {done});
		b.label(done);
		curLabel = done;
		return b.op(spv::OpPhi, ty, {v, yes, w, no});
	};
	if (!ok)
		return doLoad();
	// kernels: a branch, not a select on the address: a selected address kept lavapipe from vectorizing the access (9x
	// slower vector add); out of range reads 0. Vertex and fragment functions read constants, one here and one there, and
	// in CoreAnimation's largest a thousand of them: there a block and a phi each cost the drivers seconds
	Id doIt = b.newId(), after = b.newId(), before = curLabel;
	b.opNoResult(spv::OpSelectionMerge, {after, spv::SelectionControlMaskNone});
	b.opNoResult(spv::OpBranchConditional, {ok, doIt, after});
	b.label(doIt);
	curLabel = doIt;
	Id v = doLoad();
	doIt = curLabel;
	b.opNoResult(spv::OpBranch, {after});
	b.label(after);
	curLabel = after;
	return b.op(spv::OpPhi, ty, {v, doIt, b.cNull(ty), before});
}

void Translator::store(Type *t, unsigned as, Id addr, Id v, uint64_t align)
{
	if (as == 2)
		throw Unsupported("a store to constant memory");
	if (!wide(as)) {
		storeWords(t, as, addr, v);
		return;
	}
	if (narrowPointer(t)) {
		store(Type::getInt64Ty(t->getContext()), as, addr, b.op(spv::OpUConvert, tU64, {v}), align);
		return;
	}
	if (softHalf(t)) {
		store(halfBits(t), as, addr, bitcast(v, t, halfBits(t)), align);
		return;
	}
	if (auto *st = dyn_cast<StructType>(t)) {
		const StructLayout *sl = DL.getStructLayout(st);
		for (unsigned i = 0; i < st->getNumElements(); i++) {
			uint64_t o = sl->getElementOffset(i);
			store(st->getElementType(i), as, addOff(addr, o),
			      b.op(spv::OpCompositeExtract, mapType(st->getElementType(i)), {v, i}), MinAlign(align, o));
		}
		return;
	}
	if (auto *at = dyn_cast<ArrayType>(t)) {
		uint64_t es = DL.getTypeAllocSize(at->getElementType());
		for (uint64_t i = 0; i < at->getNumElements(); i++)
			store(at->getElementType(), as, addOff(addr, i * es),
			      b.op(spv::OpCompositeExtract, mapType(at->getElementType()), {v, (uint32_t)i}), MinAlign(align, i * es));
		return;
	}
	if (isBoolish(t)) {
		Type *bt = t->isVectorTy() ? (Type *)FixedVectorType::get(Type::getInt8Ty(t->getContext()), cast<FixedVectorType>(t)->getNumElements())
		                           : Type::getInt8Ty(t->getContext());
		Id one = b.cInt(b.tInt(8), 1), zero = b.cInt(b.tInt(8), 0);
		if (t->isVectorTy()) {
			unsigned n = cast<FixedVectorType>(t)->getNumElements();
			one = b.cComposite(mapType(bt), std::vector<Id>(n, one));
			zero = b.cNull(mapType(bt));
		}
		store(bt, as, addr, b.op(spv::OpSelect, mapType(bt), {v, one, zero}), align);
		return;
	}
	unsigned es = (unsigned)DL.getTypeStoreSizeInBits(t->getScalarType());
	if (es == 8) b.capability(spv::CapabilityStorageBuffer8BitAccess);
	if (es == 16) b.capability(spv::CapabilityStorageBuffer16BitAccess);
	Id ty = mapType(t);
	Id ok = inRange(addr, DL.getTypeStoreSize(t));
	if (!ok)
		addr = guarded(addr, DL.getTypeStoreSize(t), true);
	Id doIt = 0, after = 0;
	if (ok) { // out of range: dropped
		doIt = b.newId();
		after = b.newId();
		b.opNoResult(spv::OpSelectionMerge, {after, spv::SelectionControlMaskNone});
		b.opNoResult(spv::OpBranchConditional, {ok, doIt, after});
		b.label(doIt);
		curLabel = doIt;
	}
	auto storeAs = [&](uint64_t align) {
		if (const unsigned piece = pieceOf(es, align)) {
			auto *vt = dyn_cast<FixedVectorType>(t);
			const Id it = b.tInt(es), pt = b.tInt(piece * 8), ptr = b.tPtr(spv::StorageClassPhysicalStorageBuffer, pt), et = mapType(t->getScalarType());
			for (unsigned i = 0; i < (vt ? vt->getNumElements() : 1); i++) {
				Id x = vt ? b.op(spv::OpCompositeExtract, et, {v, i}) : v;
				if (et != it) x = b.op(spv::OpBitcast, it, {x});
				for (unsigned k = 0; k < es / 8; k += piece) {
					Id y = b.op(spv::OpUConvert, pt, {k ? b.op(spv::OpShiftRightLogical, it, {x, b.cU32(k * 8)}) : x});
					b.opNoResult(spv::OpStore, {b.op(spv::OpConvertUToPtr, ptr, {addOff(addr, i * es / 8 + k)}), y, spv::MemoryAccessAlignedMask, piece});
				}
			}
		} else {
			Id p = b.op(spv::OpConvertUToPtr, b.tPtr(spv::StorageClassPhysicalStorageBuffer, ty), {addr});
			b.opNoResult(spv::OpStore, {p, v, spv::MemoryAccessAlignedMask, alignedOperand(align)});
		}
	};
	unsigned unit;
	if (const Id whole = keepsAlign(t, as, addr, align, unit)) {
		Id yes = b.newId(), no = b.newId(), done = b.newId();
		b.opNoResult(spv::OpSelectionMerge, {done, spv::SelectionControlMaskNone});
		b.opNoResult(spv::OpBranchConditional, {whole, yes, no});
		b.label(yes);
		storeAs(align);
		b.opNoResult(spv::OpBranch, {done});
		b.label(no);
		storeAs(unit);
		b.opNoResult(spv::OpBranch, {done});
		b.label(done);
		curLabel = done;
	} else {
		storeAs(align);
	}
	if (ok) {
		b.opNoResult(spv::OpBranch, {after});
		b.label(after);
		curLabel = after;
	}
}

// ---- address arithmetic ------------------------------------------------------------------------------------

Id Translator::gep(GEPOperator *g)
{
	unsigned as = g->getPointerAddressSpace();
	bool w = wide(as);
	Id it = w ? tU64 : tU32;
	Id addr = value(g->getPointerOperand());
	if (g->getType()->isVectorTy())
		throw Unsupported("vector GEP");
	uint64_t constOff = 0;
	for (gep_type_iterator gi = gep_type_begin(g), ge = gep_type_end(g); gi != ge; ++gi) {
		Value *idx = gi.getOperand();
		if (StructType *st = gi.getStructTypeOrNull()) {
			unsigned fi = (unsigned)cast<ConstantInt>(idx)->getZExtValue();
			constOff += DL.getStructLayout(st)->getElementOffset(fi);
			continue;
		}
		uint64_t es = gi.getSequentialElementStride(DL);
		if (auto *ci = dyn_cast<ConstantInt>(idx)) {
			constOff += (uint64_t)ci->getSExtValue() * es;
			continue;
		}
		Type *itTy = idx->getType();
		Id iv = value(idx);
		unsigned iw = itTy->getIntegerBitWidth();
		unsigned pw = w ? 64 : 32;
		if (iw < pw)
			iv = b.op(spv::OpSConvert, it, {iv});
		else if (iw > pw)
			iv = b.op(spv::OpUConvert, it, {iv});
		else if (b.tInt(iw) != it)
			iv = b.op(spv::OpBitcast, it, {iv});
		Id scaled = es == 1 ? iv : b.op(spv::OpIMul, it, {iv, b.cInt(it, es)});
		addr = b.op(spv::OpIAdd, it, {addr, scaled});
	}
	if (constOff && w)
		addr = addOff(addr, constOff);
	else if (constOff)
		addr = b.op(spv::OpIAdd, it, {addr, b.cInt(it, constOff)});
	return addr;
}

// ---- conversions -------------------------------------------------------------------------------------------

Id Translator::boolToInt(Id v, Type *t)
{
	Id ty = mapType(t);
	Id one = b.cInt(mapType(t->getScalarType()), 1), zero = b.cInt(mapType(t->getScalarType()), 0);
	if (auto *vt = dyn_cast<FixedVectorType>(t)) {
		one = b.cComposite(ty, std::vector<Id>(vt->getNumElements(), one));
		zero = b.cNull(ty);
	}
	return b.op(spv::OpSelect, ty, {v, one, zero});
}

Id Translator::convertInt(Id v, Type *from, Type *to, bool sign)
{
	if (isBoolish(from))
		return boolToInt(v, to); // zext of i1; sext of i1 is handled by the caller
	if (isBoolish(to)) {
		Id one = b.cInt(mapType(from->getScalarType()), 1);
		Id zero = b.cInt(mapType(from->getScalarType()), 0);
		if (auto *vt = dyn_cast<FixedVectorType>(from)) {
			one = b.cComposite(mapType(from), std::vector<Id>(vt->getNumElements(), one));
			zero = b.cNull(mapType(from));
		}
		return b.op(spv::OpINotEqual, mapType(to), {b.op(spv::OpBitwiseAnd, mapType(from), {v, one}), zero});
	}
	if (sign && isOdd(from))
		v = sextOdd(v, from);
	unsigned fw = b.scalarWidth(mapType(from->getScalarType())), tw = b.scalarWidth(mapType(to->getScalarType()));
	if (fw != tw)
		v = b.op(sign ? spv::OpSConvert : spv::OpUConvert, mapType(to), {v});
	if (isOdd(to) && to->getScalarSizeInBits() < from->getScalarSizeInBits())
		v = maskOdd(v, to);
	return v;
}

Id Translator::castInst(CastInst *c, Id src)
{
	Type *from = c->getSrcTy(), *to = c->getDestTy();
	Id ty = mapType(to);
	switch (c->getOpcode()) {
	case Instruction::Trunc:
	case Instruction::ZExt:
		return convertInt(src, from, to, false);
	case Instruction::SExt:
		if (isBoolish(from)) {
			Id one = b.cInt(mapType(to->getScalarType()), ~0ull), zero = b.cInt(mapType(to->getScalarType()), 0);
			if (auto *vt = dyn_cast<FixedVectorType>(to)) {
				one = b.cComposite(ty, std::vector<Id>(vt->getNumElements(), one));
				zero = b.cNull(ty);
			}
			return b.op(spv::OpSelect, ty, {src, one, zero});
		}
		return convertInt(src, from, to, true);
	case Instruction::FPTrunc:
	case Instruction::FPExt:
		if (brain(from) && brain(to))
			return src;
		if (brain(from) || brain(to)) { // a bfloat is a 32-bit float here
			const bool half = opt.float16 && (from->getScalarType()->isHalfTy() || to->getScalarType()->isHalfTy());
			if (brain(from))
				return half ? b.op(spv::OpFConvert, ty, {src}) : softHalf(to) ? b.roundToHalf(ty, src) : src;
			return roundBrain(to, half ? b.op(spv::OpFConvert, ty, {src}) : src);
		}
		if (softHalf(from) && !softHalf(to))
			return src; // it is one already; rounding it again would make zeros of the smallest halves
		return b.op(spv::OpFConvert, ty, {src});
	case Instruction::FPToUI:
	case Instruction::FPToSI: {
		// Metal float->int conversion saturates and NaN gives 0 (spec 02 §9.1, MSL §2.23)
		bool s = c->getOpcode() == Instruction::FPToSI;
		unsigned w = to->getScalarSizeInBits();
		Id ft = mapType(from);
		double lo = s ? -std::ldexp(1.0, w - 1) : 0.0, hi = s ? std::ldexp(1.0, w - 1) : std::ldexp(1.0, w);
		auto fc = [&](double d) {
			Type *st = from->getScalarType();
			APFloat af(d);
			bool lost;
			af.convert(st->getFltSemantics(), APFloat::rmTowardZero, &lost);
			Id sc = floatConst(st, af);
			if (auto *vt = dyn_cast<FixedVectorType>(from))
				return b.cComposite(ft, std::vector<Id>(vt->getNumElements(), sc));
			return sc;
		};
		// clamp to [lo, largest representable below hi]; values at or past hi saturate below
		Id cl = b.op(spv::OpExtInst, ft, {b.glsl450(), 40 /* NMax */, src, fc(lo)});
		Id r = b.op(s ? spv::OpConvertFToS : spv::OpConvertFToU, ty, {b.op(spv::OpExtInst, ft, {b.glsl450(), 37 /* FMin */, cl, fc(hi * 0.9999999)})});
		Id big = b.op(spv::OpFOrdGreaterThanEqual, mapType(CmpInst::makeCmpResultType(from)), {src, fc(hi)});
		uint64_t maxv = s ? (1ull << (w - 1)) - 1 : (w == 64 ? ~0ull : (1ull << w) - 1);
		Id mx = b.cInt(mapType(to->getScalarType()), maxv);
		if (auto *vt = dyn_cast<FixedVectorType>(to))
			mx = b.cComposite(ty, std::vector<Id>(vt->getNumElements(), mx));
		r = b.op(spv::OpSelect, ty, {big, mx, r});
		// NaN -> 0
		return b.op(spv::OpSelect, ty, {b.op(spv::OpIsNan, mapType(CmpInst::makeCmpResultType(from)), {src}), b.cNull(ty), r});
	}
	case Instruction::UIToFP:
	case Instruction::SIToFP: {
		bool sg = c->getOpcode() == Instruction::SIToFP;
		if (sg && isOdd(from))
			src = sextOdd(src, from);
		if (isBoolish(from)) {
			Type *i32 = Type::getInt32Ty(c->getContext());
			if (auto *vt = dyn_cast<FixedVectorType>(from))
				i32 = FixedVectorType::get(i32, vt->getNumElements());
			Id iv = boolToInt(src, i32);
			if (sg) // i1 true is -1 as a signed value
				iv = b.op(spv::OpSNegate, mapType(i32), {iv});
			src = iv;
		}
		return b.op(sg ? spv::OpConvertSToF : spv::OpConvertUToF, ty, {src});
	}
	case Instruction::BitCast:
		if (from == to)
			return src;
		if (from->isPointerTy() && to->isPointerTy())
			return src;
		return bitcast(src, from, to);
	case Instruction::PtrToInt:
	case Instruction::IntToPtr: {
		unsigned fw = from->isPointerTy() ? (wide(from->getPointerAddressSpace()) ? 64 : 32) : from->getIntegerBitWidth();
		unsigned tw = to->isPointerTy() ? (wide(to->getPointerAddressSpace()) ? 64 : 32) : to->getIntegerBitWidth();
		if (fw == tw)
			return src;
		return b.op(spv::OpUConvert, ty, {src});
	}
	case Instruction::AddrSpaceCast:
		if (wide(from->getPointerAddressSpace()) == wide(to->getPointerAddressSpace()))
			return src;
		throw Unsupported("address space cast " + std::to_string(from->getPointerAddressSpace()) + " -> " +
		                  std::to_string(to->getPointerAddressSpace()));
	default:
		throw Unsupported(std::string("cast ") + c->getOpcodeName());
	}
}

// ---- instructions --------------------------------------------------------------------------------------------

static spv::Op icmpOp(CmpInst::Predicate p)
{
	switch (p) {
	case CmpInst::ICMP_EQ: return spv::OpIEqual;
	case CmpInst::ICMP_NE: return spv::OpINotEqual;
	case CmpInst::ICMP_UGT: return spv::OpUGreaterThan;
	case CmpInst::ICMP_UGE: return spv::OpUGreaterThanEqual;
	case CmpInst::ICMP_ULT: return spv::OpULessThan;
	case CmpInst::ICMP_ULE: return spv::OpULessThanEqual;
	case CmpInst::ICMP_SGT: return spv::OpSGreaterThan;
	case CmpInst::ICMP_SGE: return spv::OpSGreaterThanEqual;
	case CmpInst::ICMP_SLT: return spv::OpSLessThan;
	case CmpInst::ICMP_SLE: return spv::OpSLessThanEqual;
	default: throw Unsupported("icmp predicate");
	}
}

static spv::Op fcmpOp(CmpInst::Predicate p)
{
	switch (p) {
	case CmpInst::FCMP_OEQ: return spv::OpFOrdEqual;
	case CmpInst::FCMP_ONE: return spv::OpFOrdNotEqual;
	case CmpInst::FCMP_OGT: return spv::OpFOrdGreaterThan;
	case CmpInst::FCMP_OGE: return spv::OpFOrdGreaterThanEqual;
	case CmpInst::FCMP_OLT: return spv::OpFOrdLessThan;
	case CmpInst::FCMP_OLE: return spv::OpFOrdLessThanEqual;
	case CmpInst::FCMP_UEQ: return spv::OpFUnordEqual;
	case CmpInst::FCMP_UNE: return spv::OpFUnordNotEqual;
	case CmpInst::FCMP_UGT: return spv::OpFUnordGreaterThan;
	case CmpInst::FCMP_UGE: return spv::OpFUnordGreaterThanEqual;
	case CmpInst::FCMP_ULT: return spv::OpFUnordLessThan;
	case CmpInst::FCMP_ULE: return spv::OpFUnordLessThanEqual;
	default: return spv::OpNop;
	}
}

Id Translator::fop(spv::Op o, Id type, std::vector<uint32_t> ops)
{
	Id r = b.op(o, type, ops);
	if (precise)
		b.decorate(r, spv::DecorationNoContraction);
	return r;
}

Id Translator::binaryInt(unsigned opc, Type *t, Id x, Id y)
{
	Id ty = mapType(t);
		switch (opc) {
	case Instruction::Add: return b.op(spv::OpIAdd, ty, {x, y});
	case Instruction::Sub: return b.op(spv::OpISub, ty, {x, y});
	case Instruction::Mul: return b.op(spv::OpIMul, ty, {x, y});
	case Instruction::Shl: return b.op(spv::OpShiftLeftLogical, ty, {x, y});
	case Instruction::LShr: return b.op(spv::OpShiftRightLogical, ty, {x, y});
	case Instruction::AShr: return b.op(spv::OpShiftRightArithmetic, ty, {x, y});
	case Instruction::And: return b.op(spv::OpBitwiseAnd, ty, {x, y});
	case Instruction::Or: return b.op(spv::OpBitwiseOr, ty, {x, y});
	case Instruction::Xor: return b.op(spv::OpBitwiseXor, ty, {x, y});
	default: break;
	}
	// division: a zero divisor (and INT_MIN / -1) would trap on a CPU device (lavapipe runs in the client
	// process); Metal leaves the result undefined, so divide by 1 instead (spec 07 R6)
	Type *st = t->getScalarType();
	Id zero = b.cNull(ty), one = b.cInt(mapType(st), 1);
	if (auto *vt = dyn_cast<FixedVectorType>(t))
		one = b.cComposite(ty, std::vector<Id>(vt->getNumElements(), one));
	Id bt = mapType(CmpInst::makeCmpResultType(t));
	Id bad = b.op(spv::OpIEqual, bt, {y, zero});
	bool sdiv = opc == Instruction::SDiv || opc == Instruction::SRem;
	if (sdiv) {
		Id m1 = b.cInt(mapType(st), ~0ull);
		if (auto *vt = dyn_cast<FixedVectorType>(t))
			m1 = b.cComposite(ty, std::vector<Id>(vt->getNumElements(), m1));
		bad = b.op(spv::OpLogicalOr, bt, {bad, b.op(spv::OpIEqual, bt, {y, m1})});
	}
	Id ys = b.op(spv::OpSelect, ty, {bad, one, y});
	switch (opc) {
	case Instruction::UDiv: return b.op(spv::OpUDiv, ty, {x, ys});
	case Instruction::URem: return b.op(spv::OpUMod, ty, {x, ys});
	case Instruction::SDiv: {
		// x / -1 = -x (wrapping); x / 0 left as x / 1
		Id q = b.op(spv::OpSDiv, ty, {x, ys});
		Id m1 = b.cInt(mapType(st), ~0ull);
		if (auto *vt = dyn_cast<FixedVectorType>(t))
			m1 = b.cComposite(ty, std::vector<Id>(vt->getNumElements(), m1));
		Id isM1 = b.op(spv::OpIEqual, bt, {y, m1});
		return b.op(spv::OpSelect, ty, {isM1, b.op(spv::OpSNegate, ty, {x}), q});
	}
	default: { // SRem: sign of the dividend (C, LLVM); x % -1 = 0
		// as x - (x / y) * y: OpSRem gave the divisor's sign on NVIDIA (03-T1-17, -7 % 2)
		Id r = b.op(spv::OpISub, ty, {x, b.op(spv::OpIMul, ty, {b.op(spv::OpSDiv, ty, {x, ys}), ys})});
		Id m1 = b.cInt(mapType(st), ~0ull);
		if (auto *vt = dyn_cast<FixedVectorType>(t))
			m1 = b.cComposite(ty, std::vector<Id>(vt->getNumElements(), m1));
		return b.op(spv::OpSelect, ty, {b.op(spv::OpIEqual, bt, {y, m1}), zero, r});
	}
	}
	
}

Id Translator::instruction(Instruction *in)
{
	Id r = instructionRaw(in);
	if (!r || !softHalf(in->getType()))
		return r;
	switch (in->getOpcode()) {
	case Instruction::FAdd: case Instruction::FSub: case Instruction::FMul: case Instruction::FDiv: case Instruction::FRem:
	case Instruction::UIToFP: case Instruction::SIToFP: case Instruction::Call:
		if (brain(in->getType())) return roundBrain(in->getType(), r);
		switch (in->getOpcode()) {
		case Instruction::FAdd: case Instruction::FSub: return b.roundToHalf(mapType(in->getType()), r, SpvBuilder::From::Sum);
		case Instruction::UIToFP: case Instruction::SIToFP: return b.roundToHalf(mapType(in->getType()), r, SpvBuilder::From::Integer);
		default: return b.roundToHalf(mapType(in->getType()), r);
		}
	default:
		return r;
	}
}

Id Translator::instructionRaw(Instruction *in)
{
	Type *t = in->getType();
	auto laneIndex = [&](Value *x) { // a one-bit index is a bool here, and SPIR-V takes only integers
		return x->getType()->isIntegerTy(1) ? b.op(spv::OpSelect, tU32, {value(x), b.cU32(1), b.cU32(0)}) : value(x);
	};
	switch (in->getOpcode()) {
	case Instruction::Add: case Instruction::Sub: case Instruction::Mul:
	case Instruction::Shl: case Instruction::LShr: case Instruction::AShr:
	case Instruction::And: case Instruction::Or: case Instruction::Xor:
	case Instruction::UDiv: case Instruction::SDiv: case Instruction::URem: case Instruction::SRem: {
		Id x = value(in->getOperand(0)), y = value(in->getOperand(1)), ty = mapType(t);
		if (isOdd(t)) {
			unsigned opc = in->getOpcode();
			bool sgnOp = opc == Instruction::SDiv || opc == Instruction::SRem || opc == Instruction::AShr;
			if (sgnOp) {
				x = sextOdd(x, t);
				if (opc != Instruction::AShr) y = sextOdd(y, t);
			}
			// computed in the carrier width, then cut back to the odd width
			Id r = binaryInt(opc, t, x, y);
			return maskOdd(r, t);
		}
		if (isBoolish(t)) {
			switch (in->getOpcode()) {
			case Instruction::And: case Instruction::Mul: return b.op(spv::OpLogicalAnd, ty, {x, y});
			case Instruction::Or: return b.op(spv::OpLogicalOr, ty, {x, y});
			case Instruction::Xor: case Instruction::Add: case Instruction::Sub: return b.op(spv::OpLogicalNotEqual, ty, {x, y});
			default: throw Unsupported(std::string("i1 ") + in->getOpcodeName());
			}
		}
		return binaryInt(in->getOpcode(), t, x, y);
	}
	case Instruction::FAdd: return fop(spv::OpFAdd, mapType(t), {value(in->getOperand(0)), value(in->getOperand(1))});
	case Instruction::FSub: return fop(spv::OpFSub, mapType(t), {value(in->getOperand(0)), value(in->getOperand(1))});
	case Instruction::FMul: return fop(spv::OpFMul, mapType(t), {value(in->getOperand(0)), value(in->getOperand(1))});
	case Instruction::FDiv: {
		Id x = value(in->getOperand(0)), y = value(in->getOperand(1)), ty = mapType(t);
		if (!precise || !t->getScalarType()->isFloatTy())
			return fop(spv::OpFDiv, ty, {x, y});
		// correctly rounded for every divisor: a GPU's division may go through a reciprocal that underflows for
		// |y| > 2^126 (seen on NVIDIA: 1e30 / 2^127 gave 0); scale both by 1/4 there (03 §9.2, 03-T1-18)
		Type *st = t->getScalarType();
		auto fc = [&](float v) {
			Id c = b.cFloatBits(mapType(st), APFloat(v).bitcastToAPInt().getZExtValue());
			if (auto *vt = dyn_cast<FixedVectorType>(t)) return b.cComposite(ty, std::vector<Id>(vt->getNumElements(), c));
			return c;
		};
		Id big = b.op(spv::OpFOrdGreaterThan, mapType(CmpInst::makeCmpResultType(t)),
		              {b.op(spv::OpExtInst, ty, {b.glsl450(), 4 /* FAbs */, y}), fc(8.5070592e37f /* 2^126 */)});
		Id xs = fop(spv::OpFMul, ty, {x, fc(0.25f)}), ys = fop(spv::OpFMul, ty, {y, fc(0.25f)});
		Id q = fop(spv::OpFDiv, ty, {b.op(spv::OpSelect, ty, {big, xs, x}), b.op(spv::OpSelect, ty, {big, ys, y})});
		// 0/0 is NaN (03-T1-22); lavapipe folded it to 0
		Id bt = mapType(CmpInst::makeCmpResultType(t));
		Id zz = b.op(spv::OpLogicalAnd, bt, {b.op(spv::OpFOrdEqual, bt, {x, fc(0.0f)}), b.op(spv::OpFOrdEqual, bt, {y, fc(0.0f)})});
		return b.op(spv::OpSelect, ty, {zz, fc(__builtin_nanf("")), q});
	}
	case Instruction::FRem: return b.op(spv::OpFRem, mapType(t), {value(in->getOperand(0)), value(in->getOperand(1))});
	case Instruction::FNeg: return b.op(spv::OpFNegate, mapType(t), {value(in->getOperand(0))});
	case Instruction::ICmp: {
		auto *c = cast<ICmpInst>(in);
		Type *ot = c->getOperand(0)->getType();
		Id x = value(c->getOperand(0)), y = value(c->getOperand(1));
		if (isBoolish(ot)) {
			if (c->getPredicate() == CmpInst::ICMP_EQ) return b.op(spv::OpLogicalEqual, mapType(t), {x, y});
			if (c->getPredicate() == CmpInst::ICMP_NE) return b.op(spv::OpLogicalNotEqual, mapType(t), {x, y});
			Type *i32 = Type::getInt32Ty(in->getContext());
			if (auto *vt = dyn_cast<FixedVectorType>(ot))
				i32 = FixedVectorType::get(i32, vt->getNumElements());
			x = boolToInt(x, i32);
			y = boolToInt(y, i32);
			// i1 as signed is 0 / -1
			if (c->isSigned())
				std::swap(x, y);
			CmpInst::Predicate p = c->isSigned() ? ICmpInst::getUnsignedPredicate(c->getPredicate()) : c->getPredicate();
			return b.op(icmpOp(p), mapType(t), {x, y});
		}
		if (isOdd(ot) && c->isSigned()) {
			x = sextOdd(x, ot);
			y = sextOdd(y, ot);
		}
		return b.op(icmpOp(c->getPredicate()), mapType(t), {x, y});
	}
	case Instruction::FCmp: {
		auto *c = cast<FCmpInst>(in);
		Id x = value(c->getOperand(0)), y = value(c->getOperand(1)), ty = mapType(t);
		switch (c->getPredicate()) {
		case CmpInst::FCMP_TRUE: return t->isVectorTy() ? b.cComposite(ty, std::vector<Id>(cast<FixedVectorType>(t)->getNumElements(), b.cBool(true))) : b.cBool(true);
		case CmpInst::FCMP_FALSE: return b.cNull(ty);
		case CmpInst::FCMP_ORD:
			return b.op(spv::OpLogicalNot, ty, {b.op(spv::OpLogicalOr, ty, {b.op(spv::OpIsNan, ty, {x}), b.op(spv::OpIsNan, ty, {y})})});
		case CmpInst::FCMP_UNO:
			return b.op(spv::OpLogicalOr, ty, {b.op(spv::OpIsNan, ty, {x}), b.op(spv::OpIsNan, ty, {y})});
		default: return b.op(fcmpOp(c->getPredicate()), ty, {x, y});
		}
	}
	case Instruction::Select: {
		Id c = value(in->getOperand(0)), x = value(in->getOperand(1)), y = value(in->getOperand(2));
		Type *ct = in->getOperand(0)->getType();
		Id ty = mapType(t);
		if (!ct->isVectorTy() && (t->isVectorTy() || t->isStructTy() || t->isArrayTy())) {
			if (t->isVectorTy()) {
				unsigned n = cast<FixedVectorType>(t)->getNumElements();
				std::vector<uint32_t> cs(n, c);
				c = b.op(spv::OpCompositeConstruct, b.tVec(tBool, n), cs);
			}
		}
		return b.op(spv::OpSelect, ty, {c, x, y});
	}
	case Instruction::Trunc: case Instruction::ZExt: case Instruction::SExt: case Instruction::FPTrunc:
	case Instruction::FPExt: case Instruction::FPToUI: case Instruction::FPToSI: case Instruction::UIToFP:
	case Instruction::SIToFP: case Instruction::BitCast: case Instruction::PtrToInt: case Instruction::IntToPtr:
	case Instruction::AddrSpaceCast:
		return castInst(llvm::cast<CastInst>(in), value(in->getOperand(0)));
	case Instruction::GetElementPtr:
		return gep(llvm::cast<GEPOperator>(in));
	case Instruction::Alloca:
		return b.cU32(allocaOff.at(llvm::cast<AllocaInst>(in)));
	case Instruction::Load: {
		auto *l = llvm::cast<LoadInst>(in);
		if (l->isAtomic())
			throw Unsupported("LLVM atomic load (use air.atomic)");
		unsigned as = l->getPointerAddressSpace();
		Id addr = value(l->getPointerOperand());
		curSlot = wide(as) ? slotOf(l->getPointerOperand()) : -1;
		Id r = load(t, as, addr, l->getAlign().value());
		curSlot = -1;
		return r;
	}
	case Instruction::Store: {
		auto *s = llvm::cast<StoreInst>(in);
		if (s->isAtomic())
			throw Unsupported("LLVM atomic store (use air.atomic)");
		unsigned as = s->getPointerAddressSpace();
		Id addr = value(s->getPointerOperand()), v = value(s->getValueOperand());
		Type *vt = s->getValueOperand()->getType();
		uint64_t al = s->getAlign().value();
		int slot = wide(as) ? slotOf(s->getPointerOperand()) : -1;
		struct SlotScope { int &c; SlotScope(int &x, int v) : c(x) { c = v; } ~SlotScope() { c = -1; } } scope(curSlot, slot);
		if (as == 0) // thread memory is private: no grid guard needed
			store(vt, as, addr, v, al);
		else
			guarded([&] { store(vt, as, addr, v, al); });
		return 0;
	}
	case Instruction::ExtractElement: {
		Id v = value(in->getOperand(0));
		if (auto *ci = dyn_cast<ConstantInt>(in->getOperand(1)))
			return b.op(spv::OpCompositeExtract, mapType(t), {v, (uint32_t)ci->getZExtValue()});
		return b.op(spv::OpVectorExtractDynamic, mapType(t), {v, laneIndex(in->getOperand(1))});
	}
	case Instruction::InsertElement: {
		Id v = value(in->getOperand(0)), e = value(in->getOperand(1));
		if (auto *ci = dyn_cast<ConstantInt>(in->getOperand(2)))
			return b.op(spv::OpCompositeInsert, mapType(t), {e, v, (uint32_t)ci->getZExtValue()});
		return b.op(spv::OpVectorInsertDynamic, mapType(t), {v, e, laneIndex(in->getOperand(2))});
	}
	case Instruction::ShuffleVector: {
		auto *sv = llvm::cast<ShuffleVectorInst>(in);
		Id x = value(sv->getOperand(0)), y = value(sv->getOperand(1));
		std::vector<uint32_t> ops{x, y};
		for (int m : sv->getShuffleMask())
			ops.push_back(m < 0 ? 0xffffffffu : (uint32_t)m);
		if (!t->isVectorTy()) // a 1-element result is not a SPIR-V vector
			throw Unsupported("shuffle to a single element");
		return b.op(spv::OpVectorShuffle, mapType(t), ops);
	}
	case Instruction::ExtractValue: {
		auto *ev = llvm::cast<ExtractValueInst>(in);
		std::vector<uint32_t> ops{value(ev->getAggregateOperand())};
		for (unsigned i : ev->indices())
			ops.push_back(i);
		return b.op(spv::OpCompositeExtract, mapType(t), ops);
	}
	case Instruction::InsertValue: {
		auto *iv = llvm::cast<InsertValueInst>(in);
		std::vector<uint32_t> ops{value(iv->getInsertedValueOperand()), value(iv->getAggregateOperand())};
		for (unsigned i : iv->indices())
			ops.push_back(i);
		return b.op(spv::OpCompositeInsert, mapType(t), ops);
	}
	case Instruction::Freeze:
		return value(in->getOperand(0));
	case Instruction::Call:
		return call(llvm::cast<CallInst>(in));
	default:
		throw Unsupported(std::string("instruction ") + in->getOpcodeName());
	}
}

} // namespace air2spv
