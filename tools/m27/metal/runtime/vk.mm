// SPDX-License-Identifier: MIT
#include "calltimes.h"
#include "vk.h"
#import <Foundation/Foundation.h>
#include <CoreFoundation/CoreFoundation.h>
#include <chrono>
#include <CommonCrypto/CommonDigest.h>
#include <condition_variable>
#include <deque>
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <sys/stat.h>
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

#ifndef ANA_VULKAN_LIB // a test build (tests/rosetta.sh) names another folder; never an environment variable
#define ANA_VULKAN_LIB "/Library/Anathema/Vulkan/lib"
#endif
static const char *kLoaders[] = {ANA_VULKAN_LIB "/libvulkan.1.dylib", "/usr/local/lib/libvulkan.1.dylib", "libvulkan.1.dylib"};
static const char *kLavapipe = ANA_VULKAN_LIB "/libvulkan_lvp.dylib";

AnaVk *AnaVk::get(std::string *why)
{
	static AnaVk *the;
	static std::string reason;
	static std::once_flag once;
	std::call_once(once, [] {
		auto *v = new AnaVk;
		if (v->init(reason))
			the = v;
		else
			anaLog("no Vulkan device: %s", reason.c_str());
	});
	if (!the && why)
		*why = reason;
	return the;
}

