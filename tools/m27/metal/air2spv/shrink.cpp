// SPDX-License-Identifier: MIT
// shrink.cpp: keeps the generated shader small. SPIR-V has functions, but Mesa's drivers copy every one into its
// callers (and then spend their time on the copies), so this happens before inlining, on the LLVM side:
//  - mergeCalls: a large function that is called from several places of the same loop level gets one copy. Its calls
//    become one block that all of them branch to, with a number that says where to go on afterwards.
//  - unflow (after StructurizeCFG): an if/else that it turned into two ifs in a row becomes an if/else again.
#include "internal.h"

#include <llvm/ADT/SmallPtrSet.h>
#include <llvm/ADT/SmallVector.h>
#include <llvm/Analysis/LoopInfo.h>
#include <llvm/Analysis/PostDominators.h>
#include <llvm/IR/CFG.h>
#include <llvm/IR/Constants.h>
#include <llvm/IR/Dominators.h>
#include <llvm/IR/InstIterator.h>
#include <llvm/IR/Instructions.h>
#include <llvm/IR/PassManager.h>
#include <llvm/Transforms/IPO/AlwaysInliner.h>
#include <llvm/Transforms/Utils/BasicBlockUtils.h>
#include <llvm/Transforms/Utils/Cloning.h>
#include <llvm/Transforms/Utils/Local.h>
#include <llvm/Transforms/Utils/SSAUpdater.h>
#include <algorithm>
#include <functional>
#include <set>

using namespace llvm;

namespace air2spv {

namespace {

// (measured with CoreAnimation's largest shader: joining small functions too makes more phis than it saves code, up to 3 times slower)
constexpr size_t kMergeBody = 200;  // instructions (with its callees') from which a function is worth a loop
constexpr size_t kMergeSaved = 500; // and the copies that go away must hold this many

struct Facts {
	size_t size = 0;
	bool merge = true; // may run for threads that called it from different places
};

// Threads that come from different calls run a merged function together. That must not be seen: nothing in it may
// look at or wait for other threads (SIMD-group and quad functions, barriers).
bool seesOtherThreads(StringRef n)
{
	return n.starts_with("air.simd") || n.starts_with("air.quad") || n.contains("barrier") || n.starts_with("air.wg.");
}

class Merger {
public:
	Merger(Module &m, Function &f, const std::vector<ArgRole> &r) : M(m), F(f), roles(r) {}
	unsigned run(ModuleAnalysisManager &MAM);

private:
	Module &M;
	Function &F;
	const std::vector<ArgRole> &roles;
	std::map<Function *, Facts> facts;
	std::set<Function *> open; // on the path from the entry: recursion
	std::map<std::pair<Function *, std::vector<Constant *>>, size_t> sizes;

