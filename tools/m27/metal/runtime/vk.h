// SPDX-License-Identifier: MIT
// vk.h: the process's one Vulkan device (spec 04 §4.1): loader and driver loading, the device and its single
// queue, buffer memory with device addresses, the timeline that orders every submission, one-shot submissions.
#pragma once
#include <map>
#include <memory>
#define VK_NO_PROTOTYPES 1
#include <vulkan/vulkan.h>
#include <atomic>
#include <condition_variable>
#include <cstdint>
#include <functional>
#include <mutex>
#include <string>
#include <vector>
#include "shared_format.h"
#include "../air2spv/abi.h"
#include "../air2spv/air2spv.h"
#include "vkfuncs.h"

struct AnaBlock;
struct AnaAlloc {
	AnaBlock *block = nullptr; // sub-allocated: mem is the block's, at blockOff (never freed by itself)
	uint64_t blockOff = 0;
	VkBuffer buf = VK_NULL_HANDLE;
	VkDeviceMemory mem = VK_NULL_HANDLE;
	void *map = nullptr;
	VkDeviceAddress addr = 0;
	uint64_t size = 0;
	bool host = false;
	bool cached = false; // VK_MEMORY_PROPERTY_HOST_CACHED_BIT (WB: plain memcpy is fast, no movntdqa/mfence needed)
	uint32_t heap = 0;
	uint64_t charged = 0;
	bool staging = false; // made for nothing but copies out of it and into it (alloc)
};

class AnaVk {
public:
	// the process's device; nullptr with a reason when Vulkan or a usable device is missing
	static AnaVk *get(std::string *why = nullptr);
	static bool processorOnly; // set before the first get()
	bool onProcessor() const { return props.deviceType == VK_PHYSICAL_DEVICE_TYPE_CPU; }

#define ANA_DECL(f) PFN_##f f = nullptr;
	ANA_VK_INSTANCE_FUNCS(ANA_DECL)
	ANA_VK_DEVICE_FUNCS(ANA_DECL)
#undef ANA_DECL

