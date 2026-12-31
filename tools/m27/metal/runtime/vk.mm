// SPDX-License-Identifier: MIT
#include <iterator>
#include "calltimes.h"
#include "vk.h"
#include "drivers.h"
#include "fits.h"
#include "formats.h"
#include "onprocessor.h"
#include "shared.h"
#import <Foundation/Foundation.h>
#include <CoreFoundation/CoreFoundation.h>
#include <chrono>
#include <CommonCrypto/CommonDigest.h>
#include <condition_variable>
#include <deque>
#include <errno.h>
#include <immintrin.h>
#include <fcntl.h>
#include <pthread.h>
#include <sys/acl.h>
#include <sys/stat.h>
#include <sys/sysctl.h>
#include <thread>
#include <unistd.h>
#include "../air2spv/abi.h"
#include <algorithm>
#include <cstdarg>
#include <map>
#include <set>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <dlfcn.h>
#include <os/log.h>
#include <unistd.h>

void anaLog(const char *fmt, ...)
{
	static os_log_t log = os_log_create("net.summyt.anathema", "metal");
	char buf[1024];
	va_list ap;
	va_start(ap, fmt);
	vsnprintf(buf, sizeof buf, fmt, ap);
	va_end(ap);
	os_log(log, "%{public}s", buf);
	if (getenv("ANATHEMA_METAL_LOG"))
		fprintf(stderr, "anametal: %s\n", buf);
}

bool AnaVk::processorOnly = false;

static std::atomic<uint64_t> gLastWork{0}; // CLOCK_UPTIME_RAW ns: the last submission, on the processor's device

// A service of kLeavesWhenIdle ends itself once it has drawn nothing for a minute, the way launchd's services do when they have
// nothing to do: xpc_transaction_exit_clean() waits for questions still being answered, and launchd starts it with the next one.
static void leaveWhenIdle(AnaVk *vk)
{
	const double idle = (clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - gLastWork) / 1e9;
	const double in = anaLeaveIn(getprogname(), idle, vk->compiling || vk->completed() < vk->lastSubmitted());
	if (in < 0) return;
	if (in == 0) {
		if (auto leave = (void (*)(void))dlsym(RTLD_DEFAULT, "xpc_transaction_exit_clean")) {
			anaLog("nothing drawn for %.0f s: %s leaves, its memory comes back; launchd starts it when it is needed", idle, getprogname());
			leave();
		}
		return;
	}
	dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(in * 1e9) + 100000000), dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{
		leaveWhenIdle(vk);
	});
}

AnaVk *AnaVk::get(std::string *why)
{
	static AnaVk *the;
	static std::string reason;
	static std::once_flag once;
	std::call_once(once, [] {
		auto *v = new AnaVk;
		if (v->init(reason)) {
			the = v;
			gLastWork = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
			if (processorOnly) leaveWhenIdle(v);
		} else
			anaLog("no Vulkan device: %s", reason.c_str());
	});
	if (!the && why)
		*why = reason;
	return the;
}

