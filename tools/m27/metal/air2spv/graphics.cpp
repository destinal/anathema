// SPDX-License-Identifier: MIT
// graphics.cpp: the vertex and fragment interfaces (spec 03 §14-16, 02 §7.2-7.3). Vertex inputs ([[attribute(n)]])
// become Input locations fed by Vulkan's vertex input; varyings are matched by key (the vertex function numbers its
// outputs, the fragment function takes the numbers from Options::link); [[color(n)]] outputs are Output location n.
// Every interface value is carried with 32-bit components (half and short widen) so no 16-bit I/O is needed.
#include "internal.h"
#include "abi.h"
#include <llvm/IR/Constants.h>

using namespace llvm;

namespace air2spv {

static int64_t mdNum(const Metadata *m)
{
	if (auto *c = dyn_cast<ConstantAsMetadata>(m))
		if (auto *ci = dyn_cast<ConstantInt>(c->getValue()))
			return ci->getSExtValue();
	throw Unsupported("malformed AIR metadata: expected an integer");
}

void Translator::parseOutputs(const MDNode *list)
{
	for (const MDOperand &o : list->operands()) {
		Output out;
		out.r = parseArgNode(cast<MDNode>(o.get()), 0);
		outputs.push_back(out);
	}
}

// the 32-bit-component interface type of an LLVM scalar or vector, and its description
Id Translator::ifaceType(Type *t, IfaceVar &iv)
{
	Type *s = t->getScalarType();
	iv.comps = isa<FixedVectorType>(t) ? cast<FixedVectorType>(t)->getNumElements() : 1;
	if (iv.comps > 4)
		throw Unsupported("interface value of " + std::to_string(iv.comps) + " components");
	Id comp;
	if (s->isFloatTy() || s->isHalfTy()) {
		iv.kind = 'f';
		comp = b.tFloat(32);
	} else if (s->isIntegerTy() && s->getIntegerBitWidth() <= 32) {
		iv.kind = 'u'; // signedness of the value is the shader's business; the bits are what Vulkan carries
		comp = tU32;
	} else
		throw Unsupported("interface value of type " + typeName(t));
	return iv.comps == 1 ? comp : b.tVec(comp, iv.comps);
}

Id Translator::toIface(Id v, Type *t, Id ifType)
{
	Type *s = t->getScalarType();
	if (s->isFloatTy() || (s->isIntegerTy(32)))
		return v;
	if (s->isHalfTy())
		return b.op(spv::OpFConvert, ifType, {v});
	if (s->isIntegerTy(1)) {
		auto *vt = dyn_cast<FixedVectorType>(t);
		Id one = b.cU32(1);
		if (vt) one = b.cComposite(ifType, std::vector<Id>(vt->getNumElements(), one));
		return b.op(spv::OpSelect, ifType, {v, one, b.cNull(ifType)});
	}
	return b.op(spv::OpUConvert, ifType, {v}); // narrow integers: zero-extended bits
}

Id Translator::fromIface(Id v, Type *t, Id ifType)
{
	if (t->getScalarType()->isIntegerTy(1)) return b.op(spv::OpINotEqual, mapType(t), {v, b.cNull(ifType)});
	Type *s = t->getScalarType();
	if (s->isFloatTy() || s->isIntegerTy(32))
		return v;
	if (s->isHalfTy())
		return b.op(spv::OpFConvert, mapType(t), {v});
	return b.op(spv::OpUConvert, mapType(t), {v});
}

// a value of `have` components into `want` components: extra lanes are dropped, missing ones read 0 (03 §14.4)
static Id resize(SpvBuilder &b, Id v, unsigned have, unsigned want, Id compType, Id wantType)
{
	if (have == want)
		return v;
	std::vector<uint32_t> parts;
	for (unsigned i = 0; i < want; i++)
		parts.push_back(i < have ? (have == 1 ? v : b.op(spv::OpCompositeExtract, compType, {v, i})) : b.cNull(compType));
	if (want == 1)
		return parts[0];
	return b.op(spv::OpCompositeConstruct, wantType, parts);
}

// a kernel's [[stage_in]] attribute. Vulkan has no fixed function for it, so the kernel reads the buffer itself: at the thread's x or
// y position, straight or through an index buffer, as MTLStageInputOutputDescriptor says
Id Translator::stageInArg(const ArgRole &r, Type *t, Id gpos)
{
	const uint32_t loc = (uint32_t)mdNum(r.keys.at("air.location_index")[0]);
	const Options::StageInAttr *at = nullptr;
	for (auto &x : opt.stageIn)
		if (x.location == loc) at = &x;
	if (!at && !opt.unlinked)
		throw Unsupported("stage-in attribute " + std::to_string(loc) + " is not in the pipeline's stageInputDescriptor");
	const Options::StageInAttr none;
	if (!at) at = &none;
	LLVMContext &c = F.getContext();
	Type *i32 = Type::getInt32Ty(c), *i16 = Type::getInt16Ty(c), *i8 = Type::getInt8Ty(c);
	Id tF = b.tFloat(32), tI32 = b.tInt(32, true);

	struct Fmt { Type *t; unsigned n; char kind; bool bgra; }; // kind: u, i raw integers; U, S normalized; f float; p 1010102
	auto fmt = [&](uint32_t f) -> Fmt {
		if (f >= 1 && f <= 12) return {i8, (f - 1) % 3 + 2, "uiUS"[(f - 1) / 3], false};
		if (f >= 13 && f <= 24) return {i16, (f - 13) % 3 + 2, "uiUS"[(f - 13) / 3], false};
		if (f >= 25 && f <= 27) return {Type::getHalfTy(c), f - 23, 'f', false};
		if (f >= 28 && f <= 31) return {Type::getFloatTy(c), f - 27, 'f', false};
		if (f >= 32 && f <= 35) return {i32, f - 31, 'i', false};
		if (f >= 36 && f <= 39) return {i32, f - 35, 'u', false};
		if (f == 40 || f == 41) return {i32, 4, f == 40 ? 's' : 'p', false};
		if (f == 42) return {i8, 4, 'U', true};
		if (f >= 45 && f <= 48) return {i8, 1, "uiUS"[f - 45], false};
		if (f >= 49 && f <= 52) return {i16, 1, "uiUS"[f - 49], false};
		if (f == 53) return {Type::getHalfTy(c), 1, 'f', false};
		if (!f && opt.unlinked) return {i32, 1, 'u', false};
		throw Unsupported("stage-in attribute format " + std::to_string(f));
	};
	const Fmt fm = fmt(at->format);

	auto base = [&](uint32_t slot) {
		if (slot >= ANA_MAX_BUFFERS) throw Unsupported("stage-in from buffer " + std::to_string(slot));
		Id a = argsU64(ANA_ARGS_OFF_ADDR + 8 * slot);
		if (opt.boundsChecks && !slotBaseLen.count(slot))
			slotBaseLen[slot] = {a, b.op(spv::OpUConvert, tU64, {argsU32(ANA_ARGS_OFF_LEN + 4 * slot)})};
		return slotBaseLen.count(slot) ? slotBaseLen[slot].first : a;
	};
	auto plus = [&](Id a, Id n32, uint32_t mul, uint32_t add) {
		return b.op(spv::OpIAdd, tU64, {a, b.op(spv::OpIAdd, tU64, {b.op(spv::OpIMul, tU64, {b.op(spv::OpUConvert, tU64, {n32}), b.cU64(mul)}), b.cU64(add)})});
	};
	Id n = b.cU32(0);
	if (at->step >= 5) { // ThreadPositionInGridX, Y, XIndexed, YIndexed; 0 is Constant
		n = b.op(spv::OpCompositeExtract, tU32, {gpos, (at->step - 5) & 1});
		if (at->step >= 7) {
			Type *it = at->index32 ? i32 : i16;
			curSlot = (int)at->indexBuffer;
			n = convertInt(load(it, 1, plus(base(at->indexBuffer), n, at->index32 ? 4 : 2, 0), at->index32 ? 4 : 2), it, i32, false);
			curSlot = -1;
		} else if (at->rate > 1)
			n = b.op(spv::OpUDiv, tU32, {n, b.cU32(at->rate)});
	} else if (at->step)
		throw Unsupported("stage-in step function " + std::to_string(at->step));
	Id addr = plus(base(at->buffer), n, at->stride, at->offset);

	auto *vt = dyn_cast<FixedVectorType>(t);
	Type *want = t->getScalarType();
	const unsigned lanes = vt ? vt->getNumElements() : 1, bytes = (unsigned)fm.t->getPrimitiveSizeInBits() / 8;
	const bool toFloat = want->isFloatingPointTy();
	Id packed = 0;
	curSlot = (int)at->buffer;
	if (fm.kind == 'p' || fm.kind == 's') packed = load(i32, 1, addr, 4);
	std::vector<uint32_t> out;
	for (unsigned k = 0; k < lanes; k++) {
		if (k >= fm.n) { // missing components: 0, 0, 0, 1
			Id one = k == 3 ? (toFloat ? b.cFloatBits(tF, 0x3f800000) : b.cU32(1)) : (toFloat ? b.cNull(tF) : b.cU32(0));
			out.push_back(toFloat ? (want->isFloatTy() ? one : b.op(spv::OpFConvert, mapType(want), {one})) : (want->isIntegerTy(32) ? one : convertInt(one, i32, want, false)));
			continue;
		}
		const unsigned src = fm.bgra && k < 3 ? 2 - k : k;
		Id f = 0, raw = 0; // the value as a 32-bit float, or as the integer it is
		if (packed) {
			const unsigned bits = k == 3 ? 2 : 10;
			const bool sgn = fm.kind == 's';
			Id e = b.op(sgn ? spv::OpBitFieldSExtract : spv::OpBitFieldUExtract, sgn ? tI32 : tU32, {sgn ? b.op(spv::OpBitcast, tI32, {packed}) : packed, b.cU32(10 * k), b.cU32(bits)});
			raw = sgn ? b.op(spv::OpBitcast, tU32, {e}) : e;
			f = b.op(spv::OpFDiv, tF, {b.op(sgn ? spv::OpConvertSToF : spv::OpConvertUToF, tF, {e}), b.op(spv::OpConvertUToF, tF, {b.cU32((1u << (bits - sgn)) - 1)})});
			if (sgn) f = b.op(spv::OpExtInst, tF, {b.glsl450(), 40 /* FMax */, f, b.cFloatBits(tF, 0xbf800000)});
		} else {
			Id v = load(fm.t, 1, b.op(spv::OpIAdd, tU64, {addr, b.cU64(src * bytes)}), std::min(4u, bytes));
			if (fm.kind == 'f') f = fm.t->isHalfTy() ? b.op(spv::OpFConvert, tF, {v}) : v;
			else {
				const bool sgn = fm.kind == 'i' || fm.kind == 'S';
				raw = bytes == 4 ? v : convertInt(v, fm.t, i32, sgn);
				f = sgn ? b.op(spv::OpConvertSToF, tF, {b.op(spv::OpBitcast, tI32, {raw})}) : b.op(spv::OpConvertUToF, tF, {raw});
				if (fm.kind == 'U' || fm.kind == 'S')
					f = b.op(spv::OpFDiv, tF, {f, b.op(spv::OpConvertUToF, tF, {b.cU32((1u << (8 * bytes - (fm.kind == 'S'))) - 1)})});
				if (fm.kind == 'S') f = b.op(spv::OpExtInst, tF, {b.glsl450(), 40 /* FMax */, f, b.cFloatBits(tF, 0xbf800000)});
			}
		}
		if (toFloat) out.push_back(want->isFloatTy() ? f : b.op(spv::OpFConvert, mapType(want), {f}));
		else if (!raw) throw Unsupported("stage-in attribute " + std::to_string(loc) + ": a float format for an integer");
		else out.push_back(want->isIntegerTy(32) ? raw : convertInt(raw, i32, want, false));
	}
	curSlot = -1;
	return vt ? b.op(spv::OpCompositeConstruct, mapType(t), out) : out[0];
}

void Translator::emitStageInputs()
{
	auto builtinIn = [&](spv::BuiltIn bi, Id type) {
		Id v = b.variable(b.tPtr(spv::StorageClassInput, type), spv::StorageClassInput);
		b.decorate(v, spv::DecorationBuiltIn, {(uint32_t)bi});
		interface.push_back(v);
		return b.op(spv::OpLoad, type, {v});
	};
	Id tI32 = b.tInt(32, true);
	for (unsigned i = 0; i < F.arg_size(); i++) {
		Argument *a = F.getArg(i);
		const ArgRole &r = roles[i];
		Type *t = a->getType();
		Id v = 0;
		if (r.role == "air.buffer" || r.role == "air.indirect_buffer") {
			unsigned as = r.has("air.address_space") ? (unsigned)mdNum(r.keys.at("air.address_space")[0]) : cast<PointerType>(t)->getAddressSpace();
			if (as == 3)
				throw Unsupported("threadgroup memory in a " + std::string(stage == Stage::Vertex ? "vertex" : "fragment") + " function");
			uint32_t slot = (uint32_t)mdNum(r.keys.at("air.location_index")[0]);
			v = argsU64(ANA_ARGS_OFF_ADDR + 8 * slot);
			if (opt.boundsChecks)
				slotBaseLen[slot] = {v, b.op(spv::OpUConvert, tU64, {argsU32(ANA_ARGS_OFF_LEN + 4 * slot)})};
		} else if (stage == Stage::Vertex && (r.role == "air.vertex_id" || r.role == "air.instance_id" ||
		                                      r.role == "air.base_vertex" || r.role == "air.base_instance")) {
			// all include the draw's bases as in Metal (03 §14.3)
			spv::BuiltIn bi = r.role == "air.vertex_id" ? spv::BuiltInVertexIndex : r.role == "air.instance_id" ? spv::BuiltInInstanceIndex
			                : r.role == "air.base_vertex" ? spv::BuiltInBaseVertex : spv::BuiltInBaseInstance;
			if (bi == spv::BuiltInBaseVertex || bi == spv::BuiltInBaseInstance)
				b.capability(spv::CapabilityDrawParameters);
			Id u = b.op(spv::OpBitcast, tU32, {builtinIn(bi, tI32)});
			v = fitScalarBuiltin(u, t);
		} else if (stage == Stage::Vertex && r.role == "air.vertex_input") {
			IfaceVar iv;
			iv.location = (uint32_t)mdNum(r.keys.at("air.location_index")[0]);
			Id it = ifaceType(t, iv);
			info.vertexInputs.push_back(iv);
			Id var = b.variable(b.tPtr(spv::StorageClassInput, it), spv::StorageClassInput);
			b.decorate(var, spv::DecorationLocation, {iv.location});
			b.name(var, a->getName().str());
			interface.push_back(var);
			v = fromIface(b.op(spv::OpLoad, it, {var}), t, it);
		} else if (stage == Stage::Fragment && r.role == "air.position") {
			Id fc = builtinIn(spv::BuiltInFragCoord, b.tVec(b.tFloat(32), 4));
			v = t->getScalarType()->isHalfTy() ? b.op(spv::OpFConvert, mapType(t), {fc}) : fc;
		} else if (stage == Stage::Fragment && r.role == "air.front_facing") {
			Id ff = builtinIn(spv::BuiltInFrontFacing, tBool);
			v = t->isIntegerTy(1) ? ff : boolToInt(ff, t);
		} else if (stage == Stage::Fragment && r.role == "air.point_coord") {
			v = builtinIn(spv::BuiltInPointCoord, b.tVec(b.tFloat(32), 2));
		} else if (stage == Stage::Fragment && r.role == "air.sample_id") {
			b.capability(spv::CapabilitySampleRateShading);
			v = fitScalarBuiltin(b.op(spv::OpBitcast, tU32, {builtinIn(spv::BuiltInSampleId, tI32)}), t);
		} else if (stage == Stage::Fragment && (r.role == "air.sample_mask_in" || r.role == "air.sample_mask")) {
			Id arr = b.tArray(tI32, b.cU32(1));
			Id m = builtinIn(spv::BuiltInSampleMask, arr);
			v = fitScalarBuiltin(b.op(spv::OpBitcast, tU32, {b.op(spv::OpCompositeExtract, tI32, {m, 0})}), t);
		} else if (stage == Stage::Fragment && (r.role == "air.primitive_id" || r.role == "air.render_target_array_index" || r.role == "air.viewport_array_index")) {
			bool prim = r.role == "air.primitive_id", layer = r.role == "air.render_target_array_index";
			if (!(prim ? opt.geometry : layer ? opt.layerOutput : opt.viewportOutput))
				throw Unsupported("fragment function argument role '" + r.role + "' on this device");
			b.capability(prim ? spv::CapabilityGeometry : layer ? spv::CapabilityShaderLayer : spv::CapabilityShaderViewportIndex);
			Id var = b.variable(b.tPtr(spv::StorageClassInput, tI32), spv::StorageClassInput);
			b.decorate(var, spv::DecorationBuiltIn, {(uint32_t)(prim ? spv::BuiltInPrimitiveId : layer ? spv::BuiltInLayer : spv::BuiltInViewportIndex)});
			b.decorate(var, spv::DecorationFlat);
			interface.push_back(var);
			v = fitScalarBuiltin(b.op(spv::OpBitcast, tU32, {b.op(spv::OpLoad, tI32, {var})}), t);
		} else if (stage == Stage::Fragment && r.role == "air.barycentric_coord") {
			if (!opt.barycentric)
				throw Unsupported("fragment function argument role '" + r.role + "' on this device");
			b.capability(spv::CapabilityFragmentBarycentricKHR);
			b.extension("SPV_KHR_fragment_shader_barycentric");
			Id f3 = b.tVec(b.tFloat(32), 3);
			Id var = b.variable(b.tPtr(spv::StorageClassInput, f3), spv::StorageClassInput);
			b.decorate(var, spv::DecorationBuiltIn, {(uint32_t)(r.has("air.no_perspective") ? spv::BuiltInBaryCoordNoPerspKHR : spv::BuiltInBaryCoordKHR)});
			if (r.has("air.centroid"))
				b.decorate(var, spv::DecorationCentroid);
			if (r.has("air.sample")) {
				b.capability(spv::CapabilitySampleRateShading);
				b.decorate(var, spv::DecorationSample);
			}
			interface.push_back(var);
			auto *vt = dyn_cast<FixedVectorType>(t);
			unsigned want = vt ? vt->getNumElements() : 1; // float2: the first two
			v = resize(b, b.op(spv::OpLoad, f3, {var}), 3, want, b.tFloat(32), want == 1 ? b.tFloat(32) : b.tVec(b.tFloat(32), want));
			if (t->getScalarType()->isHalfTy()) v = b.op(spv::OpFConvert, mapType(t), {v});
		} else if (stage == Stage::Fragment && (r.role == "air.thread_index_in_simdgroup" || r.role == "air.threads_per_simdgroup")) {
			// the device's own subgroup, whatever its size: a fragment function cannot know 32 (Metal promises none here)
			if (!opt.fragmentSubgroups)
				throw Unsupported("fragment function argument role '" + r.role + "' on this device");
			b.capability(spv::CapabilityGroupNonUniform);
			Id var = b.variable(b.tPtr(spv::StorageClassInput, tU32), spv::StorageClassInput);
			b.decorate(var, spv::DecorationBuiltIn, {(uint32_t)(r.role == "air.threads_per_simdgroup" ? spv::BuiltInSubgroupSize : spv::BuiltInSubgroupLocalInvocationId)});
			b.decorate(var, spv::DecorationFlat);
			interface.push_back(var);
			v = fitScalarBuiltin(b.op(spv::OpLoad, tU32, {var}), t);
		} else if (r.role == "air.amplification_id") {
			v = fitScalarBuiltin(b.cU32(0), t);
		} else if (r.role == "air.amplification_count") {
			v = fitScalarBuiltin(b.cU32(1), t);
		} else if (stage == Stage::Fragment && r.role == "air.fragment_input") {
			IfaceVar mine;
			Id myType = ifaceType(t, mine);
			mine.key = mdString(r.keys.at("@")[0]);
			const IfaceVar *src = nullptr;
			for (auto &l : opt.link)
				if (l.key == mine.key)
					src = &l;
			if (!src && opt.unlinked) {
				mine.location = (uint32_t)info.varyings.size();
				src = &mine;
			}
			if (!src)
				throw Unsupported("link: fragment input '" + mine.key + "' (" + (r.has("air.arg_name") ? mdString(r.keys.at("air.arg_name")[0]) : "") +
				                  ") has no matching vertex output");
			if (src->kind != mine.kind)
				throw Unsupported("link: fragment input '" + mine.key + "' does not match the vertex output's type");
			mine.location = src->location;
			info.varyings.push_back(mine);
			Id comp = mine.kind == 'f' ? b.tFloat(32) : tU32;
			Id srcType = src->comps == 1 ? comp : b.tVec(comp, src->comps);
			Id var = b.variable(b.tPtr(spv::StorageClassInput, srcType), spv::StorageClassInput);
			b.decorate(var, spv::DecorationLocation, {src->location});
			b.name(var, a->getName().str());
			if (mine.kind != 'f' || r.has("air.flat"))
				b.decorate(var, spv::DecorationFlat);
			else {
				if (r.has("air.no_perspective"))
					b.decorate(var, spv::DecorationNoPerspective);
				if (r.has("air.centroid"))
					b.decorate(var, spv::DecorationCentroid);
				if (r.has("air.sample")) {
					b.capability(spv::CapabilitySampleRateShading);
					b.decorate(var, spv::DecorationSample);
				}
			}
			interface.push_back(var);
			Id raw = resize(b, b.op(spv::OpLoad, srcType, {var}), src->comps, mine.comps, comp, myType);
			v = fromIface(raw, t, myType);
		} else if (stage == Stage::Fragment && r.role == "air.render_target") {
			// framebuffer fetch: [[color(n)]] read by the fragment function (programmable blending). An input attachment
			// (set 1, binding n, InputAttachmentIndex n) the runtime binds to the pass's colour attachment n, read with
			// dynamic rendering local read (VK_KHR_dynamic_rendering_local_read)
			uint32_t loc = (uint32_t)mdNum(r.keys.at("@")[0]);
			if (loc >= 8)
				throw Unsupported("framebuffer fetch of [[color(" + std::to_string(loc) + ")]]");
			IfaceVar iv;
			Id ift = ifaceType(t, iv);
			Id comp = iv.kind == 'f' ? b.tFloat(32) : tU32;
			Id img = b.tImage(comp, spv::DimSubpassData, 0, false, false, 2);
			Id var = b.variable(b.tPtr(spv::StorageClassUniformConstant, img), spv::StorageClassUniformConstant);
			b.decorate(var, spv::DecorationDescriptorSet, {1});
			b.decorate(var, spv::DecorationBinding, {loc});
			b.decorate(var, spv::DecorationInputAttachmentIndex, {loc});
			b.capability(spv::CapabilityInputAttachment);
			interface.push_back(var);
			info.fetchedTargets |= 1u << loc;
			Id px = b.op(spv::OpImageRead, b.tVec(comp, 4), {b.op(spv::OpLoad, img, {var}), b.cComposite(b.tVec(b.tInt(32, true), 2), {b.cInt(b.tInt(32, true), 0), b.cInt(b.tInt(32, true), 0)})});
			Id raw = px;
			if (iv.comps == 1)
				raw = b.op(spv::OpCompositeExtract, comp, {px, 0});
			else if (iv.comps < 4) {
				std::vector<uint32_t> sh{px, px};
				for (unsigned k = 0; k < iv.comps; k++) sh.push_back(k);
				raw = b.op(spv::OpVectorShuffle, ift, sh);
			}
			v = fromIface(raw, t, ift);
		} else if (!(v = resourceArg(r, t, a)))
			throw Unsupported(std::string(stage == Stage::Vertex ? "vertex" : "fragment") + " function argument role '" + r.role + "'");
		vals[a] = v;
	}

	// outputs: one variable per output node (03 §14.4, §16.2)
	Type *rt = F.getReturnType();
	auto *st = dyn_cast<StructType>(rt);
	unsigned n = rt->isVoidTy() ? 0 : st ? st->getNumElements() : 1;
	if (n != outputs.size())
		throw Unsupported("malformed AIR: output nodes do not match the return value");
	info.returnsVoid = n == 0;
	uint32_t nextLoc = 0;
	for (unsigned k = 0; k < n; k++) {
		Output &o = outputs[k];
		o.t = st ? st->getElementType(k) : rt;
		const std::string &role = o.r.role;
		auto builtinOut = [&](spv::BuiltIn bi, Id type) {
			o.var = b.variable(b.tPtr(spv::StorageClassOutput, type), spv::StorageClassOutput);
			o.varType = type;
			b.decorate(o.var, spv::DecorationBuiltIn, {(uint32_t)bi});
			interface.push_back(o.var);
		};
		if (stage == Stage::Vertex && role == "air.position") {
			builtinOut(spv::BuiltInPosition, b.tVec(b.tFloat(32), 4));
			if (o.r.has("air.invariant"))
				b.decorate(o.var, spv::DecorationInvariant);
		} else if (stage == Stage::Vertex && role == "air.point_size") {
			builtinOut(spv::BuiltInPointSize, b.tFloat(32));
			info.writesPointSize = true;
		} else if (stage == Stage::Vertex && (role == "air.render_target_array_index" || role == "air.viewport_array_index")) {
			bool layer = role == "air.render_target_array_index";
			if (!(layer ? opt.layerOutput : opt.viewportOutput))
				throw Unsupported("vertex output '" + role + "' on this device");
			b.capability(layer ? spv::CapabilityShaderLayer : spv::CapabilityShaderViewportIndex);
			builtinOut(layer ? spv::BuiltInLayer : spv::BuiltInViewportIndex, tI32);
		} else if (stage == Stage::Vertex && role == "air.clip_distance") {
			if (!opt.clipDistance)
				throw Unsupported("vertex output 'air.clip_distance' on this device");
			b.capability(spv::CapabilityClipDistance);
			auto *at = dyn_cast<ArrayType>(o.t);
			builtinOut(spv::BuiltInClipDistance, b.tArray(b.tFloat(32), b.cU32(at ? (uint32_t)at->getNumElements() : 1)));
		} else if (stage == Stage::Vertex && role == "air.vertex_output") {
			IfaceVar iv;
			iv.key = mdString(o.r.keys.at("@")[0]);
			Id it = ifaceType(o.t, iv);
			iv.location = nextLoc++;
			info.varyings.push_back(iv);
			o.var = b.variable(b.tPtr(spv::StorageClassOutput, it), spv::StorageClassOutput);
			o.varType = it;
			b.decorate(o.var, spv::DecorationLocation, {iv.location});
			if (iv.kind != 'f')
				b.decorate(o.var, spv::DecorationFlat); // not required on outputs, harmless
			interface.push_back(o.var);
		} else if (stage == Stage::Fragment && role == "air.render_target") {
			IfaceVar iv;
			iv.location = (uint32_t)mdNum(o.r.keys.at("@")[0]);
			iv.index = o.r.keys.at("@").size() > 1 ? (uint32_t)mdNum(o.r.keys.at("@")[1]) : 0;
			ifaceType(o.t, iv);
			if (o.t->getScalarType()->isIntegerTy() && o.t->getScalarType()->getIntegerBitWidth() < 32)
				iv.kind = 'u';
			// declared with four components: missing ones are written as (0, 0, 0, 1) (03 §16.2)
			unsigned comps = iv.comps;
			iv.comps = 4;
			info.renderTargets.push_back(iv);
			iv.comps = comps;
			Id comp = iv.kind == 'f' ? b.tFloat(32) : tU32;
			o.varType = b.tVec(comp, 4);
			o.var = b.variable(b.tPtr(spv::StorageClassOutput, o.varType), spv::StorageClassOutput);
			b.decorate(o.var, spv::DecorationLocation, {iv.location});
			if (iv.index) {
				b.decorate(o.var, spv::DecorationIndex, {iv.index});
			}
			interface.push_back(o.var);
		} else if (stage == Stage::Fragment && role == "air.depth") {
			builtinOut(spv::BuiltInFragDepth, b.tFloat(32));
			info.writesDepth = true;
		} else if (stage == Stage::Fragment && role == "air.stencil") {
			if (!opt.stencilExport)
				throw Unsupported("fragment output 'air.stencil' on this device");
			b.capability(spv::CapabilityStencilExportEXT);
			b.extension("SPV_EXT_shader_stencil_export");
			builtinOut(spv::BuiltInFragStencilRefEXT, tI32);
			info.writesStencil = true;
		} else if (stage == Stage::Fragment && role == "air.sample_mask") {
			builtinOut(spv::BuiltInSampleMask, b.tArray(tI32, b.cU32(1)));
		} else
			throw Unsupported(std::string(stage == Stage::Vertex ? "vertex" : "fragment") + " output '" + role + "'");
	}
}

void Translator::emitReturn(Value *rv)
{
	if (!rv) {
		if (!outputs.empty())
			throw Unsupported("malformed AIR: no return value for the outputs");
		return;
	}
	Id whole = value(rv);
	bool isStruct = rv->getType()->isStructTy();
	Id tI32 = b.tInt(32, true);
	for (unsigned k = 0; k < outputs.size(); k++) {
		Output &o = outputs[k];
		Id v = isStruct ? b.op(spv::OpCompositeExtract, mapType(o.t), {whole, k}) : whole;
		const std::string &role = o.r.role;
		Id outV;
		if (role == "air.position" || role == "air.point_size" || role == "air.depth") {
			outV = o.t->getScalarType()->isHalfTy() ? b.op(spv::OpFConvert, o.varType, {v}) : v;
		} else if (role == "air.stencil" || role == "air.render_target_array_index" || role == "air.viewport_array_index") {
			outV = b.op(spv::OpBitcast, tI32, {convertInt(v, o.t, Type::getInt32Ty(F.getContext()), false)});
		} else if (role == "air.clip_distance") {
			std::vector<uint32_t> parts{v};
			if (auto *at = dyn_cast<ArrayType>(o.t)) {
				parts.clear();
				for (unsigned i = 0; i < at->getNumElements(); i++)
					parts.push_back(b.op(spv::OpCompositeExtract, b.tFloat(32), {v, i}));
			}
			outV = b.op(spv::OpCompositeConstruct, o.varType, parts);
		} else if (role == "air.sample_mask") {
			outV = b.op(spv::OpCompositeConstruct, o.varType, {b.op(spv::OpBitcast, tI32, {convertInt(v, o.t, Type::getInt32Ty(F.getContext()), false)})});
		} else if (role == "air.render_target") {
			IfaceVar iv;
			Id it = ifaceType(o.t, iv);
			Id w = toIface(v, o.t, it);
			Id comp = iv.kind == 'f' ? b.tFloat(32) : tU32;
			std::vector<uint32_t> parts;
			for (unsigned i = 0; i < 4; i++)
				parts.push_back(i < iv.comps ? (iv.comps == 1 ? w : b.op(spv::OpCompositeExtract, comp, {w, i}))
				                             : (i == 3 ? (iv.kind == 'f' ? b.cFloatBits(comp, 0x3f800000) : b.cInt(comp, 1)) : b.cNull(comp)));
			// targets stored without their alpha channel's own place (A8Unorm kept as R8): alpha into every channel
			uint32_t loc = (uint32_t)mdNum(o.r.keys.at("@")[0]);
			if (loc < 32 && (opt.alphaTargets >> loc & 1))
				parts = {parts[3], parts[3], parts[3], parts[3]};
			outV = b.op(spv::OpCompositeConstruct, o.varType, parts);
		} else
			outV = toIface(v, o.t, o.varType);
		b.opNoResult(spv::OpStore, {o.var, outV});
	}
}

void Translator::stageModes()
{
	if (stage == Stage::Fragment) {
		b.executionMode(fnId, spv::ExecutionModeOriginUpperLeft);
		if (earlyTests)
			b.executionMode(fnId, spv::ExecutionModeEarlyFragmentTests);
		for (auto &o : outputs)
			if (o.r.role == "air.stencil")
				b.executionMode(fnId, spv::ExecutionModeStencilRefReplacingEXT);
			else if (o.r.role == "air.depth") {
				b.executionMode(fnId, spv::ExecutionModeDepthReplacing);
				if (o.r.has("air.depth_qualifier")) {
					std::string q = mdString(o.r.keys.at("air.depth_qualifier")[0]);
					if (q == "air.greater")
						b.executionMode(fnId, spv::ExecutionModeDepthGreater);
					else if (q == "air.less")
						b.executionMode(fnId, spv::ExecutionModeDepthLess);
				}
			}
	}
}

} // namespace air2spv
