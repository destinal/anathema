// SPDX-License-Identifier: MIT
// internal.h: the translator's state, shared by translate.cpp (entry, builtins), passes.cpp (LLVM preparation),
// cfg.cpp (structured control flow), insts.cpp (instructions, memory) and intrinsics.cpp (air.* and llvm.*).
#pragma once
#include "air2spv.h"
#include "spvbuilder.h"
#include <llvm/IR/DataLayout.h>
#include <llvm/IR/Function.h>
#include <llvm/IR/Instructions.h>
#include <llvm/IR/Module.h>
#include <llvm/IR/Operator.h>
#include <llvm/IR/PassManager.h>
#include <map>
#include <memory>
#include <stdexcept>
#include <string>
#include <vector>

namespace llvm {
class LLVMContext;
class LoopInfo;
class PostDominatorTree;
class DominatorTree;
} // namespace llvm

namespace air2spv {

// an input this layer cannot run with Metal's semantics: becomes the pipeline creation error (spec 03 §1.3)
struct Unsupported : std::runtime_error {
	explicit Unsupported(const std::string &s) : std::runtime_error(s) {}
};

struct ArgRole;
std::string mdString(const llvm::Metadata *m);
void lowerFunctionTables(llvm::LLVMContext &ctx, llvm::Module &m, const std::vector<Options::Linked> &linked); // fntables.cpp
void structFields(const llvm::MDNode *n, std::vector<StructField> &out, unsigned depth); // reflection
ArgRole parseArgNode(const llvm::MDNode *n, unsigned first);
std::string typeName(llvm::Type *t);
std::unique_ptr<llvm::Module> loadModule(llvm::LLVMContext &ctx, const void *data, size_t size);

struct ArgRole {
	std::string role;
	std::map<std::string, std::vector<const llvm::Metadata *>> keys;
	bool has(const std::string &k) const { return keys.count(k); }
};

// shrink.cpp: several calls of one large function share a copy; returns how many copies that saved
unsigned mergeCalls(llvm::Module &M, llvm::Function &F, const std::vector<ArgRole> &roles, llvm::ModuleAnalysisManager &MAM);
// what StructurizeCFG split into two ifs in a row becomes if/else again; returns how many
unsigned unflow(llvm::Function &F);

// picks.cpp: operations on textures and samplers chosen at run time become one copy per choice; returns how many did
// a texture or sampler loaded out of a buffer argument: which one and where in it. The part known here, then what is added at run time
struct HandleMemory {
	llvm::Argument *buffer = nullptr;
	int64_t offset = 0;
	uint64_t step = 0;     // what the part added at run time is a multiple of, 0: nothing is added
	uint64_t largest = 0;  // the largest step
	bool back = false;     // an index was counted down: the known part may lie before the array meant
	bool whole = false;    // the place in the buffer cannot be bounded by the type it was declared with
};
bool handleMemory(const llvm::DataLayout &DL, const llvm::LoadInst *l, HandleMemory &m);
bool isArgumentMemory(const llvm::Argument *a, const std::vector<ArgRole> &roles);
void argMembers(const llvm::MDNode *n, uint32_t off, uint32_t id, std::vector<ArgMember> &out, unsigned depth);
unsigned lowerPicks(llvm::Module &M, llvm::Function &F, const std::vector<ArgRole> &roles, bool fragment);

class Translator {
public:
	Translator(llvm::Module &m, llvm::Function &f, const Options &o, KernelInfo &ki);
	void run(std::vector<uint32_t> &out);

	// translate.cpp
	Id mapType(llvm::Type *t);
	static bool wide(unsigned addressSpace); // 64-bit pointer representation
	static bool narrowPointer(llvm::Type *t);
	unsigned pieceOf(unsigned scalarBits, uint64_t align);
	Id keepsAlign(llvm::Type *t, unsigned as, Id addr, uint64_t align, unsigned &unit);
	Id constant(llvm::Constant *c);
	Id value(llvm::Value *v);
	void setupModule();
	void emitBuiltins();
	void emitFunction();
	Id argsU32(uint32_t offset);
	Id argsU64(uint32_t offset);
	Id argsV3(uint32_t offset);
	Id fitBuiltin(Id v3, llvm::Type *t);
	Id fitScalarBuiltin(Id u32, llvm::Type *t);

	// passes.cpp
	void prepare();
	void scan();
	Id globalAddress(llvm::GlobalVariable *g);

	// graphics.cpp: vertex and fragment interfaces
	Stage stage = Stage::Kernel;
	bool earlyTests = false;
	struct Output {
		ArgRole r;
		Id var = 0;       // the Output variable
		Id varType = 0;   // its type (32-bit components)
		llvm::Type *t = nullptr; // the LLVM type of the returned member, once known
	};
	std::vector<Output> outputs;
	void parseOutputs(const llvm::MDNode *list);
	void emitStageInputs();
	Id stageInArg(const ArgRole &r, llvm::Type *t, Id gpos); // kernels
	void emitReturn(llvm::Value *v);
	void stageModes();
	Id ifaceType(llvm::Type *t, IfaceVar &iv);       // 32-bit-component type for an interface value
	Id toIface(Id v, llvm::Type *t, Id ifType);       // a value of type t into an interface type
	Id fromIface(Id v, llvm::Type *t, Id ifType);     // and back
	Id bufferArg(unsigned i);                          // a buffer argument's address (kernel and graphics)