bool AnaVk::init(std::string &why)
{
	anaCloseEnvironment();
	if (processorOnly) { // half of the processors at most, and its threads come after WindowServer's (virtio3d/mesa/0007)
		int cpus = 2;
		size_t len = sizeof cpus;
		sysctlbyname("hw.logicalcpu", &cpus, &len, nullptr, 0);
		setenv("LP_NUM_THREADS", std::to_string(std::clamp(cpus / 2, 1, 8)).c_str(), 1);
	}
	// one cache on disk, ours (loadPipelineCache), not Mesa's own as well
	setenv("MESA_SHADER_CACHE_DISABLE", "true", 1);
	{
		// Metal's own GPU watchdog is a few seconds; 10 s leaves long kernels room (spec 06 RT-1-41: <= 10 s).
		// ANATHEMA_METAL_WATCHDOG_MS=0 turns it off
		const char *w = getenv("ANATHEMA_METAL_WATCHDOG_MS");
		uint64_t ms = w ? strtoull(w, nullptr, 10) : 10000;
		watchdogNs = ms ? ms * 1000000ull : UINT64_MAX;
	}
	// device choice: ANATHEMA_METAL_VK names one by substring; else a real GPU (Venus) before the CPU (lavapipe)
	const char *want = getenv("ANATHEMA_METAL_VK");
	static std::string plistWant; // or the plist's VulkanDevice (system processes such as WindowServer have no env of ours)
	if (!want) {
		CFPropertyListRef v = CFPreferencesCopyValue(CFSTR("VulkanDevice"), CFSTR("/Library/Preferences/net.summyt.anathema.metal"),
		                                             kCFPreferencesAnyUser, kCFPreferencesCurrentHost);
		char buf[128];
		if (v && CFGetTypeID(v) == CFStringGetTypeID() && CFStringGetCString((CFStringRef)v, buf, sizeof buf, kCFStringEncodingUTF8)) {
			plistWant = buf;
			want = plistWant.c_str();
		}
		if (v) CFRelease(v);
	}
	static char paths[ANA_MAX_DRIVERS][PATH_MAX];
	int drivers = anaDrivers(paths, true), bestScore = -1, chosen = 0;
	if (anaRefused[0])
		anaLog("Vulkan driver left out: %s", anaRefused);
	PFN_vkGetInstanceProcAddr gipa = nullptr;
	std::string took; // what each step cost, for the log: WebKit gives its GPU process 3 s for all of this
	auto since = std::chrono::steady_clock::now();
	auto step = [&](const char *what) {
		auto now = std::chrono::steady_clock::now();
		took += (took.empty() ? "" : ", ") + std::string(what) + " " +
		        std::to_string(std::chrono::duration_cast<std::chrono::milliseconds>(now - since).count());
		since = now;
	};
#define ANA_LOAD_I(f) f = (PFN_##f)gipa(instance, #f);
	for (int k = 0; k < drivers; k++) {
		if (processorOnly && !strstr(paths[k], "libvulkan_lvp"))
			continue;
		if (bestScore >= 2 && k == drivers - 1 && strstr(paths[k], "libvulkan_lvp") && !(want && bestScore < 10))
			break; // there is a GPU: the processor's driver (LLVM, 67 MB) stays on the disk
		if (!anaDriverFits(paths[k]))
			continue;
		uint32_t (*drops)(void) = nullptr;
		AnaJobStatus asks = nullptr;
		PFN_vkGetInstanceProcAddr g = anaOpenDriver(paths[k], &drops, &asks);
		step(strrchr(paths[k], '/') + 1);
		auto create = g ? (PFN_vkCreateInstance)g(nullptr, "vkCreateInstance") : nullptr;
		VkApplicationInfo app{VK_STRUCTURE_TYPE_APPLICATION_INFO};
		app.pApplicationName = "Anathema Metal";
		app.apiVersion = VK_API_VERSION_1_3;
		VkInstanceCreateInfo ici{VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO};
		ici.pApplicationInfo = &app;
		VkInstance inst = VK_NULL_HANDLE;
		VkResult r = create ? create(&ici, nullptr, &inst) : VK_ERROR_INCOMPATIBLE_DRIVER;
		if (r != VK_SUCCESS) {
			anaLog("%s: no instance (%d)", paths[k], r);
			continue;
		}
		auto enumerate = (PFN_vkEnumeratePhysicalDevices)g(inst, "vkEnumeratePhysicalDevices");
		auto properties = (PFN_vkGetPhysicalDeviceProperties)g(inst, "vkGetPhysicalDeviceProperties");
		uint32_t np = 0;
		enumerate(inst, &np, nullptr);
		std::vector<VkPhysicalDevice> pds(np);
		if (np && enumerate(inst, &np, pds.data()) < 0)
			np = 0;
		bool taken = false;
		for (uint32_t i = 0; i < np; i++) {
			VkPhysicalDeviceProperties p;
			properties(pds[i], &p);
			if (p.apiVersion < VK_API_VERSION_1_3)
				continue;
			int score = p.deviceType == VK_PHYSICAL_DEVICE_TYPE_CPU ? 1 : 2;
			if (want && strstr(p.deviceName, want))
				score = 10;
			if (score > bestScore) {
				if (!taken && instance)
					((PFN_vkDestroyInstance)gipa(instance, "vkDestroyInstance"))(instance, nullptr);
				bestScore = score, phys = pds[i], instance = inst, gipa = g, dropped = drops, jobStatus = asks, taken = true, chosen = k;
			}
		}
		if (!taken)
			((PFN_vkDestroyInstance)g(inst, "vkDestroyInstance"))(inst, nullptr);
		step("card");
	}
	if (bestScore < 0) {
		why = drivers ? "no Vulkan 1.3 device" : anaRefused[0] ? std::string("no Vulkan driver: ") + anaRefused : "no Vulkan driver in " ANA_DRIVER_DIR;
		return false;
	}
	driverPath = paths[chosen];
	wantsStaging = driverPath.find("libvulkan_svga3d") != std::string::npos;
	anaDriverId(paths[chosen], (const void *)gipa, driverId);
	ANA_VK_INSTANCE_FUNCS(ANA_LOAD_I)
#undef ANA_LOAD_I
	vkGetPhysicalDeviceProperties(phys, &props);
	vkGetPhysicalDeviceMemoryProperties(phys, &memProps);
	const auto stencil = [&](VkFormat f) {
		VkFormatProperties p{};
		vkGetPhysicalDeviceFormatProperties(phys, f, &p);
		return (p.optimalTilingFeatures & VK_FORMAT_FEATURE_DEPTH_STENCIL_ATTACHMENT_BIT) != 0;
	};
	if (!stencil(VK_FORMAT_S8_UINT)) // the smaller one first
		for (VkFormat f : {VK_FORMAT_D24_UNORM_S8_UINT, VK_FORMAT_D32_SFLOAT_S8_UINT})
			if (stencil(f)) {
				anaStencil8In(f);
				anaLog("this card has no stencil without depth: Stencil8 is kept in format %d", (int)f);
				break;
			}

	VkPhysicalDeviceSubgroupSizeControlProperties ssc{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SUBGROUP_SIZE_CONTROL_PROPERTIES};
	VkPhysicalDeviceMaintenance4Properties m4{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MAINTENANCE_4_PROPERTIES, &ssc};
	VkPhysicalDeviceDriverProperties drv{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DRIVER_PROPERTIES, &m4};
	subgroup = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SUBGROUP_PROPERTIES, &drv};
	VkPhysicalDeviceProperties2 p2{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2, &subgroup};
	vkGetPhysicalDeviceProperties2(phys, &p2);
	minSubgroup = ssc.minSubgroupSize;
	maxSubgroup = ssc.maxSubgroupSize;
	bool stage32 = (ssc.requiredSubgroupSizeStages & VK_SHADER_STAGE_COMPUTE_BIT) != 0;
	maxBuffer = m4.maxBufferSize;
	driverName = drv.driverName;

	// robustness2: null descriptors for unbound textures (03 §10.4) and Metal's out-of-bounds texel reads (§10.3)
	VkPhysicalDeviceRobustness2FeaturesEXT fr2{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ROBUSTNESS_2_FEATURES_EXT};
	bool hasHostMemory = false;
	bool hasRobust2 = false, hasLocalRead = false, hasDivisor = false, hasLoopLayout = false, hasLoopState = false;
	const char *prioExt = nullptr;
	bool hasPush = false;
	VkPhysicalDeviceVertexAttributeDivisorFeaturesKHR fdv{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VERTEX_ATTRIBUTE_DIVISOR_FEATURES_KHR};
	VkPhysicalDeviceDynamicRenderingLocalReadFeaturesKHR flr{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DYNAMIC_RENDERING_LOCAL_READ_FEATURES_KHR};
	{
		uint32_t ne = 0;
		vkEnumerateDeviceExtensionProperties(phys, nullptr, &ne, nullptr);
		std::vector<VkExtensionProperties> ex(ne);
		vkEnumerateDeviceExtensionProperties(phys, nullptr, &ne, ex.data());
		for (auto &e : ex)
			if (!strcmp(e.extensionName, VK_EXT_ROBUSTNESS_2_EXTENSION_NAME))
				hasRobust2 = true;
			else if (!strcmp(e.extensionName, VK_KHR_PUSH_DESCRIPTOR_EXTENSION_NAME))
				hasPush = true;
			else if (!strcmp(e.extensionName, VK_KHR_DYNAMIC_RENDERING_LOCAL_READ_EXTENSION_NAME))
				hasLocalRead = true;
			else if (!strcmp(e.extensionName, VK_KHR_VERTEX_ATTRIBUTE_DIVISOR_EXTENSION_NAME))
				hasDivisor = true;
			else if (!strcmp(e.extensionName, VK_EXT_ATTACHMENT_FEEDBACK_LOOP_LAYOUT_EXTENSION_NAME))
				hasLoopLayout = true;
			else if (!strcmp(e.extensionName, VK_EXT_ATTACHMENT_FEEDBACK_LOOP_DYNAMIC_STATE_EXTENSION_NAME))
				hasLoopState = true;
			else if (!strcmp(e.extensionName, VK_EXT_MEMORY_BUDGET_EXTENSION_NAME))
				memoryBudget = true;
			else if (!strcmp(e.extensionName, VK_EXT_EXTERNAL_MEMORY_HOST_EXTENSION_NAME))
				hasHostMemory = true;
			else if (!strcmp(e.extensionName, VK_EXT_SHADER_STENCIL_EXPORT_EXTENSION_NAME))
				stencilExport = true;
			else if (!strcmp(e.extensionName, VK_KHR_FRAGMENT_SHADER_BARYCENTRIC_EXTENSION_NAME))
				barycentric = true;
			else if (!strcmp(e.extensionName, VK_KHR_GLOBAL_PRIORITY_EXTENSION_NAME))
				prioExt = VK_KHR_GLOBAL_PRIORITY_EXTENSION_NAME;
			else if (!strcmp(e.extensionName, VK_EXT_GLOBAL_PRIORITY_EXTENSION_NAME) && !prioExt)
				prioExt = VK_EXT_GLOBAL_PRIORITY_EXTENSION_NAME;
	}
	fdv.pNext = hasRobust2 ? &fr2 : nullptr;
	flr.pNext = hasDivisor ? (void *)&fdv : hasRobust2 ? (void *)&fr2 : nullptr;
	VkPhysicalDeviceVulkan13Features f13{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_3_FEATURES, hasLocalRead ? (void *)&flr : hasDivisor ? (void *)&fdv : hasRobust2 ? (void *)&fr2 : nullptr};
	VkPhysicalDeviceVulkan12Features f12{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES, &f13};
	VkPhysicalDeviceVulkan11Features f11{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_1_FEATURES, &f12};
	VkPhysicalDeviceAttachmentFeedbackLoopLayoutFeaturesEXT fll{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ATTACHMENT_FEEDBACK_LOOP_LAYOUT_FEATURES_EXT, &f11};
	VkPhysicalDeviceAttachmentFeedbackLoopDynamicStateFeaturesEXT fls{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ATTACHMENT_FEEDBACK_LOOP_DYNAMIC_STATE_FEATURES_EXT, &fll};
	VkPhysicalDeviceFeatures2 f2{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2, hasLoopLayout && hasLoopState ? (void *)&fls : (void *)&f11};
	vkGetPhysicalDeviceFeatures2(phys, &f2);
	// the T1 floor (spec 04 §4.13)
	if (!f12.bufferDeviceAddress || !f2.features.shaderInt64 || !f12.vulkanMemoryModel || !f12.timelineSemaphore) {
		why = std::string(props.deviceName) + " lacks bufferDeviceAddress, shaderInt64, vulkanMemoryModel or timelineSemaphore";
		return false;
	}
	VkPhysicalDeviceRobustness2FeaturesEXT er2{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ROBUSTNESS_2_FEATURES_EXT};
	er2.nullDescriptor = nullDescriptor = fr2.nullDescriptor;
	er2.robustImageAccess2 = robustImage = fr2.robustImageAccess2;
	// texture buffers: out-of-bounds texel reads give 0 and writes are dropped (03 §10.9); needs robustBufferAccess
	er2.robustBufferAccess2 = fr2.robustBufferAccess2 && f2.features.robustBufferAccess;
	VkPhysicalDeviceDynamicRenderingLocalReadFeaturesKHR elr{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DYNAMIC_RENDERING_LOCAL_READ_FEATURES_KHR};
	elr.dynamicRenderingLocalRead = localRead = hasLocalRead && flr.dynamicRenderingLocalRead;
	VkPhysicalDeviceVertexAttributeDivisorFeaturesKHR edv{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VERTEX_ATTRIBUTE_DIVISOR_FEATURES_KHR};
	edv.vertexAttributeInstanceRateDivisor = divisor = hasDivisor && fdv.vertexAttributeInstanceRateDivisor;
	edv.pNext = hasRobust2 ? &er2 : nullptr;
	elr.pNext = divisor ? (void *)&edv : hasRobust2 ? (void *)&er2 : nullptr;
	VkPhysicalDeviceVulkan13Features e13{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_3_FEATURES,
	                                     localRead ? (void *)&elr : divisor ? (void *)&edv : hasRobust2 ? (void *)&er2 : nullptr};
	e13.shaderZeroInitializeWorkgroupMemory = zeroInitWorkgroup = f13.shaderZeroInitializeWorkgroupMemory;
	e13.subgroupSizeControl = subgroupSizeControl = f13.subgroupSizeControl;
	// a reported size of 32 is no promise: Mesa's Intel driver reports 32 and runs 8 or 16 lanes unless a pipeline
	// requires a size (pipeline.mm does). Without a way to be sure, SIMD-groups are emulated
	simd32 = (minSubgroup == 32 && maxSubgroup == 32) || (subgroupSizeControl && stage32 && minSubgroup <= 32 && maxSubgroup >= 32);
	// and with all we translate SIMD-group functions to: hasvk on Haswell has the size, but no arithmetic, and its compiler aborts on it
	const VkSubgroupFeatureFlags simdOps = VK_SUBGROUP_FEATURE_BASIC_BIT | VK_SUBGROUP_FEATURE_VOTE_BIT | VK_SUBGROUP_FEATURE_BALLOT_BIT |
	                                       VK_SUBGROUP_FEATURE_ARITHMETIC_BIT | VK_SUBGROUP_FEATURE_SHUFFLE_BIT;
	simd32 = simd32 && (subgroup.supportedOperations & simdOps) == simdOps && (subgroup.supportedStages & VK_SHADER_STAGE_COMPUTE_BIT);
	anaLog("SIMD-groups of 32: %s (subgroups of %u to %u, operations 0x%x, stages 0x%x)", simd32 ? "native" : "not native", minSubgroup, maxSubgroup,
	       subgroup.supportedOperations, subgroup.supportedStages);
	e13.computeFullSubgroups = fullSubgroups = f13.computeFullSubgroups;
	e13.maintenance4 = f13.maintenance4;
	e13.pipelineCreationCacheControl = cacheControl = f13.pipelineCreationCacheControl;
	e13.synchronization2 = f13.synchronization2;
	// T2: one dynamic rendering per render encoder, demote for discard_fragment (spec 04 §4.13)
	e13.dynamicRendering = rendering = f13.dynamicRendering;
	e13.shaderDemoteToHelperInvocation = f13.shaderDemoteToHelperInvocation;
	VkPhysicalDeviceVulkan12Features e12{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES, &e13};
	e12.bufferDeviceAddress = 1;
	e12.vulkanMemoryModel = 1;
	e12.vulkanMemoryModelDeviceScope = f12.vulkanMemoryModelDeviceScope;
	e12.timelineSemaphore = 1;
	e12.shaderInt8 = int8 = f12.shaderInt8;
	e12.shaderFloat16 = float16 = f12.shaderFloat16;
	e12.storageBuffer8BitAccess = storage8 = f12.storageBuffer8BitAccess;
	e12.uniformAndStorageBuffer8BitAccess = f12.uniformAndStorageBuffer8BitAccess;
	e12.shaderBufferInt64Atomics = f12.shaderBufferInt64Atomics;
	e12.shaderSharedInt64Atomics = f12.shaderSharedInt64Atomics;
	e12.scalarBlockLayout = f12.scalarBlockLayout;
	e12.hostQueryReset = f12.hostQueryReset;
	// textures and samplers are one bindless descriptor set (indices in the argument blocks)
	e12.runtimeDescriptorArray = f12.runtimeDescriptorArray;
	e12.descriptorBindingPartiallyBound = f12.descriptorBindingPartiallyBound;
	e12.descriptorBindingSampledImageUpdateAfterBind = f12.descriptorBindingSampledImageUpdateAfterBind;
	e12.descriptorBindingStorageImageUpdateAfterBind = f12.descriptorBindingStorageImageUpdateAfterBind;
	e12.descriptorBindingUpdateUnusedWhilePending = f12.descriptorBindingUpdateUnusedWhilePending;
	e12.samplerMirrorClampToEdge = f12.samplerMirrorClampToEdge;
	e12.shaderOutputLayer = layerOutput = f12.shaderOutputLayer;
	e12.shaderOutputViewportIndex = viewportOutput = f12.shaderOutputViewportIndex;
	e12.samplerFilterMinmax = minmaxFilter = f12.samplerFilterMinmax;
	// handles that are not straight from an argument may differ per invocation (air2spv textures.cpp)
	e12.shaderSampledImageArrayNonUniformIndexing = f12.shaderSampledImageArrayNonUniformIndexing;
	e12.shaderStorageImageArrayNonUniformIndexing = f12.shaderStorageImageArrayNonUniformIndexing;
	bindless = f12.runtimeDescriptorArray && f12.descriptorBindingPartiallyBound && f12.descriptorBindingSampledImageUpdateAfterBind &&
	           f12.descriptorBindingStorageImageUpdateAfterBind && f12.descriptorBindingUpdateUnusedWhilePending;
	// without descriptor indexing: fixed bindings (vk.h). ANATHEMA_METAL_FIXED_BINDINGS or the plist's FixedBindings: on any device, for tests
	bool wantFixed = getenv("ANATHEMA_METAL_FIXED_BINDINGS");
	if (CFPropertyListRef v = CFPreferencesCopyValue(CFSTR("FixedBindings"), CFSTR("/Library/Preferences/net.summyt.anathema.metal"),
	                                                 kCFPreferencesAnyUser, kCFPreferencesCurrentHost)) {
		wantFixed |= CFGetTypeID(v) == CFBooleanGetTypeID() && CFBooleanGetValue((CFBooleanRef)v);
		CFRelease(v);
	}
	fixedBindings = (!bindless || wantFixed) && hasPush && nullDescriptor;
	if (fixedBindings) bindless = false;
	bool texelBindless = f12.descriptorBindingUniformTexelBufferUpdateAfterBind && f12.descriptorBindingStorageTexelBufferUpdateAfterBind;
	e12.descriptorBindingUniformTexelBufferUpdateAfterBind = f12.descriptorBindingUniformTexelBufferUpdateAfterBind;
	e12.descriptorBindingStorageTexelBufferUpdateAfterBind = f12.descriptorBindingStorageTexelBufferUpdateAfterBind;
	e12.shaderUniformTexelBufferArrayNonUniformIndexing = f12.shaderUniformTexelBufferArrayNonUniformIndexing;
	e12.shaderStorageTexelBufferArrayNonUniformIndexing = f12.shaderStorageTexelBufferArrayNonUniformIndexing;
	VkPhysicalDeviceVulkan11Features e11{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_1_FEATURES, &e12};
	e11.storageBuffer16BitAccess = storage16 = f11.storageBuffer16BitAccess;
	e11.uniformAndStorageBuffer16BitAccess = f11.uniformAndStorageBuffer16BitAccess;
	e11.shaderDrawParameters = f11.shaderDrawParameters;
	feedbackLoop = fll.attachmentFeedbackLoopLayout && fls.attachmentFeedbackLoopDynamicState && !getenv("ANATHEMA_METAL_NO_FEEDBACK_LOOP");
	VkPhysicalDeviceAttachmentFeedbackLoopLayoutFeaturesEXT ell{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ATTACHMENT_FEEDBACK_LOOP_LAYOUT_FEATURES_EXT, &e11, VK_TRUE};
	VkPhysicalDeviceAttachmentFeedbackLoopDynamicStateFeaturesEXT els{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ATTACHMENT_FEEDBACK_LOOP_DYNAMIC_STATE_FEATURES_EXT, &ell, VK_TRUE};
	VkPhysicalDeviceFeatures2 e2{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2, feedbackLoop ? (void *)&els : (void *)&e11};
	e2.features.shaderFloat64 = float64 = f2.features.shaderFloat64;
	e2.features.shaderInt64 = 1;
	e2.features.shaderInt16 = int16 = f2.features.shaderInt16;
	{ // the T2 render features, as far as the device has them (R4.13)
		const VkPhysicalDeviceFeatures &h = f2.features;
		VkPhysicalDeviceFeatures &e = e2.features;
		e.independentBlend = h.independentBlend;
		e.dualSrcBlend = h.dualSrcBlend;
		e.depthClamp = h.depthClamp;
		e.depthBiasClamp = h.depthBiasClamp;
		e.fillModeNonSolid = h.fillModeNonSolid;
		e.largePoints = h.largePoints;
		e.multiViewport = h.multiViewport;
		e.geometryShader = h.geometryShader; // for [[primitive_id]] in fragment functions, and [[barycentric_coord]] without its extension
		e.shaderTessellationAndGeometryPointSize = h.shaderTessellationAndGeometryPointSize;
		e.sampleRateShading = h.sampleRateShading;
		e.samplerAnisotropy = h.samplerAnisotropy;
		e.imageCubeArray = h.imageCubeArray;
		e.fragmentStoresAndAtomics = h.fragmentStoresAndAtomics;
		e.vertexPipelineStoresAndAtomics = h.vertexPipelineStoresAndAtomics;
		e.shaderClipDistance = h.shaderClipDistance;
		e.drawIndirectFirstInstance = h.drawIndirectFirstInstance;
		e.fullDrawIndexUint32 = h.fullDrawIndexUint32;
		e.shaderStorageImageWriteWithoutFormat = h.shaderStorageImageWriteWithoutFormat;
		e.shaderStorageImageReadWithoutFormat = h.shaderStorageImageReadWithoutFormat;
		e.shaderImageGatherExtended = h.shaderImageGatherExtended;
		// the processor too: the lavapipe we ship (mesa 26.3.1 with our patches) reads all of them (mtlref fmt.BC*); an older one crashed there
		e.textureCompressionBC = h.textureCompressionBC;
		e.occlusionQueryPrecise = h.occlusionQueryPrecise;
		e.alphaToOne = h.alphaToOne;
		e.shaderResourceMinLod = h.shaderResourceMinLod;
		e.robustBufferAccess = fr2.robustBufferAccess2 && h.robustBufferAccess;
		features = e;
	}

	uint32_t nq = 0;
	vkGetPhysicalDeviceQueueFamilyProperties(phys, &nq, nullptr);
	std::vector<VkQueueFamilyProperties> qf(nq);
	vkGetPhysicalDeviceQueueFamilyProperties(phys, &nq, qf.data());
	int fam = -1;
	for (uint32_t i = 0; i < nq; i++) // one queue that does graphics and compute (R4.1.3)
		if ((qf[i].queueFlags & (VK_QUEUE_GRAPHICS_BIT | VK_QUEUE_COMPUTE_BIT)) == (VK_QUEUE_GRAPHICS_BIT | VK_QUEUE_COMPUTE_BIT)) {
			fam = (int)i;
			break;
		}
	if (fam < 0)
		for (uint32_t i = 0; i < nq && fam < 0; i++)
			if (qf[i].queueFlags & VK_QUEUE_COMPUTE_BIT)
				fam = (int)i;
	if (fam < 0) {
		why = "no compute queue";
		return false;
	}
	queueFamily = (uint32_t)fam;
	float prio = 1;
	VkDeviceQueueCreateInfo qci{VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO};
	qci.queueFamilyIndex = queueFamily;
	qci.queueCount = 1;
	qci.pQueuePriorities = &prio;
	// high priority for the compositor (setGPUPriority: can only be recorded: Vulkan fixes it per queue at creation);
	// ANATHEMA_METAL_PRIORITY=high|medium|low overrides, for tests
	VkDeviceQueueGlobalPriorityCreateInfoKHR gp{VK_STRUCTURE_TYPE_DEVICE_QUEUE_GLOBAL_PRIORITY_CREATE_INFO_KHR};
	{
		const char *env = getenv("ANATHEMA_METAL_PRIORITY");
		gp.globalPriority = env ? (!strcmp(env, "high") ? VK_QUEUE_GLOBAL_PRIORITY_HIGH_KHR : !strcmp(env, "low") ? VK_QUEUE_GLOBAL_PRIORITY_LOW_KHR
		                                                                                     : VK_QUEUE_GLOBAL_PRIORITY_MEDIUM_KHR)
		                        : !strcmp(getprogname(), "WindowServer") ? VK_QUEUE_GLOBAL_PRIORITY_HIGH_KHR : VK_QUEUE_GLOBAL_PRIORITY_MEDIUM_KHR;
		if (prioExt && gp.globalPriority != VK_QUEUE_GLOBAL_PRIORITY_MEDIUM_KHR) qci.pNext = &gp;
	}
	VkPhysicalDeviceFragmentShaderBarycentricFeaturesKHR bary{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FRAGMENT_SHADER_BARYCENTRIC_FEATURES_KHR};
	if (barycentric) {
		VkPhysicalDeviceFeatures2 q{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2, &bary};
		vkGetPhysicalDeviceFeatures2(phys, &q);
		barycentric = bary.fragmentShaderBarycentric;
		bary.pNext = e2.pNext;
		if (barycentric) e2.pNext = &bary;
	}
	VkDeviceCreateInfo dci{VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO, &e2};
	const char *devExts[10];
	uint32_t nde = 0;
	if (hasRobust2) devExts[nde++] = VK_EXT_ROBUSTNESS_2_EXTENSION_NAME;
	if (barycentric) devExts[nde++] = VK_KHR_FRAGMENT_SHADER_BARYCENTRIC_EXTENSION_NAME;
	if (fixedBindings) devExts[nde++] = VK_KHR_PUSH_DESCRIPTOR_EXTENSION_NAME;
	if (stencilExport) devExts[nde++] = VK_EXT_SHADER_STENCIL_EXPORT_EXTENSION_NAME;
	if (localRead) devExts[nde++] = VK_KHR_DYNAMIC_RENDERING_LOCAL_READ_EXTENSION_NAME;
	if (feedbackLoop) {
		devExts[nde++] = VK_EXT_ATTACHMENT_FEEDBACK_LOOP_LAYOUT_EXTENSION_NAME;
		devExts[nde++] = VK_EXT_ATTACHMENT_FEEDBACK_LOOP_DYNAMIC_STATE_EXTENSION_NAME;
	}
	if (divisor) devExts[nde++] = VK_KHR_VERTEX_ATTRIBUTE_DIVISOR_EXTENSION_NAME;
	// the program's own pages, only where the "card" is this process itself: a real card would keep them wired, and no kernel part of
	// ours counts such pages or watches how long they are used
	hasHostMemory &= onProcessor();
	if (hasHostMemory) { // and not where it is switched off: HostImport false in the settings file
		NSNumber *on = [NSDictionary dictionaryWithContentsOfFile:@"/Library/Preferences/net.summyt.anathema.metal.plist"][@"HostImport"];
		if ([on isKindOfClass:[NSNumber class]] && !on.boolValue) {
			hasHostMemory = false;
			anaLog("client memory: HostImport is off: copied");
		}
	}
	if (hasHostMemory) devExts[nde++] = VK_EXT_EXTERNAL_MEMORY_HOST_EXTENSION_NAME;
	// last, so the retry below can drop it again
	if (qci.pNext) devExts[nde++] = prioExt;
	dci.enabledExtensionCount = nde;
	dci.ppEnabledExtensionNames = devExts;
	dci.queueCreateInfoCount = 1;
	dci.pQueueCreateInfos = &qci;
	VkResult r = vkCreateDevice(phys, &dci, nullptr, &dev);
	if (qci.pNext && (r == VK_ERROR_NOT_PERMITTED_KHR || r == VK_ERROR_INITIALIZATION_FAILED)) {
		// a host that refuses the priority (it may need privileges there): the default queue rather than none
		anaLog("queue priority %d refused by the driver (%d): default priority", (int)gp.globalPriority, (int)r);
		qci.pNext = nullptr;
		dci.enabledExtensionCount = --nde;
		r = vkCreateDevice(phys, &dci, nullptr, &dev);
	}
	if (r == VK_SUCCESS && qci.pNext) globalPriority = gp.globalPriority;
	step("device");
	if (hasHostMemory) {
		VkPhysicalDeviceExternalMemoryHostPropertiesEXT hp{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_EXTERNAL_MEMORY_HOST_PROPERTIES_EXT};
		VkPhysicalDeviceProperties2 p2{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2, &hp};
		vkGetPhysicalDeviceProperties2(phys, &p2);
		hostImport = hp.minImportedHostPointerAlignment;
	}
	anaLog("memory budget query: %s", memoryBudget ? "VK_EXT_memory_budget" : "none (heap size only)");
	std::string enabled;
	for (uint32_t i = 0; i < dci.enabledExtensionCount; i++) enabled += std::string(i ? " " : "") + devExts[i];
	anaLog("device extensions enabled: %s", enabled.c_str());
	anaLog("queue global priority: %s (%s)", qci.pNext ? (gp.globalPriority == VK_QUEUE_GLOBAL_PRIORITY_HIGH_KHR ? "high" : "low") : "default",
	       prioExt ? prioExt : "no global priority extension");
	if (r != VK_SUCCESS) {
		why = "vkCreateDevice failed (" + std::to_string(r) + ")";
		return false;
	}