bool AnaVk::init(std::string &why)
{
	{
		// Metal's own GPU watchdog is a few seconds; 10 s leaves long kernels room (spec 06 RT-1-41: <= 10 s).
		// ANATHEMA_METAL_WATCHDOG_MS=0 turns it off
		const char *w = getenv("ANATHEMA_METAL_WATCHDOG_MS");
		uint64_t ms = w ? strtoull(w, nullptr, 10) : 10000;
		watchdogNs = ms ? ms * 1000000ull : UINT64_MAX;
	}
	for (const char *p : kLoaders)
		if ((loader = dlopen(p, RTLD_NOW | RTLD_LOCAL)))
			break;
	if (!loader) {
		why = "no Vulkan loader";
		return false;
	}
	auto gipa = (PFN_vkGetInstanceProcAddr)dlsym(loader, "vkGetInstanceProcAddr");
	auto createInstance = (PFN_vkCreateInstance)gipa(nullptr, "vkCreateInstance");
	auto enumExt = (PFN_vkEnumerateInstanceExtensionProperties)gipa(nullptr, "vkEnumerateInstanceExtensionProperties");
	if (!createInstance || !enumExt) {
		why = "the Vulkan loader lacks vkCreateInstance";
		return false;
	}
	std::vector<const char *> exts;
	uint32_t n = 0;
	enumExt(nullptr, &n, nullptr);
	std::vector<VkExtensionProperties> ep(n);
	enumExt(nullptr, &n, ep.data());
	bool haveDirect = false, havePortEnum = false;
	for (auto &e : ep) {
		if (!strcmp(e.extensionName, VK_LUNARG_DIRECT_DRIVER_LOADING_EXTENSION_NAME)) haveDirect = true;
		if (!strcmp(e.extensionName, VK_KHR_PORTABILITY_ENUMERATION_EXTENSION_NAME)) havePortEnum = true;
	}
	// lavapipe is not in the loader's search path (it must not be the system's Vulkan for other apps); add it
	// to this instance only, next to whatever the loader finds (Venus)
	VkDirectDriverLoadingInfoLUNARG lvp{VK_STRUCTURE_TYPE_DIRECT_DRIVER_LOADING_INFO_LUNARG};
	VkDirectDriverLoadingListLUNARG list{VK_STRUCTURE_TYPE_DIRECT_DRIVER_LOADING_LIST_LUNARG};
	void *lvpLib = haveDirect ? dlopen(kLavapipe, RTLD_NOW | RTLD_LOCAL) : nullptr;
	if (lvpLib) {
		lvp.pfnGetInstanceProcAddr = (PFN_vkGetInstanceProcAddrLUNARG)dlsym(lvpLib, "vk_icdGetInstanceProcAddr");
		if (lvp.pfnGetInstanceProcAddr) {
			list.mode = VK_DIRECT_DRIVER_LOADING_MODE_INCLUSIVE_LUNARG;
			list.driverCount = 1;
			list.pDrivers = &lvp;
			exts.push_back(VK_LUNARG_DIRECT_DRIVER_LOADING_EXTENSION_NAME);
		}
	}
	if (havePortEnum)
		exts.push_back(VK_KHR_PORTABILITY_ENUMERATION_EXTENSION_NAME);
	VkApplicationInfo app{VK_STRUCTURE_TYPE_APPLICATION_INFO};
	app.pApplicationName = "Anathema Metal";
	app.apiVersion = VK_API_VERSION_1_3;
	VkInstanceCreateInfo ici{VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO};
	ici.pNext = list.driverCount ? &list : nullptr;
	ici.pApplicationInfo = &app;
	ici.enabledExtensionCount = (uint32_t)exts.size();
	ici.ppEnabledExtensionNames = exts.data();
	if (havePortEnum)
		ici.flags |= VK_INSTANCE_CREATE_ENUMERATE_PORTABILITY_BIT_KHR;
	VkResult r = createInstance(&ici, nullptr, &instance);
	if (r != VK_SUCCESS) {
		why = "vkCreateInstance failed (" + std::to_string(r) + ")";
		return false;
	}
#define ANA_LOAD_I(f) f = (PFN_##f)gipa(instance, #f);
	ANA_VK_INSTANCE_FUNCS(ANA_LOAD_I)
#undef ANA_LOAD_I

	// device choice: ANATHEMA_METAL_VK names one by substring; else a real GPU (Venus) before the CPU (lavapipe)
	uint32_t np = 0;
	vkEnumeratePhysicalDevices(instance, &np, nullptr);
	std::vector<VkPhysicalDevice> pds(np);
	vkEnumeratePhysicalDevices(instance, &np, pds.data());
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
	int best = -1, bestScore = -1;
	for (uint32_t i = 0; i < np; i++) {
		VkPhysicalDeviceProperties p;
		vkGetPhysicalDeviceProperties(pds[i], &p);
		if (p.apiVersion < VK_API_VERSION_1_3)
			continue;
		int score = p.deviceType == VK_PHYSICAL_DEVICE_TYPE_CPU ? 1 : 2;
		if (want && strstr(p.deviceName, want))
			score = 10;
		if (score > bestScore) {
			best = (int)i;
			bestScore = score;
		}
	}
	if (best < 0) {
		why = "no Vulkan 1.3 device";
		return false;
	}
	phys = pds[best];
	vkGetPhysicalDeviceProperties(phys, &props);
	vkGetPhysicalDeviceMemoryProperties(phys, &memProps);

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
			else if (!strcmp(e.extensionName, VK_EXT_SHADER_STENCIL_EXPORT_EXTENSION_NAME))
				stencilExport = true;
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
	e13.computeFullSubgroups = fullSubgroups = f13.computeFullSubgroups;
	e13.maintenance4 = f13.maintenance4;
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
		e.geometryShader = h.geometryShader; // only for [[primitive_id]] in fragment functions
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
		// not on a CPU device: lavapipe crashed in its own shader code reading them (guest and Rosetta, mtlref fmt.BC*)
		e.textureCompressionBC = h.textureCompressionBC && props.deviceType != VK_PHYSICAL_DEVICE_TYPE_CPU;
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
	VkDeviceCreateInfo dci{VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO, &e2};
	const char *devExts[9];
	uint32_t nde = 0;
	if (hasRobust2) devExts[nde++] = VK_EXT_ROBUSTNESS_2_EXTENSION_NAME;
	if (fixedBindings) devExts[nde++] = VK_KHR_PUSH_DESCRIPTOR_EXTENSION_NAME;
	if (stencilExport) devExts[nde++] = VK_EXT_SHADER_STENCIL_EXPORT_EXTENSION_NAME;
	if (localRead) devExts[nde++] = VK_KHR_DYNAMIC_RENDERING_LOCAL_READ_EXTENSION_NAME;
	if (feedbackLoop) {
		devExts[nde++] = VK_EXT_ATTACHMENT_FEEDBACK_LOOP_LAYOUT_EXTENSION_NAME;
		devExts[nde++] = VK_EXT_ATTACHMENT_FEEDBACK_LOOP_DYNAMIC_STATE_EXTENSION_NAME;
	}
	if (divisor) devExts[nde++] = VK_KHR_VERTEX_ATTRIBUTE_DIVISOR_EXTENSION_NAME;
	dci.enabledExtensionCount = nde;
	dci.ppEnabledExtensionNames = devExts;
	if (qci.pNext) devExts[nde++] = prioExt;
	dci.queueCreateInfoCount = 1;
	dci.pQueueCreateInfos = &qci;
	r = vkCreateDevice(phys, &dci, nullptr, &dev);
	if (qci.pNext && (r == VK_ERROR_NOT_PERMITTED_KHR || r == VK_ERROR_INITIALIZATION_FAILED)) {
		// a host that refuses the priority (it may need privileges there): the default queue rather than none
		anaLog("queue priority %d refused by the driver (%d): default priority", (int)gp.globalPriority, (int)r);
		qci.pNext = nullptr;
		dci.enabledExtensionCount = --nde;
		r = vkCreateDevice(phys, &dci, nullptr, &dev);
	}
	if (r == VK_SUCCESS && qci.pNext) globalPriority = gp.globalPriority;
	anaLog("memory budget query: %s", memoryBudget ? "VK_EXT_memory_budget" : "none (heap size only)");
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
	if (memShared < 0) {
		why = "no host-visible coherent memory";
		return false;
	}
	if (memPrivate < 0)
		memPrivate = memShared;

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
		VkDescriptorSetLayoutCreateInfo fli{VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO, &ffi};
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
	anaLog("Vulkan device: %s (%s), subgroups %u..%u, shared memory type %d, private %d", props.deviceName,
	       driverName.c_str(), minSubgroup, maxSubgroup, memShared, memPrivate);
	return true;
}