	VkInstance instance = VK_NULL_HANDLE;
	VkPhysicalDevice phys = VK_NULL_HANDLE;
	VkDevice dev = VK_NULL_HANDLE;
	VkQueue queue = VK_NULL_HANDLE;
	uint32_t queueFamily = 0;
	VkPhysicalDeviceProperties props{};
	VkPhysicalDeviceMemoryProperties memProps{};
	VkPhysicalDeviceSubgroupProperties subgroup{};
	uint32_t minSubgroup = 0, maxSubgroup = 0;
	bool layerOutput = false, viewportOutput = false, stencilExport = false, barycentric = false, minmaxFilter = false;
	bool float64 = false, float16 = false, int8 = false, int16 = false, storage8 = false, storage16 = false;
	bool simd32 = false; // SIMD-groups can run on native 32-wide subgroups (see vk.mm)
	bool zeroInitWorkgroup = false, subgroupSizeControl = false, fullSubgroups = false;
	uint64_t maxBuffer = 0, heapBytes = 0;
	VkPipelineLayout layout = VK_NULL_HANDLE; // 16 bytes of push constants + the bindless set (air2spv/abi.h)
	VkPhysicalDeviceFeatures features{};       // the core features enabled
	bool rendering = false, bindless = false;
	// bindless textures and samplers: set 0, binding 0 sampled images, 1 storage images, 2 samplers
	// samplers: groups of ANA_SAMPLER_VARIANTS (abi.h); slot 0 of the image arrays is a null descriptor, sampler group 0
	// the default sampler (unbound slots read 0)
	static constexpr uint32_t kMaxSampled = 16384, kMaxStorage = 4096, kMaxSamplers = 6 * 2048;
	bool nullDescriptor = false, robustImage = false;
	// framebuffer fetch: VK_KHR_dynamic_rendering_local_read; set 1 = 8 input attachments (colour attachment n at binding n)
	bool localRead = false;
	// passes that sample their own colour target (VK_EXT_attachment_feedback_loop_layout + _dynamic_state)
	bool feedbackLoop = false;
	bool divisor = false; // VK_KHR/EXT_vertex_attribute_divisor: per-instance step rates above 1
	// the queue's global priority (VK_KHR/EXT_global_priority), one per process: WindowServer asks for high, so its
	// composition is not queued behind apps' work on the host GPU; 0 = the driver's default (medium)
	VkQueueGlobalPriorityKHR globalPriority = (VkQueueGlobalPriorityKHR)0;
	// VK_EXT_memory_budget: big allocations are also checked against what the driver says is left (on Venus the
	// host's, which other VMs share); without it the host can run out first and Venus aborts in vn_relax (RT-1-42)
	bool memoryBudget = false;
	uint64_t hostImport = 0; // VK_EXT_external_memory_host: what an address must be aligned to; 0 without it
	std::atomic<uint32_t> hostFailed{0}, hostMade{0}; // imports the driver refused, and made
	// a device without descriptor indexing: the slots above are places in tables here, and a pipeline's textures and
	// samplers are descriptors of its own layout (air2spv KernelInfo::bindings), pushed for each draw and dispatch
	bool fixedBindings = false;
	uint32_t maxPush = 0;
	struct Slot { VkImageView view; VkSampler sampler; VkBufferView texels; VkImageLayout layout; };
	std::vector<Slot> slotTable[5];
	VkPipelineLayout layoutFor(const std::vector<air2spv::Binding> &vs, const std::vector<air2spv::Binding> &fs); // `layout` unless fixedBindings; 0: too many
	std::mutex layoutLock;
	std::map<std::string, VkPipelineLayout> layouts; // by the descriptor types in order; kept for the device's life
	struct StageBindings { const std::vector<air2spv::Binding> *bindings; const ana_args *args; const std::vector<uint32_t> *constSamplers;
	                       const uint64_t *handles = nullptr; }; // handles: of the bindings that come out of argument buffers, by their place in bindings
	void pushBindings(VkCommandBuffer cb, VkPipelineBindPoint point, VkPipelineLayout l, const StageBindings *stages, int count);
	VkDescriptorSetLayout fetchLayout = VK_NULL_HANDLE;
	VkDescriptorPool fetchPool = VK_NULL_HANDLE;
	std::mutex fetchLock;
	VkDescriptorSet takeFetchSet(); // VK_NULL_HANDLE when none left
	void giveFetchSet(VkDescriptorSet s);
	// VkSamplers by create info, shared by every sampler state that needs the same one (Vulkan devices may allow as
	// few as 4000); kept for the device's life
	VkSampler sampler(const VkSamplerCreateInfo &ci);
	std::mutex samplerLock;
	std::map<std::vector<uint8_t>, VkSampler> samplers;
	uint32_t maxSampled = 0, maxStorage = 0, maxSamplers = 0;
	// texture buffers: binding 3 uniform texel buffers, 4 storage texel buffers (kinds 3 and 4; 0 = none)
	static constexpr uint32_t kMaxTexelBuffers = 4096;
	uint32_t maxTexel = 0;
	void writeTexelSlot(int kind, uint32_t slot, VkBufferView view);
	VkDescriptorSetLayout setLayout = VK_NULL_HANDLE;
	VkDescriptorSet descSet = VK_NULL_HANDLE;
	void reserveSamplers();
	uint32_t takeSlot(int kind, uint32_t count = 1); // kind 0 sampled, 1 storage, 2 sampler, 3/4 texel buffers; UINT32_MAX when full
	void giveSlot(int kind, uint32_t slot, uint32_t count = 1);
	// sampler groups kept for constexpr samplers, placed by their contents (render.mm): the first ones after group 0
	uint32_t fixedSamplerGroups = 0;
	void writeSlot(int kind, uint32_t slot, VkImageView view, VkSampler sampler, VkImageLayout layout = VK_IMAGE_LAYOUT_GENERAL);
	VkPipelineCache pipelineCache = VK_NULL_HANDLE;
	std::string driverPath;
	AnaDriverId driverId{};    // the driver's file and build, for the shared file of compiled pipelines (shared.mm)
	bool cacheControl = false; // the driver can be told not to compile
	// Pipelines are compiled on threads of their own, the caller waits. On Venus a thread that also records or submits
	// creates pipelines asynchronously on the ring its submits go through, so one long host compile (8-10 s for
	// CoreAnimation's generic shader) held up every later submit; a thread that only compiles gets a ring of its own.
	// name is for the log: compiles over 100 ms are reported.
	VkResult compile(const std::function<VkResult()> &create, const char *name); // through anaMakePipeline (shared.h)
	// Nobody waits longer than the plist's CompileSeconds (120): the answer is VK_TIMEOUT then, the compile goes on, and
	// late gets the pipeline when it is there. So create and late must own what they use. A pipeline that the driver's
	// compiler refuses is remembered by its key (pipelineKey) and not tried again: in this process, and for the next ones
	// if the driver said VK_ERROR_UNKNOWN (which is not for want of memory); a new driver has a new list.
	using CompileFn = std::function<VkResult(VkPipeline *)>;
	VkResult compileLimited(CompileFn create, const std::string &name, const std::string &key, VkPipeline *out, std::function<void(VkPipeline)> late);
	static std::string pipelineKey(std::initializer_list<std::pair<const void *, size_t>> parts); // SHA-256
	void loadPipelineCache(); // the process's compiled pipelines from the last run (per-user cache folder)
	void savePipelineCache();
	uint64_t warmed = 0;          // the list of pipelines (warm.mm) that is in the cache already
	void compileHere(bool on);    // this thread compiles by itself from now on, behind nobody and holding nobody up
	std::atomic<uint32_t> compiling{0};
	int memShared = -1, memReadback = -1, memPrivate = -1;
	std::string driverName;

