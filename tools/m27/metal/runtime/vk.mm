// SPDX-License-Identifier: MIT
#include "vk.h"
#include <cstdarg>
#include <cstdio>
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

static const char *kLoaders[] = {"/Library/Anathema/Vulkan/lib/libvulkan.1.dylib", "/usr/local/lib/libvulkan.1.dylib", "libvulkan.1.dylib"};
static const char *kLavapipe = "/Library/Anathema/Vulkan/lib/libvulkan_lvp.dylib";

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
	maxBuffer = m4.maxBufferSize;
	driverName = drv.driverName;

	VkPhysicalDeviceVulkan13Features f13{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_3_FEATURES};
	VkPhysicalDeviceVulkan12Features f12{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES, &f13};
	VkPhysicalDeviceVulkan11Features f11{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_1_FEATURES, &f12};
	VkPhysicalDeviceFeatures2 f2{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2, &f11};
	vkGetPhysicalDeviceFeatures2(phys, &f2);
	// the T1 floor (spec 04 §4.13)
	if (!f12.bufferDeviceAddress || !f2.features.shaderInt64 || !f12.vulkanMemoryModel || !f12.timelineSemaphore) {
		why = std::string(props.deviceName) + " lacks bufferDeviceAddress, shaderInt64, vulkanMemoryModel or timelineSemaphore";
		return false;
	}
	VkPhysicalDeviceVulkan13Features e13{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_3_FEATURES};
	e13.shaderZeroInitializeWorkgroupMemory = zeroInitWorkgroup = f13.shaderZeroInitializeWorkgroupMemory;
	e13.subgroupSizeControl = subgroupSizeControl = f13.subgroupSizeControl;
	e13.computeFullSubgroups = fullSubgroups = f13.computeFullSubgroups;
	e13.maintenance4 = f13.maintenance4;
	e13.synchronization2 = f13.synchronization2;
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
	VkPhysicalDeviceVulkan11Features e11{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_1_FEATURES, &e12};
	e11.storageBuffer16BitAccess = storage16 = f11.storageBuffer16BitAccess;
	e11.uniformAndStorageBuffer16BitAccess = f11.uniformAndStorageBuffer16BitAccess;
	VkPhysicalDeviceFeatures2 e2{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2, &e11};
	e2.features.shaderFloat64 = float64 = f2.features.shaderFloat64;
	e2.features.shaderInt64 = 1;
	e2.features.shaderInt16 = int16 = f2.features.shaderInt16;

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
	VkDeviceCreateInfo dci{VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO, &e2};
	dci.queueCreateInfoCount = 1;
	dci.pQueueCreateInfos = &qci;
	r = vkCreateDevice(phys, &dci, nullptr, &dev);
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

	VkPushConstantRange pcr{VK_SHADER_STAGE_COMPUTE_BIT, 0, 8};
	VkPipelineLayoutCreateInfo pli{VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO};
	pli.pushConstantRangeCount = 1;
	pli.pPushConstantRanges = &pcr;
	vkCreatePipelineLayout(dev, &pli, nullptr, &layout);
	VkPipelineCacheCreateInfo pcci{VK_STRUCTURE_TYPE_PIPELINE_CACHE_CREATE_INFO};
	vkCreatePipelineCache(dev, &pcci, nullptr, &pipelineCache);

	VkSemaphoreTypeCreateInfo st{VK_STRUCTURE_TYPE_SEMAPHORE_TYPE_CREATE_INFO};
	st.semaphoreType = VK_SEMAPHORE_TYPE_TIMELINE;
	VkSemaphoreCreateInfo sci{VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO, &st};
	vkCreateSemaphore(dev, &sci, nullptr, &timeline);
	anaLog("Vulkan device: %s (%s), subgroups %u..%u, shared memory type %d, private %d", props.deviceName,
	       driverName.c_str(), minSubgroup, maxSubgroup, memShared, memPrivate);
	return true;
}

uint64_t AnaVk::zeroAddr()
{
	std::call_once(zeroOnce, [this] {
		if (alloc(65536, true, zeroPage) && zeroPage.map)
			memset(zeroPage.map, 0, 65536);
	});
	return zeroPage.addr;
}

bool AnaVk::alloc(uint64_t size, bool host, AnaAlloc &out, std::string *why)
{
	out = AnaAlloc();
	out.size = size ? size : 16;
	out.host = host;
	VkBufferCreateInfo bi{VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO};
	bi.size = (out.size + 15) & ~15ull;
	bi.usage = VK_BUFFER_USAGE_STORAGE_BUFFER_BIT | VK_BUFFER_USAGE_SHADER_DEVICE_ADDRESS_BIT |
	           VK_BUFFER_USAGE_TRANSFER_SRC_BIT | VK_BUFFER_USAGE_TRANSFER_DST_BIT | VK_BUFFER_USAGE_INDIRECT_BUFFER_BIT;
	if (vkCreateBuffer(dev, &bi, nullptr, &out.buf) != VK_SUCCESS) {
		if (why) *why = "vkCreateBuffer";
		return false;
	}
	VkMemoryRequirements req;
	vkGetBufferMemoryRequirements(dev, out.buf, &req);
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
		if (heapUsed[heap] + req.size > budget) {
			vkDestroyBuffer(dev, out.buf, nullptr);
			out.buf = VK_NULL_HANDLE;
			if (why) *why = "out of memory (heap budget)";
			return false;
		}
	}
	VkMemoryAllocateFlagsInfo fl{VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_FLAGS_INFO};
	fl.flags = VK_MEMORY_ALLOCATE_DEVICE_ADDRESS_BIT;
	VkMemoryAllocateInfo ai{VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, &fl};
	ai.allocationSize = req.size;
	ai.memoryTypeIndex = (uint32_t)type;
	if (type < 0 || vkAllocateMemory(dev, &ai, nullptr, &out.mem) != VK_SUCCESS) {
		vkDestroyBuffer(dev, out.buf, nullptr);
		out.buf = VK_NULL_HANDLE;
		if (why) *why = "out of memory";
		return false;
	}
	vkBindBufferMemory(dev, out.buf, out.mem, 0);
	if (host && vkMapMemory(dev, out.mem, 0, VK_WHOLE_SIZE, 0, &out.map) != VK_SUCCESS) {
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
	if (a.buf) vkDestroyBuffer(dev, a.buf, nullptr);
	if (a.mem) {
		vkFreeMemory(dev, a.mem, nullptr);
		allocated -= a.charged;
		heapUsed[a.heap] -= a.charged;
	}
	a = AnaAlloc();
}

uint64_t AnaVk::submit(VkCommandBuffer cb)
{
	std::lock_guard<std::mutex> g(submitLock);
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
	VkResult r = vkQueueSubmit(queue, 1, &si, VK_NULL_HANDLE);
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
	VkResult r = vkWaitSemaphores(dev, &wi, timeoutNs);
	if (r == VK_ERROR_DEVICE_LOST)
		lost = true;
	return r == VK_SUCCESS;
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