#define ANA_LOAD_D(f) f = (PFN_##f)vkGetDeviceProcAddr(dev, #f);
	ANA_VK_DEVICE_FUNCS(ANA_LOAD_D)
#undef ANA_LOAD_D
	vkGetDeviceQueue(dev, queueFamily, 0, &queue);

	// memory types: Shared = host visible + coherent (cached preferred, R4.3.4); Private = device local
	int coherent = -1, cached = -1;
	for (uint32_t i = 0; i < memProps.memoryTypeCount; i++) {
		VkMemoryPropertyFlags f = memProps.memoryTypes[i].propertyFlags;
		bool hv = (f & VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT) && (f & VK_MEMORY_PROPERTY_HOST_COHERENT_BIT);
		if (hv && coherent < 0) coherent = (int)i;
		if (hv && (f & VK_MEMORY_PROPERTY_HOST_CACHED_BIT) && cached < 0) cached = (int)i;
		if ((f & VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT) && memPrivate < 0) memPrivate = (int)i;
		if (f & VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT)
			heapBytes = std::max<uint64_t>(heapBytes, memProps.memoryHeaps[memProps.memoryTypes[i].heapIndex].size);
	}
	memShared = cached >= 0 ? cached : coherent;
	memReadback = cached >= 0 ? cached : coherent;
	if (memShared < 0) {
		why = "no host-visible coherent memory";
		return false;
	}
	if (memPrivate < 0)
		memPrivate = memShared;
	anaLog("Vulkan memory: shared type %d (flags 0x%x), readback type %d (flags 0x%x, %s), private type %d",
	       memShared, memProps.memoryTypes[memShared].propertyFlags,
	       memReadback, memProps.memoryTypes[memReadback].propertyFlags,
	       (memProps.memoryTypes[memReadback].propertyFlags & VK_MEMORY_PROPERTY_HOST_CACHED_BIT) ? "cached WB" : "UNCACHED/WC",
	       memPrivate);

	// one layout for every pipeline: 16 bytes of push constants (the argument blocks of the vertex/kernel and the
	// fragment stage) and, set 0, the bindless arrays of sampled images, storage images and samplers
	if (bindless) {
		const VkPhysicalDeviceLimits &l = props.limits;
		maxSampled = std::min<uint32_t>(kMaxSampled, l.maxPerStageDescriptorSampledImages);
		maxStorage = std::min<uint32_t>(kMaxStorage, l.maxPerStageDescriptorStorageImages);
		maxSamplers = std::min<uint32_t>(kMaxSamplers, l.maxPerStageDescriptorSamplers);
		maxTexel = texelBindless ? kMaxTexelBuffers : 0;
		uint32_t nb = maxTexel ? 5 : 3;
		VkDescriptorSetLayoutBinding bd[5] = {
			{0, VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE, maxSampled, VK_SHADER_STAGE_ALL, nullptr},
			{1, VK_DESCRIPTOR_TYPE_STORAGE_IMAGE, maxStorage, VK_SHADER_STAGE_ALL, nullptr},
			{2, VK_DESCRIPTOR_TYPE_SAMPLER, maxSamplers, VK_SHADER_STAGE_ALL, nullptr},
			{3, VK_DESCRIPTOR_TYPE_UNIFORM_TEXEL_BUFFER, maxTexel, VK_SHADER_STAGE_ALL, nullptr},
			{4, VK_DESCRIPTOR_TYPE_STORAGE_TEXEL_BUFFER, maxTexel, VK_SHADER_STAGE_ALL, nullptr},
		};
		VkDescriptorBindingFlags bf[5];
		for (auto &f : bf)
			f = VK_DESCRIPTOR_BINDING_PARTIALLY_BOUND_BIT | VK_DESCRIPTOR_BINDING_UPDATE_AFTER_BIND_BIT |
			    VK_DESCRIPTOR_BINDING_UPDATE_UNUSED_WHILE_PENDING_BIT;
		VkDescriptorSetLayoutBindingFlagsCreateInfo bfi{VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_BINDING_FLAGS_CREATE_INFO};
		bfi.bindingCount = nb;
		bfi.pBindingFlags = bf;
		VkDescriptorSetLayoutCreateInfo dli{VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO, &bfi};
		dli.flags = VK_DESCRIPTOR_SET_LAYOUT_CREATE_UPDATE_AFTER_BIND_POOL_BIT;
		dli.bindingCount = nb;
		dli.pBindings = bd;
		VkDescriptorSetLayout dsl;
		if (vkCreateDescriptorSetLayout(dev, &dli, nullptr, &dsl) == VK_SUCCESS) {
			VkDescriptorPoolSize ps[5] = {{VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE, maxSampled}, {VK_DESCRIPTOR_TYPE_STORAGE_IMAGE, maxStorage},
			                              {VK_DESCRIPTOR_TYPE_SAMPLER, maxSamplers}, {VK_DESCRIPTOR_TYPE_UNIFORM_TEXEL_BUFFER, maxTexel},
			                              {VK_DESCRIPTOR_TYPE_STORAGE_TEXEL_BUFFER, maxTexel}};
			VkDescriptorPoolCreateInfo dpi{VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO};
			dpi.flags = VK_DESCRIPTOR_POOL_CREATE_UPDATE_AFTER_BIND_BIT;
			dpi.maxSets = 1;
			dpi.poolSizeCount = nb;
			dpi.pPoolSizes = ps;
			VkDescriptorPool dp;
			vkCreateDescriptorPool(dev, &dpi, nullptr, &dp);
			VkDescriptorSetAllocateInfo dai{VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO};
			dai.descriptorPool = dp;
			dai.descriptorSetCount = 1;
			dai.pSetLayouts = &dsl;
			if (vkAllocateDescriptorSets(dev, &dai, &descSet) == VK_SUCCESS)
				setLayout = dsl;
			// reserved entries: image slot 0 (null descriptors), sampler group 0 (the default sampler, 03 §11.4)
			slotNext[0] = slotNext[1] = slotNext[3] = slotNext[4] = 1;
			if (nullDescriptor) {
				writeSlot(0, 0, VK_NULL_HANDLE, VK_NULL_HANDLE);
				writeSlot(1, 0, VK_NULL_HANDLE, VK_NULL_HANDLE);
				if (maxTexel) {
					writeTexelSlot(3, 0, VK_NULL_HANDLE);
					writeTexelSlot(4, 0, VK_NULL_HANDLE);
				}
			} else
				anaLog("no nullDescriptor: unbound textures are undefined");
			reserveSamplers();
		}
	}
	if (fixedBindings) {
		VkPhysicalDevicePushDescriptorPropertiesKHR pp{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PUSH_DESCRIPTOR_PROPERTIES_KHR};
		VkPhysicalDeviceProperties2 pp2{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2, &pp};
		vkGetPhysicalDeviceProperties2(phys, &pp2);
		maxPush = pp.maxPushDescriptors;
		maxSampled = kMaxSampled;
		maxStorage = kMaxStorage;
		maxSamplers = kMaxSamplers;
		maxTexel = kMaxTexelBuffers;
		const uint32_t sizes[5] = {maxSampled, maxStorage, maxSamplers, maxTexel, maxTexel};
		for (int k = 0; k < 5; k++) slotTable[k].assign(sizes[k], Slot{});
		// the same reserved slots as in the bindless set: 0 is nothing, sampler group 0 the default sampler
		slotNext[0] = slotNext[1] = slotNext[3] = slotNext[4] = 1;
		reserveSamplers();
		anaLog("no descriptor indexing: textures and samplers have fixed bindings (%u at most in a pipeline)", maxPush);
	} else if (!setLayout)
		anaLog("no bindless descriptor set (descriptor indexing missing): textures and samplers are unavailable");
	VkPushConstantRange pcr{VK_SHADER_STAGE_ALL, 0, 16};
	VkPipelineLayoutCreateInfo pli{VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO};
	// set 1: input attachments for framebuffer fetch (only with local read; pipelines without fetch never bind it)
	if ((setLayout || fixedBindings) && localRead) {
		VkDescriptorSetLayoutBinding fb[8];
		for (uint32_t i = 0; i < 8; i++) fb[i] = {i, VK_DESCRIPTOR_TYPE_INPUT_ATTACHMENT, 1, VK_SHADER_STAGE_FRAGMENT_BIT, nullptr};
		VkDescriptorBindingFlags ff[8];
		for (auto &f : ff) f = VK_DESCRIPTOR_BINDING_PARTIALLY_BOUND_BIT;
		VkDescriptorSetLayoutBindingFlagsCreateInfo ffi{VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_BINDING_FLAGS_CREATE_INFO};
		ffi.bindingCount = 8;
		ffi.pBindingFlags = ff;
		// partially bound is descriptor indexing's; without it (fixed bindings) the bindings a shader doesn't use needn't be set
		VkDescriptorSetLayoutCreateInfo fli{VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO, setLayout ? &ffi : nullptr};
		fli.bindingCount = 8;
		fli.pBindings = fb;
		if (vkCreateDescriptorSetLayout(dev, &fli, nullptr, &fetchLayout) == VK_SUCCESS) {
			VkDescriptorPoolSize ps{VK_DESCRIPTOR_TYPE_INPUT_ATTACHMENT, 8 * 1024};
			VkDescriptorPoolCreateInfo dpi{VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO};
			dpi.flags = VK_DESCRIPTOR_POOL_CREATE_FREE_DESCRIPTOR_SET_BIT;
			dpi.maxSets = 1024;
			dpi.poolSizeCount = 1;
			dpi.pPoolSizes = &ps;
			vkCreateDescriptorPool(dev, &dpi, nullptr, &fetchPool);
		}
	}
	VkDescriptorSetLayout sets[2] = {setLayout, fetchLayout};
	pli.setLayoutCount = setLayout ? (fetchLayout ? 2 : 1) : 0;
	pli.pSetLayouts = sets;
	pli.pushConstantRangeCount = 1;
	pli.pPushConstantRanges = &pcr;
	vkCreatePipelineLayout(dev, &pli, nullptr, &layout);
	loadPipelineCache();

	VkSemaphoreTypeCreateInfo st{VK_STRUCTURE_TYPE_SEMAPHORE_TYPE_CREATE_INFO};
	st.semaphoreType = VK_SEMAPHORE_TYPE_TIMELINE;
	VkSemaphoreCreateInfo sci{VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO, &st};
	vkCreateSemaphore(dev, &sci, nullptr, &timeline);
	step("objects");
	anaLog("Vulkan device: %s (%s), subgroups %u..%u, shared memory type %d, private %d; ms: %s", props.deviceName,
	       driverName.c_str(), minSubgroup, maxSubgroup, memShared, memPrivate, took.c_str());
	return true;
}