	bool alloc(uint64_t size, bool host, AnaAlloc &out, std::string *why = nullptr, bool staging = false);
	bool allocReadback(uint64_t size, AnaAlloc &out, std::string *why = nullptr, bool staging = false);
	bool allocWithType(uint64_t size, bool host, int preferredType, AnaAlloc &out, std::string *why = nullptr, bool staging = false);
	// VMware's card has its own copy of all memory a shader could look at, compared and sent at every submit; from and
	// to a buffer that is only copied the driver takes the bytes itself
	bool wantsStaging = false;
	bool importHost(void *p, uint64_t size, AnaAlloc &out); // a buffer that is the program's own memory
	// n bytes out of mapped memory that the GPU wrote. In a virtual machine that memory can be write-combined, where
	// ordinary loads take 40 ms for a 1080p picture and streaming ones 3; from cached memory both take the same
	static void readMapped(void *to, const void *from, size_t n);
	// small buffers share 8 MiB blocks of device memory (one vkAllocateMemory + one map per block instead of per
	// buffer: on Venus each is a host round trip, host-visible ones a blob as well; spec 04 B5). Each buffer keeps
	// its own VkBuffer bound at its offset, so its device address and offset-0 uses are unchanged.
	static constexpr uint64_t kBlock = 8ull << 20, kSubMax = 256 * 1024;
	std::mutex blockLock;
	std::vector<AnaBlock *> blocks[VK_MAX_MEMORY_TYPES];
	bool subAlloc(uint32_t type, const VkMemoryRequirements &req, bool host, AnaAlloc &out);
	void subFree(AnaAlloc &a);
	uint64_t blockCount = 0; // under blockLock (tests, logs)
	// command buffers' upload blocks (argument blocks, setBytes): kUploadBlock host-visible bytes, recycled, because
	// an allocation per command buffer costs several driver round trips on Venus
	static constexpr uint64_t kUploadBlock = 64 * 1024;
	bool takeUpload(AnaAlloc &out);
	void giveUpload(AnaAlloc &a);
	std::mutex uploadLock;
	std::vector<AnaAlloc> uploadPool;
	// host memory of buffers over client memory (newBufferWithBytesNoCopy): WindowServer makes one or two per command
	// buffer while a window scrolls, and on Venus a new host-visible allocation made, mapped and freed each time took
	// ~10 ms. Kept by size in 1 MiB steps, up to kRecycleMax bytes (plist Recycle = false: the old way)
	static constexpr uint64_t kRecycleStep = 1ull << 20, kRecycleMax = 128ull << 20;
	bool takeRecycled(uint64_t n, AnaAlloc &out, bool staging = false);
	void giveRecycled(AnaAlloc &a);
	bool dropRecycled(uint64_t before); // frees them all if none was used since (CLOCK_UPTIME_RAW ns); false: none left
	uint64_t recUsedAt = 0;             // under uploadLock
	std::vector<AnaAlloc> recPool; // under uploadLock
	uint64_t recPooled = 0;
	std::atomic<uint32_t> recMade{0}, recReused{0}; // logs
	VkDeviceAddress subAddress(const AnaAlloc &a, const VkBufferDeviceAddressInfo &da);
	void free(AnaAlloc &a);
	// a zeroed, never written 64 KiB buffer: the address of unbound buffer slots, so that no access through them
	// reaches address 0 even when a driver runs a load the bounds check skips (lavapipe did, RT-1-20)
	uint64_t zeroAddr();
	std::once_flag zeroOnce;
	AnaAlloc zeroPage;
	std::atomic<uint64_t> allocated{0};
	std::atomic<uint64_t> heapUsed[VK_MAX_MEMORY_HEAPS] = {};

