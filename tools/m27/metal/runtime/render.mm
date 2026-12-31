// SPDX-License-Identifier: MIT
// render.mm: sampler states (spec 04 §4.5), depth-stencil states (§4.9.4), render pipeline states (§4.9.3) and the
// render command encoder (§4.7.4, §4.8). One Vulkan dynamic rendering per render encoder; the encoder's state is
// Vulkan dynamic state (viewport, scissor, cull, winding, depth/stencil, bias, blend colour); topology class, fill
// mode and depth clip select a cached pipeline variant. Metal's y-up clip space is flipped with a negative-height
// viewport (§15 of 03), which also keeps Metal's winding names.
#import "recorder.h"
#include <unistd.h>
#include "shared.h"
#import "texture.h"
#include <sys/stat.h>
#import "encoders.h"
#include <algorithm>
#include <cmath>
#include <pthread.h>
#include <set>

// ---- sampler states ----

static VkSamplerAddressMode addressMode(MTLSamplerAddressMode m, bool &border)
{
	switch (m) {
	case MTLSamplerAddressModeRepeat: return VK_SAMPLER_ADDRESS_MODE_REPEAT;
	case MTLSamplerAddressModeMirrorRepeat: return VK_SAMPLER_ADDRESS_MODE_MIRRORED_REPEAT;
	case MTLSamplerAddressModeMirrorClampToEdge: return VK_SAMPLER_ADDRESS_MODE_MIRROR_CLAMP_TO_EDGE;
	case MTLSamplerAddressModeClampToZero:
	case MTLSamplerAddressModeClampToBorderColor: border = true; return VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_BORDER;
	default: return VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE;
	}
}

@implementation AnaSamplerState {
	uint32_t _slot;
	MTLSamplerDescriptor *_desc;
	NSMutableDictionary *_clamped; // per-binding LOD clamps: sampler states with those clamps, by (min, max)
}
- (instancetype)initWithDevice:(AnaDevice *)d descriptor:(MTLSamplerDescriptor *)desc
{
	return [self initWithDevice:d descriptor:desc slot:UINT32_MAX];
}
- (instancetype)initWithDevice:(AnaDevice *)d descriptor:(MTLSamplerDescriptor *)desc slot:(uint32_t)fixed // UINT32_MAX: any
{
	if (!(self = [super initWithDevice:d]))
		return nil;
	AnaVk *vk = d.vk;
	self.label = desc.label;
	_desc = [desc copy];
	VkSamplerCreateInfo si{VK_STRUCTURE_TYPE_SAMPLER_CREATE_INFO};
	si.magFilter = desc.magFilter == MTLSamplerMinMagFilterLinear ? VK_FILTER_LINEAR : VK_FILTER_NEAREST;
	si.minFilter = desc.minFilter == MTLSamplerMinMagFilterLinear ? VK_FILTER_LINEAR : VK_FILTER_NEAREST;
	si.mipmapMode = desc.mipFilter == MTLSamplerMipFilterLinear ? VK_SAMPLER_MIPMAP_MODE_LINEAR : VK_SAMPLER_MIPMAP_MODE_NEAREST;
	bool border = false;
	si.addressModeU = addressMode(desc.sAddressMode, border);
	si.addressModeV = addressMode(desc.tAddressMode, border);
	si.addressModeW = addressMode(desc.rAddressMode, border);
	// ClampToZero: transparent black (formats with alpha; R4.5.2 notes the no-alpha case)
	si.borderColor = desc.borderColor == MTLSamplerBorderColorOpaqueWhite ? VK_BORDER_COLOR_FLOAT_OPAQUE_WHITE
	               : desc.borderColor == MTLSamplerBorderColorOpaqueBlack ? VK_BORDER_COLOR_FLOAT_OPAQUE_BLACK
	                                                                      : VK_BORDER_COLOR_FLOAT_TRANSPARENT_BLACK;
	if (desc.sAddressMode == MTLSamplerAddressModeClampToZero || desc.tAddressMode == MTLSamplerAddressModeClampToZero ||
	    desc.rAddressMode == MTLSamplerAddressModeClampToZero)
		si.borderColor = VK_BORDER_COLOR_FLOAT_TRANSPARENT_BLACK;
	si.anisotropyEnable = desc.maxAnisotropy > 1 && vk->features.samplerAnisotropy;
	si.maxAnisotropy = std::min<float>((float)desc.maxAnisotropy, vk->props.limits.maxSamplerAnisotropy);
	si.minLod = desc.lodMinClamp;
	si.maxLod = desc.lodMaxClamp >= FLT_MAX ? VK_LOD_CLAMP_NONE : desc.lodMaxClamp;
	if (desc.mipFilter == MTLSamplerMipFilterNotMipmapped) {
		si.minLod = 0; // one level, min vs mag still chosen from lambda (R4.5.2)
		si.maxLod = 0.25f;
	}
	const bool has26 = [desc respondsToSelector:@selector(reductionMode)]; // macOS 26's sampler properties
	if (has26) { // Metal's sampler bias applies to explicit levels too, as Vulkan's mipLodBias does
		const float most = vk->props.limits.maxSamplerLodBias;
		si.mipLodBias = std::clamp(desc.lodBias, -most, most);
	}
	si.unnormalizedCoordinates = !desc.normalizedCoordinates;
	if (si.unnormalizedCoordinates) {
		si.mipmapMode = VK_SAMPLER_MIPMAP_MODE_NEAREST;
		si.minLod = si.maxLod = 0;
		si.anisotropyEnable = VK_FALSE;
		si.mipLodBias = 0;
	}
	VkSamplerReductionModeCreateInfo red{VK_STRUCTURE_TYPE_SAMPLER_REDUCTION_MODE_CREATE_INFO};
	if (has26)
		red.reductionMode = desc.reductionMode == MTLSamplerReductionModeMinimum   ? VK_SAMPLER_REDUCTION_MODE_MIN
		                  : desc.reductionMode == MTLSamplerReductionModeMaximum ? VK_SAMPLER_REDUCTION_MODE_MAX
		                                                                           : VK_SAMPLER_REDUCTION_MODE_WEIGHTED_AVERAGE;
	if (red.reductionMode != VK_SAMPLER_REDUCTION_MODE_WEIGHTED_AVERAGE) {
		if (vk->minmaxFilter)
			si.pNext = &red; // not with comparison (the compare variant drops it)
		else
			anaLog("sampler reduction mode without samplerFilterMinmax: averaged");
	}
	// the variants the shaders pick from (abi.h, 03 §10.6): plain, compare, integer; then the same without LOD clamps
	VkSampler v[ANA_SAMPLER_VARIANTS];
	for (uint32_t i = 0; i < ANA_SAMPLER_VARIANTS; i++) {
		VkSamplerCreateInfo x = si;
		uint32_t kind = i % ANA_SAMPLER_UNCLAMPED;
		if (kind == ANA_SAMPLER_COMPARE && !x.unnormalizedCoordinates) {
			x.compareEnable = VK_TRUE;
			x.pNext = nullptr;
			x.compareOp = (VkCompareOp)desc.compareFunction; // same numbering ([MTLDepthStencil.h])
		}
		if (kind == ANA_SAMPLER_INTEGER) { // integer formats: no filtering, integer border colours
			x.magFilter = x.minFilter = VK_FILTER_NEAREST;
			x.pNext = nullptr;
			x.mipmapMode = VK_SAMPLER_MIPMAP_MODE_NEAREST;
			x.anisotropyEnable = VK_FALSE;
			x.borderColor = x.borderColor == VK_BORDER_COLOR_FLOAT_OPAQUE_WHITE ? VK_BORDER_COLOR_INT_OPAQUE_WHITE
			              : x.borderColor == VK_BORDER_COLOR_FLOAT_OPAQUE_BLACK ? VK_BORDER_COLOR_INT_OPAQUE_BLACK
			                                                                    : VK_BORDER_COLOR_INT_TRANSPARENT_BLACK;
		}
		if (i >= ANA_SAMPLER_UNCLAMPED && desc.mipFilter != MTLSamplerMipFilterNotMipmapped && !x.unnormalizedCoordinates) {
			x.minLod = 0;
			x.maxLod = VK_LOD_CLAMP_NONE;
		}
		v[i] = vk->sampler(x);
		if (!v[i])
			return nil;
	}
	_slot = fixed != UINT32_MAX ? fixed : vk->takeSlot(2);
	if (_slot == UINT32_MAX) {
		anaLog("out of sampler descriptors");
		return nil;
	}
	for (uint32_t i = 0; i < ANA_SAMPLER_VARIANTS; i++)
		vk->writeSlot(2, _slot + i, VK_NULL_HANDLE, v[i]);
	return self;
}
- (void)dealloc
{
	AnaVk::get()->giveSlot(2, _slot); // the VkSamplers stay in the device's cache
}
- (uint32_t)slot // as the shaders want it (abi.h)
{
	return _slot | (_desc.normalizedCoordinates ? 0 : ANA_SAMPLER_PIXEL) | (_desc.mipFilter == MTLSamplerMipFilterNotMipmapped ? ANA_SAMPLER_NOMIP : 0);
}
- (uint32_t)slotWithLodMin:(float)lo max:(float)hi
{
	if (lo == _desc.lodMinClamp && hi == _desc.lodMaxClamp)
		return self.slot;
	@synchronized(self) {
		if (!_clamped) _clamped = [NSMutableDictionary dictionary];
		NSArray *key = @[@(lo), @(hi)];
		AnaSamplerState *s = _clamped[key];
		if (!s) {
			MTLSamplerDescriptor *d = [_desc copy];
			d.lodMinClamp = lo;
			d.lodMaxClamp = hi;
			s = [[AnaSamplerState alloc] initWithDevice:self.anaDevice descriptor:d];
			if (!s) return self.slot;
			_clamped[key] = s;
		}
		return s.slot;
	}
}
- (id<MTLDevice>)device { return self.anaDevice; }
- (MTLResourceID)gpuResourceID { MTLResourceID r; r._impl = self.slot; return r; }
@end

// the constexpr samplers of a translated function, as sampler states (the pipeline keeps them) and their slots
NSArray *anaConstSamplers(AnaDevice *d, const air2spv::KernelInfo &info, std::vector<uint32_t> &slots)
{
	// A constexpr sampler's slot is a specialization constant, so it is part of the compiled pipeline's key: it must be
	// the same in every run or the pipeline cache misses (CoreAnimation's generic shader: 15 s again at every boot).
	// So the slot comes from the sampler's contents, and one state per contents lives as long as the process.
	struct Known { std::string key; AnaSamplerState *state; };
	static std::mutex m;
	static std::map<uint32_t, Known> known; // by group
	NSMutableArray *a = [NSMutableArray array];
	for (const air2spv::ConstSampler &c : info.constSamplers) {
		char key[256];
		snprintf(key, sizeof key, "%u %u %u %u %u %u %u %u %a %a %a %u %u", c.sAddress, c.tAddress, c.rAddress, c.minFilter, c.magFilter,
		         c.mipFilter, c.compare, c.maxAnisotropy, c.lodMin, c.lodMax, c.lodBias, c.borderColor, c.reduction);
		uint32_t groups = d.vk->fixedSamplerGroups, hash = 2166136261u, slot = UINT32_MAX, group = 0;
		for (const char *p = key; *p; p++) hash = (hash ^ (uint8_t)*p) * 16777619u;
		std::lock_guard<std::mutex> g(m);
		AnaSamplerState *have = nil;
		for (uint32_t i = 0; i < groups && !have && !group; i++) {
			uint32_t at = 1 + (hash + i) % groups;
			auto it = known.find(at);
			if (it == known.end()) group = at;
			else if (it->second.key == key) have = it->second.state;
		}
		if (have) {
			[a addObject:have];
			slots.push_back(have.slot);
			continue;
		}
		if (group) slot = group * ANA_SAMPLER_VARIANTS; // none left: an ordinary slot
		MTLSamplerDescriptor *sd = [MTLSamplerDescriptor new];
		sd.sAddressMode = (MTLSamplerAddressMode)c.sAddress;
		sd.tAddressMode = (MTLSamplerAddressMode)c.tAddress;
		sd.rAddressMode = (MTLSamplerAddressMode)c.rAddress;
		sd.minFilter = (MTLSamplerMinMagFilter)c.minFilter;
		sd.magFilter = (MTLSamplerMinMagFilter)c.magFilter;
		sd.mipFilter = (MTLSamplerMipFilter)c.mipFilter;
		sd.normalizedCoordinates = YES; // pixel coordinates are divided in the shader (03 §11.3)
		sd.compareFunction = (MTLCompareFunction)c.compare;
		sd.maxAnisotropy = c.maxAnisotropy;
		sd.lodMinClamp = c.lodMin;
		sd.lodMaxClamp = c.lodMax >= 65504.0f ? FLT_MAX : c.lodMax;
		sd.borderColor = (MTLSamplerBorderColor)c.borderColor;
		AnaSamplerState *s = [[AnaSamplerState alloc] initWithDevice:d descriptor:sd slot:slot];
		if (s && group) known[group] = {key, s};
		if (!s)
			return nil;
		[a addObject:s];
		slots.push_back(s.slot);
	}
	return a;
}

// ---- depth-stencil states ----

@implementation AnaDepthStencilState {
	AnaStencilFace _face[2];
}
- (instancetype)initWithDevice:(AnaDevice *)d descriptor:(MTLDepthStencilDescriptor *)desc
{
	if (!(self = [super initWithDevice:d]))
		return nil;
	self.label = desc.label;
	_depthWrite = desc.depthWriteEnabled;
	_depthCompare = desc.depthCompareFunction;
	_front = [desc.frontFaceStencil copy];
	_back = [desc.backFaceStencil copy];
	for (int k = 0; k < 2; k++)
		if (MTLStencilDescriptor *f = k ? _back : _front)
			_face[k] = {(uint32_t)f.stencilFailureOperation, (uint32_t)f.depthStencilPassOperation, (uint32_t)f.depthFailureOperation,
			            (uint32_t)f.stencilCompareFunction, f.readMask, f.writeMask};
	return self;
}
- (const AnaStencilFace &)face:(int)back { return _face[back]; }
- (id<MTLDevice>)device { return self.anaDevice; }
- (MTLResourceID)gpuResourceID { MTLResourceID r; r._impl = 0; return r; }
@end

// ---- render pipeline states ----

