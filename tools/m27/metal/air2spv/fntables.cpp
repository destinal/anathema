// SPDX-License-Identifier: MIT
// fntables.cpp: visible function tables. Vulkan has no function pointers, but a pipeline names every function a table may
// hold (MTLLinkedFunctions), so a call through a table becomes a switch over those of the right type, all inlined later.
// A table is a buffer (runtime/fntable.mm): the number of entries in its first word, then from ANA_FNTABLE_ENTRIES on one
// 64-bit entry each, the function's position in the pipeline's list plus one (0: none; calling it gives zero).
#include "internal.h"
#include "abi.h"
#include <llvm/IR/Constants.h>
#include <llvm/IR/IRBuilder.h>
#include <llvm/IR/InstIterator.h>
#include <llvm/IR/Instructions.h>
#include <llvm/IR/Module.h>
#include <llvm/Linker/Linker.h>
#include <llvm/Transforms/Utils/BasicBlockUtils.h>

using namespace llvm;

namespace air2spv {

std::unique_ptr<Module> loadModule(LLVMContext &ctx, const void *bitcode, size_t size); // translate.cpp

static const char *const kMark = "ana-function-pointers";

void markFunctionPointers(CallInst *c)
{
	c->getFunction()->addFnAttr(kMark);
}

bool usesFunctionPointers(const Function &entry)
{
	std::vector<const Function *> seen = {&entry};
	for (size_t i = 0; i < seen.size(); i++) {
		if (seen[i]->hasFnAttribute(kMark)) return true;
		for (const Instruction &in : instructions(*seen[i]))
			if (auto *c = dyn_cast<CallInst>(&in))
				if (auto *g = dyn_cast<Function>(c->getCalledOperand()->stripPointerCasts()); g && !is_contained(seen, g)) seen.push_back(g);
	}
	return false;
}

void lowerFunctionTables(LLVMContext &ctx, Module &m, const std::vector<Options::Linked> &linked)
{
	std::vector<CallInst *> gets, others;
	for (Function &f : m)
		for (Instruction &in : instructions(f))
			if (auto *c = dyn_cast<CallInst>(&in))
				if (Function *g = c->getCalledFunction()) {
					if (g->getName().starts_with("air.get_function_pointer_visible_function_table")) gets.push_back(c);
					else if (g->getName().starts_with("air.get_size_visible_function_table") || g->getName().starts_with("air.is_null_visible_function_table")) others.push_back(c);
				}
	Type *i64 = Type::getInt64Ty(ctx), *i32 = Type::getInt32Ty(ctx), *i8 = Type::getInt8Ty(ctx);
	for (CallInst *c : others) {
		markFunctionPointers(c);
		IRBuilder<> ib(c);
		Value *t = c->getArgOperand(0);
		if (c->getType()->isIntegerTy(1)) { // is_null: address 0 in an argument buffer, which must not be read, or a buffer without entries (nothing bound)
			Value *some = ib.CreateICmpNE(ib.CreatePtrToInt(t, i64), ib.getInt64(0));
			BasicBlock *before = c->getParent();
			Instruction *then = SplitBlockAndInsertIfThen(some, c, false);
			Value *none = new ICmpInst(then, ICmpInst::ICMP_EQ, new LoadInst(i32, t, "", false, Align(4), then), ib.getInt32(0));
			PHINode *phi = PHINode::Create(c->getType(), 2, "", c->getIterator());
			phi->addIncoming(ib.getTrue(), before);
			phi->addIncoming(none, then->getParent());
			c->replaceAllUsesWith(phi);
		} else
			c->replaceAllUsesWith(ib.CreateZExtOrTrunc(ib.CreateAlignedLoad(i32, t, Align(4)), c->getType()));
		c->eraseFromParent();
	}
	// Functions as values: a pointer to one is its position in the pipeline's list plus one, or, for a function of the module
	// itself whose address is taken, a number behind those. So pointers can be stored, chosen and handed on like any number,
	// and wherever one is called there is a switch
	auto indirect = [](CallInst *c) { return !c->isInlineAsm() && !isa<Function>(c->getCalledOperand()->stripPointerCasts()); };
	bool any = !gets.empty();
	for (Function &f : m)
		for (Instruction &in : instructions(f))
			if (auto *c = dyn_cast<CallInst>(&in)) any |= indirect(c);
	if (!any) return;

	std::vector<Function *> cands;
	for (size_t i = 0; i < linked.size(); i++) {
		auto lm = loadModule(ctx, linked[i].air.data(), linked[i].air.size());
		Function *def = lm->getFunction(linked[i].name);
		if (!def || def->isDeclaration()) throw Unsupported("linked function '" + linked[i].name + "' has no body in its module");
		const std::string name = "ana.fn" + std::to_string(i);
		def->setName(name);
		def->setLinkage(GlobalValue::ExternalLinkage);
		for (GlobalValue &gv : lm->global_values())
			if (&gv != def && !gv.isDeclaration() && !gv.hasLocalLinkage()) gv.setLinkage(GlobalValue::InternalLinkage);
		if (Linker::linkModules(m, std::move(lm))) throw Unsupported("linking the visible function '" + linked[i].name + "' failed");
		cands.push_back(m.getFunction(name));
	}
	std::vector<Function *> taken;
	for (Function &f : m)
		if (!f.isDeclaration() && f.hasAddressTaken()) taken.push_back(&f);
	for (Function *f : taken) {
		cands.push_back(f);
		std::vector<CallInst *> direct;
		for (User *u : f->users())
			if (auto *c = dyn_cast<CallInst>(u); c && c->getCalledOperand() == f) direct.push_back(c);
		f->replaceNonMetadataUsesWith(ConstantExpr::getIntToPtr(ConstantInt::get(i64, cands.size()), f->getType()));
		for (CallInst *c : direct) c->setCalledFunction(f);
	}
	for (Function &f : m) // those that came with the linked functions, too
		for (Instruction &in : instructions(f))
			if (auto *c = dyn_cast<CallInst>(&in))
				if (Function *g = c->getCalledFunction(); g && g->getName().starts_with("air.get_function_pointer_visible_function_table") && !is_contained(gets, c)) gets.push_back(c);
	for (CallInst *g : gets) {
		markFunctionPointers(g);
		IRBuilder<> ib(g);
		Value *at = ib.CreateAdd(ib.CreateMul(ib.CreateZExtOrTrunc(g->getArgOperand(1), i64), ib.getInt64(8)), ib.getInt64(ANA_FNTABLE_ENTRIES));
		Value *id = ib.CreateAlignedLoad(i32, ib.CreateGEP(i8, g->getArgOperand(0), at), Align(4));
		g->replaceAllUsesWith(ib.CreateIntToPtr(ib.CreateZExt(id, i64), g->getType()));
		g->eraseFromParent();
	}
	std::vector<CallInst *> calls;
	for (Function &f : m)
		for (Instruction &in : instructions(f))
			if (auto *c = dyn_cast<CallInst>(&in); c && indirect(c)) calls.push_back(c);
	for (CallInst *call : calls) {
		markFunctionPointers(call);
		Value *id = IRBuilder<>(call).CreatePtrToInt(call->getCalledOperand(), i32);
		Type *rt = call->getType();
		BasicBlock *before = call->getParent(), *after = SplitBlock(before, call);
		before->getTerminator()->eraseFromParent();
		SwitchInst *sw = SwitchInst::Create(id, after, (unsigned)cands.size(), before);
		PHINode *phi = rt->isVoidTy() ? nullptr : PHINode::Create(rt, (unsigned)cands.size() + 1, "", after->begin());
		if (phi) phi->addIncoming(Constant::getNullValue(rt), before);
		for (size_t i = 0; i < cands.size(); i++) {
			if (cands[i]->getFunctionType() != call->getFunctionType()) continue;
			BasicBlock *bb = BasicBlock::Create(ctx, "", before->getParent(), after);
			CallInst *d = CallInst::Create(cands[i], SmallVector<Value *, 8>(call->args()), "", bb);
			BranchInst::Create(after, bb);
			sw->addCase(ConstantInt::get(Type::getInt32Ty(ctx), i + 1), bb);
			if (phi) phi->addIncoming(d, bb);
		}
		if (phi) call->replaceAllUsesWith(phi);
		call->eraseFromParent();
	}
}

} // namespace air2spv