// ---- pipeline compilation ----

// The cache file: <the user's cache folder, confstr(_CS_DARWIN_USER_CACHE_DIR)>/net.summyt.anathema.metal/
// <process>-<pipelineCacheUUID>.vkcache, mode 0600 in a folder of mode 0700. Owner, mode, access list and links of both are
// checked (cacheDir, loadPipelineCache). Missing, foreign or damaged = an empty cache.
struct AnaCacheHeader {
	char magic[8];
	uint64_t size;
	unsigned char sha256[CC_SHA256_DIGEST_LENGTH]; // of what follows the header
	uint64_t warmed;
};
static const char kCacheMagic[8] = {'a', 'n', 'a', 'v', 'k', 'p', 'c', '2'};

static std::string pipelineCacheName(AnaVk *vk)
{
	std::string p = std::string(getprogname()) + "-";
	char hex[3];
	for (uint8_t b : vk->props.pipelineCacheUUID) {
		snprintf(hex, sizeof hex, "%02x", b);
		p += hex;
	}
	return p + ".vkcache";
}

// Only WindowServer (its user, 88, runs nothing else) and root's programs keep a cache on disk. All others compile again at
// each start: Maps, which makes the most pipelines of its own of the apps measured, 160 ms instead of 44.
// What Apple's programs make is in the shared file of compiled pipelines (shared.mm). The job that makes that file must not take
// anything from here.
static bool keepsCache() { return (geteuid() == 88 || geteuid() == 0) && strcmp(getprogname(), ANA_SHADERJOB); }

static bool hasAcl(int fd)
{
	acl_t a = acl_get_fd_np(fd, ACL_TYPE_EXTENDED);
	acl_entry_t e;
	bool some = a && !acl_get_entry(a, ACL_FIRST_ENTRY, &e);
	if (a) acl_free(a);
	return some;
}

// The folder, or -1. One that is there already may be anybody's work: it has to be a real folder of our own user, and
// if others may enter or write it, that is taken away. All files are then named from this descriptor.
static int cacheDir(std::string &path)
{
	char dir[1024];
	size_t n = confstr(_CS_DARWIN_USER_CACHE_DIR, dir, sizeof dir);
	if (getenv("ANATHEMA_METAL_NO_PIPELINE_CACHE") || !n || n > sizeof dir)
		return -1;
	path = std::string(dir) + "net.summyt.anathema.metal";
	if (!keepsCache()) {
		path = "none for this program";
		return -1;
	}
	mkdir(path.c_str(), 0700);
	int fd = open(path.c_str(), O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC);
	struct stat st;
	if (fd >= 0 && !fstat(fd, &st) && st.st_uid == geteuid()) {
		bool ok = !(st.st_mode & 077) || !fchmod(fd, 0700);
		if (ok && hasAcl(fd)) {
			acl_t none = acl_init(0);
			ok = none && !acl_set_fd_np(fd, none, ACL_TYPE_EXTENDED) && !hasAcl(fd);
			if (none) acl_free(none);
		}
		if (ok)
			return fd;
	}
	if (fd >= 0) close(fd);
	path += ": not a folder of our own";
	return -1;
}

void AnaVk::loadPipelineCache()
{
	if (!keepsCache()) return; // no cache object either: it would keep the driver's intermediate code of every shader for as long as the program runs
	std::vector<char> data;
	std::string path, name = pipelineCacheName(this);
	int dir = cacheDir(path);
	// only a file of our own user that nobody else can get at, under this one name (O_NONBLOCK: a pipe must not hold us up)
	int fd = dir < 0 ? -1 : openat(dir, name.c_str(), O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC);
	struct stat st;
	if (fd >= 0 && !fstat(fd, &st) && S_ISREG(st.st_mode) && st.st_uid == geteuid() && !(st.st_mode & 077) && st.st_nlink == 1 &&
	    !hasAcl(fd) && st.st_size > 32 && st.st_size < (256 << 20)) {
		data.resize((size_t)st.st_size);
		if (read(fd, data.data(), data.size()) != (ssize_t)data.size()) data.clear();
	}
	if (fd >= 0) close(fd);
	if (dir >= 0) {
		close(dir);
		path += "/" + name;
	}
	// the driver only checks its own header: a damaged or cut-off file must not get that far
	if (!data.empty()) {
		AnaCacheHeader h;
		memcpy(&h, data.data(), std::min(sizeof h, data.size()));
		unsigned char d[CC_SHA256_DIGEST_LENGTH];
		bool ok = data.size() > sizeof h && !memcmp(h.magic, kCacheMagic, sizeof h.magic) && h.size == data.size() - sizeof h;
		if (ok) {
			CC_SHA256(data.data() + sizeof h, (CC_LONG)h.size, d);
			ok = !memcmp(d, h.sha256, sizeof d);
		}
		if (ok) {
			data.erase(data.begin(), data.begin() + sizeof h);
			warmed = h.warmed;
		}
		else {
			anaLog("pipeline cache ignored: not ours, cut off or damaged (%s)", path.c_str());
			data.clear();
		}
	}
	VkPipelineCacheCreateInfo ci{VK_STRUCTURE_TYPE_PIPELINE_CACHE_CREATE_INFO};
	ci.initialDataSize = data.size();
	ci.pInitialData = data.empty() ? nullptr : data.data();
	VkResult r = vkCreatePipelineCache(dev, &ci, nullptr, &pipelineCache);
	if (r != VK_SUCCESS && !data.empty()) {
		ci.initialDataSize = 0;
		ci.pInitialData = nullptr;
		r = vkCreatePipelineCache(dev, &ci, nullptr, &pipelineCache);
	}
	anaLog("pipeline cache: %zu bytes from the last run (%s)", data.size(), path.c_str());
}

void AnaVk::savePipelineCache()
{
	size_t n = 0;
	if (!keepsCache() || !pipelineCache || lost ||
	    vkGetPipelineCacheData(dev, pipelineCache, &n, nullptr) != VK_SUCCESS || !n)
		return;
	std::vector<char> data(n);
	if (vkGetPipelineCacheData(dev, pipelineCache, &n, data.data()) != VK_SUCCESS)
		return;
	static std::mutex one; // compiler threads may finish together
	std::lock_guard<std::mutex> g(one);
	std::string path, name = pipelineCacheName(this), tmp = name + "." + std::to_string(getpid());
	int dir = cacheDir(path);
	if (dir < 0)
		return;
	unlinkat(dir, tmp.c_str(), 0); // left by an earlier process of this number
	int fd = openat(dir, tmp.c_str(), O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC, 0600);
	if (fd < 0) {
		anaLog("pipeline cache not saved: %s/%s: %s", path.c_str(), tmp.c_str(), strerror(errno));
		close(dir);
		return;
	}
	AnaCacheHeader h;
	memcpy(h.magic, kCacheMagic, sizeof h.magic);
	h.size = n;
	h.warmed = warmed;
	CC_SHA256(data.data(), (CC_LONG)n, h.sha256);
	bool ok = write(fd, &h, sizeof h) == (ssize_t)sizeof h && write(fd, data.data(), n) == (ssize_t)n;
	close(fd);
	if (!ok || renameat(dir, tmp.c_str(), dir, name.c_str()))
		unlinkat(dir, tmp.c_str(), 0);
	else
		anaLog("pipeline cache saved: %zu bytes", n);
	close(dir);
}

struct AnaCompiler { // never destroyed: its threads wait for work as long as the process lives
	std::mutex m;
	std::condition_variable work, done;
	std::deque<std::function<void()>> q;
	uint32_t threads = 0, idle = 0;
	bool dirty = false; // compiled something since the cache was last saved
};
static thread_local bool tCompilerThread;

void AnaVk::compileHere(bool on) { tCompilerThread = on; }