static const VkBlendFactor kBlend[] = {
	VK_BLEND_FACTOR_ZERO, VK_BLEND_FACTOR_ONE, VK_BLEND_FACTOR_SRC_COLOR, VK_BLEND_FACTOR_ONE_MINUS_SRC_COLOR,
	VK_BLEND_FACTOR_SRC_ALPHA, VK_BLEND_FACTOR_ONE_MINUS_SRC_ALPHA, VK_BLEND_FACTOR_DST_COLOR, VK_BLEND_FACTOR_ONE_MINUS_DST_COLOR,
	VK_BLEND_FACTOR_DST_ALPHA, VK_BLEND_FACTOR_ONE_MINUS_DST_ALPHA, VK_BLEND_FACTOR_SRC_ALPHA_SATURATE, VK_BLEND_FACTOR_CONSTANT_COLOR,
	VK_BLEND_FACTOR_ONE_MINUS_CONSTANT_COLOR, VK_BLEND_FACTOR_CONSTANT_ALPHA, VK_BLEND_FACTOR_ONE_MINUS_CONSTANT_ALPHA,
	VK_BLEND_FACTOR_SRC1_COLOR, VK_BLEND_FACTOR_ONE_MINUS_SRC1_COLOR, VK_BLEND_FACTOR_SRC1_ALPHA, VK_BLEND_FACTOR_ONE_MINUS_SRC1_ALPHA,
};
static VkBlendFactor blendFactor(MTLBlendFactor f) { return (unsigned)f < sizeof kBlend / sizeof kBlend[0] ? kBlend[f] : VK_BLEND_FACTOR_ONE; }

// debug (plist DumpShaders or environment ANATHEMA_METAL_DUMP_SHADERS = a name substring): a matching function's AIR and SPIR-V into /var/tmp/anashaders/
void anaDumpShader(const std::string &name, const std::vector<uint8_t> &air, const std::vector<uint32_t> &spv)
{
	static NSString *want = []() -> NSString * {
		NSDictionary *pl = [NSDictionary dictionaryWithContentsOfFile:@"/Library/Preferences/net.summyt.anathema.metal.plist"];
		if (const char *e = getenv("ANATHEMA_METAL_DUMP_SHADERS")) return (NSString *)@(e);
		return [pl[@"DumpShaders"] isKindOfClass:[NSString class]] ? (NSString *)pl[@"DumpShaders"] : nil;
	}();
	if (!want || name.find(want.UTF8String) == std::string::npos) return;
	mkdir("/var/tmp/anashaders", 0777);
	std::string base = "/var/tmp/anashaders/" + std::string(getprogname()) + "-" + name;
	if (FILE *f = fopen((base + ".air").c_str(), "wb")) { fwrite(air.data(), 1, air.size(), f); fclose(f); }
	if (FILE *f = fopen((base + ".spv").c_str(), "wb")) { fwrite(spv.data(), 4, spv.size(), f); fclose(f); }
	anaLog("shader dumped: %s (%zu bytes AIR, %zu SPIR-V words)", base.c_str(), air.size(), spv.size());
}

static const uint32_t kMaxViewports = 16; // Metal's limit, and what multiViewport promises

struct AnaColorTarget {
	MTLPixelFormat format = MTLPixelFormatInvalid;
	VkPipelineColorBlendAttachmentState blend{};
};

@interface AnaRenderPipeline (Debug)
- (NSString *)blendDesc;
@end

// An argument block is 26 lines of 64 bytes, of which a function reads a few: only those are written, and only when one
// of them changed. The others may hold anything (sink is never read)
static constexpr uint32_t argLine(uint32_t offset) { return 1u << (offset / 64); }
static_assert(sizeof(ana_args) == 26 * 64 && ANA_ARGS_OFF_ZEROS % 64 == 0 && ANA_ARGS_OFF_SAMPLER % 64 == 0, "ana_args in lines");

@implementation AnaRenderPipeline {
	VkShaderModule _gs[3]; // for points, lines, triangles: barycentric coordinates on devices without them, else null
	AnaHash _gsHash[3];
	AnaHash _modules[2];
	uint64_t _airs[2];
#ifdef ANA_RECORDER
	std::string _recipe;
#endif
	air2spv::KernelInfo _vsInfo, _fsInfo;
	AnaMemRef _vsConst, _fsConst;
	NSArray *_vsSamplers, *_fsSamplers; // constexpr samplers, kept alive with the pipeline
	std::vector<uint32_t> _vsSamplerSlots, _fsSamplerSlots;
	VkPipelineLayout _layout;
	VkShaderModule _vs, _fs;
	std::string _vsName, _fsName;
	AnaColorTarget _targets[8];
	uint32_t _targetCount;
	MTLPixelFormat _depthFormat, _stencilFormat;
	NSUInteger _samples;
	BOOL _alphaToCoverage, _alphaToOne, _rasterizes;
	std::vector<VkVertexInputAttributeDescription> _attrs;
	std::vector<VkVertexInputBindingDescription> _bindings;
	std::vector<VkVertexInputBindingDivisorDescriptionKHR> _divisors; // per-instance step rates above 1
	BOOL _dynStrides;                                                // a layout with MTLBufferLayoutStrideDynamic
	std::set<uint32_t> _dynStrideSet;                                // those bindings
	std::vector<uint32_t> _vertexBindings;
	std::vector<uint32_t> _sampledIdx[2], _writtenIdx[2];
	uint32_t _argLines[2], _usedBuffers[2];
	std::mutex _lock;
	std::map<AnaRenderVariantKey, VkPipeline> _variants;
	std::string _spvHash[2]; // of the vertex and the fragment function: names the pipeline from run to run
}

static VkShaderModule makeModule(AnaVk *vk, const std::vector<uint32_t> &spv)
{
	VkShaderModuleCreateInfo ci{VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO};
	ci.codeSize = spv.size() * 4;
	ci.pCode = spv.data();
	VkShaderModule m = VK_NULL_HANDLE;
	vk->vkCreateShaderModule(vk->dev, &ci, nullptr, &m);
	return m;
}

static AnaMemRef constUpload(AnaVk *vk, const std::vector<uint8_t> &bytes)
{
	if (bytes.empty())
		return nullptr;
	AnaAlloc a;
	if (!vk->alloc(bytes.size(), true, a))
		return nullptr;
	memcpy(a.map, bytes.data(), bytes.size());
	return std::make_shared<AnaMem>(a);
}

// what a stage is translated from (anaMakePipeline's airs)
static uint64_t airOf(const std::vector<uint8_t> &air, const std::string &name, const air2spv::Options &opt)
{
	const uint64_t o[] = {opt.samples, opt.alphaTargets, opt.linked.size()};
	return anaRough(anaRough(anaRough(1, air.data(), air.size()), name.data(), name.size()), o, sizeof o);
}