	// textures.cpp: textures and samplers (03 §10, §11)
	Id resourceArg(const ArgRole &r, llvm::Type *t, llvm::Argument *a = nullptr); // 0 if not a texture or sampler
	Id textureCall(llvm::CallInst *ci, const std::string &name); // air.*_texture_* / *_depth_*; 0 = not one of those
	bool isTextureCall(const std::string &name);
	Id constSampler(const llvm::GlobalVariable *g); // the spec-constant handle of a constexpr sampler, 0 if g is not one
	void collectSamplerStates(); // !air.sampler_states -> constSamplerIdx, KernelInfo::constSamplers (scan)
	std::map<const llvm::GlobalVariable *, uint32_t> constSamplerIdx;
	std::map<std::string, Id> imageVars; // bindless array variables by image type
	Id samplerVar = 0;
	// fixed bindings: the argument the current operation's texture and sampler come from (set by textureCall)
	struct Source {
		int slot = -1;      // [[texture(n)]] or [[sampler(n)]]
		int constant = -1;  // position in KernelInfo::constSamplers
		bool null = false;  // no texture; the default sampler
		int buffer = -1;    // [[buffer(n)]]: the handle is in this buffer, at offset
		uint32_t offset = 0;
	};
	Source texSrc, smpSrc;
	uint32_t texLevel = 0; // the constant level of a write
	Source sourceOf(const llvm::Value *v, const char *role);
	Id fixedDescriptor(Binding want, Id type);
	std::map<std::pair<uint32_t, Id>, Id> fixedVars; // (binding, type) -> variable
	bool textureFences = false; // the function orders its texture accesses (fence(), a barrier with mem_texture)
	Id imageArray(Id imageType, unsigned binding, const std::string &key);
	Id loadImage(Id handle, bool storage, Id imageType, const std::string &key, bool nonUniform, bool texelBuffer = false, Id level = 0);
	Id loadSampler(Id handle, uint32_t variant, bool nonUniform);

	// cfg.cpp
	void emitBlocks();

	// insts.cpp
	Id instruction(llvm::Instruction *in); // translates one instruction (0 if no result)
	Id load(llvm::Type *t, unsigned as, Id addr, uint64_t align);
	void store(llvm::Type *t, unsigned as, Id addr, Id val, uint64_t align);
	Id loadWords(llvm::Type *t, unsigned as, Id byteOff);
	void storeWords(llvm::Type *t, unsigned as, Id byteOff, Id val);
	Id wordPtr(unsigned as, Id wordIndex);
	Id gep(llvm::GEPOperator *g);
	Id castInst(llvm::CastInst *c, Id src);
	Id instructionRaw(llvm::Instruction *in);
	// a device without shaderFloat16: half values are 32-bit floats holding 16-bit values, rounded after each operation
	// (SpvBuilder::op turns the conversions into roundToHalf); their 16 bits are made only where they are seen
	// 16-bit floats kept as 32-bit ones, rounded after each operation: half without shaderFloat16, bfloat always
	static bool brain(llvm::Type *t) { return t->getScalarType()->isBFloatTy(); }
	bool softHalf(llvm::Type *t) const { return brain(t) || (!opt.float16 && t->getScalarType()->isHalfTy()); }
	Id roundBrain(llvm::Type *t, Id v); // to the nearest bfloat, ties to even
	Id bitcast(Id v, llvm::Type *from, llvm::Type *to);
	Id floatConst(llvm::Type *scalar, llvm::APFloat v); // the scalar constant, rounded to its type
	Id convertInt(Id v, llvm::Type *from, llvm::Type *to, bool sign);
	Id boolToInt(Id v, llvm::Type *t);
	Id binaryInt(unsigned opcode, llvm::Type *t, Id x, Id y);
	Id maskOdd(Id v, llvm::Type *t);
	Id sextOdd(Id v, llvm::Type *t);
	// runs `body` only for invocations that are in the grid (stores and atomics after a non-uniform dispatch)
	template <class Fn> void guarded(Fn body);

	// intrinsics.cpp, air_intrinsics.cpp, simd.cpp
	Id call(llvm::CallInst *ci);
	Id airCall(llvm::CallInst *ci, const std::string &name);
	Id floatMath(const std::string &op, llvm::Type *t, const std::vector<Id> &a, llvm::Type *expType, const std::string &full);
	Id simdCall(llvm::CallInst *ci, const std::string &name, const std::string &op, const std::string &rest);
	Id simdEmulated(llvm::CallInst *ci, const std::string &name, const std::string &op, const std::string &rest);
	Id laneId();
	Id bitCount(Id x, llvm::Type *t);
	Id quadLane(const std::string &op, Id lane, Id delta, Id *inside);
	Id laneCache = 0; // thread_index_in_simdgroup, computed in the entry block
	Id tgThreadsThis = 0; // threads in this (possibly partial) threadgroup