VkResult AnaVk::compile(const std::function<VkResult()> &create, const char *name)
{
	static AnaCompiler *c = new AnaCompiler;
	auto timed = [&]() {
		uint64_t t0 = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
		++compiling;
		VkResult r = create();
		--compiling;
		uint64_t ms = (clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - t0) / 1000000;
		if (ms >= 100) anaLog("pipeline %s compiled in %llu ms", name, (unsigned long long)ms);
		return r;
	};
	if (tCompilerThread)
		return timed();
	VkResult r = VK_ERROR_UNKNOWN;
	bool finished = false;
	std::unique_lock<std::mutex> g(c->m);
	c->q.push_back([&] {
		VkResult x = timed();
		std::lock_guard<std::mutex> g2(c->m);
		r = x;
		finished = true;
		c->dirty = true;
		c->done.notify_all();
	});
	if (c->idle < c->q.size() && c->threads < 4) {
		c->threads++;
		std::thread([this] {
			pthread_setname_np("anametal compiler");
			tCompilerThread = true;
			std::unique_lock<std::mutex> l(c->m);
			for (;;) {
				c->idle++;
				bool got = c->work.wait_for(l, std::chrono::seconds(1), [] { return !c->q.empty(); });
				c->idle--;
				if (got) {
					auto job = std::move(c->q.front());
					c->q.pop_front();
					l.unlock();
					uint64_t t0 = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
					job();
					if (clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - t0 > 1000000000ull)
						savePipelineCache(); // worth keeping even if the process ends right after
					l.lock();
				} else if (c->dirty) { // quiet for a while: keep what was compiled for the next run
					c->dirty = false;
					l.unlock();
					savePipelineCache();
					l.lock();
				}
			}
		}).detach();
	}
	c->work.notify_one();
	c->done.wait(g, [&] { return finished; });
	return r;
}

// The same with a limit, and a list of what the driver refused (vk.h): devices with fixed bindings
std::string AnaVk::pipelineKey(std::initializer_list<std::pair<const void *, size_t>> parts)
{
	CC_SHA256_CTX c;
	CC_SHA256_Init(&c);
	for (auto &p : parts) {
		uint64_t n = p.second;
		CC_SHA256_Update(&c, &n, sizeof n);
		CC_SHA256_Update(&c, p.first, (CC_LONG)p.second);
	}
	std::string k(CC_SHA256_DIGEST_LENGTH, 0);
	CC_SHA256_Final((unsigned char *)&k[0], &c);
	return k;
}

// Refused pipelines: the keys, one after the other, beside the pipeline cache (whose name has the driver's UUID in it).
struct AnaRefused {
	std::mutex m;
	std::set<std::string> now, kept; // this process; in the file
	std::string name; // in the cache folder; empty: nothing is kept
};
static const size_t kMaxRefused = 1024;

static AnaRefused *refusedPipelines(AnaVk *vk)
{
	static AnaRefused *r = [vk] {
		AnaRefused *n = new AnaRefused;
		std::string path;
		int dir = cacheDir(path);
		if (dir < 0)
			return n;
		n->name = pipelineCacheName(vk) + ".refused";
		path += "/" + n->name;
		int fd = openat(dir, n->name.c_str(), O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC);
		close(dir);
		struct stat st;
		if (fd >= 0 && !fstat(fd, &st) && S_ISREG(st.st_mode) && st.st_uid == geteuid() && !(st.st_mode & 077) && st.st_nlink == 1 && !hasAcl(fd)) {
			std::string k(CC_SHA256_DIGEST_LENGTH, 0);
			while (n->kept.size() < kMaxRefused && read(fd, &k[0], k.size()) == (ssize_t)k.size()) n->kept.insert(k);
		}
		if (fd >= 0) close(fd);
		if (!n->kept.empty()) anaLog("%zu pipelines this driver refused before are not tried again (%s)", n->kept.size(), path.c_str());
		return n;
	}();
	return r;
}

VkResult AnaVk::compileLimited(CompileFn create, const std::string &name, const std::string &key, VkPipeline *out, std::function<void(VkPipeline)> late)
{
	static AnaCompiler *c = new AnaCompiler;
	static const double limit = [] {
		NSDictionary *pl = [NSDictionary dictionaryWithContentsOfFile:@"/Library/Preferences/net.summyt.anathema.metal.plist"];
		if (const char *e = getenv("ANATHEMA_METAL_COMPILE_SECONDS")) return atof(e);
		return [pl[@"CompileSeconds"] isKindOfClass:[NSNumber class]] ? [pl[@"CompileSeconds"] doubleValue] : 120.;
	}();
	AnaRefused *refused = refusedPipelines(this);
	*out = VK_NULL_HANDLE;
	{
		std::lock_guard<std::mutex> g(refused->m);
		if (refused->now.count(key) || refused->kept.count(key))
			return VK_ERROR_UNKNOWN;
	}
	auto timed = [this, create, name, key, refused](VkPipeline *p) {
		uint64_t t0 = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
		++compiling;
		static const char *refuse = getenv("ANATHEMA_METAL_TEST_REFUSE"); // tests: part of a pipeline's name
		VkResult r = refuse && name.find(refuse) != std::string::npos ? VK_ERROR_UNKNOWN : create(p);
		--compiling;
		uint64_t ms = (clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - t0) / 1000000;
		if (r != VK_SUCCESS)
			anaLog("pipeline %s refused by the driver after %llu ms: %d", name.c_str(), (unsigned long long)ms, r);
		else if (ms >= 100)
			anaLog("pipeline %s compiled in %llu ms", name.c_str(), (unsigned long long)ms);
		if (r == VK_ERROR_UNKNOWN || (r != VK_SUCCESS && r != VK_ERROR_DEVICE_LOST && ms >= 1000)) {
			std::lock_guard<std::mutex> g(refused->m);
			refused->now.insert(key);
			if (r == VK_ERROR_UNKNOWN && !refused->name.empty() && refused->kept.size() < kMaxRefused && refused->kept.insert(key).second) {
				std::string path;
				int dir = cacheDir(path), fd = dir < 0 ? -1 : openat(dir, refused->name.c_str(), O_WRONLY | O_CREAT | O_APPEND | O_NOFOLLOW | O_CLOEXEC, 0600);
				if (fd >= 0) {
					if (write(fd, key.data(), key.size()) != (ssize_t)key.size()) unlinkat(dir, refused->name.c_str(), 0);
					close(fd);
				}
				if (dir >= 0) close(dir);
			}
		}
		return r;
	};
	if (tCompilerThread)
		return timed(out);
	struct Job {
		VkResult r = VK_ERROR_UNKNOWN;
		VkPipeline p = VK_NULL_HANDLE;
		bool finished = false, abandoned = false;
	};
	auto job = std::make_shared<Job>();
	std::unique_lock<std::mutex> g(c->m);
	c->q.push_back([job, timed, late] {
		VkPipeline p = VK_NULL_HANDLE;
		VkResult x = timed(&p);
		std::unique_lock<std::mutex> g2(c->m);
		job->r = x;
		job->p = p;
		job->finished = true;
		c->dirty = true;
		c->done.notify_all();
		bool abandoned = job->abandoned;
		g2.unlock();
		if (abandoned && x == VK_SUCCESS) late(p);
	});
	if (c->idle < c->q.size() && c->threads < 4) {
		c->threads++;
		std::thread([this] {
			pthread_setname_np("anametal compiler");
			tCompilerThread = true;
			std::unique_lock<std::mutex> l(c->m);
			for (;;) {
				c->idle++;
				bool got = c->work.wait_for(l, std::chrono::seconds(1), [] { return !c->q.empty(); });
				c->idle--;
				if (got) {
					auto job = std::move(c->q.front());
					c->q.pop_front();
					l.unlock();
					uint64_t t0 = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
					job();
					job = nullptr; // what it owns may be the last reference to a pipeline object
					if (clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - t0 > 1000000000ull)
						savePipelineCache(); // worth keeping even if the process ends right after
					l.lock();
				} else if (c->dirty) { // quiet for a while: keep what was compiled for the next run
					c->dirty = false;
					l.unlock();
					savePipelineCache();
					l.lock();
				}
			}
		}).detach();
	}
	c->work.notify_one();
	if (!c->done.wait_for(g, std::chrono::duration<double>(limit), [&] { return job->finished; })) {
		job->abandoned = true;
		anaLog("pipeline %s: not compiled within %.0f s, drawn without it until it is", name.c_str(), limit);
		return VK_TIMEOUT;
	}
	*out = job->p;
	return job->r;
}

__attribute__((target("sse4.1"))) void AnaVk::readMapped(void *to, const void *from, size_t n)
{
	uint8_t *d = (uint8_t *)to;
	const uint8_t *s = (const uint8_t *)from;
	const size_t head = std::min(n, (size_t)(-(uintptr_t)s & 63));
	memcpy(d, s, head);
	d += head, s += head, n -= head;
	_mm_mfence(); // a line fetched before the GPU's work was seen as done must not answer
	for (; n >= 64; n -= 64, s += 64, d += 64) {
		__m128i a = _mm_stream_load_si128((__m128i *)s), b = _mm_stream_load_si128((__m128i *)(s + 16)),
		        c = _mm_stream_load_si128((__m128i *)(s + 32)), e = _mm_stream_load_si128((__m128i *)(s + 48));
		_mm_storeu_si128((__m128i *)d, a), _mm_storeu_si128((__m128i *)(d + 16), b);
		_mm_storeu_si128((__m128i *)(d + 32), c), _mm_storeu_si128((__m128i *)(d + 48), e);
	}
	memcpy(d, s, n);
}

uint64_t AnaVk::zeroAddr()
{
	std::call_once(zeroOnce, [this] {
		if (alloc(65536, true, zeroPage) && zeroPage.map)
			memset(zeroPage.map, 0, 65536);
	});
	return zeroPage.addr;
}

struct AnaBlock {
	VkDeviceMemory mem = VK_NULL_HANDLE;
	void *map = nullptr;
	std::atomic<uint64_t> base{0}; // device address of offset 0, learnt from its first buffer (subAddress)
	uint32_t type = 0;
	uint64_t used = 0;
	std::map<uint64_t, uint64_t> holes; // offset -> size, coalesced
};

// A sub-allocated buffer's device address without asking the driver. vkGetBufferDeviceAddress is a synchronous call on
// Venus and took 10 ms each in WindowServer while it scrolled (it makes one or two buffers over client memory per
// command buffer: 20+ ms of encoding). Drivers give a buffer the address of its memory plus the bind offset; that is
// checked on the first kAddrChecks buffers (every mismatch: back to asking every time, logged). Plist PredictAddresses =
// false: ask every time, for comparisons.
static constexpr int kAddrChecks = 16;
static std::atomic<int> gAddrChecked{0};
static std::atomic<bool> gAddrPredict{[] {
	NSDictionary *pl = [NSDictionary dictionaryWithContentsOfFile:@"/Library/Preferences/net.summyt.anathema.metal.plist"];
	bool on = !([pl[@"PredictAddresses"] isKindOfClass:[NSNumber class]] && ![pl[@"PredictAddresses"] boolValue]);
	if (!on) anaLog("buffer addresses: asked from the driver for every buffer (plist PredictAddresses)");
	return on;
}()};

VkDeviceAddress AnaVk::subAddress(const AnaAlloc &a, const VkBufferDeviceAddressInfo &da)
{
	AnaBlock *b = a.block;
	const uint64_t base = b->base.load(std::memory_order_relaxed);
	if (gAddrPredict.load(std::memory_order_relaxed) && base && gAddrChecked.load(std::memory_order_relaxed) >= kAddrChecks)
		return base + a.blockOff;
	const VkDeviceAddress got = vkGetBufferDeviceAddress(dev, &da);
	if (!gAddrPredict.load(std::memory_order_relaxed)) return got;
	if (!base) {
		uint64_t zero = 0;
		b->base.compare_exchange_strong(zero, got - a.blockOff);
	} else if (base + a.blockOff == got) {
		if (++gAddrChecked == kAddrChecks)
			anaLog("buffer addresses: %d checked, all at their memory's address plus offset: not asked from the driver any more", kAddrChecks);
	} else if (gAddrPredict.exchange(false)) {
		anaLog("buffer addresses: %llx is not block base %llx + offset %llx: asked from the driver for every buffer", (unsigned long long)got,
		       (unsigned long long)base, (unsigned long long)a.blockOff);
	}
	return got;
}

bool AnaVk::subAlloc(uint32_t type, const VkMemoryRequirements &req, bool host, AnaAlloc &out)
{
	// Metal's 16-byte base alignment (R4.3.8) and the buffer's own requirement
	uint64_t align = req.alignment > 16 ? req.alignment : 16, size = (req.size + 15) & ~15ull;
	std::unique_lock<std::mutex> g(blockLock, std::defer_lock);
	{
		ANA_STEP("subAlloc/subFree: waiting for blockLock");
		g.lock();
	}
	for (int pass = 0; pass < 2; pass++) {
		for (AnaBlock *b : blocks[type]) {
			// where private and shared memory are the same type (integrated cards, the processor's driver) a private buffer may have
			// made this block, without a CPU pointer: a shared one got NULL as its contents and crashed on it
			if (host && !b->map && vkMapMemory(dev, b->mem, 0, VK_WHOLE_SIZE, 0, &b->map) != VK_SUCCESS) {
				b->map = nullptr;
				continue;
			}
			for (auto it = b->holes.begin(); it != b->holes.end(); ++it) {
				uint64_t off = (it->first + align - 1) & ~(align - 1), end = it->first + it->second;
				if (off + size > end) continue;
				uint64_t hoff = it->first;
				b->holes.erase(it);
				if (off > hoff) b->holes[hoff] = off - hoff;
				if (end > off + size) b->holes[off + size] = end - (off + size);
				b->used += size;
				out.block = b;
				out.blockOff = off;
				out.mem = b->mem;
				out.map = b->map ? (uint8_t *)b->map + off : nullptr;
				out.charged = size;
				return true;
			}
		}
		if (pass) break;
		// a new block: allocated and (host) mapped once for its life
		VkMemoryAllocateFlagsInfo fl{VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_FLAGS_INFO};
		fl.flags = VK_MEMORY_ALLOCATE_DEVICE_ADDRESS_BIT;
		VkMemoryAllocateInfo ai{VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, &fl};
		ai.allocationSize = kBlock;
		ai.memoryTypeIndex = type;
		auto *b = new AnaBlock();
		b->type = type;
		if (vkAllocateMemory(dev, &ai, nullptr, &b->mem) != VK_SUCCESS) {
			delete b;
			return false;
		}
		if (host && vkMapMemory(dev, b->mem, 0, VK_WHOLE_SIZE, 0, &b->map) != VK_SUCCESS) {
			vkFreeMemory(dev, b->mem, nullptr);
			delete b;
			return false;
		}
		b->holes[0] = kBlock;
		blocks[type].push_back(b);
		blockCount++;
	}
	return false;
}