- (instancetype)initWithDevice:(AnaDevice *)d descriptor:(MTLRenderPipelineDescriptor *)desc error:(NSError **)error
{
	if (!(self = [super initWithDevice:d]))
		return nil;
	AnaVk *vk = d.vk;
	const uint64_t started = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
	self.label = desc.label;
	auto fail = [&](NSString *msg) {
		if (error) *error = anaError(MTLLibraryErrorDomain, MTLLibraryErrorUnsupported, @"%@", msg);
		anaLog("render pipeline: %s", msg.UTF8String);
		return (AnaRenderPipeline *)nil;
	};
	if (!vk->rendering)
		return fail(@"the Vulkan device has no dynamic rendering");
#ifdef ANA_RECORDER
	_recipe = anaRecipe(desc);
#endif
	id<MTLFunction> vf = desc.vertexFunction, ff = desc.fragmentFunction;
	if (!vf)
		return fail(@"no vertex function");
	air2spv::Options opt = anaTranslatorOptions(vk);
	std::vector<uint8_t> air = anaFunctionAIR(vf);
	opt.linked = anaLinkedFunctions(desc.vertexLinkedFunctions, "vertex");
	opt.samples = (uint32_t)std::max<NSUInteger>(1, desc.rasterSampleCount);
	std::vector<uint32_t> spv;
	std::string err;
	_vsName = vf.name.UTF8String;
	if (air.empty() || !air2spv::translate(air.data(), air.size(), _vsName, opt, spv, _vsInfo, err))
		return fail([NSString stringWithFormat:@"%@: %s", vf.name, air.empty() ? "no AIR" : err.c_str()]);
	anaDumpShader(_vsName, air, spv);
	anaNameless(spv);
	_vs = makeModule(vk, spv);
	const std::vector<uint32_t> vsSpv = opt.barycentricVarying ? spv : std::vector<uint32_t>();
	_modules[0] = anaHash(spv.data(), spv.size() * 4);
	_airs[0] = airOf(air, _vsName, opt);
	if (vk->fixedBindings) _spvHash[0] = AnaVk::pipelineKey({{spv.data(), spv.size() * 4}});
	_vsConst = constUpload(vk, _vsInfo.constantData);
	if (!(_vsSamplers = anaConstSamplers(d, _vsInfo, _vsSamplerSlots)))
		return fail(@"constexpr samplers of the vertex function");
	_rasterizes = desc.rasterizationEnabled && !_vsInfo.returnsVoid; // also without a fragment function: depth and stencil are still written
	if (ff && _rasterizes) {
		opt.firstBinding = (uint32_t)_vsInfo.bindings.size();
		opt.link = _vsInfo.varyings; // fragment inputs take the vertex outputs' locations (03 §14.4)
		for (uint32_t i = 0; i < 8; i++) // A8Unorm attachments are R8 images
			if (desc.colorAttachments[i].pixelFormat == MTLPixelFormatA8Unorm)
				opt.alphaTargets |= 1u << i;
		air = anaFunctionAIR(ff);
		opt.linked = anaLinkedFunctions(desc.fragmentLinkedFunctions, "fragment");
		_fsName = ff.name.UTF8String;
		if (air.empty() || !air2spv::translate(air.data(), air.size(), _fsName, opt, spv, _fsInfo, err)) {
			// a link error is Metal's pipeline creation error (T-AIR-52)
			if (error) *error = anaError(MTLLibraryErrorDomain, MTLLibraryErrorUnsupported, @"%@: %s", ff.name, err.c_str());
			anaLog("render pipeline: %s: %s (%zu linked functions%s%s)", _fsName.c_str(), err.c_str(), opt.linked.size(),
			       opt.linked.empty() ? "" : ", the first ", opt.linked.empty() ? "" : opt.linked[0].name.c_str());
			return nil;
		}
		anaDumpShader(_fsName, air, spv);
		// CoreAnimation makes one program that can draw everything (18000 of the card's instructions) on a queue of its own and
		// draws with it as soon as it is there, until the small ones are. VMware's renderer compiles it for 12 to 30 s with the
		// whole card standing still, at every start of WindowServer; two of them are more than the 60 s after which the card
		// counts as lost. An error would end WindowServer. While this one isn't ready CoreAnimation makes the small ones where it
		// needs them, 10 to 400 ms each: so on this card it never gets ready.
		if (spv.size() > 80000 && [self.label hasPrefix:@"com.apple.coreanimation."] && vk->driverPath.find("libvulkan_svga3d") != std::string::npos &&
		    !strcmp(dispatch_queue_get_label(DISPATCH_CURRENT_QUEUE_LABEL) ?: "", "com.apple.coreanimation.pipelines")) {
			anaLog("render pipeline: %s, %zu words, is too large for this card: CoreAnimation goes on without it", self.label.UTF8String, spv.size());
			spv = {}, air = {};
			for (;;)
				pause();
		}
		if (opt.barycentricVarying && air2spv::readsBarycentricVarying(spv))
			for (unsigned corners = 1; corners <= 3; corners++) {
				std::vector<uint32_t> gs;
				if (!air2spv::barycentricGeometry(vsSpv, spv, corners, vk->features.shaderTessellationAndGeometryPointSize, gs, err)) {
					anaLog("render pipeline: %s: %s", _fsName.c_str(), err.c_str());
					return fail(@(err.c_str()));
				}
				_gs[corners - 1] = makeModule(vk, gs);
				_gsHash[corners - 1] = anaHash(gs.data(), gs.size() * 4);
				if (corners == 3) anaLog("render pipeline: %s: barycentric coordinates by a geometry shader of %zu words", _fsName.c_str(), gs.size());
			}
		anaNameless(spv);
		_fs = makeModule(vk, spv);
		_modules[1] = anaHash(spv.data(), spv.size() * 4);
		_airs[1] = airOf(air, _fsName, opt);
		if (vk->fixedBindings) _spvHash[1] = AnaVk::pipelineKey({{spv.data(), spv.size() * 4}});
		_fsConst = constUpload(vk, _fsInfo.constantData);
		if (!(_fsSamplers = anaConstSamplers(d, _fsInfo, _fsSamplerSlots)))
			return fail(@"constexpr samplers of the fragment function");
	}
	for (int s = 0; s < 2; s++) {
		const air2spv::KernelInfo &f = s ? _fsInfo : _vsInfo;
		uint32_t &lines = _argLines[s];
		lines = argLine(ANA_ARGS_OFF_CONST) | argLine(ANA_ARGS_OFF_ZEROS);
		for (auto &b : f.buffers)
			if (b.index < ANA_MAX_BUFFERS) {
				lines |= argLine(ANA_ARGS_OFF_ADDR + 8 * b.index) | argLine(ANA_ARGS_OFF_LEN + 4 * b.index);
				_usedBuffers[s] |= 1u << b.index;
			}
		for (auto &t : f.textures)
			for (uint32_t k = t.index; k < t.index + t.count && k < ANA_MAX_TEXTURES; k++)
				lines |= argLine(ANA_ARGS_OFF_TEXTURE + 4 * k) | argLine(ANA_ARGS_OFF_TEXSTORAGE + 4 * k);
		if (!f.samplers.empty()) lines |= argLine(ANA_ARGS_OFF_SAMPLER);
	}
	if (!(_layout = vk->layoutFor(_vsInfo.bindings, _fsInfo.bindings)))
		return fail(@"too many textures and samplers for this device");
	for (int s = 0; s < 2; s++)
		for (auto &t : (s ? _fsInfo : _vsInfo).textures)
			for (uint32_t k = 0; !t.unused && k < t.count && t.index + k < ANA_MAX_TEXTURES; k++) _sampledIdx[s].push_back(t.index + k);
	_writtenIdx[0] = anaWrittenIndices(_vsInfo);
	_writtenIdx[1] = anaWrittenIndices(_fsInfo);
	_targetCount = 0;
	for (uint32_t i = 0; i < 8; i++) {
		MTLRenderPipelineColorAttachmentDescriptor *c = desc.colorAttachments[i];
		AnaColorTarget &t = _targets[i];
		t.format = c.pixelFormat;
		if (t.format == MTLPixelFormatInvalid)
			continue;
		_targetCount = i + 1;
		const AnaFormat *f = anaFormat(t.format);
		if (!f)
			return fail([NSString stringWithFormat:@"colour attachment %u: pixel format %lu", i, (unsigned long)t.format]);
		// a format the device cannot render to must not get as far as the driver (Venus's host side died of it)
		VkFormatProperties fp{};
		vk->vkGetPhysicalDeviceFormatProperties(vk->phys, f->vk, &fp);
		if (!(fp.optimalTilingFeatures & VK_FORMAT_FEATURE_COLOR_ATTACHMENT_BIT))
			return fail([NSString stringWithFormat:@"colour attachment %u: pixel format %lu is not color renderable", i, (unsigned long)t.format]);
		if (c.blendingEnabled && f->kind == 'f' && !(fp.optimalTilingFeatures & VK_FORMAT_FEATURE_COLOR_ATTACHMENT_BLEND_BIT))
			return fail([NSString stringWithFormat:@"colour attachment %u: pixel format %lu is not blendable", i, (unsigned long)t.format]);
		VkPipelineColorBlendAttachmentState &b = t.blend;
		b.blendEnable = c.blendingEnabled && f->kind == 'f';
		if (b.blendEnable && _fsInfo.stencilByBits) // stencilBits: draws the colours several times
			return fail([NSString stringWithFormat:@"colour attachment %u: blending beside a stencil value from the fragment function, on this card", i]);
		b.srcColorBlendFactor = blendFactor(c.sourceRGBBlendFactor);
		b.dstColorBlendFactor = blendFactor(c.destinationRGBBlendFactor);
		b.colorBlendOp = (VkBlendOp)c.rgbBlendOperation;
		b.srcAlphaBlendFactor = blendFactor(c.sourceAlphaBlendFactor);
		b.dstAlphaBlendFactor = blendFactor(c.destinationAlphaBlendFactor);
		b.alphaBlendOp = (VkBlendOp)c.alphaBlendOperation;
		// Metal: red 8, green 4, blue 2, alpha 1; Vulkan the reverse (R4.9.21)
		MTLColorWriteMask m = c.writeMask;
		if (t.format == MTLPixelFormatA8Unorm) { // alpha lives in the red channel: its factors, operation and mask go there
			auto inRed = [](VkBlendFactor f) {
				return f == VK_BLEND_FACTOR_DST_ALPHA ? VK_BLEND_FACTOR_DST_COLOR : f == VK_BLEND_FACTOR_ONE_MINUS_DST_ALPHA ? VK_BLEND_FACTOR_ONE_MINUS_DST_COLOR
				     : f == VK_BLEND_FACTOR_CONSTANT_COLOR ? VK_BLEND_FACTOR_CONSTANT_ALPHA : f == VK_BLEND_FACTOR_ONE_MINUS_CONSTANT_COLOR ? VK_BLEND_FACTOR_ONE_MINUS_CONSTANT_ALPHA
				     : f == VK_BLEND_FACTOR_SRC_ALPHA_SATURATE ? VK_BLEND_FACTOR_ONE : f;
			};
			b.srcColorBlendFactor = inRed(b.srcAlphaBlendFactor);
			b.dstColorBlendFactor = inRed(b.dstAlphaBlendFactor);
			b.colorBlendOp = b.alphaBlendOp;
			m = (m & MTLColorWriteMaskAlpha) ? MTLColorWriteMaskRed : 0;
		}
		b.colorWriteMask = ((m & MTLColorWriteMaskRed) ? VK_COLOR_COMPONENT_R_BIT : 0) | ((m & MTLColorWriteMaskGreen) ? VK_COLOR_COMPONENT_G_BIT : 0) |
		                   ((m & MTLColorWriteMaskBlue) ? VK_COLOR_COMPONENT_B_BIT : 0) | ((m & MTLColorWriteMaskAlpha) ? VK_COLOR_COMPONENT_A_BIT : 0);
	}
	_depthFormat = desc.depthAttachmentPixelFormat;
	_stencilFormat = desc.stencilAttachmentPixelFormat;
	_samples = std::max<NSUInteger>(1, desc.rasterSampleCount);
	_alphaToCoverage = desc.alphaToCoverageEnabled;
	_alphaToOne = desc.alphaToOneEnabled;

	// vertex input from the vertex descriptor (03 §14.1, R4.9.24): the Vulkan binding is the Metal buffer index
	MTLVertexDescriptor *vd = desc.vertexDescriptor;
	std::set<uint32_t> used;
	for (auto &in : _vsInfo.vertexInputs) {
		MTLVertexAttributeDescriptor *a = vd ? vd.attributes[in.location] : nil;
		if (!a || a.format == MTLVertexFormatInvalid)
			return fail([NSString stringWithFormat:@"vertex attribute %u has no format in the vertex descriptor", in.location]);
		VkFormat vf2 = anaVertexFormat(a.format);
		VkFormatProperties fp{};
		if (vf2 != VK_FORMAT_UNDEFINED)
			vk->vkGetPhysicalDeviceFormatProperties(vk->phys, vf2, &fp);
		if (VkFormat scaled = in.kind == 'f' ? anaScaledFormat(vf2) : VK_FORMAT_UNDEFINED; scaled != VK_FORMAT_UNDEFINED) { // whole numbers for a float: 3 is 3.0 (WebGL's vertexAttribPointer without normalizing)
			VkFormatProperties sp{};
			vk->vkGetPhysicalDeviceFormatProperties(vk->phys, scaled, &sp);
			if (sp.bufferFeatures & VK_FORMAT_FEATURE_VERTEX_BUFFER_BIT)
				vf2 = scaled, fp = sp;
		}
		if (vf2 == VK_FORMAT_UNDEFINED || !(fp.bufferFeatures & VK_FORMAT_FEATURE_VERTEX_BUFFER_BIT))
			return fail([NSString stringWithFormat:@"vertex format %lu (attribute %u) is not a Vulkan vertex format on this device",
			                                       (unsigned long)a.format, in.location]);
		_attrs.push_back({in.location, (uint32_t)a.bufferIndex, vf2, (uint32_t)a.offset});
		used.insert((uint32_t)a.bufferIndex);
	}
	for (uint32_t bi : used) {
		MTLVertexBufferLayoutDescriptor *l = vd.layouts[bi];
		uint32_t stride = (uint32_t)l.stride;
		bool dynStride = l.stride == MTLBufferLayoutStrideDynamic; // set per binding with setVertexBuffer:offset:attributeStride:
		if (dynStride)
			stride = 0;
		VkVertexInputRate rate = VK_VERTEX_INPUT_RATE_VERTEX;
		if (l.stepFunction == MTLVertexStepFunctionPerInstance) {
			rate = VK_VERTEX_INPUT_RATE_INSTANCE;
			if (l.stepRate == 0)
				return fail(@"per-instance step rate 0");
			if (l.stepRate != 1) {
				if (!vk->divisor)
					return fail(@"per-instance step rate above 1 without VK_KHR_vertex_attribute_divisor");
				_divisors.push_back({bi, (uint32_t)l.stepRate});
			}
		} else if (l.stepFunction == MTLVertexStepFunctionConstant) {
			stride = 0; // every vertex and instance reads the element at the buffer offset (03-T2-15)
			dynStride = false;
		} else if (l.stepFunction != MTLVertexStepFunctionPerVertex)
			return fail([NSString stringWithFormat:@"vertex step function %lu", (unsigned long)l.stepFunction]);
		if (dynStride) {
			_dynStrides = YES;
			_dynStrideSet.insert(bi);
		}
		_bindings.push_back({bi, stride, rate});
		_vertexBindings.push_back(bi);
	}
	// Compile the variant a pass with the descriptor's formats will use now: a Metal pipeline state is compiled when the
	// client gets it. Left to the first draw, the compile stalled the frame (and on Venus all submits) instead of
	// CoreAnimation's pipeline queue, which exists to wait for this.
	AnaRenderVariantKey key{};
	for (uint32_t i = 0; i < _targetCount; i++)
		if (const AnaFormat *f = anaFormat(_targets[i].format)) key.color[i] = (int)f->vk;
	if (const AnaFormat *f = _depthFormat != MTLPixelFormatInvalid ? anaFormat(_depthFormat) : nullptr) key.depth = (int)f->vk;
	if (const AnaFormat *f = _stencilFormat != MTLPixelFormatInvalid ? anaFormat(_stencilFormat) : nullptr) key.stencil = (int)f->vk;
	key.topologyClass = desc.inputPrimitiveTopology == MTLPrimitiveTopologyClassPoint  ? VK_PRIMITIVE_TOPOLOGY_POINT_LIST
	                  : desc.inputPrimitiveTopology == MTLPrimitiveTopologyClassLine ? VK_PRIMITIVE_TOPOLOGY_LINE_LIST
	                                                                                  : VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST;
	key.fill = (int)MTLTriangleFillModeFill;
	key.depthClamp = (int)MTLDepthClipModeClip;
	const uint64_t translated = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
	[self variant:key];
	const uint64_t done = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
	if (done - started > 8000000) { // half a frame: worth knowing whose time it was
		char thread[64] = "";
		pthread_getname_np(pthread_self(), thread, sizeof thread);
		anaLog("pipeline %s / %s made in %.1f ms (translated %.1f, compiled %.1f) on %s %s", _vsName.c_str(), self.label.length ? self.label.UTF8String : _fsName.c_str(),
		       (done - started) / 1e6, (translated - started) / 1e6, (done - translated) / 1e6, pthread_main_np() ? "the main thread" : thread,
		       dispatch_queue_get_label(DISPATCH_CURRENT_QUEUE_LABEL) ?: "");
	}
	return self;
}

- (void)dealloc
{
	AnaVk *vk = AnaVk::get();
	for (auto &v : _variants)
		vk->vkDestroyPipeline(vk->dev, v.second, nullptr);
	if (_vs) vk->vkDestroyShaderModule(vk->dev, _vs, nullptr);
	if (_fs) vk->vkDestroyShaderModule(vk->dev, _fs, nullptr);
	for (VkShaderModule g : _gs) if (g) vk->vkDestroyShaderModule(vk->dev, g, nullptr);
}

- (air2spv::KernelInfo)vsInfo { return _vsInfo; }
- (air2spv::KernelInfo)fsInfo { return _fsInfo; }
- (NSString *)blendDesc // debug: each colour target's blend state, "[b src/dst rgb, src/dst a, ops; mask]"; formats
{
	NSMutableString *d = [NSMutableString string];
	for (uint32_t i = 0; i < (_targetCount ? _targetCount : 1); i++) {
		const VkPipelineColorBlendAttachmentState &b = _targets[i].blend;
		[d appendFormat:@"%s[%s %d/%d %d/%d op %d/%d m%x f%lu]", i ? " " : "", b.blendEnable ? "b" : "-", b.srcColorBlendFactor,
		                b.dstColorBlendFactor, b.srcAlphaBlendFactor, b.dstAlphaBlendFactor, b.colorBlendOp, b.alphaBlendOp,
		                b.colorWriteMask, (unsigned long)_targets[i].format];
	}
	[d appendFormat:@" depth %lu stencil %lu", (unsigned long)_depthFormat, (unsigned long)_stencilFormat];
	return d;
}
- (const std::vector<uint32_t> &)sampledIndices:(int)stage { return _sampledIdx[stage]; }
- (bool)stencilByBits { return _fsInfo.stencilByBits; }
- (const std::vector<uint32_t> &)writtenIndices:(int)stage { return _writtenIdx[stage]; }
- (uint32_t)fetchedTargets { return _fsInfo.fetchedTargets; }
- (BOOL)dynamicStrides { return _dynStrides; }
- (uint32_t)staticStrideOf:(uint32_t)binding // UINT32_MAX: dynamic
{
	for (auto &b : _bindings)
		if (b.binding == binding)
			return _dynStrideSet.count(binding) ? UINT32_MAX : b.stride;
	return 0;
}
- (uint64_t)constAddr:(int)stage { const AnaMemRef &m = stage ? _fsConst : _vsConst; return m ? m->a.addr : 0; }
- (uint32_t)argLines:(int)stage { return _argLines[stage]; }
- (uint32_t)usedBuffers:(int)stage { return _usedBuffers[stage]; }
- (const std::vector<uint32_t> &)vertexBindings { return _vertexBindings; }
- (VkPipelineLayout)layout { return _layout; }
- (AnaVk::StageBindings)stageBindings:(int)s args:(const ana_args *)a { return {s ? &_fsInfo.bindings : &_vsInfo.bindings, a, s ? &_fsSamplerSlots : &_vsSamplerSlots}; }
- (MTLPixelFormat)depthFormat { return _depthFormat; }
- (MTLPixelFormat)stencilFormat { return _stencilFormat; }
- (BOOL)rasterizes { return _rasterizes; }
- (id<MTLDevice>)device { return self.anaDevice; }
- (MTLResourceID)gpuResourceID { MTLResourceID r; r._impl = 0; return r; }
- (BOOL)supportIndirectCommandBuffers { return NO; }
- (NSUInteger)maxTotalThreadsPerObject { return 0; }
- (NSUInteger)maxTotalThreadsPerMeshThreadgroup { return 0; }
- (NSUInteger)objectThreadExecutionWidth { return 0; }
- (NSUInteger)imageblockSampleLength { return 0; }
- (MTLShaderValidation)shaderValidation { return MTLShaderValidationDefault; }

// shaderjob.mm: colour formats 0 to 7, depth, stencil, topology, fill, clip, as recorder.mm writes them
- (void)anaMakeVariant:(const int *)v
{
	AnaRenderVariantKey k{};
	for (int i = 0; i < 8; i++) k.color[i] = v[i];
	k.depth = v[8], k.stencil = v[9], k.topologyClass = v[10], k.fill = v[11], k.depthClamp = v[12];
	[self variant:k];
}

- (VkPipeline)variant:(const AnaRenderVariantKey &)key
{
	std::lock_guard<std::mutex> g(_lock);
	auto it = _variants.find(key);
	if (it != _variants.end())
		return it->second;
	VkPipeline p = VK_NULL_HANDLE;
	VkResult r;
	if (!self.anaDevice.vk->fixedBindings) {
		r = [self create:key pipeline:&p];
	} else {
		std::string id = AnaVk::pipelineKey({{_spvHash[0].data(), _spvHash[0].size()}, {_spvHash[1].data(), _spvHash[1].size()}, {&key.topologyClass, sizeof key.topologyClass},
		                                     {&key.fill, sizeof key.fill}, {&key.depthClamp, sizeof key.depthClamp}, {key.color.data(), sizeof key.color},
		                                     {&key.depth, sizeof key.depth}, {&key.stencil, sizeof key.stencil}, {&_samples, sizeof _samples}});
		std::string name = self.label.length ? self.label.UTF8String : _fsName.c_str();
		AnaRenderVariantKey k = key;
		r = self.anaDevice.vk->compileLimited([self, k](VkPipeline *out) { return [self create:k pipeline:out]; }, name, id, &p, [self, k](VkPipeline late) {
			std::lock_guard<std::mutex> g2(self->_lock);
			self->_variants[k] = late;
		});
	}
	if (r != VK_SUCCESS)
		anaLog("vkCreateGraphicsPipelines (%s, %s): %d", _vsName.c_str(), _fsName.c_str(), r);
	_variants[key] = p;
	return p;
}