	llvm::Module &M;
	llvm::Function &F;
	const llvm::DataLayout &DL;
	const Options &opt;
	uint32_t baryVaryings = 0; // barycentric coordinates that came as varyings (Options::barycentricVarying)
	KernelInfo &info;
	SpvBuilder b;
	std::vector<ArgRole> roles;

	std::map<const llvm::Value *, Id> vals;
	std::map<const llvm::BasicBlock *, Id> labels, exitLabel;
	std::map<std::pair<const llvm::BasicBlock *, const llvm::BasicBlock *>, Id> edgeLabel; // (from, to) -> the SPIR-V predecessor
	std::map<llvm::Type *, Id> typeIds;
	struct PendingPhi {
		llvm::PHINode *phi;
		size_t at;
	};
	std::vector<PendingPhi> phis;
	std::map<std::pair<const llvm::BasicBlock *, const llvm::Value *>, Id> edgeVals; // constants a phi takes from a block that need code there
	std::vector<Id> interface;

	Id tU32 = 0, tU64 = 0, tBool = 0, tV3 = 0;
	Id flatSpec = 0, tgShape = 0; // see ANA_SPEC_REQ_X in abi.h
	Id fnId = 0, pushVar = 0, wgSize = 0, inLocalId = 0, inGroupId = 0, inLocalIndex = 0;
	Id argsAddr = 0, constAddr = 0, inactive = 0, stencilBit = 0;
	Id curLabel = 0; // the SPIR-V block being written (an LLVM block may become several)
	bool predicate = false;
	bool usesHalf = false;
	bool precise = true; // !air.compile_options has air.compile.fast_math_disable: IEEE results, no contraction
	Id fop(spv::Op o, Id type, std::vector<uint32_t> ops); // a float op, marked NoContraction when precise

	// threadgroup memory: one Workgroup u32 array (static globals first, then [[threadgroup(n)]] regions)
	bool needTg = false;
	uint32_t staticTgBytes = 0;
	Id tgVar = 0, tgWords = 0, simdScratch = 0;
	Id emuExchange(Id bits, Id srcLane); // emulated SIMD-groups: lane srcLane's 32-bit value
	void emuStore(Id bits);
	Id emuLoad(Id lane);
	void emuBarrier();
	std::map<uint32_t, Id> tgArgOff;                    // [[threadgroup(n)]] -> spec constant byte offset
	std::map<const llvm::GlobalVariable *, uint32_t> tgGlobalOff;
	// program-scope constants: uploaded bytes, addressed through ana_args.const_addr
	std::map<const llvm::GlobalVariable *, uint32_t> constGlobalOff;
	// thread memory: one Function u32 array for allocas that SROA left
	uint32_t privBytes = 0, privWords = 0;
	Id privVar = 0;
	std::map<const llvm::AllocaInst *, uint32_t> allocaOff;
	std::map<const llvm::Argument *, uint32_t> byvalOff; // byval texture arrays: their copy in thread memory
	// bounds checks (03 §3.8): accesses whose pointer provably derives from buffer argument `slot` are checked
	// against [base, base + len) and redirected to the argument block's zeros/sink when outside
	struct BaseLen {
		Id base, len, len32; // u64 address, the length as u64 and as u32
	};
	// beyond the buffer arguments: the program's own constant data, and null pointers
	static constexpr uint32_t kConstSlot = 1000, kNullSlot = 1001;
	std::map<uint32_t, BaseLen> slotBaseLen;
	BaseLen baseLen(Id base, uint32_t slot);
	std::map<Id, uint64_t> knownOff; // addresses at a fixed offset from the start of their own buffer argument
	Id addOff(Id addr, uint64_t off);
	Id zerosAddr = 0; // the argument block's zeros
	std::map<const llvm::Value *, int> slotCache;
	int slotOf(const llvm::Value *ptr);
	void constData(); // constAddr and its slot
	int curSlot = -1; // provenance of the access being emitted (-1: unchecked)
	Id checked(Id addr, uint64_t size, bool isStore, Id *inside = nullptr); // *inside: the check itself, 0 if there is none
	Id guarded(Id addr, uint64_t size, bool isStore);
	Id inRange(Id addr, uint64_t size);
};

template <class Fn> void Translator::guarded(Fn body)
{
	if (!predicate) {
		body();
		return;
	}
	Id doIt = b.newId(), after = b.newId();
	b.opNoResult(spv::OpSelectionMerge, {after, spv::SelectionControlMaskNone});
	b.opNoResult(spv::OpBranchConditional, {inactive, after, doIt});
	b.label(doIt);
	curLabel = doIt;
	body();
	b.opNoResult(spv::OpBranch, {after});
	b.label(after);
	curLabel = after;
}

} // namespace air2spv