void AnaVk::subFree(AnaAlloc &a)
{
	std::unique_lock<std::mutex> g(blockLock, std::defer_lock);
	{
		ANA_STEP("subAlloc/subFree: waiting for blockLock");
		g.lock();
	}
	AnaBlock *b = a.block;
	uint64_t off = a.blockOff, size = a.charged;
	// coalesce with the holes either side
	auto next = b->holes.lower_bound(off);
	if (next != b->holes.end() && next->first == off + size) {
		size += next->second;
		next = b->holes.erase(next);
	}
	if (next != b->holes.begin()) {
		auto prev = std::prev(next);
		if (prev->first + prev->second == off) {
			off = prev->first;
			size += prev->second;
			b->holes.erase(prev);
		}
	}
	b->holes[off] = size;
	b->used -= a.charged;
	// an empty block goes back to the driver unless it is the type's last one (kept for the next small buffer)
	auto &v = blocks[b->type];
	if (!b->used && v.size() > 1) {
		v.erase(std::find(v.begin(), v.end(), b));
		if (b->map) vkUnmapMemory(dev, b->mem);
		vkFreeMemory(dev, b->mem, nullptr);
		delete b;
		blockCount--;
	}
}

static const VkBufferUsageFlags kBufferUsage = VK_BUFFER_USAGE_STORAGE_BUFFER_BIT | VK_BUFFER_USAGE_SHADER_DEVICE_ADDRESS_BIT |
	VK_BUFFER_USAGE_TRANSFER_SRC_BIT | VK_BUFFER_USAGE_TRANSFER_DST_BIT | VK_BUFFER_USAGE_INDIRECT_BUFFER_BIT |
	VK_BUFFER_USAGE_VERTEX_BUFFER_BIT | VK_BUFFER_USAGE_INDEX_BUFFER_BIT | // any MTLBuffer may feed vertex input
	VK_BUFFER_USAGE_UNIFORM_TEXEL_BUFFER_BIT | VK_BUFFER_USAGE_STORAGE_TEXEL_BUFFER_BIT; // or back a texture buffer
bool AnaVk::allocReadback(uint64_t size, AnaAlloc &out, std::string *why, bool staging)
{
	return allocWithType(size, true, memReadback, out, why, staging);
}

bool AnaVk::alloc(uint64_t size, bool host, AnaAlloc &out, std::string *why, bool staging)
{
	return allocWithType(size, host, host ? memShared : memPrivate, out, why, staging);
}

bool AnaVk::allocWithType(uint64_t size, bool host, int preferredType, AnaAlloc &out, std::string *why, bool staging)
{
	out = AnaAlloc();
	out.size = size ? size : 16;
	out.host = host;
	VkBufferCreateInfo bi{VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO};
	bi.size = (out.size + 15) & ~15ull;
	bi.usage = staging ? VK_BUFFER_USAGE_TRANSFER_SRC_BIT | VK_BUFFER_USAGE_TRANSFER_DST_BIT : kBufferUsage;
	out.staging = staging;
	bool created;
	{
		ANA_STEP("alloc: vkCreateBuffer");
		created = vkCreateBuffer(dev, &bi, nullptr, &out.buf) == VK_SUCCESS;
	}
	if (!created) {
		if (why) *why = "vkCreateBuffer";
		return false;
	}
	VkMemoryRequirements req;
	{
		ANA_STEP("alloc: vkGetBufferMemoryRequirements");
		vkGetBufferMemoryRequirements(dev, out.buf, &req);
	}
	int type = preferredType >= 0 ? preferredType : (host ? memShared : memPrivate);
	if (!(req.memoryTypeBits & (1u << type))) {
		type = -1;
		for (uint32_t i = 0; i < memProps.memoryTypeCount && type < 0; i++)
			if ((req.memoryTypeBits & (1u << i)) && (!host || (memProps.memoryTypes[i].propertyFlags & VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT)))
				type = (int)i;
	}
	if (type >= 0) {
		// a budget of 3/4 of the heap: past it nil, as Metal does on out of memory; Venus aborted inside the driver
		// when the host ran out (RT-1-42)
		uint32_t heap = memProps.memoryTypes[type].heapIndex;
		uint64_t budget = memProps.memoryHeaps[heap].size / 4 * 3;
		bool over = heapUsed[heap] + req.size > budget;
		if (!over && memoryBudget && req.size >= (64ull << 20)) { // one query (a round trip on Venus) per big one
			VkPhysicalDeviceMemoryBudgetPropertiesEXT mb{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MEMORY_BUDGET_PROPERTIES_EXT};
			VkPhysicalDeviceMemoryProperties2 mp{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MEMORY_PROPERTIES_2, &mb};
			vkGetPhysicalDeviceMemoryProperties2(phys, &mp);
			// keep 1/16 of the budget free for the driver and everyone else
			uint64_t left = mb.heapBudget[heap] > mb.heapUsage[heap] ? mb.heapBudget[heap] - mb.heapUsage[heap] : 0;
			// lavapipe's budget is the memory that is free now, and it calls everyone else's memory our usage: with more than half
			// of the machine in use nothing would be left
			if (onProcessor()) left = mb.heapBudget[heap];
			over = req.size + mb.heapBudget[heap] / 16 > left;
			if (over) anaLog("alloc %llu MiB: the driver's budget has %llu MiB left of %llu", (unsigned long long)(req.size >> 20),
			                 (unsigned long long)(left >> 20), (unsigned long long)(mb.heapBudget[heap] >> 20));
		}
		if (over) {
			vkDestroyBuffer(dev, out.buf, nullptr);
			out.buf = VK_NULL_HANDLE;
			if (why) *why = "out of memory (heap budget)";
			return false;
		}
	}
	bool sub = false;
	if (type >= 0 && req.size <= kSubMax && !getenv("ANATHEMA_METAL_NO_SUBALLOC")) {
		ANA_STEP("alloc: subAlloc");
		sub = subAlloc((uint32_t)type, req, host, out);
	}
	if (sub) {
		{
			ANA_STEP("alloc: vkBindBufferMemory (sub)");
			sub = vkBindBufferMemory(dev, out.buf, out.mem, out.blockOff) == VK_SUCCESS;
		}
		if (!sub) {
			vkDestroyBuffer(dev, out.buf, nullptr);
			subFree(out);
			out = AnaAlloc();
			if (why) *why = "vkBindBufferMemory";
			return false;
		}
		VkBufferDeviceAddressInfo da{VK_STRUCTURE_TYPE_BUFFER_DEVICE_ADDRESS_INFO};
		da.buffer = out.buf;
		{
			ANA_STEP("alloc: device address (sub)");
			out.addr = subAddress(out, da);
		}
		allocated += out.charged;
		out.cached = (memProps.memoryTypes[type].propertyFlags & VK_MEMORY_PROPERTY_HOST_CACHED_BIT) != 0;
		out.heap = memProps.memoryTypes[type].heapIndex;
		heapUsed[out.heap] += out.charged;
		return true;
	}
	VkMemoryAllocateFlagsInfo fl{VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_FLAGS_INFO};
	fl.flags = VK_MEMORY_ALLOCATE_DEVICE_ADDRESS_BIT;
	VkMemoryAllocateInfo ai{VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, &fl};
	ai.allocationSize = req.size;
	ai.memoryTypeIndex = (uint32_t)type;
	bool got = false;
	if (type >= 0) {
		ANA_STEP("alloc: vkAllocateMemory (own)");
		got = vkAllocateMemory(dev, &ai, nullptr, &out.mem) == VK_SUCCESS;
	}
	if (!got) {
		vkDestroyBuffer(dev, out.buf, nullptr);
		out.buf = VK_NULL_HANDLE;
		if (why) *why = "out of memory";
		return false;
	}
	const bool bound = vkBindBufferMemory(dev, out.buf, out.mem, 0) == VK_SUCCESS;
	bool mapped = bound;
	if (host && bound) {
		ANA_STEP("alloc: vkMapMemory (own)");
		mapped = vkMapMemory(dev, out.mem, 0, VK_WHOLE_SIZE, 0, &out.map) == VK_SUCCESS;
	}
	if (!mapped) {
		free(out);
		if (why) *why = bound ? "vkMapMemory" : "vkBindBufferMemory";
		return false;
	}
	VkBufferDeviceAddressInfo da{VK_STRUCTURE_TYPE_BUFFER_DEVICE_ADDRESS_INFO};
	da.buffer = out.buf;
	out.addr = vkGetBufferDeviceAddress(dev, &da);
	if (out.addr & 15) // Metal's alignment for every buffer base (R4.3.8); Vulkan gives at least the requirement's
		anaLog("buffer address %llx is not 16-byte aligned", (unsigned long long)out.addr);
	allocated += req.size;
	heapUsed[memProps.memoryTypes[type].heapIndex] += req.size;
	out.cached = (memProps.memoryTypes[type].propertyFlags & VK_MEMORY_PROPERTY_HOST_CACHED_BIT) != 0;
	out.heap = memProps.memoryTypes[type].heapIndex;
	out.charged = req.size;
	return true;
}

// The program's memory as a buffer, for newBufferWithBytesNoCopy. False where the driver can't or won't: then its pages are
// copied (buffer.mm). Not counted against the heap: the program has the memory already
bool AnaVk::importHost(void *p, uint64_t size, AnaAlloc &out)
{
	out = AnaAlloc();
	// a driver that refused the first 64 refuses every time: not asked for ever
	if (!hostImport || !size || ((uintptr_t)p | size) & (hostImport - 1) || !vkGetMemoryHostPointerPropertiesEXT || (!hostMade && hostFailed >= 64))
		return false;
	const char *no = getenv("ANATHEMA_METAL_NO_IMPORT"); // "refuse": as if the driver had said no, for tests; anything else: not asked
	const bool refuse = no && !strcmp(no, "refuse");
	if (no && !refuse) return false;
	auto refused = [&] {
		const uint32_t k = ++hostFailed;
		if ((k & (k - 1)) == 0)
			anaLog("client memory: %u times not taken by the driver (%llu KiB): copied%s", k, (unsigned long long)(size >> 10), k == 64 && !hostMade ? ", not asked again" : "");
		return false;
	};
	VkMemoryHostPointerPropertiesEXT hp{VK_STRUCTURE_TYPE_MEMORY_HOST_POINTER_PROPERTIES_EXT};
	if (vkGetMemoryHostPointerPropertiesEXT(dev, VK_EXTERNAL_MEMORY_HANDLE_TYPE_HOST_ALLOCATION_BIT_EXT, p, &hp) != VK_SUCCESS)
		return false;
	VkExternalMemoryBufferCreateInfo ext{VK_STRUCTURE_TYPE_EXTERNAL_MEMORY_BUFFER_CREATE_INFO};
	ext.handleTypes = VK_EXTERNAL_MEMORY_HANDLE_TYPE_HOST_ALLOCATION_BIT_EXT;
	VkBufferCreateInfo bi{VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO, &ext};
	bi.size = size;
	bi.usage = kBufferUsage;
	if (vkCreateBuffer(dev, &bi, nullptr, &out.buf) != VK_SUCCESS)
		return false;
	VkMemoryRequirements req;
	vkGetBufferMemoryRequirements(dev, out.buf, &req);
	int type = -1;
	for (uint32_t i = 0; i < memProps.memoryTypeCount && type < 0; i++)
		if (req.memoryTypeBits & hp.memoryTypeBits & (1u << i))
			type = (int)i;
	VkMemoryAllocateFlagsInfo fl{VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_FLAGS_INFO};
	fl.flags = VK_MEMORY_ALLOCATE_DEVICE_ADDRESS_BIT;
	VkImportMemoryHostPointerInfoEXT im{VK_STRUCTURE_TYPE_IMPORT_MEMORY_HOST_POINTER_INFO_EXT, &fl};
	im.handleType = VK_EXTERNAL_MEMORY_HANDLE_TYPE_HOST_ALLOCATION_BIT_EXT;
	im.pHostPointer = p;
	VkMemoryAllocateInfo ai{VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, &im};
	ai.allocationSize = size;
	ai.memoryTypeIndex = (uint32_t)std::max(type, 0);
	if (refuse || type < 0 || req.size > size || vkAllocateMemory(dev, &ai, nullptr, &out.mem) != VK_SUCCESS) {
		out.mem = VK_NULL_HANDLE;
		free(out);
		return refused();
	}
	VkBufferDeviceAddressInfo da{VK_STRUCTURE_TYPE_BUFFER_DEVICE_ADDRESS_INFO};
	da.buffer = out.buf;
	if (vkBindBufferMemory(dev, out.buf, out.mem, 0) != VK_SUCCESS || !(out.addr = vkGetBufferDeviceAddress(dev, &da)) || out.addr & 15) {
		free(out);
		return refused();
	}
	const uint32_t k = ++hostMade;
	if ((k & (k - 1)) == 0) anaLog("client memory: %u times used in place (%llu KiB)", k, (unsigned long long)(size >> 10));
	out.map = p;
	out.size = size;
	out.host = true;
	out.heap = memProps.memoryTypes[type].heapIndex;
	return true;
}