	// submissions: every one signals the next value of the device timeline; completion = value reached
	uint64_t submit(VkCommandBuffer cb); // 0 on failure (device lost)
	bool wait(uint64_t value, uint64_t timeoutNs = UINT64_MAX);
	uint64_t lastSubmitted()
	{
		std::lock_guard<std::mutex> g(submitLock);
		return timelineNext;
	}
	uint64_t completed();
	// waits for a submission: Done; CutOff: the driver ended it before it was through; Lost: it never ran, or the device is gone;
	// Stuck: the whole timeline made no progress for limitNs. Work still moving, even other queues' ahead of it, is never Stuck.
	enum class Waited { Done, CutOff, Lost, Stuck };
	Waited waitProgress(uint64_t value, uint64_t limitNs);
	// debug: hold the timeline up for a while before the next submission (a submission that waits for a CPU signal
	// `seconds` later), as a very slow command buffer would, without occupying the GPU
	void testStall(double seconds);
	std::mutex submitLock;
	std::atomic<bool> lost{false};
	uint32_t (*dropped)(void) = nullptr; // how many commands our VMware driver left out for want of the card's memory
	std::atomic<uint32_t> droppedSeen{0};
	int (*jobStatus)(VkDevice, VkSemaphore, uint64_t, uint64_t) = nullptr; // drivers.h; without it a lost device spoils all that isn't handled yet
	int askJob(uint64_t value, uint64_t timeoutNs);
	void testCut(uint64_t value, int status); // test hook: the driver says this of that submission
	std::mutex cutLock;
	std::map<uint64_t, int> cuts;
	std::atomic<bool> cutting{false};
	bool judges() const { return jobStatus || cutting; } // can say of each submission how it ended
	uint64_t watchdogNs = 0; // a command buffer segment not done by then ends with Timeout (R4.14.3)

	// command buffers come from pools that are recycled whole after their work completed
	VkCommandPool takePool();
	void givePool(VkCommandPool p, bool spoilt = false); // spoilt: destroyed, not used again
	VkCommandBuffer commandBuffer(VkCommandPool p); // the pool's next one, not begun
	// runs `rec` in a command buffer and waits for it (zeroing Private memory, small copies)
	bool immediate(const std::function<void(VkCommandBuffer)> &rec);
	// the same without the wait: for work whose outcome only later submissions need (one queue, in order, each begins with
	// a barrier). keep lives until the GPU is through
	bool later(const std::function<void(VkCommandBuffer)> &rec, std::shared_ptr<void> keep);
	void collectLater();                       // gives back what later() held and the GPU has finished
	struct Later { uint64_t value; VkCommandPool pool; std::shared_ptr<void> keep; };
	std::vector<Later> laters;
	std::mutex laterLock;

private:
	bool init(std::string &why);
	VkSemaphore timeline = VK_NULL_HANDLE;
	uint64_t timelineNext = 0;
	std::mutex poolLock;
	std::vector<VkCommandPool> pools;
	struct PoolBuffers { std::vector<VkCommandBuffer> all; size_t used = 0; };
	std::map<VkCommandPool, PoolBuffers> poolBuffers;
	std::mutex slotLock;
	std::vector<uint32_t> slotFree[5];
	std::map<uint32_t, std::vector<uint32_t>> slotRuns; // storage slots given back in runs, by length
	uint32_t slotNext[5] = {0, 0, 0, 0, 0};
};

void anaSweepLater(); // texture.mm: a second later, what is kept for reuse and was not used goes
void anaLog(const char *fmt, ...) __attribute__((format(printf, 1, 2)));