// ---- pipeline compilation ----

// The cache file: <the user's cache folder, confstr(_CS_DARWIN_USER_CACHE_DIR)>/net.summyt.anathema.metal/
// <process>-<pipelineCacheUUID>.vkcache, mode 0600 in a folder of mode 0700. Only that user (and root) can write it, and
// only the process's own name is read: WindowServer's is _windowserver's. Missing, foreign or damaged = an empty cache.
struct AnaCacheHeader {
	char magic[8];
	uint64_t size;
	unsigned char sha256[CC_SHA256_DIGEST_LENGTH];
};
static const char kCacheMagic[8] = {'a', 'n', 'a', 'v', 'k', 'p', 'c', '1'};

static std::string pipelineCachePath(AnaVk *vk)
{
	char dir[1024];
	size_t n = confstr(_CS_DARWIN_USER_CACHE_DIR, dir, sizeof dir);
	if (!n || n > sizeof dir)
		return "";
	std::string p = std::string(dir) + "net.summyt.anathema.metal";
	mkdir(p.c_str(), 0700);
	p += "/" + std::string(getprogname()) + "-";
	char hex[3];
	for (uint8_t b : vk->props.pipelineCacheUUID) {
		snprintf(hex, sizeof hex, "%02x", b);
		p += hex;
	}
	return p + ".vkcache";
}