void AnaVk::free(AnaAlloc &a)
{
	ANA_STEP("free (buffer and memory)");
	if (a.buf) vkDestroyBuffer(dev, a.buf, nullptr);
	if (a.block) {
		allocated -= a.charged;
		heapUsed[a.heap] -= a.charged;
		subFree(a);
	} else if (a.mem) {
		vkFreeMemory(dev, a.mem, nullptr);
		allocated -= a.charged;
		heapUsed[a.heap] -= a.charged;
	}
	a = AnaAlloc();
}

uint64_t AnaVk::submit(VkCommandBuffer cb)
{
	std::unique_lock<std::mutex> g(submitLock, std::defer_lock);
	{
		ANA_STEP("submit: waiting for submitLock");
		g.lock();
	}
	if (lost)
		return 0;
	uint64_t v = ++timelineNext;
	if (processorOnly) gLastWork = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
	VkTimelineSemaphoreSubmitInfo ts{VK_STRUCTURE_TYPE_TIMELINE_SEMAPHORE_SUBMIT_INFO};
	ts.signalSemaphoreValueCount = 1;
	ts.pSignalSemaphoreValues = &v;
	VkSubmitInfo si{VK_STRUCTURE_TYPE_SUBMIT_INFO, &ts};
	si.commandBufferCount = cb ? 1 : 0;
	si.pCommandBuffers = &cb;
	si.signalSemaphoreCount = 1;
	si.pSignalSemaphores = &timeline;
	VkResult r;
	{
		ANA_STEP("submit: vkQueueSubmit");
		r = vkQueueSubmit(queue, 1, &si, VK_NULL_HANDLE);
	}
	if (r != VK_SUCCESS) {
		anaLog("vkQueueSubmit: %d", r);
		if (r == VK_ERROR_DEVICE_LOST)
			lost = true;
		--timelineNext;
		return 0;
	}
	return v;
}

bool AnaVk::wait(uint64_t value, uint64_t timeoutNs)
{
	if (lost)
		return false;
	VkSemaphoreWaitInfo wi{VK_STRUCTURE_TYPE_SEMAPHORE_WAIT_INFO};
	wi.semaphoreCount = 1;
	wi.pSemaphores = &timeline;
	wi.pValues = &value;
	VkResult r;
	{
		ANA_STEP("wait: vkWaitSemaphores");
		r = vkWaitSemaphores(dev, &wi, timeoutNs);
	}
	if (r == VK_ERROR_DEVICE_LOST)
		lost = true;
	return r == VK_SUCCESS;
}

void AnaVk::testCut(uint64_t value, int status)
{
	std::lock_guard<std::mutex> g(cutLock);
	cuts[value] = status;
	cutting = true;
}

// how a submission ended (drivers.h). A semaphore can't say that its work was cut off, so vkWaitSemaphores calls that a success
int AnaVk::askJob(uint64_t value, uint64_t timeoutNs)
{
	{
		std::lock_guard<std::mutex> g(cutLock);
		auto c = cuts.find(value);
		if (c != cuts.end())
			return c->second;
	}
	if (!jobStatus)
		return cutting && completed() >= value ? 0 : ENOENT;
	ANA_STEP("wait: how the work ended");
	return jobStatus(dev, timeline, value, timeoutNs);
}

AnaVk::Waited AnaVk::waitProgress(uint64_t value, uint64_t limitNs)
{
	uint64_t seen = completed(), since = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
	for (;;) {
		const uint64_t slice = std::min<uint64_t>(limitNs, 1000000000ull);
		const bool reached = wait(value, slice);
		if (reached || lost) {
			// each submission answers for itself: this one may have been cut off although its value is reached, and may have
			// ended well although the device was lost since
			const int how = askJob(value, slice);
			if (how == 0 || (how == ENOENT && reached))
				return Waited::Done;
			if (how != ETIME)
				return how == ECANCELED || how == ENOENT ? Waited::Lost : Waited::CutOff;
		}
		uint64_t c = completed(), now = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
		if (c != seen) {
			seen = c;
			since = now;
		} else {
			// not yet its turn (an earlier submission is still running): it is not the slow one, so it gets longer
			uint64_t lim = c + 1 >= value || limitNs > UINT64_MAX / 6 ? limitNs : limitNs * 6;
			if (now - since >= lim)
				return Waited::Stuck;
		}
	}
}

void AnaVk::testStall(double seconds)
{
	VkSemaphoreTypeCreateInfo st{VK_STRUCTURE_TYPE_SEMAPHORE_TYPE_CREATE_INFO};
	st.semaphoreType = VK_SEMAPHORE_TYPE_TIMELINE;
	VkSemaphoreCreateInfo sci{VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO, &st};
	VkSemaphore sem = VK_NULL_HANDLE; // not destroyed: a test
	if (vkCreateSemaphore(dev, &sci, nullptr, &sem) != VK_SUCCESS)
		return;
	uint64_t one = 1;
	VkTimelineSemaphoreSubmitInfo ts{VK_STRUCTURE_TYPE_TIMELINE_SEMAPHORE_SUBMIT_INFO};
	ts.waitSemaphoreValueCount = 1;
	ts.pWaitSemaphoreValues = &one;
	VkPipelineStageFlags stage = VK_PIPELINE_STAGE_ALL_COMMANDS_BIT;
	VkSubmitInfo si{VK_STRUCTURE_TYPE_SUBMIT_INFO, &ts};
	si.waitSemaphoreCount = 1;
	si.pWaitSemaphores = &sem;
	si.pWaitDstStageMask = &stage;
	{
		std::unique_lock<std::mutex> g(submitLock, std::defer_lock);
	{
		ANA_STEP("submit: waiting for submitLock");
		g.lock();
	}
		vkQueueSubmit(queue, 1, &si, VK_NULL_HANDLE);
	}
	anaLog("test hook: the GPU queue is held up for %.1f s", seconds);
	std::thread([this, sem, seconds] {
		usleep((useconds_t)(seconds * 1e6));
		VkSemaphoreSignalInfo sg{VK_STRUCTURE_TYPE_SEMAPHORE_SIGNAL_INFO};
		sg.semaphore = sem;
		sg.value = 1;
		vkSignalSemaphore(dev, &sg);
		anaLog("test hook: the GPU queue goes on");
	}).detach();
}

uint64_t AnaVk::completed()
{
	uint64_t v = 0;
	vkGetSemaphoreCounterValue(dev, timeline, &v);
	return v;
}

VkCommandPool AnaVk::takePool()
{
	{
		std::lock_guard<std::mutex> g(poolLock);
		if (!pools.empty()) {
			VkCommandPool p = pools.back();
			pools.pop_back();
			return p;
		}
	}
	VkCommandPoolCreateInfo ci{VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO};
	ci.queueFamilyIndex = queueFamily;
	ci.flags = VK_COMMAND_POOL_CREATE_TRANSIENT_BIT;
	VkCommandPool p = VK_NULL_HANDLE;
	vkCreateCommandPool(dev, &ci, nullptr, &p);
	return p;
}

// A command buffer that once ran out of memory while it was recorded stays broken in some drivers (Mesa's anv and hasvk set its state
// only when it is made, not at a reset): its pool goes, or the same picture would be missing again and again.
void AnaVk::givePool(VkCommandPool p, bool spoilt)
{
	if (!spoilt && vkResetCommandPool(dev, p, 0) == VK_SUCCESS) { // its command buffers stay allocated, ready to be recorded again
		std::lock_guard<std::mutex> g(poolLock);
		poolBuffers[p].used = 0;
		pools.push_back(p);
		return;
	}
	{
		std::lock_guard<std::mutex> g(poolLock);
		poolBuffers.erase(p);
	}
	vkDestroyCommandPool(dev, p, nullptr);
}

// A pool's command buffers live until the pool is destroyed or they are freed; resetting it doesn't do that. So they are used
// again: with a new one each time, every command buffer a program ever made stayed in memory and each reset walked all of them
// (r2test cbleak, 2026-12-24: 20,000 small ones cost 211 MB).
VkCommandBuffer AnaVk::commandBuffer(VkCommandPool p)
{
	{
		std::lock_guard<std::mutex> g(poolLock);
		PoolBuffers &b = poolBuffers[p];
		if (b.used < b.all.size())
			return b.all[b.used++];
	}
	VkCommandBufferAllocateInfo ai{VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO};
	ai.commandPool = p;
	ai.commandBufferCount = 1;
	VkCommandBuffer cb = VK_NULL_HANDLE;
	VkResult r = vkAllocateCommandBuffers(dev, &ai, &cb);
	if (r != VK_SUCCESS) {
		anaLog("no command buffer from the driver: VkResult %d", (int)r);
		return VK_NULL_HANDLE;
	}
	std::lock_guard<std::mutex> g(poolLock);
	PoolBuffers &b = poolBuffers[p];
	b.all.push_back(cb);
	b.used++;
	return cb;
}

static uint64_t submitOnce(AnaVk *vk, VkCommandPool pool, const std::function<void(VkCommandBuffer)> &rec)
{
	VkCommandBuffer cb = vk->commandBuffer(pool);
	if (!cb)
		return 0;
	VkCommandBufferBeginInfo bi{VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO};
	bi.flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT;
	if (vk->vkBeginCommandBuffer(cb, &bi) != VK_SUCCESS)
		return 0;
	rec(cb);
	return vk->vkEndCommandBuffer(cb) == VK_SUCCESS ? vk->submit(cb) : 0;
}

bool AnaVk::immediate(const std::function<void(VkCommandBuffer)> &rec)
{
	VkCommandPool pool = takePool();
	uint64_t v = submitOnce(this, pool, rec);
	bool ok = v && wait(v);
	givePool(pool, !v);
	return ok;
}

bool AnaVk::later(const std::function<void(VkCommandBuffer)> &rec, std::shared_ptr<void> keep)
{
	collectLater();
	VkCommandPool pool = takePool();
	uint64_t v = submitOnce(this, pool, rec);
	if (!v) {
		givePool(pool, true);
		return false;
	}
	std::lock_guard<std::mutex> g(laterLock);
	laters.push_back({v, pool, std::move(keep)});
	return true;
}

void AnaVk::collectLater()
{
	std::vector<Later> done;
	{
		std::lock_guard<std::mutex> g(laterLock);
		if (laters.empty()) return;
		const uint64_t c = completed();
		auto it = std::stable_partition(laters.begin(), laters.end(), [&](const Later &l) { return l.value > c; });
		std::move(it, laters.end(), std::back_inserter(done));
		laters.erase(it, laters.end());
	}
	for (auto &l : done) givePool(l.pool); // (what they kept goes outside the lock)
}

// ---- bindless descriptor slots ----

// sampler group 0, the default sampler (03 §11.4), and the groups kept for constexpr samplers
void AnaVk::reserveSamplers()
{
	VkSamplerCreateInfo si{VK_STRUCTURE_TYPE_SAMPLER_CREATE_INFO};
	si.addressModeU = si.addressModeV = si.addressModeW = VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE;
	si.maxLod = VK_LOD_CLAMP_NONE;
	VkSampler ds = sampler(si);
	for (uint32_t v = 0; v < ANA_SAMPLER_VARIANTS; v++) {
		si.compareEnable = v % ANA_SAMPLER_UNCLAMPED == ANA_SAMPLER_COMPARE;
		si.compareOp = VK_COMPARE_OP_NEVER;
		writeSlot(2, v, VK_NULL_HANDLE, si.compareEnable ? sampler(si) : ds);
	}
	fixedSamplerGroups = std::min<uint32_t>(512, maxSamplers / ANA_SAMPLER_VARIANTS / 4);
	slotNext[2] = ANA_SAMPLER_VARIANTS * (1 + fixedSamplerGroups);
}

static VkDescriptorType descriptorType(air2spv::Binding::Kind k)
{
	static const VkDescriptorType t[] = {VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE, VK_DESCRIPTOR_TYPE_STORAGE_IMAGE, VK_DESCRIPTOR_TYPE_SAMPLER,
	                                     VK_DESCRIPTOR_TYPE_UNIFORM_TEXEL_BUFFER, VK_DESCRIPTOR_TYPE_STORAGE_TEXEL_BUFFER};
	return t[k];
}