// on a compiler thread, perhaps after everybody stopped waiting
- (VkResult)create:(const AnaRenderVariantKey &)key pipeline:(VkPipeline *)p
{
	AnaVk *vk = self.anaDevice.vk;
	VkPipelineShaderStageCreateInfo st[3] = {{VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO}, {VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO}, {VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO}};
	// constexpr samplers: their bindless indices (abi.h ANA_SPEC_CONST_SAMPLER)
	std::vector<VkSpecializationMapEntry> vsEnts, fsEnts;
	for (uint32_t k = 0; k < _vsSamplerSlots.size(); k++) vsEnts.push_back({ANA_SPEC_CONST_SAMPLER + k, 4 * k, 4});
	for (uint32_t k = 0; k < _fsSamplerSlots.size(); k++) fsEnts.push_back({ANA_SPEC_CONST_SAMPLER + k, 4 * k, 4});
	VkSpecializationInfo vsSpec{(uint32_t)vsEnts.size(), vsEnts.data(), 4 * _vsSamplerSlots.size(), _vsSamplerSlots.data()};
	VkSpecializationInfo fsSpec{(uint32_t)fsEnts.size(), fsEnts.data(), 4 * _fsSamplerSlots.size(), _fsSamplerSlots.data()};
	st[0].stage = VK_SHADER_STAGE_VERTEX_BIT;
	st[0].module = _vs;
	st[0].pName = "main";
	st[0].pSpecializationInfo = vsEnts.empty() ? nullptr : &vsSpec;
	uint32_t nst = 1;
	if (_fs) {
		st[1].stage = VK_SHADER_STAGE_FRAGMENT_BIT;
		st[1].module = _fs;
		st[1].pName = "main";
		st[1].pSpecializationInfo = fsEnts.empty() ? nullptr : &fsSpec;
		nst = 2;
	}
	AnaHash modules[3] = {_modules[0], _modules[1]};
	uint64_t airs[3] = {_airs[0], _airs[1]};
	const int gk = key.topologyClass == VK_PRIMITIVE_TOPOLOGY_POINT_LIST ? 0 : key.topologyClass == VK_PRIMITIVE_TOPOLOGY_LINE_LIST ? 1 : 2;
	if (_fs && _gs[gk]) {
		st[2].stage = VK_SHADER_STAGE_GEOMETRY_BIT;
		st[2].module = _gs[gk];
		st[2].pName = "main";
		modules[2] = _gsHash[gk];
		memcpy(&airs[2], _gsHash[gk].data(), sizeof airs[2]);
		nst = 3;
	}
	VkPipelineVertexInputStateCreateInfo vin{VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO};
	vin.vertexBindingDescriptionCount = (uint32_t)_bindings.size();
	vin.pVertexBindingDescriptions = _bindings.data();
	vin.vertexAttributeDescriptionCount = (uint32_t)_attrs.size();
	vin.pVertexAttributeDescriptions = _attrs.data();
	VkPipelineVertexInputDivisorStateCreateInfoKHR div{VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_DIVISOR_STATE_CREATE_INFO_KHR};
	if (!_divisors.empty()) {
		div.vertexBindingDivisorCount = (uint32_t)_divisors.size();
		div.pVertexBindingDivisors = _divisors.data();
		vin.pNext = &div;
	}
	VkPipelineInputAssemblyStateCreateInfo ia{VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO};
	ia.topology = (VkPrimitiveTopology)key.topologyClass;
	VkPipelineViewportStateCreateInfo vp{VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO};
	VkPipelineRasterizationStateCreateInfo rs{VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO};
	rs.depthClampEnable = key.depthClamp == MTLDepthClipModeClamp && vk->features.depthClamp;
	rs.rasterizerDiscardEnable = !_rasterizes;
	rs.polygonMode = key.fill == MTLTriangleFillModeLines && vk->features.fillModeNonSolid ? VK_POLYGON_MODE_LINE : VK_POLYGON_MODE_FILL;
	rs.lineWidth = 1;
	VkPipelineMultisampleStateCreateInfo ms{VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO};
	ms.rasterizationSamples = (VkSampleCountFlagBits)_samples;
	ms.alphaToCoverageEnable = _alphaToCoverage;
	ms.alphaToOneEnable = _alphaToOne && vk->features.alphaToOne;
	VkPipelineDepthStencilStateCreateInfo ds{VK_STRUCTURE_TYPE_PIPELINE_DEPTH_STENCIL_STATE_CREATE_INFO};
	VkPipelineColorBlendAttachmentState blends[8];
	VkFormat formats[8];
	// the pass's formats (R4.7.46): outputs to attachments the pass lacks, or holds in another format, are dropped
	uint32_t ncolor = 0;
	for (uint32_t i = 0; i < 8; i++)
		if (key.color[i]) ncolor = i + 1;
	for (uint32_t i = 0; i < ncolor; i++) {
		const AnaFormat *f = i < _targetCount ? anaFormat(_targets[i].format) : nullptr;
		formats[i] = (VkFormat)key.color[i];
		if (f && f->vk == formats[i])
			blends[i] = _targets[i].blend;
		else
			blends[i] = VkPipelineColorBlendAttachmentState{}; // writes nothing
	}
	VkPipelineColorBlendStateCreateInfo cb{VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO};
	cb.attachmentCount = ncolor;
	cb.pAttachments = blends;
	static const VkDynamicState dyn[] = {
		VK_DYNAMIC_STATE_VIEWPORT_WITH_COUNT, VK_DYNAMIC_STATE_SCISSOR_WITH_COUNT, VK_DYNAMIC_STATE_CULL_MODE, VK_DYNAMIC_STATE_FRONT_FACE,
		VK_DYNAMIC_STATE_PRIMITIVE_TOPOLOGY, VK_DYNAMIC_STATE_DEPTH_TEST_ENABLE, VK_DYNAMIC_STATE_DEPTH_WRITE_ENABLE,
		VK_DYNAMIC_STATE_DEPTH_COMPARE_OP, VK_DYNAMIC_STATE_STENCIL_TEST_ENABLE, VK_DYNAMIC_STATE_STENCIL_OP,
		VK_DYNAMIC_STATE_STENCIL_COMPARE_MASK, VK_DYNAMIC_STATE_STENCIL_WRITE_MASK, VK_DYNAMIC_STATE_STENCIL_REFERENCE,
		VK_DYNAMIC_STATE_DEPTH_BIAS, VK_DYNAMIC_STATE_DEPTH_BIAS_ENABLE, VK_DYNAMIC_STATE_BLEND_CONSTANTS,
		VK_DYNAMIC_STATE_PRIMITIVE_RESTART_ENABLE,
	};
	std::vector<VkDynamicState> dynv(dyn, dyn + sizeof dyn / sizeof dyn[0]);
	if (vk->feedbackLoop)
		dynv.push_back(VK_DYNAMIC_STATE_ATTACHMENT_FEEDBACK_LOOP_ENABLE_EXT);
	if (_dynStrides)
		dynv.push_back(VK_DYNAMIC_STATE_VERTEX_INPUT_BINDING_STRIDE);
	VkPipelineDynamicStateCreateInfo dsi{VK_STRUCTURE_TYPE_PIPELINE_DYNAMIC_STATE_CREATE_INFO};
	dsi.dynamicStateCount = (uint32_t)dynv.size();
	dsi.pDynamicStates = dynv.data();
	VkPipelineRenderingCreateInfo rci{VK_STRUCTURE_TYPE_PIPELINE_RENDERING_CREATE_INFO};
	rci.colorAttachmentCount = ncolor;
	rci.pColorAttachmentFormats = formats;
	rci.depthAttachmentFormat = (VkFormat)key.depth;
	rci.stencilAttachmentFormat = (VkFormat)key.stencil;
	VkGraphicsPipelineCreateInfo gp{VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO, &rci};
	gp.stageCount = nst;
	gp.pStages = st;
	gp.pVertexInputState = &vin;
	gp.pInputAssemblyState = &ia;
	gp.pViewportState = &vp;
	gp.pRasterizationState = &rs;
	gp.pMultisampleState = &ms;
	gp.pDepthStencilState = &ds;
	gp.pColorBlendState = &cb;
	gp.pDynamicState = &dsi;
	gp.layout = _layout;
	if (vk->fixedBindings) // a layout of its own, which the shared list doesn't know
		return vk->vkCreateGraphicsPipelines(vk->dev, vk->pipelineCache, 1, &gp, nullptr, p);
#ifdef ANA_RECORDER
	const uint64_t t0 = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
#endif
	VkResult r = anaMakePipeline(vk, &gp, nullptr, modules, airs, p, self.label.length ? self.label.UTF8String : _fsName.c_str());
#ifdef ANA_RECORDER
	std::string what;
	for (int f : key.color) what += std::to_string(f) + " ";
	for (int f : {(int)key.depth, (int)key.stencil, (int)key.topologyClass, (int)key.fill, (int)key.depthClamp}) what += std::to_string(f) + " ";
	anaRecord("v", clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - t0, what + "| " + _recipe);
#endif
	return r;
}
@end

// ---- the render command encoder ----

struct AnaBinding {
	__unsafe_unretained AnaBuffer *buf = nil; // kept alive like texObj; nil with vkbuf set: setBytes data in the command buffer's upload memory
	VkBuffer vkbuf = VK_NULL_HANDLE; // for vertex input
	uint64_t vkoff = 0;
	uint32_t stride = 0; // setVertexBuffer:offset:attributeStride: (dynamic-stride layouts)
};

struct AnaStage {
	AnaBinding buffers[ANA_MAX_BUFFERS];
	ana_args args{}; // textures and samplers: 0 = the null descriptors and the default sampler (abi.h)
	__unsafe_unretained AnaTexture *texObj[ANA_MAX_TEXTURES] = {}; // kept alive by the command buffer
	// the function's argument block as last uploaded, and which of its lines (argLine) are as args has them now, but for
	// the buffers in movedBuffers (bit n): CoreAnimation moves only the offset of its vertex data between most draws,
	// which vertex functions do not read through the block, though its entry shares a line with others
	uint64_t block = 0;
	uint32_t fresh = 0, movedBuffers = 0;
};

@interface AnaRenderEncoder : AnaObject <MTLRenderCommandEncoder>
- (instancetype)initWithCommandBuffer:(AnaCommandBuffer *)cb descriptor:(MTLRenderPassDescriptor *)d;
@end

// [array objectAtIndexedSubscript:] makes the descriptors a pass does not use, seven objects for every pass;
// Metal's own array can also be asked for what is there (nil: nothing)
@interface NSObject (AnaPassDescriptor)
- (id)_descriptorAtIndex:(NSUInteger)i;
@end
static MTLRenderPassColorAttachmentDescriptor *colorAttachment(MTLRenderPassColorAttachmentDescriptorArray *a, uint32_t i)
{
	static const bool asks = [a respondsToSelector:@selector(_descriptorAtIndex:)];
	return asks ? [(NSObject *)a _descriptorAtIndex:i] : a[i];
}

@implementation AnaRenderEncoder {
	AnaTexture *_dumpTarget; // debug: colour attachment 0, dumped at endEncoding (anaDumpWanted)
	NSMutableString *_dumpPipes; // the pipelines the pass used, for the dump's log line
	NSMutableSet *_dumpSampled;  // debug: textures the pass samples that match DumpTargets, dumped after the pass
	AnaCommandBuffer *_cb;
	AnaVk *_vk;
	VkCommandBuffer _vkcb;
	BOOL _ended;
	AnaRenderPipeline *_pipe;
	AnaBoundState *_b; // what the command buffer has been told already
	// the last pipeline lookup: a map under a lock otherwise
	__unsafe_unretained AnaRenderPipeline *_variantOf;
	AnaRenderVariantKey _variantKey;
	VkPipeline _variant;
	BOOL _loopChecked, _samplesTarget; // prepareLoop's answer for the pipeline and textures as they are
	AnaStage *_stage; // vertex, fragment; the command buffer's memory
	uint32_t _rtW, _rtH;
	std::vector<MTLViewport> _viewports;
	std::vector<MTLScissorRect> _scissors;
	MTLCullMode _cull;
	MTLWinding _winding;
	MTLTriangleFillMode _fill;
	MTLDepthClipMode _depthClip;
	float _bias[3];
	AnaDepthStencilState *_dss;
	uint32_t _stencilRef[2];
	float _blend[4];
	BOOL _dirty, _dirtyView, _hasDepth, _hasStencil; // _dirtyView: viewports and scissors; _dirty: the other dynamic state
	NSMutableArray<AnaTexture *> *_written; // attachments and resolve targets: IOSurface write-back at the end
	VkImageView _colorViews[8];             // the pass's colour attachments, for framebuffer fetch (set 1)
	AnaRenderVariantKey _passKey;           // its attachment formats
	VkDescriptorSet _fetchSet;
	// the open rendering, to end and begin it again in the middle of the pass (splitPass)
	VkRenderingInfo _ri;
	VkRenderingAttachmentInfo _riColors[8], _riDepth, _riStencil;
	std::shared_ptr<AnaImage> _colorImgs[8];
	BOOL _loop;         // the pass samples a colour target: targets in the feedback-loop layout from here on
	BOOL _needBarrier;  // textureBarrier since the last split: the next draw that samples a target must see earlier draws
	BOOL _loopReported;
	BOOL _surfaces; // a texture over an IOSurface was bound
	// visibility results (occlusion queries): one query per setVisibilityResultMode span, summed per offset at completion
	AnaBuffer *_visBuf;
	VkQueryPool _qpool;
	uint32_t _qcount;
	BOOL _qactive;
	MTLVisibilityResultMode _visMode;
	std::vector<std::pair<NSUInteger, uint32_t>> _queries; // (offset, query)
}

