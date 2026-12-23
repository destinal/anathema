// SPDX-License-Identifier: MIT
// stitch.cpp: the arguments of a [[stitchable]] function. The layout was read off Apple's compiler output for our own
// MSL (macOS 27.3, metalfe-32023.925):
//   !air.visible = !{!{ptr @fn, outputs, inputs, !{"air.stitching_info", RESULT | null, ARGUMENT...}}}
//   ARGUMENT = !{"air.stitching_argument", TYPE, "name"}      RESULT, TYPE = !{"air.stitching_type", DESCRIPTION, helpers...}
//   DESCRIPTION = !{"air.KIND_type", i32 size, i32 align, qualifiers | null, ...}: vector element, count; matrix element,
//   columns, rows; struct "name", !{!{"air.record_field", i32 offset, i32 align, type, "name", null}...}; pointer and
//   lvalue_reference target (its qualifiers hold !{"air.address_space", i32 n}); texture_* element, "access"
#include "internal.h"

namespace air2spv {
using namespace llvm;

static const MDNode *node(const MDNode *n, unsigned i) { return n && i < n->getNumOperands() ? dyn_cast_or_null<MDNode>(n->getOperand(i)) : nullptr; }
static std::string text(const MDNode *n, unsigned i) { return n && i < n->getNumOperands() && n->getOperand(i) && isa<MDString>(n->getOperand(i)) ? mdString(n->getOperand(i)) : ""; }
static uint32_t num(const MDNode *n, unsigned i)
{
	auto *c = n && i < n->getNumOperands() ? mdconst::dyn_extract_or_null<ConstantInt>(n->getOperand(i)) : nullptr;
	return c ? (uint32_t)c->getZExtValue() : 0;
}

static StitchType typeOf(const MDNode *d, int depth = 0)
{
	StitchType t;
	std::string k = text(d, 0);
	if (depth > 16 || k.rfind("air.", 0) != 0 || k.size() < 10 || k.compare(k.size() - 5, 5, "_type") != 0)
		return t;
	k = k.substr(4, k.size() - 9);
	t.size = num(d, 1);
	t.align = num(d, 2);
	if (const MDNode *q = node(d, 3))
		for (unsigned i = 0; i < q->getNumOperands(); i++)
			if (text(node(q, i), 0) == "air.address_space")
				t.addressSpace = num(node(q, i), 1);
	if (k == "vector" || k == "matrix") {
		StitchType e = typeOf(node(d, 4), depth + 1);
		t.kind = k == "vector" ? StitchType::Vector : StitchType::Matrix;
		t.name = e.name;
		t.rows = num(d, k == "vector" ? 5 : 6);
		if (k == "matrix") t.columns = num(d, 5);
	} else if (k == "struct") {
		t.kind = StitchType::Struct;
		t.name = text(d, 4);
		if (const MDNode *f = node(d, 5))
			for (unsigned i = 0; i < f->getNumOperands(); i++)
				if (text(node(f, i), 0) == "air.record_field")
					t.members.push_back({text(node(f, i), 4), num(node(f, i), 1), typeOf(node(node(f, i), 3), depth + 1)});
	} else if (k == "pointer" || k == "lvalue_reference") {
		t.kind = StitchType::Pointer;
		t.element.push_back(typeOf(node(d, 4), depth + 1));
		t.addressSpace = t.element[0].addressSpace;
	} else if (k.rfind("texture", 0) == 0 || k.rfind("depth", 0) == 0) {
		t.kind = StitchType::Texture;
		t.name = k;
		t.element.push_back(typeOf(node(d, 4), depth + 1));
		t.access = text(d, 5);
	} else if (k == "sampler") {
		t.kind = StitchType::Sampler;
	} else {
		t.kind = StitchType::Scalar;
		t.name = k;
	}
	return t;
}

bool stitchInfo(const void *bitcode, size_t size, const std::string &name, StitchInfo &info, std::string &error)
{
	info = {};
	try {
		LLVMContext ctx;
		auto m = loadModule(ctx, bitcode, size);
		NamedMDNode *list = m->getNamedMetadata("air.visible");
		for (MDNode *n : list ? std::vector<MDNode *>(list->op_begin(), list->op_end()) : std::vector<MDNode *>()) {
			auto *v = n->getNumOperands() ? dyn_cast_or_null<ValueAsMetadata>(n->getOperand(0)) : nullptr;
			if (!v || v->getValue()->getName() != name)
				continue;
			for (unsigned i = 1; i < n->getNumOperands(); i++) {
				const MDNode *s = node(n, i);
				if (text(s, 0) != "air.stitching_info")
					continue;
				info.stitchable = true;
				info.returnsVoid = !node(s, 1);
				if (!info.returnsVoid)
					info.result = typeOf(node(node(s, 1), 1));
				for (unsigned a = 2; a < s->getNumOperands(); a++)
					if (text(node(s, a), 0) == "air.stitching_argument")
						info.args.push_back({text(node(s, a), 2), typeOf(node(node(node(s, a), 1), 1))});
			}
			return true;
		}
		error = "'" + name + "' is not a visible function";
	} catch (const Unsupported &u) {
		error = u.what();
	}
	return false;
}

} // namespace air2spv
