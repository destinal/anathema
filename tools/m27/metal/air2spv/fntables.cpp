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
		IRBuilder<> ib(c);
		Value *n = ib.CreateAlignedLoad(i32, c->getArgOperand(0), Align(4));
		c->replaceAllUsesWith(c->getType()->isIntegerTy(1) ? ib.CreateICmpEQ(n, ib.getInt32(0)) : ib.CreateZExtOrTrunc(n, c->getType()));
		c->eraseFromParent();
	}
	if (gets.empty()) return;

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
	for (CallInst *g : gets) {
		IRBuilder<> ib(g);
		Value *at = ib.CreateAdd(ib.CreateMul(ib.CreateZExtOrTrunc(g->getArgOperand(1), i64), ib.getInt64(8)), ib.getInt64(ANA_FNTABLE_ENTRIES));
		Value *id = ib.CreateAlignedLoad(i32, ib.CreateGEP(i8, g->getArgOperand(0), at), Align(4));
		while (!g->use_empty()) {
			User *u = *g->user_begin();
			if (auto *cmp = dyn_cast<ICmpInst>(u); cmp && isa<ConstantPointerNull>(cmp->getOperand(1))) {
				cmp->replaceAllUsesWith(IRBuilder<>(cmp).CreateICmp(cmp->getPredicate(), id, ConstantInt::get(i32, 0)));
				cmp->eraseFromParent();
				continue;
			}
			if (auto *bc = dyn_cast<BitCastInst>(u)) { // (of ptr to ptr)
				bc->replaceAllUsesWith(g);
				bc->eraseFromParent();
				continue;
			}
			auto *call = dyn_cast<CallInst>(u);
			if (!call || call->getCalledOperand() != g || is_contained(call->args(), g))
				throw Unsupported("a function pointer that is not called directly");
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
		g->eraseFromParent();
	}
}

} // namespace air2spv