- (instancetype)initWithCommandBuffer:(AnaCommandBuffer *)cb descriptor:(MTLRenderPassDescriptor *)d
{
	if (!(self = [super initWithDevice:(AnaDevice *)cb.device]))
		return nil;
	_cb = cb;
	_vk = self.anaDevice.vk;
	_written = [NSMutableArray array];
	_visBuf = (AnaBuffer *)d.visibilityResultBuffer;
	if (_visBuf) [cb keepBuffer:_visBuf];
	if (anaDumpWanted((AnaTexture *)d.colorAttachments[0].texture))
		_dumpTarget = (AnaTexture *)d.colorAttachments[0].texture;
	// attachments (R4.8.1-R4.8.7)
	VkRenderingAttachmentInfo colors[8];
	uint32_t ncolor = 0;
	uint32_t w = UINT32_MAX, h = UINT32_MAX;
	const uint32_t passLayers = (uint32_t)std::max<NSUInteger>(1, d.renderTargetArrayLength); // [[render_target_array_index]]
	auto dims = [&](AnaTexture *t, NSUInteger level) {
		w = std::min<uint32_t>(w, (uint32_t)std::max<NSUInteger>(1, t.width >> level));
		h = std::min<uint32_t>(h, (uint32_t)std::max<NSUInteger>(1, t.height >> level));
	};
	auto loadOp = [](MTLLoadAction a) {
		return a == MTLLoadActionLoad ? VK_ATTACHMENT_LOAD_OP_LOAD : a == MTLLoadActionClear ? VK_ATTACHMENT_LOAD_OP_CLEAR : VK_ATTACHMENT_LOAD_OP_DONT_CARE;
	};
	MTLRenderPassColorAttachmentDescriptorArray *attachments = d.colorAttachments;
	for (uint32_t i = 0; i < 8; i++) {
		MTLRenderPassColorAttachmentDescriptor *c = colorAttachment(attachments, i);
		AnaTexture *t = (AnaTexture *)c.texture;
		VkRenderingAttachmentInfo &a = colors[i];
		a = {VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO};
		if (t && !(t.img->usage & VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT)) {
			anaLog("render pass: colour attachment %u (pixel format %lu) is not a render target on this device: left out", i, (unsigned long)t.pixelFormat);
			t = nil;
		}
		if (!t)
			continue;
		ncolor = i + 1;
		[cb keepObject:t];
		if (c.loadAction == MTLLoadActionLoad)
			[cb useTexture:t];
		else if (t.hasSurface)
			[t surfaceReplaced];
		dims(t, c.level);
		a.imageView = [t attachmentView:(uint32_t)c.level layer:(uint32_t)(t.textureType == MTLTextureType3D ? c.depthPlane : c.slice)
		                               count:passLayers];
		_colorViews[i] = a.imageView;
		_colorImgs[i] = t.img;
		_passKey.color[i] = (int)t.format->vk;
		a.imageLayout = VK_IMAGE_LAYOUT_GENERAL;
		a.loadOp = loadOp(c.loadAction);
		// Unknown and DontCare are kept as Store: always an outcome Metal allows (R4.7.38)
		a.storeOp = VK_ATTACHMENT_STORE_OP_STORE;
		MTLClearColor cc = c.clearColor;
		if (t.pixelFormat == MTLPixelFormatA8Unorm) {
			a.clearValue.color.float32[0] = (float)cc.alpha;
		} else if (t.format->kind == 'f') {
			a.clearValue.color.float32[0] = (float)cc.red;
			a.clearValue.color.float32[1] = (float)cc.green;
			a.clearValue.color.float32[2] = (float)cc.blue;
			a.clearValue.color.float32[3] = (float)cc.alpha;
		} else { // saturated to the channel's 32-bit range (a negative colour of an unsigned format is 0)
			const bool sint = t.format->kind == 'i';
			const double in[4] = {cc.red, cc.green, cc.blue, cc.alpha};
			for (int k = 0; k < 4; k++)
				a.clearValue.color.uint32[k] = sint ? (uint32_t)(int32_t)std::clamp(in[k], -2147483648.0, 2147483647.0)
				                                    : (uint32_t)std::clamp(in[k], 0.0, 4294967295.0);
		}
		AnaTexture *rt = (AnaTexture *)c.resolveTexture;
		bool resolve = rt && (c.storeAction == MTLStoreActionMultisampleResolve || c.storeAction == MTLStoreActionStoreAndMultisampleResolve ||
		                      c.storeAction == MTLStoreActionUnknown);
		if (resolve && t.sampleCount > 1) {
			[cb keepObject:rt];
			a.resolveMode = t.format->kind == 'f' ? VK_RESOLVE_MODE_AVERAGE_BIT : VK_RESOLVE_MODE_SAMPLE_ZERO_BIT;
			a.resolveImageView = [rt attachmentView:(uint32_t)c.resolveLevel layer:(uint32_t)c.resolveSlice count:passLayers];
			a.resolveImageLayout = VK_IMAGE_LAYOUT_GENERAL;
			[_written addObject:rt];
		}
		[_written addObject:t];
	}
	VkRenderingAttachmentInfo depth{VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO}, stencil{VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO};
	AnaTexture *dt = (AnaTexture *)d.depthAttachment.texture, *stt = (AnaTexture *)d.stencilAttachment.texture;
	if (dt && dt.format->depth) {
		MTLRenderPassDepthAttachmentDescriptor *da = d.depthAttachment;
		[cb keepObject:dt];
		dims(dt, da.level);
		depth.imageView = [dt attachmentView:(uint32_t)da.level layer:(uint32_t)da.slice count:passLayers];
		depth.imageLayout = VK_IMAGE_LAYOUT_GENERAL;
		depth.loadOp = loadOp(da.loadAction);
		depth.storeOp = VK_ATTACHMENT_STORE_OP_STORE;
		depth.clearValue.depthStencil.depth = (float)da.clearDepth;
		_hasDepth = YES;
		_passKey.depth = (int)dt.format->vk;
	}
	if (dt && stt && dt != stt && stt.pixelFormat == MTLPixelFormatStencil8 && anaHasUnusedDepth(stt.format)) {
		// such a card binds one image for both; its driver asserts it
		anaLog("render pass: a Stencil8 texture beside a depth texture of its own is not supported on this card: drawn without stencil");
		stt = nil;
	}
	if (stt && stt.format->stencil) {
		MTLRenderPassStencilAttachmentDescriptor *sa = d.stencilAttachment;
		[cb keepObject:stt];
		dims(stt, sa.level);
		stencil.imageView = [stt attachmentView:(uint32_t)sa.level layer:(uint32_t)sa.slice count:passLayers];
		stencil.imageLayout = VK_IMAGE_LAYOUT_GENERAL;
		stencil.loadOp = loadOp(sa.loadAction);
		stencil.storeOp = VK_ATTACHMENT_STORE_OP_STORE;
		stencil.clearValue.depthStencil.stencil = sa.clearStencil;
		_hasStencil = YES;
		_passKey.stencil = (int)stt.format->vk;
		if (dt && dt != stt && dt.format->stencil)
			anaLog("render pass: separate depth and stencil textures (R4.8.7): using each one's own aspect");
	}
	if (d.renderTargetWidth) w = std::min<uint32_t>(w, (uint32_t)d.renderTargetWidth);
	if (d.renderTargetHeight) h = std::min<uint32_t>(h, (uint32_t)d.renderTargetHeight);
	if (w == UINT32_MAX || h == UINT32_MAX) {
		if (!d.renderTargetWidth || !d.renderTargetHeight) {
			anaLog("render pass without attachments and without a render target size (R4.8.4)");
			return nil;
		}
		w = (uint32_t)d.renderTargetWidth;
		h = (uint32_t)d.renderTargetHeight;
	}
	_rtW = w;
	_rtH = h;
	static_assert(std::is_trivially_destructible<AnaStage>::value, "nobody destroys what is in the block");
	_stage = (AnaStage *)[cb encoderMemory:2 * sizeof(AnaStage)];
	for (int k = 0; k < 2; k++) {
		new (&_stage[k]) AnaStage;
		for (uint64_t &a : _stage[k].args.buffer_addr) a = _vk->zeroAddr();
	}
	// default encoder state (R4.7.30)
	_viewports = {{0, 0, (double)w, (double)h, 0, 1}};
	_scissors = {{0, 0, w, h}};
	_cull = MTLCullModeNone;
	_winding = MTLWindingClockwise;
	_fill = MTLTriangleFillModeFill;
	_depthClip = MTLDepthClipModeClip;
	_dirty = _dirtyView = YES;

	cb.inRenderPass = NO;
	_vkcb = [cb vkcb]; // after the attachments' uploads (prologue)
	VkRenderingInfo ri{VK_STRUCTURE_TYPE_RENDERING_INFO};
	ri.renderArea = {{0, 0}, {w, h}};
	ri.layerCount = passLayers;
	ri.colorAttachmentCount = ncolor;
	ri.pColorAttachments = colors;
	ri.pDepthAttachment = _hasDepth ? &depth : nullptr;
	ri.pStencilAttachment = _hasStencil ? &stencil : nullptr;
	_vk->vkCmdBeginRendering(_vkcb, &ri);
	cb.inRenderPass = YES;
	_ri = ri;
	for (uint32_t i = 0; i < 8; i++) _riColors[i] = colors[i];
	_riDepth = depth;
	_riStencil = stencil;
	_ri.pColorAttachments = _riColors;
	if (_ri.pDepthAttachment) _ri.pDepthAttachment = &_riDepth;
	if (_ri.pStencilAttachment) _ri.pStencilAttachment = &_riStencil;
	_b = &[cb bound];
	[self setLoopAspects:0];
	if (_vk->descSet && !_b->set0) {
		_vk->vkCmdBindDescriptorSets(_vkcb, VK_PIPELINE_BIND_POINT_GRAPHICS, _vk->layout, 0, 1, &_vk->descSet, 0, nullptr);
		_b->set0 = true;
	}
	if (dt) [_written addObject:dt];
	if (stt && stt != dt) [_written addObject:stt];
	return self;
}

- (id<MTLDevice>)device { return self.anaDevice; }

// ---- state ----
- (void)setRenderPipelineState:(id<MTLRenderPipelineState>)p
{
	if (gTraceRes) anaTraceRes("render pipeline %s / %s label '%s' %s", ((AnaRenderPipeline *)p).vsInfo.name.c_str(),
	                           ((AnaRenderPipeline *)p).fsInfo.name.c_str(), p.label.UTF8String ?: "", [((AnaRenderPipeline *)p) blendDesc].UTF8String);
	if (_dumpTarget) {
		if (!_dumpPipes) _dumpPipes = [NSMutableString string];
		[_dumpPipes appendFormat:@" %s%@", ((AnaRenderPipeline *)p).fsInfo.name.c_str(), [((AnaRenderPipeline *)p) blendDesc]];
	}
	if (_pipe == (AnaRenderPipeline *)p) return;
	_pipe = (AnaRenderPipeline *)p;
	_loopChecked = NO;
	[_cb keepObject:p];
}
- (void)setArg:(int)s buffer:(NSUInteger)i addr:(uint64_t)addr len:(uint32_t)len
{
	ana_args &a = _stage[s].args;
	if (!addr) addr = _vk->zeroAddr();
	if (a.buffer_addr[i] == addr && a.buffer_len[i] == len) return;
	a.buffer_addr[i] = addr;
	a.buffer_len[i] = len;
	_stage[s].movedBuffers |= 1u << i;
}
- (void)bind:(int)s buffer:(id<MTLBuffer>)buffer offset:(NSUInteger)offset index:(NSUInteger)i
{
	if (i >= ANA_MAX_BUFFERS) return;
	AnaBuffer *b = (AnaBuffer *)buffer;
	AnaBinding &x = _stage[s].buffers[i];
	x.buf = b;
	[self setArg:s buffer:i addr:b ? b.gpuAddress + offset : 0
	         len:b && offset <= b.length ? (uint32_t)std::min<uint64_t>(UINT32_MAX, b.length - offset) : 0];
	x.vkbuf = b ? b.mem->a.buf : VK_NULL_HANDLE;
	x.vkoff = offset;
	if (b) [_cb keepBuffer:b];
}
- (void)bind:(int)s bytes:(const void *)bytes length:(NSUInteger)length index:(NSUInteger)i
{
	if (i >= ANA_MAX_BUFFERS) return;
	AnaBinding &x = _stage[s].buffers[i];
	x.buf = nil;
	VkBuffer vb;
	uint64_t off;
	[self setArg:s buffer:i addr:[_cb upload:bytes length:length buffer:&vb offset:&off] len:(uint32_t)length]; // copied now (R4.7.4)
	x.vkbuf = vb;
	x.vkoff = off;
}
- (void)bind:(int)s texture:(id<MTLTexture>)t index:(NSUInteger)i
{
	if (gTraceRes) anaTraceRes("%s texture[%lu] = %s", s ? "fs" : "vs", (unsigned long)i, anaTexDesc(t));
	if (t && anaDumpWanted((AnaTexture *)t) && t != (id<MTLTexture>)_dumpTarget) {
		if (!_dumpSampled) _dumpSampled = [NSMutableSet set];
		[_dumpSampled addObject:t];
	}
	if (i >= ANA_MAX_TEXTURES) return;
	AnaTexture *x = (AnaTexture *)t;
	AnaStage &st = _stage[s];
	const uint32_t slot = x ? x.sampledSlot : 0, storage = x ? x.storageSlot : 0;
	if (st.texObj[i] != x || st.args.texture[i] != slot || st.args.texture_storage[i] != storage) {
		st.args.texture[i] = slot;
		st.args.texture_storage[i] = storage;
		st.texObj[i] = x;
		st.fresh &= ~(argLine(ANA_ARGS_OFF_TEXTURE + 4 * (uint32_t)i) | argLine(ANA_ARGS_OFF_TEXSTORAGE + 4 * (uint32_t)i));
		_loopChecked = NO;
	}
	if (x) {
		[_cb keepObject:x];
		if (x.hasSurface) {
			[_cb useTexture:x];
			_surfaces = YES;
		}
	}
}
- (void)bind:(int)s sampler:(id<MTLSamplerState>)st index:(NSUInteger)i
{
	if (i >= ANA_MAX_SAMPLERS) return;
	[self setArg:s sampler:i slot:st ? ((AnaSamplerState *)st).slot : 0];
	if (st) [_cb keepObject:st];
}
- (void)setArg:(int)s sampler:(NSUInteger)i slot:(uint32_t)slot
{
	if (_stage[s].args.sampler[i] == slot) return;
	_stage[s].args.sampler[i] = slot;
	_stage[s].fresh &= ~argLine(ANA_ARGS_OFF_SAMPLER);
}