VkPipelineLayout AnaVk::layoutFor(const std::vector<air2spv::Binding> &vs, const std::vector<air2spv::Binding> &fs)
{
	if (!fixedBindings)
		return layout;
	std::vector<VkDescriptorSetLayoutBinding> b;
	std::string key;
	for (auto *v : {&vs, &fs})
		for (auto &x : *v) {
			b.push_back({x.binding, descriptorType(x.kind), 1, VK_SHADER_STAGE_ALL, nullptr});
			key += (char)('0' + x.kind);
		}
	if (b.size() > maxPush) {
		anaLog("a pipeline with %zu textures and samplers, the device can push %u", b.size(), maxPush);
		return VK_NULL_HANDLE;
	}
	std::lock_guard<std::mutex> g(layoutLock);
	auto it = layouts.find(key);
	if (it != layouts.end())
		return it->second;
	VkDescriptorSetLayoutCreateInfo di{VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO};
	di.flags = VK_DESCRIPTOR_SET_LAYOUT_CREATE_PUSH_DESCRIPTOR_BIT_KHR;
	di.bindingCount = (uint32_t)b.size();
	di.pBindings = b.data();
	VkDescriptorSetLayout sets[2] = {VK_NULL_HANDLE, fetchLayout};
	VkPipelineLayout l = VK_NULL_HANDLE;
	if (vkCreateDescriptorSetLayout(dev, &di, nullptr, &sets[0]) != VK_SUCCESS)
		return VK_NULL_HANDLE;
	VkPushConstantRange pcr{VK_SHADER_STAGE_ALL, 0, 16};
	VkPipelineLayoutCreateInfo li{VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO};
	li.setLayoutCount = fetchLayout ? 2 : 1;
	li.pSetLayouts = sets;
	li.pushConstantRangeCount = 1;
	li.pPushConstantRanges = &pcr;
	if (vkCreatePipelineLayout(dev, &li, nullptr, &l) != VK_SUCCESS)
		return VK_NULL_HANDLE;
	return layouts[key] = l;
}

// what the argument blocks' handles mean (abi.h), looked up here instead of in the shader
void AnaVk::pushBindings(VkCommandBuffer cb, VkPipelineBindPoint point, VkPipelineLayout l, const StageBindings *stages, int count)
{
	std::vector<VkDescriptorImageInfo> ii(maxPush);
	std::vector<VkBufferView> bv(maxPush);
	std::vector<VkWriteDescriptorSet> w;
	{
		std::lock_guard<std::mutex> g(slotLock);
		for (int s = 0; s < count; s++)
			for (const air2spv::Binding &x : *stages[s].bindings) {
				const ana_args &a = *stages[s].args;
				// out of an argument buffer: the same 64 bits, read by the encoder (readHandles:)
				const uint64_t h = x.buffer >= 0 && stages[s].handles ? stages[s].handles[&x - stages[s].bindings->data()] : 0;
				const uint32_t sampled = x.buffer >= 0 ? (uint32_t)h : x.index < ANA_MAX_TEXTURES ? a.texture[x.index] : 0;
				const uint32_t storage = x.buffer >= 0 ? (uint32_t)(h >> 32) : x.index < ANA_MAX_TEXTURES ? a.texture_storage[x.index] : 0;
				uint32_t slot = 0;
				switch (x.kind) {
				case air2spv::Binding::Sampled:
				case air2spv::Binding::UniformTexel:
					slot = sampled;
					break;
				case air2spv::Binding::StorageTexel:
					slot = storage;
					break;
				case air2spv::Binding::Storage: {
					if ((storage & ANA_STORAGE_INDEX) && x.level <= ((storage >> ANA_STORAGE_LEVELS_SHIFT) & 15)) slot = (storage & ANA_STORAGE_INDEX) + x.level;
					break;
				}
				case air2spv::Binding::Sampler:
					slot = ((x.defaultSampler ? 0 : x.constSampler ? (*stages[s].constSamplers)[x.index] : x.buffer >= 0 ? (uint32_t)h : a.sampler[x.index]) & ~ANA_SAMPLER_FLAGS) + x.variant;
					break;
				}
				const size_t n = w.size();
				Slot e = slot < slotTable[x.kind].size() ? slotTable[x.kind][slot] : Slot{};
				if (x.kind == air2spv::Binding::Sampler && !e.sampler) e = slotTable[x.kind][x.variant]; // no handle of ours: there are null images, but no null samplers
				ii[n] = {e.sampler, e.view, e.view ? e.layout : VK_IMAGE_LAYOUT_GENERAL};
				bv[n] = e.texels;
				VkWriteDescriptorSet d{VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET};
				d.dstBinding = x.binding;
				d.descriptorCount = 1;
				d.descriptorType = descriptorType(x.kind);
				d.pImageInfo = &ii[n];
				d.pTexelBufferView = &bv[n];
				w.push_back(d);
			}
		// under the lock: nothing keeps a texture alive that only an argument buffer names, and its slot goes before its views
		if (!w.empty())
			vkCmdPushDescriptorSetKHR(cb, point, l, 0, (uint32_t)w.size(), w.data());
	}
}

uint32_t AnaVk::takeSlot(int kind, uint32_t count)
{
	std::lock_guard<std::mutex> g(slotLock);
	auto &freeList = count > 1 ? slotRuns[count] : slotFree[kind]; // runs (the levels of a storage texture) come back whole
	if (!freeList.empty()) {
		uint32_t s = freeList.back();
		freeList.pop_back();
		return s;
	}
	uint32_t limit = kind == 0 ? maxSampled : kind == 1 ? maxStorage : kind == 2 ? maxSamplers : maxTexel;
	uint32_t n = kind == 2 ? ANA_SAMPLER_VARIANTS : count; // a sampler takes its group of variants
	if (slotNext[kind] + n > limit)
		return UINT32_MAX;
	uint32_t s = slotNext[kind];
	slotNext[kind] += n;
	return s;
}

void AnaVk::giveSlot(int kind, uint32_t s, uint32_t count)
{
	if (s == UINT32_MAX || s == 0)
		return;
	std::lock_guard<std::mutex> g(slotLock);
	// an argument buffer may still name it: nothing is there now (a sampler's VkSamplers stay)
	if (fixedBindings && kind != 2)
		for (uint32_t i = s; i < s + count && i < slotTable[kind].size(); i++) slotTable[kind][i] = Slot{};
	(count > 1 ? slotRuns[count] : slotFree[kind]).push_back(s);
}

void AnaVk::writeSlot(int kind, uint32_t slot, VkImageView view, VkSampler sampler, VkImageLayout layout)
{
	if (fixedBindings && slot < slotTable[kind].size()) {
		std::lock_guard<std::mutex> g(slotLock);
		slotTable[kind][slot] = {view, sampler, VK_NULL_HANDLE, layout};
		return;
	}
	if (!descSet || slot == UINT32_MAX)
		return;
	VkDescriptorImageInfo ii{sampler, view, layout};
	VkWriteDescriptorSet w{VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET};
	w.dstSet = descSet;
	w.dstBinding = (uint32_t)kind;
	w.dstArrayElement = slot;
	w.descriptorCount = 1;
	w.descriptorType = kind == 0 ? VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE : kind == 1 ? VK_DESCRIPTOR_TYPE_STORAGE_IMAGE : VK_DESCRIPTOR_TYPE_SAMPLER;
	w.pImageInfo = &ii;
	std::lock_guard<std::mutex> g(slotLock); // update-after-bind writes must not race each other
	vkUpdateDescriptorSets(dev, 1, &w, 0, nullptr);
}

VkSampler AnaVk::sampler(const VkSamplerCreateInfo &ci)
{
	VkSamplerCreateInfo k = ci;
	int32_t reduction = 0; // the one chained structure that is used
	if (auto *r = (const VkSamplerReductionModeCreateInfo *)ci.pNext) reduction = (int32_t)r->reductionMode;
	std::vector<uint8_t> key;
	auto put = [&](const void *p, size_t n) { key.insert(key.end(), (const uint8_t *)p, (const uint8_t *)p + n); };
	put(&k.flags, 4); put(&k.magFilter, 4); put(&k.minFilter, 4); put(&k.mipmapMode, 4); put(&k.addressModeU, 4);
	put(&k.addressModeV, 4); put(&k.addressModeW, 4); put(&k.mipLodBias, 4); put(&k.anisotropyEnable, 4);
	put(&k.maxAnisotropy, 4); put(&k.compareEnable, 4); put(&k.compareOp, 4); put(&k.minLod, 4); put(&k.maxLod, 4);
	put(&k.borderColor, 4); put(&k.unnormalizedCoordinates, 4); put(&reduction, 4);
	std::lock_guard<std::mutex> g(samplerLock);
	auto it = samplers.find(key);
	if (it != samplers.end())
		return it->second;
	VkSampler s = VK_NULL_HANDLE;
	if (vkCreateSampler(dev, &k, nullptr, &s) != VK_SUCCESS)
		return VK_NULL_HANDLE;
	samplers[key] = s;
	return s;
}

void AnaVk::writeTexelSlot(int kind, uint32_t slot, VkBufferView view)
{
	if (fixedBindings && slot < slotTable[kind].size()) {
		std::lock_guard<std::mutex> g(slotLock);
		slotTable[kind][slot] = {VK_NULL_HANDLE, VK_NULL_HANDLE, view, VK_IMAGE_LAYOUT_GENERAL};
		return;
	}
	if (!descSet || !maxTexel || slot == UINT32_MAX)
		return;
	VkWriteDescriptorSet w{VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET};
	w.dstSet = descSet;
	w.dstBinding = (uint32_t)kind;
	w.dstArrayElement = slot;
	w.descriptorCount = 1;
	w.descriptorType = kind == 3 ? VK_DESCRIPTOR_TYPE_UNIFORM_TEXEL_BUFFER : VK_DESCRIPTOR_TYPE_STORAGE_TEXEL_BUFFER;
	w.pTexelBufferView = &view;
	std::lock_guard<std::mutex> g(slotLock);
	vkUpdateDescriptorSets(dev, 1, &w, 0, nullptr);
}

bool AnaVk::takeUpload(AnaAlloc &out)
{
	{
		std::lock_guard<std::mutex> g(uploadLock);
		if (!uploadPool.empty()) {
			out = uploadPool.back();
			uploadPool.pop_back();
			return true;
		}
	}
	return alloc(kUploadBlock, true, out);
}

bool AnaVk::takeRecycled(uint64_t n, AnaAlloc &out, bool staging)
{
	if (n <= kSubMax) // sub-allocated: cheap already
		return alloc(n, true, out);
	{
		std::lock_guard<std::mutex> g(uploadLock);
		// the smallest one that holds n, not more than twice n (one that shrank does not pin a big one)
		size_t best = SIZE_MAX;
		for (size_t i = 0; i < recPool.size(); i++)
			if (recPool[i].staging == staging && recPool[i].size >= n && recPool[i].size <= 2 * n + kRecycleStep && (best == SIZE_MAX || recPool[i].size < recPool[best].size))
				best = i;
		if (best != SIZE_MAX) {
			out = recPool[best];
			recPool[best] = recPool.back();
			recPool.pop_back();
			recPooled -= out.size;
			recUsedAt = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
			recReused++;
			return true;
		}
	}
	const uint32_t k = ++recMade;
	if ((k & (k - 1)) == 0) // 1, 2, 4, ...: a pool that does not fit the client shows here
		anaLog("buffers over client memory: %u allocations made, %u used again (%llu KiB kept)", k, recReused.load(),
		       (unsigned long long)(recPooled >> 10));
	return alloc((n + kRecycleStep - 1) & ~(kRecycleStep - 1), true, out, nullptr, staging);
}

void AnaVk::giveRecycled(AnaAlloc &a)
{
	if (a.size > kSubMax && !a.block && a.map) {
		std::lock_guard<std::mutex> g(uploadLock);
		if (recPooled + a.size <= kRecycleMax) {
			recPool.push_back(a);
			recPooled += a.size;
			recUsedAt = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
			a = AnaAlloc();
			anaSweepLater();
			return;
		}
	}
	free(a);
}

bool AnaVk::dropRecycled(uint64_t before)
{
	std::vector<AnaAlloc> gone;
	{
		std::lock_guard<std::mutex> g(uploadLock);
		if (recUsedAt >= before) return !recPool.empty();
		gone.swap(recPool);
		recPooled = 0;
	}
	for (auto &a : gone) free(a);
	return false;
}

void AnaVk::giveUpload(AnaAlloc &a)
{
	if (a.size == kUploadBlock) {
		std::lock_guard<std::mutex> g(uploadLock);
		if (uploadPool.size() < 64) { // up to 4 MiB kept
			uploadPool.push_back(a);
			a = AnaAlloc();
			return;
		}
	}
	giveRecycled(a); // the pixels of a surface: as big again in the next frame
}

VkDescriptorSet AnaVk::takeFetchSet()
{
	if (!fetchPool)
		return VK_NULL_HANDLE;
	std::lock_guard<std::mutex> g(fetchLock);
	VkDescriptorSetAllocateInfo dai{VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO};
	dai.descriptorPool = fetchPool;
	dai.descriptorSetCount = 1;
	dai.pSetLayouts = &fetchLayout;
	VkDescriptorSet s = VK_NULL_HANDLE;
	if (vkAllocateDescriptorSets(dev, &dai, &s) != VK_SUCCESS)
		return VK_NULL_HANDLE;
	return s;
}

void AnaVk::giveFetchSet(VkDescriptorSet s)
{
	if (!s)
		return;
	std::lock_guard<std::mutex> g(fetchLock);
	vkFreeDescriptorSets(dev, fetchPool, 1, &s);
}