	const Facts &look(Function *g);
	const Value *origin(const Value *p) const;
	size_t sizeWith(Function *g, const std::vector<Constant *> &known);
	size_t sizeAt(ArrayRef<CallInst *> sites);
	long saved(ArrayRef<CallInst *> sites);
	std::vector<CallInst *> calls(Function &in, Function *of);
	unsigned mergeGroups(Function *g);
	void mergeSites(ArrayRef<CallInst *> sites);
	void repairDominance();
};

const Facts &Merger::look(Function *g)
{
	auto it = facts.find(g);
	if (it != facts.end())
		return it->second;
	Facts r;
	open.insert(g);
	for (Instruction &in : instructions(*g)) {
		r.size++;
		auto *ci = dyn_cast<CallInst>(&in);
		if (!ci)
			continue;
		Function *c = ci->getCalledFunction();
		if (!c || open.count(c))
			r.merge = false; // refused later anyway
		else if (c->isDeclaration())
			r.merge &= !seesOtherThreads(c->getName());
		else {
			const Facts &k = look(c);
			r.size += k.size;
			r.merge &= k.merge;
		}
	}
	open.erase(g);
	for (Argument &a : g->args())
		r.merge &= !a.hasByValAttr() && !a.hasStructRetAttr();
	return facts[g] = r;
}

// the buffer argument a pointer is an address in, or nullptr. slotOf (insts.cpp) finds the same one through the phi
// that a merged call makes of several such pointers, so the accesses keep their range check
const Value *Merger::origin(const Value *p) const
{
	while (true) {
		if (auto *g = dyn_cast<GEPOperator>(p))
			p = g->getPointerOperand();
		else if (Operator::getOpcode(p) == Instruction::BitCast)
			p = cast<Operator>(p)->getOperand(0);
		else
			break;
	}
	auto *a = dyn_cast<Argument>(p);
	return a && a->getParent() == &F && roles[a->getArgNo()].role == "air.buffer" ? a : nullptr;
}

std::vector<CallInst *> Merger::calls(Function &in, Function *of)
{
	std::vector<CallInst *> r;
	for (Instruction &i : instructions(in))
		if (auto *ci = dyn_cast<CallInst>(&i))
			if (ci->getCalledFunction() == of)
				r.push_back(ci);
	return r;
}

// Instructions of one copy of g when these arguments are constants (nullptr: not known). Inlining folds them and drops
// what they switch off, which can be nearly everything: a merged call must not be judged by the whole function. The
// same cloning as the inliner's, thrown away again; the functions g calls likewise
size_t Merger::sizeWith(Function *g, const std::vector<Constant *> &known)
{
	auto key = std::make_pair(g, known);
	if (auto it = sizes.find(key); it != sizes.end())
		return it->second;
	Function *tmp = Function::Create(g->getFunctionType(), GlobalValue::InternalLinkage, "ana.size", &M);
	ValueToValueMapTy map;
	for (Argument &a : g->args())
		map[&a] = known[a.getArgNo()] ? (Value *)known[a.getArgNo()] : tmp->getArg(a.getArgNo());
	SmallVector<ReturnInst *, 4> rets;
	ClonedCodeInfo info;
	CloneAndPruneFunctionInto(tmp, g, map, false, rets, "", info);
	size_t n = 0;
	for (Instruction &in : instructions(*tmp)) {
		n++;
		auto *ci = dyn_cast<CallInst>(&in);
		if (ci && ci->getCalledFunction() && !ci->getCalledFunction()->isDeclaration())
			n += sizeAt(ci);
	}
	tmp->eraseFromParent();
	return sizes[key] = n;
}

// ... of one copy for all of `sites`: only what they agree on is known in it
size_t Merger::sizeAt(ArrayRef<CallInst *> sites)
{
	std::vector<Constant *> known;
	for (unsigned a = 0; a < sites[0]->arg_size(); a++) {
		auto *k = dyn_cast<Constant>(sites[0]->getArgOperand(a));
		known.push_back(k && all_of(sites, [&](CallInst *c) { return c->getArgOperand(a) == k; }) ? k : nullptr);
	}
	return sizeWith(sites[0]->getCalledFunction(), known);
}

// what goes away when `sites` get one copy together
long Merger::saved(ArrayRef<CallInst *> sites)
{
	long n = -(long)sizeAt(sites);
	for (CallInst *c : sites)
		n += (long)sizeAt(c);
	return n;
}

// one copy of the called function for all of `sites` (same function, same loop, arguments that may be joined)
void Merger::mergeSites(ArrayRef<CallInst *> sites)
{
	LLVMContext &C = F.getContext();
	Type *i32 = Type::getInt32Ty(C);
	unsigned n = (unsigned)sites.size();
	BasicBlock *body = BasicBlock::Create(C, "ana.merged", &F, sites[0]->getParent()->getNextNode());
	PHINode *from = PHINode::Create(i32, n, "ana.from", body);
	std::vector<Value *> args;
	for (unsigned a = 0; a < sites[0]->arg_size(); a++) {
		Value *v = sites[0]->getArgOperand(a);
		if (all_of(sites, [&](CallInst *c) { return c->getArgOperand(a) == v; })) {
			args.push_back(v);
			continue;
		}
		PHINode *p = PHINode::Create(v->getType(), n, "ana.arg", body);
		args.push_back(p);
	}
	auto *call = cast<CallInst>(sites[0]->clone());
	call->insertInto(body, body->end());
	for (CallInst *c : sites) // what all of them promise
		if (isa<FPMathOperator>(call))
			call->andIRFlags(c);
	for (CallInst *c : sites)
		call->setAttributes(call->getAttributes().intersectWith(C, c->getAttributes()).value_or(AttributeList()));
	call->dropUnknownNonDebugMetadata(); // alias scopes and ranges were said about one of them
	std::vector<BasicBlock *> after;
	for (unsigned i = 0; i < n; i++) {
		CallInst *c = sites[i];
		BasicBlock *before = c->getParent();
		BasicBlock *rest = SplitBlock(before, c->getNextNode());
		before->getTerminator()->eraseFromParent();
		BranchInst::Create(body, before);
		from->addIncoming(ConstantInt::get(i32, i), before);
		for (unsigned a = 0; a < args.size(); a++)
			if (auto *p = dyn_cast<PHINode>(args[a]); p && p->getParent() == body)
				p->addIncoming(c->getArgOperand(a), before);
		if (!c->getType()->isVoidTy()) { // each call's result is a value of its own: later rounds make new ones
			PHINode *r = PHINode::Create(c->getType(), 1, "ana.result", rest->begin());
			r->addIncoming(call, body);
			c->replaceAllUsesWith(r);
		}
		after.push_back(rest);
	}
	for (unsigned a = 0; a < args.size(); a++)
		call->setArgOperand(a, args[a]);
	auto *sw = SwitchInst::Create(from, after[n - 1], n - 1, body);
	for (unsigned i = 0; i + 1 < n; i++)
		sw->addCase(ConstantInt::get(cast<IntegerType>(i32), i), after[i]);
	for (CallInst *c : sites)
		c->eraseFromParent();
}

// values made between two calls and used after the second: the block in the middle is reached without them too, so
// they go through memory, which SROA turns into phis
void Merger::repairDominance()
{
	DominatorTree DT(F);
	std::vector<Instruction *> lost;
	for (Instruction &in : instructions(F)) {
		if (isa<AllocaInst>(in))
			continue;
		for (Use &u : in.uses())
			if (!DT.dominates(&in, u)) {
				lost.push_back(&in);
				break;
			}
	}
	for (Instruction *in : lost)
		DemoteRegToStack(*in, false, F.getEntryBlock().getFirstInsertionPt());
}

unsigned Merger::mergeGroups(Function *g)
{
	unsigned merged = 0;
	std::set<CallInst *> done;
	while (true) {
		DominatorTree DT(F);
		LoopInfo LI(DT);
		std::vector<CallInst *> group;
		for (CallInst *c : calls(F, g)) {
			if (done.count(c) || !DT.isReachableFromEntry(c->getParent()))
				continue;
			if (group.empty()) {
				group.push_back(c);
				continue;
			}
			CallInst *o = group[0];
			// another loop: the block in the middle would be a second way into it
			bool same = LI.getLoopFor(c->getParent()) == LI.getLoopFor(o->getParent()) && c->getCallingConv() == o->getCallingConv();
			for (unsigned a = 0; same && a < c->arg_size(); a++) {
				Value *x = o->getArgOperand(a), *y = c->getArgOperand(a);
				if (x == y || !x->getType()->isPointerTy())
					continue;
				// a pointer that is one of several has no known buffer to be checked against, a texture's handle
				// would need NonUniform: only addresses in the same buffer may differ
				const Value *b = origin(x);
				same = b && b == origin(y);
			}
			if (same)
				group.push_back(c);
		}
		if (group.empty())
			return merged;
		// a call that is small on its own, thanks to its constants, stays out when the others are better off without it
		std::vector<CallInst *> all = group;
		long gain = saved(group);
		while (group.size() > 2) {
			size_t out = group.size();
			for (size_t i = 0; i < group.size(); i++) {
				std::vector<CallInst *> less = group;
				less.erase(less.begin() + i);
				if (long k = saved(less); k > gain) {
					gain = k;
					out = i;
				}
			}
			if (out == group.size())
				break;
			group.erase(group.begin() + out);
		}
		if (group.size() < 2 || gain < (long)kMergeSaved) {
			done.insert(all.begin(), all.end());
			continue;
		}
		done.insert(group.begin(), group.end());
		mergeSites(group);
		repairDominance();
		merged += (unsigned)group.size() - 1;
		for (CallInst *c : calls(F, g)) // the one that stands for them is not looked at again
			if (c->getParent()->getName().starts_with("ana.merged"))
				done.insert(c);
	}
}

unsigned Merger::run(ModuleAnalysisManager &MAM)
{
	look(&F);
	std::vector<Function *> big; // in the module's order: by address, the same shader came out one way or another
	for (Function &g : M)
		if (auto it = facts.find(&g); &g != &F && it != facts.end() && it->second.merge && it->second.size >= kMergeBody) {
			big.push_back(&g);
			g.removeFnAttr(Attribute::AlwaysInline);
			g.addFnAttr(Attribute::NoInline);
		}
	if (big.empty())
		return 0;
	unsigned merged = 0;
	ModulePassManager MPM;
	MPM.addPass(AlwaysInlinerPass(false));
	MPM.run(M, MAM); // now the entry and the large functions call nothing but large functions
	while (!big.empty()) {
		Function *next = nullptr; // one that no other large function still calls
		for (Function *g : big) {
			bool called = false;
			for (Function *h : big)
				called |= h != g && !calls(*h, g).empty();
			if (!called)
				next = g;
		}
		if (!next)
			break;
		merged += mergeGroups(next);
		for (CallInst *c : calls(F, next)) {
			InlineFunctionInfo ifi;
			InlineFunction(*c, ifi);
		}
		big.erase(std::find(big.begin(), big.end(), next));
		next->removeFnAttr(Attribute::NoInline);
		next->addFnAttr(Attribute::AlwaysInline);
	}
	MAM.clear();
	return merged;
}

} // namespace

unsigned mergeCalls(Module &M, Function &F, const std::vector<ArgRole> &roles, ModuleAnalysisManager &MAM)
{
	return Merger(M, F, roles).run(MAM);
}

namespace {

// StructurizeCFG writes `if (c) A else B` as
//     P: br c, A, Flow      Flow: k = phi [true, P], [false, end of A]; br k, B, End
// The way into Flow already says where Flow goes on. When that is End, the edge can go there at once:
//  - the other edge goes to B for certain: Flow disappears, P is an if/else (or A and B one after the other);
//  - the other edge's condition is not known: the second if stays, inside the first, with a merge block of its own.
// Both keep the nesting SPIR-V asks for: P's merge block was Flow and is End now; Flow's was End and is the new one.
struct Skip {
	BasicBlock *flow, *end, *other, *toEnd; // `toEnd`: the predecessor of flow that ends up at end; `other`: the other one
	BasicBlock *otherTo;                    // where the other one always goes on, or nullptr
};

bool findSkip(BasicBlock &flow, PostDominatorTree &PDT, LoopInfo &LI, Skip &s)
{
	auto *br = dyn_cast<BranchInst>(flow.getTerminator());
	if (!br || br->isUnconditional() || br->getSuccessor(0) == br->getSuccessor(1))
		return false;
	auto *k = dyn_cast<PHINode>(br->getCondition());
	if (!k || k->getParent() != &flow || k->getNumIncomingValues() != 2 || flow.getFirstNonPHIIt() != br->getIterator())
		return false;
	BasicBlock *a = k->getIncomingBlock(0), *c = k->getIncomingBlock(1);
	if (a == c)
		return false;
	auto merge = [&](BasicBlock *bb) -> BasicBlock * {
		auto *n = PDT.getNode(bb);
		return n && n->getIDom() ? n->getIDom()->getBlock() : nullptr;
	};
	BasicBlock *end = merge(&flow);
	if (!end || (end != br->getSuccessor(0) && end != br->getSuccessor(1)))
		return false;
	// the construct this is about: one predecessor branches to flow or around it (the if), and flow is where it meets
	bool head = false;
	for (BasicBlock *p : {a, c}) {
		auto *b = dyn_cast<BranchInst>(p->getTerminator());
		if (!b)
			return false;
		if (b->isConditional() && b->getSuccessor(0) == b->getSuccessor(1))
			return false;
		if (b->isConditional() && (head || merge(p) != &flow))
			return false;
		head |= b->isConditional();
	}
	if (!head)
		return false;
	// all in one loop, and no edge that leaves or repeats it
	Loop *L = LI.getLoopFor(&flow);
	if (LI.getLoopFor(a) != L || LI.getLoopFor(c) != L || LI.getLoopFor(end) != L)
		return false;
	if (L && (L->getHeader() == end || L->getHeader() == &flow))
		return false;
	auto target = [&](Value *v) -> BasicBlock * {
		auto *ci = dyn_cast<ConstantInt>(v);
		return ci ? br->getSuccessor(ci->isOne() ? 0 : 1) : nullptr;
	};
	BasicBlock *ta = target(k->getIncomingValue(0)), *tc = target(k->getIncomingValue(1));
	if (ta == end)
		s = {&flow, end, c, a, tc};
	else if (tc == end)
		s = {&flow, end, a, c, ta};
	else
		return false;
	return s.otherTo != end; // both to end: simplifyCFG's business, never seen
}

void applySkip(const Skip &s)
{
	BasicBlock *flow = s.flow;
	auto valueFrom = [&](Value *v, BasicBlock *pred) {
		auto *p = dyn_cast<PHINode>(v);
		return p && p->getParent() == flow ? p->getIncomingValueForBlock(pred) : v;
	};
	auto retarget = [&](BasicBlock *pred, BasicBlock *to) {
		pred->getTerminator()->replaceSuccessorWith(flow, to);
		for (PHINode &p : to->phis())
			p.addIncoming(valueFrom(p.getIncomingValueForBlock(flow), pred), pred);
	};
	std::vector<PHINode *> phis;
	for (PHINode &p : flow->phis())
		phis.push_back(&p);
	std::vector<std::pair<Value *, Value *>> in; // each phi's values: over toEnd, over other
	for (PHINode *p : phis)
		in.push_back({p->getIncomingValueForBlock(s.toEnd), p->getIncomingValueForBlock(s.other)});

	BasicBlock *stay = flow; // where the other way's values are known
	if (s.otherTo) {
		retarget(s.toEnd, s.end);
		retarget(s.other, s.otherTo);
		for (BasicBlock *to : {s.end, s.otherTo})
			for (PHINode &p : to->phis())
				p.removeIncomingValue(flow, false);
		flow->getTerminator()->eraseFromParent(); // no predecessor of anything from here on
		stay = s.other;
	} else {
		// everything that reaches end now meets in a block before it: the second if's merge block
		std::vector<BasicBlock *> preds(pred_begin(s.end), pred_end(s.end));
		BasicBlock *join = BasicBlock::Create(flow->getContext(), "ana.join", flow->getParent(), s.end);
		BranchInst::Create(s.end, join);
		for (PHINode &p : s.end->phis()) {
			PHINode *q = PHINode::Create(p.getType(), (unsigned)preds.size(), "ana.join", join->begin());
			for (BasicBlock *b : preds)
				q->addIncoming(p.getIncomingValueForBlock(b), b);
			Value *early = valueFrom(p.getIncomingValueForBlock(flow), s.toEnd);
			while (p.getNumIncomingValues())
				p.removeIncomingValue(0u, false);
			p.addIncoming(q, join);
			p.addIncoming(early, s.toEnd);
		}
		for (BasicBlock *b : preds)
			b->getTerminator()->replaceSuccessorWith(s.end, join);
		s.toEnd->getTerminator()->replaceSuccessorWith(flow, s.end);
		for (PHINode *p : phis)
			p->removeIncomingValue(s.toEnd, false);
	}
	for (size_t i = 0; i < phis.size(); i++) {
		PHINode *p = phis[i];
		SSAUpdater up;
		up.Initialize(p->getType(), "ana.flow");
		up.AddAvailableValue(s.toEnd, in[i].first);
		up.AddAvailableValue(stay, s.otherTo ? in[i].second : p);
		std::vector<Use *> uses;
		for (Use &u : p->uses()) {
			auto *user = cast<Instruction>(u.getUser());
			auto *up2 = dyn_cast<PHINode>(user);
			BasicBlock *at = up2 ? up2->getIncomingBlock(u) : user->getParent();
			if (at == flow) // flow's own branch, or its value on the edge out of it
				continue;
			uses.push_back(&u);
		}
		for (Use *u : uses)
			up.RewriteUse(*u);
	}
	if (s.otherTo) {
		for (PHINode *p : phis)
			p->replaceAllUsesWith(PoisonValue::get(p->getType()));
		flow->dropAllReferences();
		flow->eraseFromParent();
	}
}

} // namespace

unsigned unflow(Function &F)
{
	unsigned n = 0;
	while (true) {
		DominatorTree DT(F);
		PostDominatorTree PDT(F);
		LoopInfo LI(DT);
		// several at a time, as long as they have no block in common: the trees are of the function before
		std::set<BasicBlock *> touched;
		std::vector<Skip> todo;
		for (BasicBlock &bb : F) {
			Skip s;
			if (!DT.isReachableFromEntry(&bb) || !findSkip(bb, PDT, LI, s))
				continue;
			std::set<BasicBlock *> mine{s.flow, s.end, s.other, s.toEnd};
			mine.insert(succ_begin(s.flow), succ_end(s.flow));
			mine.insert(pred_begin(s.end), pred_end(s.end));
			if (any_of(mine, [&](BasicBlock *b) { return touched.count(b); }))
				continue;
			touched.insert(mine.begin(), mine.end());
			todo.push_back(s);
		}
		if (todo.empty())
			return n;
		for (const Skip &s : todo)
			applySkip(s);
		n += (unsigned)todo.size();
	}
}

} // namespace air2spv