- (void)setVertexBuffer:(id<MTLBuffer>)b offset:(NSUInteger)o atIndex:(NSUInteger)i { [self bind:0 buffer:b offset:o index:i]; }
- (void)setFragmentBuffer:(id<MTLBuffer>)b offset:(NSUInteger)o atIndex:(NSUInteger)i { [self bind:1 buffer:b offset:o index:i]; }
- (void)setVertexBuffer:(id<MTLBuffer>)b offset:(NSUInteger)o attributeStride:(NSUInteger)s atIndex:(NSUInteger)i
{
	[self bind:0 buffer:b offset:o index:i];
	if (i < ANA_MAX_BUFFERS) _stage[0].buffers[i].stride = (uint32_t)s;
}
- (void)setVertexBufferOffset:(NSUInteger)o attributeStride:(NSUInteger)s atIndex:(NSUInteger)i
{
	[self setVertexBufferOffset:o atIndex:i];
	if (i < ANA_MAX_BUFFERS) _stage[0].buffers[i].stride = (uint32_t)s;
}
- (void)setVertexBuffers:(const id<MTLBuffer> __unsafe_unretained *)b offsets:(const NSUInteger *)o attributeStrides:(const NSUInteger *)s
                withRange:(NSRange)r
{
	for (NSUInteger k = 0; k < r.length; k++) [self setVertexBuffer:b[k] offset:o[k] attributeStride:s[k] atIndex:r.location + k];
}
- (void)setVertexBytes:(const void *)p length:(NSUInteger)n attributeStride:(NSUInteger)s atIndex:(NSUInteger)i
{
	[self bind:0 bytes:p length:n index:i];
	if (i < ANA_MAX_BUFFERS) _stage[0].buffers[i].stride = (uint32_t)s;
}
- (void)setVertexBufferOffset:(NSUInteger)o atIndex:(NSUInteger)i
{
	if (i < ANA_MAX_BUFFERS && _stage[0].buffers[i].buf) [self bind:0 buffer:_stage[0].buffers[i].buf offset:o index:i];
}
- (void)setFragmentBufferOffset:(NSUInteger)o atIndex:(NSUInteger)i
{
	if (i < ANA_MAX_BUFFERS && _stage[1].buffers[i].buf) [self bind:1 buffer:_stage[1].buffers[i].buf offset:o index:i];
}
- (void)setVertexBuffers:(const id<MTLBuffer> __unsafe_unretained *)b offsets:(const NSUInteger *)o withRange:(NSRange)r
{
	for (NSUInteger k = 0; k < r.length; k++) [self bind:0 buffer:b[k] offset:o[k] index:r.location + k];
}
- (void)setFragmentBuffers:(const id<MTLBuffer> __unsafe_unretained *)b offsets:(const NSUInteger *)o withRange:(NSRange)r
{
	for (NSUInteger k = 0; k < r.length; k++) [self bind:1 buffer:b[k] offset:o[k] index:r.location + k];
}
- (void)setVertexBytes:(const void *)p length:(NSUInteger)n atIndex:(NSUInteger)i { [self bind:0 bytes:p length:n index:i]; }
- (void)setFragmentBytes:(const void *)p length:(NSUInteger)n atIndex:(NSUInteger)i { [self bind:1 bytes:p length:n index:i]; }
- (void)setVertexTexture:(id<MTLTexture>)t atIndex:(NSUInteger)i { [self bind:0 texture:t index:i]; }
- (void)setFragmentTexture:(id<MTLTexture>)t atIndex:(NSUInteger)i { [self bind:1 texture:t index:i]; }
- (void)setVertexTextures:(const id<MTLTexture> __unsafe_unretained *)t withRange:(NSRange)r
{
	for (NSUInteger k = 0; k < r.length; k++) [self bind:0 texture:t[k] index:r.location + k];
}
- (void)setFragmentTextures:(const id<MTLTexture> __unsafe_unretained *)t withRange:(NSRange)r
{
	for (NSUInteger k = 0; k < r.length; k++) [self bind:1 texture:t[k] index:r.location + k];
}
- (void)setVertexSamplerState:(id<MTLSamplerState>)s atIndex:(NSUInteger)i { [self bind:0 sampler:s index:i]; }
- (void)setFragmentSamplerState:(id<MTLSamplerState>)s atIndex:(NSUInteger)i { [self bind:1 sampler:s index:i]; }
- (void)setVertexSamplerState:(id<MTLSamplerState>)s lodMinClamp:(float)a lodMaxClamp:(float)b atIndex:(NSUInteger)i
{
	[self bind:0 sampler:s index:i];
	if (s && i < ANA_MAX_SAMPLERS) [self setArg:0 sampler:i slot:[(AnaSamplerState *)s slotWithLodMin:a max:b]];
}
- (void)setFragmentSamplerState:(id<MTLSamplerState>)s lodMinClamp:(float)a lodMaxClamp:(float)b atIndex:(NSUInteger)i
{
	[self bind:1 sampler:s index:i];
	if (s && i < ANA_MAX_SAMPLERS) [self setArg:1 sampler:i slot:[(AnaSamplerState *)s slotWithLodMin:a max:b]];
}
- (void)setVertexSamplerStates:(const id<MTLSamplerState> __unsafe_unretained *)s withRange:(NSRange)r
{
	for (NSUInteger k = 0; k < r.length; k++) [self bind:0 sampler:s[k] index:r.location + k];
}
- (void)setFragmentSamplerStates:(const id<MTLSamplerState> __unsafe_unretained *)s withRange:(NSRange)r
{
	for (NSUInteger k = 0; k < r.length; k++) [self bind:1 sampler:s[k] index:r.location + k];
}

- (void)setViewport:(MTLViewport)v { [self setViewports:&v count:1]; }
- (void)setViewports:(const MTLViewport *)v count:(NSUInteger)n
{
	n = std::min<NSUInteger>(n, kMaxViewports);
	if (!n || (_viewports.size() == n && !memcmp(_viewports.data(), v, n * sizeof *v))) return;
	_viewports.assign(v, v + n);
	_dirtyView = YES;
}
- (void)setScissorRect:(MTLScissorRect)r { [self setScissorRects:&r count:1]; }
- (void)setScissorRects:(const MTLScissorRect *)r count:(NSUInteger)n
{
	n = std::min<NSUInteger>(n, kMaxViewports);
	if (!n || (_scissors.size() == n && !memcmp(_scissors.data(), r, n * sizeof *r))) return;
	_scissors.assign(r, r + n);
	_dirtyView = YES;
}
- (void)setCullMode:(MTLCullMode)c { if (_cull != c) { _cull = c; _dirty = YES; } }
- (void)setFrontFacingWinding:(MTLWinding)w { if (_winding != w) { _winding = w; _dirty = YES; } }
- (void)setTriangleFillMode:(MTLTriangleFillMode)f { _fill = f; }
- (void)setDepthClipMode:(MTLDepthClipMode)m { _depthClip = m; }
- (void)setDepthBias:(float)b slopeScale:(float)s clamp:(float)c { _bias[0] = b; _bias[1] = s; _bias[2] = c; _dirty = YES; }
- (void)setDepthStencilState:(id<MTLDepthStencilState>)s
{
	if (_dss == (AnaDepthStencilState *)s) return;
	_dss = (AnaDepthStencilState *)s;
	if (s) [_cb keepObject:s];
	_dirty = YES;
	if (gTraceRes && _dss) {
		MTLStencilDescriptor *f = _dss.front, *b = _dss.back;
		anaTraceRes("depth-stencil '%s': depth %s cmp %lu; front %s cmp %lu ops %lu/%lu/%lu r%x w%x; back %s cmp %lu ops %lu/%lu/%lu r%x w%x",
		            s.label.UTF8String ?: "", _dss.depthWrite ? "write" : "-", (unsigned long)_dss.depthCompare, f ? "on" : "nil",
		            (unsigned long)f.stencilCompareFunction, (unsigned long)f.stencilFailureOperation,
		            (unsigned long)f.depthFailureOperation, (unsigned long)f.depthStencilPassOperation, f.readMask, f.writeMask,
		            b ? "on" : "nil", (unsigned long)b.stencilCompareFunction, (unsigned long)b.stencilFailureOperation,
		            (unsigned long)b.depthFailureOperation, (unsigned long)b.depthStencilPassOperation, b.readMask, b.writeMask);
	}
}
- (void)setStencilReferenceValue:(uint32_t)v { _stencilRef[0] = _stencilRef[1] = v; _dirty = YES; if (gTraceRes) anaTraceRes("stencil ref %u", v); }
- (void)setStencilFrontReferenceValue:(uint32_t)f backReferenceValue:(uint32_t)b { _stencilRef[0] = f; _stencilRef[1] = b; _dirty = YES; }
- (void)setBlendColorRed:(float)r green:(float)g blue:(float)b alpha:(float)a
{
	_blend[0] = r; _blend[1] = g; _blend[2] = b; _blend[3] = a;
	_dirty = YES;
}
- (void)setVisibilityResultMode:(MTLVisibilityResultMode)m offset:(NSUInteger)o
{
	if (_qactive) {
		_vk->vkCmdEndQuery(_vkcb, _qpool, _queries.back().second);
		_qactive = NO;
	}
	if (m == MTLVisibilityResultModeDisabled || !_visBuf || o + 8 > _visBuf.length)
		return;
	static const uint32_t kQueries = 1024;
	if (!_qpool) {
		VkQueryPoolCreateInfo qi{VK_STRUCTURE_TYPE_QUERY_POOL_CREATE_INFO};
		qi.queryType = VK_QUERY_TYPE_OCCLUSION;
		qi.queryCount = kQueries;
		if (_vk->vkCreateQueryPool(_vk->dev, &qi, nullptr, &_qpool) != VK_SUCCESS)
			return;
		_vk->vkResetQueryPool(_vk->dev, _qpool, 0, kQueries); // hostQueryReset: the pass has begun already
	}
	if (_qcount >= kQueries) {
		anaLog("visibility results: more than %u spans in one encoder", kQueries);
		return;
	}
	_visMode = m;
	uint32_t q = _qcount++;
	_queries.push_back({o, q});
	_vk->vkCmdBeginQuery(_vkcb, _qpool, q, m == MTLVisibilityResultModeCounting && _vk->features.occlusionQueryPrecise ? VK_QUERY_CONTROL_PRECISE_BIT : 0);
	_qactive = YES;
}
- (void)setColorStoreAction:(MTLStoreAction)a atIndex:(NSUInteger)i {} // decided at begin (R4.7.38)
- (void)setDepthStoreAction:(MTLStoreAction)a {}
- (void)setStencilStoreAction:(MTLStoreAction)a {}
- (void)setColorStoreActionOptions:(MTLStoreActionOptions)o atIndex:(NSUInteger)i {}
- (void)setDepthStoreActionOptions:(MTLStoreActionOptions)o {}
- (void)setStencilStoreActionOptions:(MTLStoreActionOptions)o {}

// ---- draws ----

- (void)flushState:(MTLPrimitiveType)prim
{
	VkCommandBuffer cb = _vkcb;
	if (_dirtyView) {
		// Metal viewport (x, y, w, h) -> Vulkan (x, y + h, w, -h): y up in clip space (03 §15); one per
		// [[viewport_array_index]], and as many scissors (rectangles not set are the whole target)
		VkViewport vv[kMaxViewports];
		VkRect2D vs[kMaxViewports];
		const uint32_t nv = _vk->features.multiViewport ? (uint32_t)std::max(_viewports.size(), _scissors.size()) : 1;
		for (uint32_t i = 0; i < nv; i++) {
			const MTLViewport m = i < _viewports.size() ? _viewports[i] : MTLViewport{0, 0, (double)_rtW, (double)_rtH, 0, 1};
			const MTLScissorRect r = i < _scissors.size() ? _scissors[i] : MTLScissorRect{0, 0, _rtW, _rtH};
			vv[i] = {(float)m.originX, (float)(m.originY + m.height), (float)m.width, (float)-m.height,
			         (float)std::clamp(m.znear, 0.0, 1.0), (float)std::clamp(m.zfar, 0.0, 1.0)};
			// Metal clips to the viewport too (R4.7.32): scissor = scissor & viewport & render area
			double x0 = std::max<double>(r.x, std::max(0.0, std::min(m.originX, m.originX + m.width)));
			double y0 = std::max<double>(r.y, std::max(0.0, std::min(m.originY, m.originY + m.height)));
			double x1 = std::min<double>(r.x + r.width, std::min<double>(_rtW, std::max(m.originX, m.originX + m.width)));
			double y1 = std::min<double>(r.y + r.height, std::min<double>(_rtH, std::max(m.originY, m.originY + m.height)));
			vs[i] = {{(int32_t)std::floor(x0), (int32_t)std::floor(y0)}, {(uint32_t)std::max(0.0, std::ceil(x1) - std::floor(x0)),
			                                                              (uint32_t)std::max(0.0, std::ceil(y1) - std::floor(y0))}};
			if (x1 <= x0 || y1 <= y0)
				vs[i].extent = {0, 0};
		}
		if (gTraceRes) anaTraceRes("viewport %g,%g %gx%g z %g..%g, scissor %d,%d %ux%u of %ux%u", vv[0].x, vv[0].y, vv[0].width, vv[0].height, vv[0].minDepth,
		                           vv[0].maxDepth, vs[0].offset.x, vs[0].offset.y, vs[0].extent.width, vs[0].extent.height, _rtW, _rtH);
		if (_b->views != nv || memcmp(_b->view, vv, nv * sizeof *vv)) {
			_vk->vkCmdSetViewportWithCount(cb, nv, vv);
			memcpy(_b->view, vv, nv * sizeof *vv);
		}
		if (_b->views != nv || memcmp(_b->scissor, vs, nv * sizeof *vs)) {
			_vk->vkCmdSetScissorWithCount(cb, nv, vs);
			memcpy(_b->scissor, vs, nv * sizeof *vs);
		}
		_b->views = nv;
		_dirtyView = NO;
	}
	if (_dirty) {
		AnaDynamicState n;
		n.cull = (uint32_t)_cull;
		n.front = _winding == MTLWindingClockwise ? VK_FRONT_FACE_CLOCKWISE : VK_FRONT_FACE_COUNTER_CLOCKWISE;
		n.depthTest = _hasDepth && _dss && (_dss.depthCompare != MTLCompareFunctionAlways || _dss.depthWrite);
		n.depthWrite = _hasDepth && _dss && _dss.depthWrite;
		n.depthCompare = _dss ? (uint32_t)_dss.depthCompare : VK_COMPARE_OP_ALWAYS;
		n.stencilTest = _hasStencil && _dss && (_dss.front || _dss.back);
		for (int k = 0; k < 2 && _dss; k++) n.stencil[k] = [_dss face:k];
		memcpy(n.stencilRef, _stencilRef, sizeof n.stencilRef);
		n.biasOn = _bias[0] != 0 || _bias[1] != 0;
		n.bias[0] = _bias[0];
		n.bias[1] = _vk->features.depthBiasClamp ? _bias[2] : 0;
		n.bias[2] = _bias[1];
		memcpy(n.blend, _blend, sizeof n.blend);
		const AnaDynamicState &o = _b->dynamic;
		const bool all = !_b->haveDynamic;
		if (all || n.cull != o.cull) _vk->vkCmdSetCullMode(cb, n.cull);
		if (all || n.front != o.front) _vk->vkCmdSetFrontFace(cb, (VkFrontFace)n.front);
		if (all || n.depthTest != o.depthTest) _vk->vkCmdSetDepthTestEnable(cb, n.depthTest);
		if (all || n.depthWrite != o.depthWrite) _vk->vkCmdSetDepthWriteEnable(cb, n.depthWrite);
		if (all || n.depthCompare != o.depthCompare) _vk->vkCmdSetDepthCompareOp(cb, (VkCompareOp)n.depthCompare);
		if (all || n.stencilTest != o.stencilTest) _vk->vkCmdSetStencilTestEnable(cb, n.stencilTest);
		for (int k = 0; k < 2; k++) {
			const VkStencilFaceFlags face = k ? VK_STENCIL_FACE_BACK_BIT : VK_STENCIL_FACE_FRONT_BIT;
			const AnaStencilFace &f = n.stencil[k];
			if (all || !(f == o.stencil[k])) {
				_vk->vkCmdSetStencilOp(cb, face, (VkStencilOp)f.fail, (VkStencilOp)f.pass, (VkStencilOp)f.depthFail, (VkCompareOp)f.compare);
				_vk->vkCmdSetStencilCompareMask(cb, face, f.readMask);
				_vk->vkCmdSetStencilWriteMask(cb, face, f.writeMask);
			}
			if (all || n.stencilRef[k] != o.stencilRef[k]) _vk->vkCmdSetStencilReference(cb, face, n.stencilRef[k]);
		}
		if (all || n.biasOn != o.biasOn) _vk->vkCmdSetDepthBiasEnable(cb, n.biasOn);
		if (all || memcmp(n.bias, o.bias, sizeof n.bias)) _vk->vkCmdSetDepthBias(cb, n.bias[0], n.bias[1], n.bias[2]);
		if (all || memcmp(n.blend, o.blend, sizeof n.blend)) _vk->vkCmdSetBlendConstants(cb, n.blend);
		_b->dynamic = n;
		_b->haveDynamic = true;
		_dirty = NO;
	}
	if (_b->prim != 1 + (int)prim) {
		_vk->vkCmdSetPrimitiveTopology(cb, (VkPrimitiveTopology)prim);
		// Metal restarts strips at the all-ones index (R4.7.39)
		_vk->vkCmdSetPrimitiveRestartEnable(cb, prim == MTLPrimitiveTypeLineStrip || prim == MTLPrimitiveTypeTriangleStrip);
		_b->prim = 1 + (int)prim;
	}
}