void AnaVk::loadPipelineCache()
{
	std::vector<char> data;
	std::string path = pipelineCachePath(this);
	// only a file of our own user that nobody else may write: its contents go to the driver
	int fd = path.empty() || getenv("ANATHEMA_METAL_NO_PIPELINE_CACHE") ? -1 : open(path.c_str(), O_RDONLY | O_NOFOLLOW | O_CLOEXEC);
	struct stat st;
	if (fd >= 0 && !fstat(fd, &st) && S_ISREG(st.st_mode) && st.st_uid == geteuid() && !(st.st_mode & 022) && st.st_size > 32 && st.st_size < (256 << 20)) {
		data.resize((size_t)st.st_size);
		if (read(fd, data.data(), data.size()) != (ssize_t)data.size()) data.clear();
	}
	if (fd >= 0) close(fd);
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
		if (ok)
			data.erase(data.begin(), data.begin() + sizeof h);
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
	anaLog("pipeline cache: %zu KiB from the last run (%s)", data.size() / 1024, path.c_str());
}

void AnaVk::savePipelineCache()
{
	std::string path = pipelineCachePath(this);
	size_t n = 0;
	if (path.empty() || getenv("ANATHEMA_METAL_NO_PIPELINE_CACHE") || !pipelineCache || lost ||
	    vkGetPipelineCacheData(dev, pipelineCache, &n, nullptr) != VK_SUCCESS || !n)
		return;
	std::vector<char> data(n);
	if (vkGetPipelineCacheData(dev, pipelineCache, &n, data.data()) != VK_SUCCESS)
		return;
	static std::mutex one; // compiler threads may finish together
	std::lock_guard<std::mutex> g(one);
	std::string tmp = path + "." + std::to_string(getpid());
	int fd = open(tmp.c_str(), O_WRONLY | O_CREAT | O_TRUNC | O_NOFOLLOW | O_CLOEXEC, 0600);
	if (fd < 0) {
		anaLog("pipeline cache not saved: %s: %s", tmp.c_str(), strerror(errno));
		return;
	}
	AnaCacheHeader h;
	memcpy(h.magic, kCacheMagic, sizeof h.magic);
	h.size = n;
	CC_SHA256(data.data(), (CC_LONG)n, h.sha256);
	bool ok = write(fd, &h, sizeof h) == (ssize_t)sizeof h && write(fd, data.data(), n) == (ssize_t)n;
	close(fd);
	if (!ok || rename(tmp.c_str(), path.c_str()))
		unlink(tmp.c_str());
	else
		anaLog("pipeline cache saved: %zu KiB", n / 1024);
}

struct AnaCompiler { // never destroyed: its threads wait for work as long as the process lives
	std::mutex m;
	std::condition_variable work, done;
	std::deque<std::function<void()>> q;
	uint32_t threads = 0, idle = 0;
	bool dirty = false; // compiled something since the cache was last saved
};
static thread_local bool tCompilerThread;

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
	std::string path;
};
static const size_t kMaxRefused = 1024;

static AnaRefused *refusedPipelines(AnaVk *vk)
{
	static AnaRefused *r = [vk] {
		AnaRefused *n = new AnaRefused;
		std::string p = pipelineCachePath(vk);
		if (p.empty() || getenv("ANATHEMA_METAL_NO_PIPELINE_CACHE"))
			return n;
		n->path = p + ".refused";
		int fd = open(n->path.c_str(), O_RDONLY | O_NOFOLLOW | O_CLOEXEC);
		struct stat st;
		if (fd >= 0 && !fstat(fd, &st) && S_ISREG(st.st_mode) && st.st_uid == geteuid() && !(st.st_mode & 022)) {
			std::string k(CC_SHA256_DIGEST_LENGTH, 0);
			while (n->kept.size() < kMaxRefused && read(fd, &k[0], k.size()) == (ssize_t)k.size()) n->kept.insert(k);
		}
		if (fd >= 0) close(fd);
		if (!n->kept.empty()) anaLog("%zu pipelines this driver refused before are not tried again (%s)", n->kept.size(), n->path.c_str());
		return n;
	}();
	return r;
}

