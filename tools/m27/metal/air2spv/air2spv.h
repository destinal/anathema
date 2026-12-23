// SPDX-License-Identifier: MIT
// air2spv: Metal AIR (LLVM bitcode, as Apple's compiler emits it) to SPIR-V for Vulkan compute. Spec 02/03.
// The binding contract with the runtime is abi.h.
#pragma once
#include <cstdint>
#include <string>
#include <vector>

namespace air2spv {

struct BufferArg {
	uint32_t index = 0;        // [[buffer(n)]]
	uint32_t addressSpace = 1; // 1 device, 2 constant
	bool read = false, write = false, unused = false;
	uint32_t typeSize = 0, typeAlign = 0, bufferSize = 0; // bufferSize: fixed-size reference (0 = unsized)
	std::string typeName, argName;
};

struct ThreadgroupArg {
	uint32_t index = 0; // [[threadgroup(n)]]
	uint32_t typeAlign = 0, typeSize = 0;
	bool unused = false;
	std::string typeName, argName;
};

enum class Stage { Kernel, Vertex, Fragment };

// [[texture(n)]] arguments (spec 02 §7.3): access 0 sample, 1 read, 2 write, 3 read_write
struct TextureArg {
	uint32_t index = 0, count = 1;
	uint32_t access = 0;
	bool unused = false;
	std::string typeName, argName;
};

struct SamplerArg {
	uint32_t index = 0;
	std::string argName;
};

// a constexpr sampler of the function (spec 02 §7.7), decoded into Metal's runtime enumerations so the runtime can
// make it exactly like an MTLSamplerDescriptor. Pixel coordinates are handled in the shader (03 §11.3): the
// runtime always makes these normalized.
struct ConstSampler {
	uint32_t sAddress = 0, tAddress = 0, rAddress = 0; // MTLSamplerAddressMode
	uint32_t minFilter = 0, magFilter = 0, mipFilter = 0; // MTLSamplerMinMagFilter, MTLSamplerMipFilter
	bool pixelCoordinates = false;
	uint32_t compare = 0;      // MTLCompareFunction (Never when none)
	uint32_t maxAnisotropy = 1;
	float lodMin = 0, lodMax = 0, lodBias = 0;
	uint32_t borderColor = 0;  // MTLSamplerBorderColor
	uint32_t reduction = 0;    // MTLSamplerReductionMode
};

// a 32-bit-component interface value: vertex input, varying, render target
struct IfaceVar {
	uint32_t location = 0; // vertex input: [[attribute(n)]]; varying: assigned by the vertex function; target: n
	uint32_t comps = 4;
	char kind = 'f'; // 'f' float, 'i' int, 'u' uint
	std::string key; // varyings: user(...) / generated(...) name, the link key (spec 03 §14.4)
	uint32_t index = 0; // render targets: dual-source index
};

// fixed bindings (Options::fixedBindings): one descriptor of set 0 the function uses, and where its contents come from
struct Binding {
	enum Kind { Sampled, Storage, Sampler, UniformTexel, StorageTexel };
	Kind kind = Sampled;
	uint32_t binding = 0;   // in set 0
	uint32_t index = 0;     // [[texture(n)]], [[sampler(n)]], or the position in constSamplers
	uint32_t level = 0;     // Storage: the level of the texture's view; a level it does not have is a null descriptor
	uint32_t variant = 0;   // Sampler: ANA_SAMPLER_* (abi.h)
	bool constSampler = false, defaultSampler = false; // Sampler: a constexpr one; the default one (sampler group 0)
};

struct KernelInfo {
	std::string name;
	Stage stage = Stage::Kernel;
	std::vector<IfaceVar> vertexInputs;  // vertex: stage_in attributes
	std::vector<IfaceVar> varyings;      // vertex: outputs; fragment: inputs (with the vertex's locations)
	std::vector<IfaceVar> renderTargets; // fragment: [[color(n)]] outputs
	bool returnsVoid = false;            // vertex function without outputs: no rasterization
	bool writesDepth = false, writesPointSize = false, usesDiscard = false, writesStencil = false;
	uint32_t fetchedTargets = 0;         // fragment: [[color(n)]] read by the function (bit n): set 1 input attachments
	std::vector<BufferArg> buffers;
	std::vector<ThreadgroupArg> threadgroupArgs;
	std::vector<TextureArg> textures;
	std::vector<SamplerArg> samplers;
	// constexpr samplers: the runtime makes each one and passes its bindless sampler index as the specialization
	// constant ANA_SPEC_CONST_SAMPLER + its position here
	std::vector<ConstSampler> constSamplers;
	uint32_t staticThreadgroupBytes = 0; // the kernel's own threadgroup variables
	uint32_t maxTotalThreadsPerThreadgroup = 0;   // [[max_total_threads_per_threadgroup]], 0 = none
	uint32_t requiredThreadsPerThreadgroup[3] = {0, 0, 0};
	std::vector<uint8_t> constantData; // program-scope constant bytes to upload (ana_args.const_addr)
	bool usesBarrier = false, usesSimdgroup = false, usesAtomics = false;
	bool simdEmulated = false; // SIMD-groups emulated in threadgroup memory: the runtime reserves one word per thread
	                           // after everything else and passes its word index (ANA_SPEC_SIMD_SCRATCH)
	std::vector<Binding> bindings; // Options::fixedBindings only: ascending, from Options::firstBinding on
	std::vector<std::string> notes; // known small differences, logged once per pipeline
};

struct Options {
	uint32_t subgroupSize = 32;        // the Vulkan device's subgroup size (SIMD-groups are always 32 wide)
	bool float16 = true, int8 = true, int16 = true; // shaderFloat16, shaderInt8, shaderInt16
	bool float64 = false; // shaderFloat64: correctly rounded rsqrt (MSL Table 8.1) through double precision
	bool storage8 = true, storage16 = true;         // 8/16-bit storage access (PhysicalStorageBuffer)
	bool boundsChecks = true;          // range-check accesses through bound buffer arguments (spec 03 §3.8)
	bool validate = false;             // the CLI runs spirv-val itself; the runtime may set this
	bool infNanPreserve = true;
	// a device without descriptor indexing: each texture and sampler argument gets a descriptor of its own (KernelInfo::
	// bindings) instead of an index into the bindless arrays. Handles from anywhere else than an argument are refused
	bool fixedBindings = false;
	uint32_t firstBinding = 0;         // fragment functions: the number of bindings the vertex function took
	bool framebufferFetch = true;      // VK_KHR_dynamic_rendering_local_read; without it functions that read [[color(n)]] are refused
	bool storageRead = true;           // shaderStorageImageReadWithoutFormat; without it read_write textures are read through
	                                   // the sampled view (as good as MSL promises while the function has no texture fence)
	bool minLod = false;               // shaderResourceMinLod: min_lod_clamp on samples
	bool gatherExtended = false;       // shaderImageGatherExtended: non-constant gather offsets
	// graphics: geometryShader (SPIR-V's condition for a fragment's primitive id), shaderOutputLayer, shaderOutputViewportIndex,
	// shaderClipDistance, VK_EXT_shader_stencil_export; the pipeline's sample count (get_sample_position)
	bool geometry = false, layerOutput = false, viewportOutput = false, clipDistance = false, stencilExport = false;
	uint32_t samples = 1;
	uint32_t alphaTargets = 0;         // fragment: [[color(n)]] (bit n) whose attachment keeps only alpha in its red channel        // shaderSignedZeroInfNanPreserveFloat32/16 (VK_KHR_shader_float_controls)
	bool unlinked = false; // fragment inputs without a vertex function (harness/mlscan: does it translate at all?)
	// fragment functions: the vertex function's outputs (KernelInfo::varyings of the vertex translation); inputs
	// are matched by key, a missing key is a link error (spec 03 §14.4)
	std::vector<IfaceVar> link;
	// the pipeline's linked functions (MTLLinkedFunctions functions + privateFunctions): [[visible]] functions that
	// an extern declaration in the entry's module names; their modules are linked in before translation. Core Image
	// builds its programs this way (the entry calls `NAME.MTL_VISIBLE_FN_REF`, the linked function is NAME)
	struct Linked {
		std::string name;
		std::vector<uint8_t> air;
	};
	std::vector<Linked> linked;
};

// the stage of a function (kernel, vertex, fragment); false if the module does not declare it as an entry
bool functionStage(const void *bitcode, size_t size, const std::string &name, Stage &stage, std::string &error);

// a member of an argument buffer (MTLArgumentEncoder): [[id(n)]] and where its value goes. Textures, samplers and
// pointers are 8 bytes (abi.h handles, addresses), constants their own size
struct ArgMember {
	uint32_t id = 0, count = 1, offset = 0, stride = 8;
	char kind = 'x'; // 't' texture, 's' sampler, 'b' buffer address, 'c' constant, 'x' something else
	std::string typeName, name;
	std::vector<ArgMember> pointee; // a pointer to another argument buffer: its members and size
	uint32_t pointeeSize = 0;
};
bool argumentLayout(const void *bitcode, size_t size, const std::string &entry, uint32_t index, std::vector<ArgMember> &members,
                    uint32_t &bytes, uint32_t &align, std::string &error);

// the entry points of a module (kernels only at T1)
bool listKernels(const void *bitcode, size_t size, std::vector<std::string> &names, std::string &error);

// translates one kernel; on failure returns false with a message naming the unsupported feature
bool translate(const void *bitcode, size_t size, const std::string &entry, const Options &opt,
               std::vector<uint32_t> &spirv, KernelInfo &info, std::string &error);

} // namespace air2spv