// the address of the stage's argument block; 0: out of memory
- (uint64_t)argsFor:(int)s
{
	AnaStage &st = _stage[s];
	const uint32_t lines = [_pipe argLines:s];
	const uint64_t constAddr = [_pipe constAddr:s];
	if (st.args.const_addr != constAddr) {
		st.args.const_addr = constAddr;
		st.fresh &= ~argLine(ANA_ARGS_OFF_CONST);
	}
	if (st.block && !(lines & ~st.fresh) && !(st.movedBuffers & [_pipe usedBuffers:s]))
		return st.block;
	const uint64_t at = [_cb upload:nullptr length:sizeof st.args];
	if (!at)
		return 0;
	uint8_t *to = (uint8_t *)[_cb uploadPointerFor:at];
	for (uint32_t l = lines; l; l &= l - 1)
		memcpy(to + 64 * __builtin_ctz(l), (const uint8_t *)&st.args + 64 * __builtin_ctz(l), 64);
	if (_loop) // the pass's own targets are read through their feedback-loop descriptors from the split on
		for (uint32_t i : [_pipe sampledIndices:s])
			if (st.texObj[i] && [self isTarget:st.texObj[i]]) ((ana_args *)to)->texture[i] = st.texObj[i].loopSlot;
	st.block = at;
	st.fresh = lines;
	st.movedBuffers = 0;
	return at;
}

// framebuffer fetch (fragment functions reading [[color(n)]]): the pass's colour attachments as input attachments
// (set 1) and, before each such draw, a by-region barrier so the draw sees what earlier draws wrote (dynamic rendering
// local read). Overlapping primitives within one draw are not ordered (Apple GPUs are raster-ordered; Vulkan would need
// fragment shader interlock): an accepted difference for now.
- (BOOL)prepareFetch
{
	if (!_vk->localRead || !_vk->fetchLayout) {
		anaLog("framebuffer fetch without VK_KHR_dynamic_rendering_local_read: draw skipped");
		return NO;
	}
	if (!_fetchSet) {
		_fetchSet = _vk->takeFetchSet();
		if (!_fetchSet) {
			anaLog("framebuffer fetch: out of descriptor sets");
			return NO;
		}
		VkDescriptorSet set = _fetchSet;
		AnaVk *vk = _vk;
		[_cb onComplete:^{ vk->giveFetchSet(set); }];
		VkDescriptorImageInfo ii[8];
		VkWriteDescriptorSet w[8];
		uint32_t n = 0;
		for (uint32_t i = 0; i < 8; i++) {
			if (!_colorViews[i])
				continue;
			ii[n] = {VK_NULL_HANDLE, _colorViews[i], VK_IMAGE_LAYOUT_GENERAL};
			w[n] = {VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET};
			w[n].dstSet = set;
			w[n].dstBinding = i;
			w[n].descriptorCount = 1;
			w[n].descriptorType = VK_DESCRIPTOR_TYPE_INPUT_ATTACHMENT;
			w[n].pImageInfo = &ii[n];
			n++;
		}
		_vk->vkUpdateDescriptorSets(_vk->dev, n, w, 0, nullptr);
	}
	_vk->vkCmdBindDescriptorSets(_vkcb, VK_PIPELINE_BIND_POINT_GRAPHICS, _pipe.layout, 1, 1, &_fetchSet, 0, nullptr);
	VkMemoryBarrier2 mb{VK_STRUCTURE_TYPE_MEMORY_BARRIER_2};
	mb.srcStageMask = VK_PIPELINE_STAGE_2_COLOR_ATTACHMENT_OUTPUT_BIT;
	mb.srcAccessMask = VK_ACCESS_2_COLOR_ATTACHMENT_WRITE_BIT;
	mb.dstStageMask = VK_PIPELINE_STAGE_2_FRAGMENT_SHADER_BIT;
	mb.dstAccessMask = VK_ACCESS_2_INPUT_ATTACHMENT_READ_BIT;
	VkDependencyInfo di{VK_STRUCTURE_TYPE_DEPENDENCY_INFO};
	di.dependencyFlags = VK_DEPENDENCY_BY_REGION_BIT;
	di.memoryBarrierCount = 1;
	di.pMemoryBarriers = &mb;
	_vk->vkCmdPipelineBarrier2(_vkcb, &di);
	return YES;
}

// ---- passes that sample their own colour target ----
// CoreAnimation does this for its destination-reading blend modes and glass on GPUs without programmable blending,
// with textureBarrier between overlapping draws. The target goes into the feedback-loop layout at the first such draw;
// a barrier splits the rendering, since a barrier inside it only orders reads of the same pixel and glass reads others.
- (BOOL)isTarget:(AnaTexture *)t
{
	std::shared_ptr<AnaImage> im = t.img;
	if (!im) return NO;
	for (uint32_t i = 0; i < _ri.colorAttachmentCount; i++)
		if (_colorImgs[i] == im) return YES;
	return NO;
}

- (void)setLoopAspects:(int)aspects
{
	if (!_vk->feedbackLoop || _b->loop == aspects) return;
	_vk->vkCmdSetAttachmentFeedbackLoopEnableEXT(_vkcb, (VkImageAspectFlags)aspects);
	_b->loop = aspects;
}

- (void)loopLayout:(BOOL)on
{
	if (!_vk->feedbackLoop) return;
	VkImageMemoryBarrier b[8];
	uint32_t n = 0;
	for (uint32_t i = 0; i < _ri.colorAttachmentCount; i++) {
		AnaImage *im = _colorImgs[i].get();
		if (!im || !(im->usage & VK_IMAGE_USAGE_ATTACHMENT_FEEDBACK_LOOP_BIT_EXT)) continue;
		_riColors[i].imageLayout = on ? VK_IMAGE_LAYOUT_ATTACHMENT_FEEDBACK_LOOP_OPTIMAL_EXT : VK_IMAGE_LAYOUT_GENERAL;
		bool seen = false;
		for (uint32_t k = 0; k < i; k++) seen |= _colorImgs[k].get() == im;
		if (seen) continue;
		b[n] = {VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER};
		b[n].srcAccessMask = VK_ACCESS_MEMORY_WRITE_BIT;
		b[n].dstAccessMask = VK_ACCESS_MEMORY_READ_BIT | VK_ACCESS_MEMORY_WRITE_BIT;
		b[n].oldLayout = on ? VK_IMAGE_LAYOUT_GENERAL : VK_IMAGE_LAYOUT_ATTACHMENT_FEEDBACK_LOOP_OPTIMAL_EXT;
		b[n].newLayout = on ? VK_IMAGE_LAYOUT_ATTACHMENT_FEEDBACK_LOOP_OPTIMAL_EXT : VK_IMAGE_LAYOUT_GENERAL;
		b[n].srcQueueFamilyIndex = b[n].dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
		b[n].image = im->image;
		b[n].subresourceRange = {VK_IMAGE_ASPECT_COLOR_BIT, 0, VK_REMAINING_MIP_LEVELS, 0, VK_REMAINING_ARRAY_LAYERS};
		n++;
	}
	if (n)
		_vk->vkCmdPipelineBarrier(_vkcb, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, 0, 0, nullptr, 0, nullptr, n, b);
}

- (void)splitPass:(BOOL)loop
{
	BOOL q = _qactive; // a query lives inside one rendering: the rest counts in another one for the same offset
	NSUInteger qoff = 0;
	if (q) {
		qoff = _queries.back().first;
		_vk->vkCmdEndQuery(_vkcb, _qpool, _queries.back().second);
		_qactive = NO;
	}
	_vk->vkCmdEndRendering(_vkcb);
	fullBarrier(_vk, _vkcb);
	if (loop && !_loop) {
		[self loopLayout:YES];
		_loop = YES;
		_stage[0].fresh = _stage[1].fresh = 0; // see argsFor:
		[self setLoopAspects:VK_IMAGE_ASPECT_COLOR_BIT];
	}
	for (auto &a : _riColors) a.loadOp = VK_ATTACHMENT_LOAD_OP_LOAD;
	_riDepth.loadOp = _riStencil.loadOp = VK_ATTACHMENT_LOAD_OP_LOAD;
	_vk->vkCmdBeginRendering(_vkcb, &_ri);
	if (q) [self setVisibilityResultMode:_visMode offset:qoff];
	_needBarrier = NO;
}

// before a draw: does its pipeline sample a colour target of this pass?
- (void)prepareLoop
{
	if (!_loopChecked) {
		_samplesTarget = NO;
		for (int s = 0; s < 2 && !_samplesTarget; s++)
			for (uint32_t i : [_pipe sampledIndices:s])
				if (_stage[s].texObj[i] && [self isTarget:_stage[s].texObj[i]]) {
					_samplesTarget = YES;
					break;
				}
		_loopChecked = YES;
	}
	if (!_samplesTarget || (_loop && !_needBarrier))
		return;
	if (_pipe.fetchedTargets && !_loopReported) {
		_loopReported = YES;
		anaLog("a draw both fetches and samples its colour target (%s)", _pipe.fsInfo.name.c_str());
	}
	[self splitPass:YES];
}

- (BOOL)prepareDraw:(MTLPrimitiveType)prim
{
	if (_ended || !_pipe) {
		anaLog("draw %s", _ended ? "after endEncoding" : "without a pipeline state");
		return NO;
	}
	const int topologyClass = prim == MTLPrimitiveTypePoint ? VK_PRIMITIVE_TOPOLOGY_POINT_LIST
	                        : (prim == MTLPrimitiveTypeLine || prim == MTLPrimitiveTypeLineStrip) ? VK_PRIMITIVE_TOPOLOGY_LINE_LIST
	                                                                                              : VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST;
	if (_variantOf != _pipe || _variantKey.topologyClass != topologyClass || _variantKey.fill != (int)_fill || _variantKey.depthClamp != (int)_depthClip) {
		_variantKey = _passKey;
		_variantKey.topologyClass = topologyClass;
		_variantKey.fill = (int)_fill;
		_variantKey.depthClamp = (int)_depthClip;
		const uint64_t t0 = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
		_variant = [_pipe variant:_variantKey];
		const uint64_t ns = clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - t0;
		if (ns > 4000000) // the draw had to wait: the pass is not what the pipeline was made for
			anaLog("a draw waited %.1f ms for a variant of pipeline %s: colour formats %d %d %d, depth %d, stencil %d, topology %d, fill %d, clip %d", ns / 1e6,
			       _pipe.fsInfo.name.c_str(), _variantKey.color[0], _variantKey.color[1], _variantKey.color[2], _variantKey.depth, _variantKey.stencil,
			       _variantKey.topologyClass, _variantKey.fill, _variantKey.depthClamp);
		_variantOf = _pipe;
	}
	const VkPipeline p = _variant;
	if (!p)
		return NO;
	[self prepareLoop];
	VkCommandBuffer cb = _vkcb;
	if (p != _b->pipe) {
		_vk->vkCmdBindPipeline(cb, VK_PIPELINE_BIND_POINT_GRAPHICS, p);
		_b->pipe = p;
		if (_pipe.dynamicStrides) // a pipeline with strides of its own in between has overwritten the dynamic ones
			memset(_b->vertex, 0, sizeof _b->vertex);
	}
	[self flushState:prim];
	if (_pipe.fetchedTargets && ![self prepareFetch])
		return NO;
	if (_surfaces) { // shader writes reach the surface at completion
		[_cb wroteBound:_stage[0].texObj at:[_pipe writtenIndices:0]];
		[_cb wroteBound:_stage[1].texObj at:[_pipe writtenIndices:1]];
	}
	uint64_t pc[2] = {[self argsFor:0], [self argsFor:1]};
	if (!pc[0] || !pc[1])
		return NO;
	if (pc[0] != _b->pushed[0] || pc[1] != _b->pushed[1]) {
		_vk->vkCmdPushConstants(cb, _pipe.layout, VK_SHADER_STAGE_ALL, 0, 16, pc);
		_b->pushed[0] = pc[0];
		_b->pushed[1] = pc[1];
	}
	if (_vk->fixedBindings) {
		ana_args a[2] = {_stage[0].args, _stage[1].args};
		if (_loop)
			for (int s = 0; s < 2; s++)
				for (uint32_t i : [_pipe sampledIndices:s])
					if (_stage[s].texObj[i] && [self isTarget:_stage[s].texObj[i]]) a[s].texture[i] = _stage[s].texObj[i].loopSlot;
		AnaVk::StageBindings b[2] = {[_pipe stageBindings:0 args:&a[0]], [_pipe stageBindings:1 args:&a[1]]};
		std::vector<uint64_t> handles[2];
		for (int s = 0; s < 2; s++) {
			const AnaBinding *bound = _stage[s].buffers;
			b[s].handles = [_cb readHandles:*b[s].bindings args:a[s] buffer:^AnaBuffer *(uint32_t i) { return bound[i].buf; } into:handles[s]];
		}
		_vk->pushBindings(cb, VK_PIPELINE_BIND_POINT_GRAPHICS, _pipe.layout, b, 2);
	}
	for (uint32_t bi : _pipe.vertexBindings) {
		const AnaBinding &x = _stage[0].buffers[bi];
		VkBuffer vb = x.vkbuf;
		VkDeviceSize off = x.vkoff;
		if (!vb) { // nothing bound: read the zero page (robust, R4.14.6)
			anaLog("draw: vertex buffer %u is not bound", bi);
			return NO;
		}
		const BOOL dynamic = _pipe.dynamicStrides; // every binding's stride comes from here then
		const uint32_t fixed = dynamic ? [_pipe staticStrideOf:bi] : 0, stride32 = fixed == UINT32_MAX ? x.stride : fixed;
		auto &bound = _b->vertex[bi];
		if (bound.buf == vb && bound.off == off && bound.stride == stride32 + (dynamic ? 1 : 0))
			continue;
		bound = {vb, off, stride32 + (dynamic ? 1 : 0)};
		if (dynamic) {
			VkDeviceSize stride = stride32;
			_vk->vkCmdBindVertexBuffers2(cb, bi, 1, &vb, &off, nullptr, &stride);
		} else
			_vk->vkCmdBindVertexBuffers(cb, bi, 1, &vb, &off);
	}
	return YES;
}