VkResult AnaVk::compile(CompileFn create, const std::string &name, const std::string &key, VkPipeline *out, std::function<void(VkPipeline)> late)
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
			if (r == VK_ERROR_UNKNOWN && !refused->path.empty() && refused->kept.size() < kMaxRefused && refused->kept.insert(key).second) {
				int fd = open(refused->path.c_str(), O_WRONLY | O_CREAT | O_APPEND | O_NOFOLLOW | O_CLOEXEC, 0600);
				if (fd >= 0) {
					if (write(fd, key.data(), key.size()) != (ssize_t)key.size()) unlink(refused->path.c_str());
					close(fd);
				}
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
		for (AnaBlock *b : blocks[type])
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

bool AnaVk::alloc(uint64_t size, bool host, AnaAlloc &out, std::string *why)
{
	out = AnaAlloc();
	out.size = size ? size : 16;
	out.host = host;
	VkBufferCreateInfo bi{VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO};
	bi.size = (out.size + 15) & ~15ull;
	bi.usage = VK_BUFFER_USAGE_STORAGE_BUFFER_BIT | VK_BUFFER_USAGE_SHADER_DEVICE_ADDRESS_BIT |
	           VK_BUFFER_USAGE_TRANSFER_SRC_BIT | VK_BUFFER_USAGE_TRANSFER_DST_BIT | VK_BUFFER_USAGE_INDIRECT_BUFFER_BIT |
	           VK_BUFFER_USAGE_VERTEX_BUFFER_BIT | VK_BUFFER_USAGE_INDEX_BUFFER_BIT | // any MTLBuffer may feed vertex input
	           VK_BUFFER_USAGE_UNIFORM_TEXEL_BUFFER_BIT | VK_BUFFER_USAGE_STORAGE_TEXEL_BUFFER_BIT; // or back a texture buffer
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
	int type = host ? memShared : memPrivate;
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
			vkBindBufferMemory(dev, out.buf, out.mem, out.blockOff);
		}
		VkBufferDeviceAddressInfo da{VK_STRUCTURE_TYPE_BUFFER_DEVICE_ADDRESS_INFO};
		da.buffer = out.buf;
		{
			ANA_STEP("alloc: device address (sub)");
			out.addr = subAddress(out, da);
		}
		allocated += out.charged;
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
	vkBindBufferMemory(dev, out.buf, out.mem, 0);
	bool mapped = true;
	if (host) {
		ANA_STEP("alloc: vkMapMemory (own)");
		mapped = vkMapMemory(dev, out.mem, 0, VK_WHOLE_SIZE, 0, &out.map) == VK_SUCCESS;
	}
	if (!mapped) {
		free(out);
		if (why) *why = "vkMapMemory";
		return false;
	}
	VkBufferDeviceAddressInfo da{VK_STRUCTURE_TYPE_BUFFER_DEVICE_ADDRESS_INFO};
	da.buffer = out.buf;
	out.addr = vkGetBufferDeviceAddress(dev, &da);
	if (out.addr & 15) // Metal's alignment for every buffer base (R4.3.8); Vulkan gives at least the requirement's
		anaLog("buffer address %llx is not 16-byte aligned", (unsigned long long)out.addr);
	allocated += req.size;
	heapUsed[memProps.memoryTypes[type].heapIndex] += req.size;
	out.heap = memProps.memoryTypes[type].heapIndex;
	out.charged = req.size;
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

AnaVk::Waited AnaVk::waitProgress(uint64_t value, uint64_t limitNs)
{
	uint64_t seen = completed(), since = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
	for (;;) {
		if (wait(value, std::min<uint64_t>(limitNs, 1000000000ull)))
			return Waited::Done;
		if (lost)
			return Waited::Lost;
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

void AnaVk::givePool(VkCommandPool p)
{
	vkResetCommandPool(dev, p, 0);
	std::lock_guard<std::mutex> g(poolLock);
	pools.push_back(p);
}

bool AnaVk::immediate(const std::function<void(VkCommandBuffer)> &rec)
{
	VkCommandPool pool = takePool();
	VkCommandBufferAllocateInfo ai{VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO};
	ai.commandPool = pool;
	ai.commandBufferCount = 1;
	VkCommandBuffer cb;
	vkAllocateCommandBuffers(dev, &ai, &cb);
	VkCommandBufferBeginInfo bi{VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO};
	bi.flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT;
	vkBeginCommandBuffer(cb, &bi);
	rec(cb);
	vkEndCommandBuffer(cb);
	uint64_t v = submit(cb);
	bool ok = v && wait(v);
	givePool(pool);
	return ok;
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
				const bool bound = x.kind == air2spv::Binding::Sampler || x.index < ANA_MAX_TEXTURES;
				uint32_t slot = 0;
				switch (x.kind) {
				case air2spv::Binding::Sampled:
				case air2spv::Binding::UniformTexel:
					slot = bound ? a.texture[x.index] : 0;
					break;
				case air2spv::Binding::StorageTexel:
					slot = bound ? a.texture_storage[x.index] : 0;
					break;
				case air2spv::Binding::Storage: {
					const uint32_t t = bound ? a.texture_storage[x.index] : 0;
					if ((t & ANA_STORAGE_INDEX) && x.level <= ((t >> ANA_STORAGE_LEVELS_SHIFT) & 15)) slot = (t & ANA_STORAGE_INDEX) + x.level;
					break;
				}
				case air2spv::Binding::Sampler:
					slot = (x.defaultSampler ? 0 : x.constSampler ? (*stages[s].constSamplers)[x.index] : a.sampler[x.index] & ~ANA_SAMPLER_PIXEL) + x.variant;
					break;
				}
				const size_t n = w.size();
				const Slot e = slot < slotTable[x.kind].size() ? slotTable[x.kind][slot] : Slot{};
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
	}
	if (!w.empty())
		vkCmdPushDescriptorSetKHR(cb, point, l, 0, (uint32_t)w.size(), w.data());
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

bool AnaVk::takeRecycled(uint64_t n, AnaAlloc &out)
{
	if (n <= kSubMax) // sub-allocated: cheap already
		return alloc(n, true, out);
	{
		std::lock_guard<std::mutex> g(uploadLock);
		// the smallest one that holds n, not more than twice n (one that shrank does not pin a big one)
		size_t best = SIZE_MAX;
		for (size_t i = 0; i < recPool.size(); i++)
			if (recPool[i].size >= n && recPool[i].size <= 2 * n + kRecycleStep && (best == SIZE_MAX || recPool[i].size < recPool[best].size))
				best = i;
		if (best != SIZE_MAX) {
			out = recPool[best];
			recPool[best] = recPool.back();
			recPool.pop_back();
			recPooled -= out.size;
			recReused++;
			return true;
		}
	}
	const uint32_t k = ++recMade;
	if ((k & (k - 1)) == 0) // 1, 2, 4, ...: a pool that does not fit the client shows here
		anaLog("buffers over client memory: %u allocations made, %u used again (%llu KiB kept)", k, recReused.load(),
		       (unsigned long long)(recPooled >> 10));
	return alloc((n + kRecycleStep - 1) & ~(kRecycleStep - 1), true, out);
}

void AnaVk::giveRecycled(AnaAlloc &a)
{
	if (a.size > kSubMax && !a.block && a.map) {
		std::lock_guard<std::mutex> g(uploadLock);
		if (recPooled + a.size <= kRecycleMax) {
			recPool.push_back(a);
			recPooled += a.size;
			a = AnaAlloc();
			return;
		}
	}
	free(a);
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
	free(a);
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