// A fragment function that writes stencil values, on a card without stencil export. The draw itself has done everything else and left the
// encoder's reference value; now the same fragments again: once all bits to 0, then for each bit the fragments that have it (air2spv.h, stencilBits).
// Colours are written again, with the same values. Right for what such functions are for (copying and resolving a stencil texture: compare
// always, replace); a stencil test against the function's own value, or a depth test that its own writes change, can't be done like this.
- (void)stencilBits:(void (^)(void))draw
{
	const AnaDynamicState d = _b->dynamic;
	if (!d.stencilTest) return;
	bool fits = !(d.depthTest && d.depthWrite && d.depthCompare != VK_COMPARE_OP_ALWAYS);
	for (auto &f : d.stencil)
		fits = fits && (!f.writeMask || (f.compare == VK_COMPARE_OP_ALWAYS && f.depthFail == VK_STENCIL_OP_KEEP && (f.pass == VK_STENCIL_OP_REPLACE || f.pass == VK_STENCIL_OP_KEEP)));
	if (!fits) {
		static std::once_flag once;
		std::call_once(once, [&] { anaLog("pipeline %s: its stencil value under this stencil or depth test is not supported on this card", _pipe.label.UTF8String ?: ""); });
		return;
	}
	const uint64_t args = _b->pushed[1];
	_vk->vkCmdSetDepthWriteEnable(_vkcb, VK_FALSE);
	for (uint32_t bit = 0; bit <= 8; bit++) { // 0: all to zero
		const uint32_t mask = bit ? 1u << (bit - 1) : 0xff;
		if (!((d.stencil[0].writeMask | d.stencil[1].writeMask) & mask)) continue;
		_vk->vkCmdSetStencilWriteMask(_vkcb, VK_STENCIL_FACE_FRONT_BIT, d.stencil[0].writeMask & mask);
		_vk->vkCmdSetStencilWriteMask(_vkcb, VK_STENCIL_FACE_BACK_BIT, d.stencil[1].writeMask & mask);
		_vk->vkCmdSetStencilReference(_vkcb, VK_STENCIL_FACE_FRONT_AND_BACK, bit ? 0xff : 0);
		const uint64_t a = args | bit;
		static_assert(ANA_STENCIL_BIT_MASK >= 8, "eight bits and none");
		_vk->vkCmdPushConstants(_vkcb, _vk->layout, VK_SHADER_STAGE_ALL, 8, 8, &a);
		draw();
	}
	_b->pushed[1] = 0;
	_b->haveDynamic = false;
	_dirty = YES;
}

- (void)drawPrimitives:(MTLPrimitiveType)t vertexStart:(NSUInteger)s vertexCount:(NSUInteger)n instanceCount:(NSUInteger)ic baseInstance:(NSUInteger)bi
{
	if (gTraceRes) anaTraceRes("draw %s type %lu start %lu count %lu inst %lu base %lu", _pipe.label.UTF8String ?: "", (unsigned long)t,
	                           (unsigned long)s, (unsigned long)n, (unsigned long)ic, (unsigned long)bi);
	if (!n || !ic || ![self prepareDraw:t]) return;
	_vk->vkCmdDraw(_vkcb, (uint32_t)n, (uint32_t)ic, (uint32_t)s, (uint32_t)bi);
	if (_pipe.stencilByBits) [self stencilBits:^{ _vk->vkCmdDraw(_vkcb, (uint32_t)n, (uint32_t)ic, (uint32_t)s, (uint32_t)bi); }];
}
- (void)drawPrimitives:(MTLPrimitiveType)t vertexStart:(NSUInteger)s vertexCount:(NSUInteger)n instanceCount:(NSUInteger)ic
{
	[self drawPrimitives:t vertexStart:s vertexCount:n instanceCount:ic baseInstance:0];
}
- (void)drawPrimitives:(MTLPrimitiveType)t vertexStart:(NSUInteger)s vertexCount:(NSUInteger)n
{
	[self drawPrimitives:t vertexStart:s vertexCount:n instanceCount:1 baseInstance:0];
}
- (void)bindIndex:(VkBuffer)buf offset:(uint64_t)off type:(MTLIndexType)it
{
	if (_b->index.buf == buf && _b->index.off == off && _b->index.type == (int)it)
		return;
	_b->index = {buf, off, (int)it};
	_vk->vkCmdBindIndexBuffer(_vkcb, buf, off, it == MTLIndexTypeUInt16 ? VK_INDEX_TYPE_UINT16 : VK_INDEX_TYPE_UINT32);
}
- (void)drawIndexedPrimitives:(MTLPrimitiveType)t indexCount:(NSUInteger)n indexType:(MTLIndexType)it indexBuffer:(id<MTLBuffer>)ib
            indexBufferOffset:(NSUInteger)off instanceCount:(NSUInteger)ic baseVertex:(NSInteger)bv baseInstance:(NSUInteger)bi
{
	if (gTraceRes) anaTraceRes("draw indexed %s type %lu count %lu idx %lu off %lu inst %lu bv %ld bi %lu", _pipe.label.UTF8String ?: "",
	                           (unsigned long)t, (unsigned long)n, (unsigned long)it, (unsigned long)off, (unsigned long)ic, (long)bv, (unsigned long)bi);
	if (!n || !ic || !ib || ![self prepareDraw:t]) return;
	AnaBuffer *b = (AnaBuffer *)ib;
	[_cb keepBuffer:b];
	// one binding for draws from different places of a buffer
	const uint32_t size = it == MTLIndexTypeUInt16 ? 2 : 4;
	const bool whole = off % size == 0 && off / size <= INT32_MAX;
	[self bindIndex:b.mem->a.buf offset:whole ? 0 : off type:it];
	_vk->vkCmdDrawIndexed(_vkcb, (uint32_t)n, (uint32_t)ic, whole ? (uint32_t)(off / size) : 0, (int32_t)bv, (uint32_t)bi);
	if (_pipe.stencilByBits) [self stencilBits:^{ _vk->vkCmdDrawIndexed(_vkcb, (uint32_t)n, (uint32_t)ic, whole ? (uint32_t)(off / size) : 0, (int32_t)bv, (uint32_t)bi); }];
}
- (void)drawIndexedPrimitives:(MTLPrimitiveType)t indexCount:(NSUInteger)n indexType:(MTLIndexType)it indexBuffer:(id<MTLBuffer>)ib
            indexBufferOffset:(NSUInteger)off instanceCount:(NSUInteger)ic
{
	[self drawIndexedPrimitives:t indexCount:n indexType:it indexBuffer:ib indexBufferOffset:off instanceCount:ic baseVertex:0 baseInstance:0];
}
- (void)drawIndexedPrimitives:(MTLPrimitiveType)t indexCount:(NSUInteger)n indexType:(MTLIndexType)it indexBuffer:(id<MTLBuffer>)ib
            indexBufferOffset:(NSUInteger)off
{
	[self drawIndexedPrimitives:t indexCount:n indexType:it indexBuffer:ib indexBufferOffset:off instanceCount:1 baseVertex:0 baseInstance:0];
}
- (void)drawPrimitives:(MTLPrimitiveType)t indirectBuffer:(id<MTLBuffer>)buf indirectBufferOffset:(NSUInteger)off
{
	if (gTraceRes) anaTraceRes("draw indirect %s type %lu", _pipe.label.UTF8String ?: "", (unsigned long)t);
	if (!buf || ![self prepareDraw:t]) return;
	AnaBuffer *b = (AnaBuffer *)buf;
	[_cb keepBuffer:b];
	_vk->vkCmdDrawIndirect(_vkcb, b.mem->a.buf, off, 1, 16); // same field order as Metal's arguments (R4.7.40)
	if (_pipe.stencilByBits) [self stencilBits:^{ _vk->vkCmdDrawIndirect(_vkcb, b.mem->a.buf, off, 1, 16); }];
}
- (void)drawIndexedPrimitives:(MTLPrimitiveType)t indexType:(MTLIndexType)it indexBuffer:(id<MTLBuffer>)ib indexBufferOffset:(NSUInteger)off
               indirectBuffer:(id<MTLBuffer>)buf indirectBufferOffset:(NSUInteger)ioff
{
	if (!buf || !ib || ![self prepareDraw:t]) return;
	AnaBuffer *b = (AnaBuffer *)buf, *x = (AnaBuffer *)ib;
	[_cb keepBuffer:b];
	[_cb keepBuffer:x];
	[self bindIndex:x.mem->a.buf offset:off type:it];
	_vk->vkCmdDrawIndexedIndirect(_vkcb, b.mem->a.buf, ioff, 1, 20);
	if (_pipe.stencilByBits) [self stencilBits:^{ _vk->vkCmdDrawIndexedIndirect(_vkcb, b.mem->a.buf, ioff, 1, 20); }];
}

// ---- synchronization and the rest ----
- (void)textureBarrier
{
	if (gTraceRes) anaTraceRes("textureBarrier");
	_needBarrier = YES; // at the next draw that samples a target (prepareLoop)
}
- (void)memoryBarrierWithScope:(MTLBarrierScope)s afterStages:(MTLRenderStages)a beforeStages:(MTLRenderStages)b
{
	if (s & MTLBarrierScopeRenderTargets) [self textureBarrier];
}
- (void)memoryBarrierWithResources:(const id<MTLResource> __unsafe_unretained *)r count:(NSUInteger)n afterStages:(MTLRenderStages)a
                      beforeStages:(MTLRenderStages)b {}
- (void)updateFence:(id<MTLFence>)f afterStages:(MTLRenderStages)s { [_cb fenceUpdated:(AnaFence *)f]; }
- (void)waitForFence:(id<MTLFence>)f beforeStages:(MTLRenderStages)s { [_cb fenceWaited:(AnaFence *)f]; }
- (void)useResource:(id<MTLResource>)r usage:(MTLResourceUsage)u { [_cb useIndirect:r usage:u]; }
- (void)useResource:(id<MTLResource>)r usage:(MTLResourceUsage)u stages:(MTLRenderStages)s { [_cb useIndirect:r usage:u]; }
- (void)useResources:(const id<MTLResource> __unsafe_unretained *)r count:(NSUInteger)n usage:(MTLResourceUsage)u
{
	for (NSUInteger i = 0; i < n; i++) [_cb useIndirect:r[i] usage:u];
}
- (void)useResources:(const id<MTLResource> __unsafe_unretained *)r count:(NSUInteger)n usage:(MTLResourceUsage)u stages:(MTLRenderStages)s
{
	[self useResources:r count:n usage:u];
}
- (void)useHeap:(id<MTLHeap>)h { if (h) [_cb keepObject:h]; }
- (void)useHeap:(id<MTLHeap>)h stages:(MTLRenderStages)s { if (h) [_cb keepObject:h]; }
- (void)useHeaps:(const id<MTLHeap> __unsafe_unretained *)h count:(NSUInteger)n {}
- (void)useHeaps:(const id<MTLHeap> __unsafe_unretained *)h count:(NSUInteger)n stages:(MTLRenderStages)s {}
- (void)insertDebugSignpost:(NSString *)s {}
- (void)pushDebugGroup:(NSString *)s {}
- (void)popDebugGroup {}

- (void)endEncoding
{
	if (_ended)
		return;
	_ended = YES;
	if (_qactive) {
		_vk->vkCmdEndQuery(_vkcb, _qpool, _queries.back().second);
		_qactive = NO;
	}
	_vk->vkCmdEndRendering(_vkcb);
	_cb.inRenderPass = NO;
	static AnaStage late[2]; // the block is the next encoder's now; what a client still sets here goes nowhere
	_stage = late;
	fullBarrier(_vk, _vkcb);
	if (_loop) [self loopLayout:NO];
	if (_dumpTarget) [_cb dumpTexture:_dumpTarget tag:_dumpPipes ?: @""];
	for (AnaTexture *t in _dumpSampled)
		[_cb dumpTexture:t tag:@" (sampled by this pass)"];
	if (_qpool) {
		// results: every query into host memory, then summed per offset into the visibility buffer at completion
		// (Metal writes the buffer at the end of the pass; values of one offset accumulate within the pass)
		VkBuffer qb;
		uint64_t qoff = 0;
		std::vector<uint64_t> zero(_qcount, 0);
		uint64_t qaddr = [_cb upload:zero.data() length:zero.size() * 8 buffer:&qb offset:&qoff];
		AnaVk *vk = _vk;
		VkQueryPool pool = _qpool;
		if (qaddr) {
			_vk->vkCmdCopyQueryPoolResults(_vkcb, pool, 0, _qcount, qb, qoff, 8, VK_QUERY_RESULT_64_BIT | VK_QUERY_RESULT_WAIT_BIT);
			fullBarrier(_vk, _vkcb, VK_PIPELINE_STAGE_HOST_BIT, VK_ACCESS_HOST_READ_BIT);
		}
		AnaBuffer *vb = _visBuf;
		auto queries = _queries;
		uint32_t n = _qcount;
		// the upload block is host memory of this command buffer: read it before it is recycled
		const uint64_t *res = qaddr ? (const uint64_t *)[_cb uploadPointerFor:qaddr] : nullptr;
		[_cb onComplete:^{
			uint8_t *dst = (uint8_t *)vb.contents;
			if (res && dst) {
				std::map<NSUInteger, uint64_t> sum;
				for (auto &q : queries) sum[q.first] = 0;
				for (auto &q : queries) if (q.second < n) sum[q.first] += res[q.second];
				for (auto &s : sum) memcpy(dst + s.first, &s.second, 8);
			} else if (!dst)
				anaLog("visibility results into a buffer without CPU access are not done");
			vk->vkDestroyQueryPool(vk->dev, pool, nullptr);
		}];
		_qpool = VK_NULL_HANDLE;
	}
	for (AnaTexture *t in _written)
		[_cb wroteTexture:t];
	[_cb encoderEnded];
}
@end

id<MTLRenderCommandEncoder> anaRenderEncoder(AnaCommandBuffer *cb, MTLRenderPassDescriptor *d)
{
	return [[AnaRenderEncoder alloc] initWithCommandBuffer:cb descriptor:d];
}
