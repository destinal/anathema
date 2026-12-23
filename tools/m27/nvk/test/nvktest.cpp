// nvktest DRIVER.so: Vulkan work through NVK and its AnathemaGPU backend, on NVClean's client code and the model of RM and the GPU
// (tools/clientcheck). The model runs copies and semaphores; what else NVK sends is only taken in. SPDX-License-Identifier: MIT
#define main clientcheck_main
#define IOConnectCallMethod model_IOConnectCallMethod
#include "clientcheck.cpp"
#undef IOConnectCallMethod
#undef main
#undef CHECK
#include <dlfcn.h>
#include <map>
#include <vulkan/vulkan_core.h>
// Every memory object and every mapping the driver asks for. A mapping has to stay inside the size its memory was asked for with
// (NVClean may give more), and may not share a page with another one: RM takes whole 2 MiB pages for a range of 2 MiB and more.
static std::map<uint32_t, uint64_t> boSize_; struct Mapped { uint64_t end; uint32_t bo; }; static std::map<uint64_t, Mapped> maps_;
static int nMaps_, beyond_, shared_; static uint64_t mostBeyond_;
static void seen(uint32_t sel, const void *si, size_t sil, const void *so)
{
    if (sel == AGPU_BO_NEW && so) { boSize_[((const agpu_bo_new *)so)->info.handle] = ((const agpu_bo_new *)si)->info.size; return; }
    if (sel != AGPU_VM_BIND || sil != sizeof(agpu_vm_bind)) return;
    const agpu_vm_bind *b = (const agpu_vm_bind *)si; const agpu_vm_bind_op *o = (const agpu_vm_bind_op *)(uintptr_t)b->op_ptr;
    for (uint32_t i = 0; i < b->op_count; i++, o++) {
        for (auto m = maps_.begin(); m != maps_.end();) if (m->first >= o->addr && m->first < o->addr + o->range) m = maps_.erase(m); else ++m;
        if (o->op != AGPU_VM_BIND_OP_MAP || !o->handle) continue;
        uint64_t n = boSize_[o->handle], end = o->bo_offset + o->range, g = o->range >= 2 << 20 ? 2 << 20 : 4096, lo = o->addr & ~(g - 1), hi = (o->addr + o->range + g - 1) & ~(g - 1);
        nMaps_++; if (end > n) { beyond_++; if (end - n > mostBeyond_) mostBeyond_ = end - n; }
        for (auto &m : maps_) if (m.first < hi && m.second.end > lo) shared_++;
        maps_[o->addr] = { hi, o->handle };
    }
}
extern "C" {
extern int model_lenient, model_ignored;
static int next_;
// The model runs NVK's copies only from a transfer queue (elsewhere NVK copies with compute shaders). NVClean has none yet, and by
// default the model says so too. With MODEL_COPY_QUEUE set (main does that: it checks copied data) there is one, with its channel on the graphics runlist, which has a copy engine, too.
int IOConnectCallMethod(unsigned c, uint32_t sel, const uint64_t *in, uint32_t nin, const void *si, size_t sil, uint64_t *out, uint32_t *nout, void *so, size_t *sol)
{
    struct agpu_channel_alloc a;
    if (sel == AGPU_CHANNEL_ALLOC && sil == sizeof a) {
        memcpy(&a, si, sizeof a);
        if (a.tt_ctxdma_handle == AGPU_ENGINE_RUNLIST_CE) { a.tt_ctxdma_handle = AGPU_ENGINE_RUNLIST_GR; si = &a; }
    }
    int r = model_IOConnectCallMethod(c, sel, in, nin, si, sil, out, nout, so, sol);
    if (!r) seen(sel, si, sil, so);
    if (!r && sel == AGPU_GETPARAM && in[0] == AGPU_PARAM_FEATURES && getenv("MODEL_COPY_QUEUE")) *out |= AGPU_FEATURE_COPY_QUEUE;
    return r;
}
int IOServiceGetMatchingServices(unsigned, void *, unsigned *it) { next_ = 1; *it = 9; return 0; }
unsigned IOIteratorNext(unsigned) { return next_-- > 0 ? 5 : 0; }
int IORegistryEntryGetRegistryEntryID(unsigned, uint64_t *id) { *id = 0x100000abc; return 0; }
void *IORegistryEntryIDMatching(uint64_t id) { return (void *)(id == 0x100000abc ? "NVCleanGPU" : "none"); }
}
static int bad_;
#define T(c, ...) do { bool ok_ = (c); printf("%s ", ok_ ? "ok  " : "FAIL"); printf(__VA_ARGS__); puts(""); if (!ok_) bad_++; } while (0)
#define MUST(c, ...) do { VkResult r_ = (c); T(!r_, __VA_ARGS__); if (r_) { printf("     result %d\n", r_); fflush(stdout); _exit(1); } } while (0)
static PFN_vkVoidFunction (*gipa)(VkInstance, const char *);
static VkInstance inst; static VkDevice dev; static VkPhysicalDevice pd; static VkQueue queue;
static PFN_vkGetDeviceProcAddr gdpa;
#define F(n) static auto n = (PFN_##n)(dev ? gdpa(dev, #n) : gipa(inst, #n))
static VkPhysicalDeviceMemoryProperties mp;
struct Buf { VkBuffer b; VkDeviceMemory m; uint32_t *cpu; };
static uint32_t typeFor(uint32_t bits, uint32_t want, uint32_t not_)
{
    for (uint32_t i = 0; i < mp.memoryTypeCount; i++) if (bits >> i & 1 && (mp.memoryTypes[i].propertyFlags & want) == want && !(mp.memoryTypes[i].propertyFlags & not_)) return i;
    return ~0u;
}
static const VkDeviceSize LEN = 256 * 1024, SKIP = 64 * 1024;
static VkDeviceMemory memory(uint32_t bits, VkDeviceSize n, bool cpu)
{
    F(vkAllocateMemory); VkDeviceMemory m;
    VkMemoryAllocateInfo ai = { VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, 0, n, typeFor(bits, cpu ? VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT : VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT, cpu ? 0 : VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT) };
    MUST(vkAllocateMemory(dev, &ai, 0, &m), "memory, %s, type %u", cpu ? "CPU" : "video", ai.memoryTypeIndex);
    return m;
}
static Buf buffer(bool cpu)
{
    F(vkCreateBuffer); F(vkGetBufferMemoryRequirements); F(vkBindBufferMemory); F(vkMapMemory);
    Buf b = {}; VkMemoryRequirements rq;
    VkBufferCreateInfo ci = { VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO, 0, 0, LEN, VK_BUFFER_USAGE_TRANSFER_SRC_BIT | VK_BUFFER_USAGE_TRANSFER_DST_BIT };
    MUST(vkCreateBuffer(dev, &ci, 0, &b.b), "buffer"); vkGetBufferMemoryRequirements(dev, b.b, &rq);
    b.m = memory(rq.memoryTypeBits, rq.size + SKIP, cpu);
    MUST(vkBindBufferMemory(dev, b.b, b.m, SKIP), "bind at 64 KiB");
    if (cpu) { void *p; MUST(vkMapMemory(dev, b.m, SKIP, LEN, 0, &p), "map"); b.cpu = (uint32_t *)p; }
    return b;
}
static VkCommandPool pool;
static VkCommandBuffer copies(const VkBuffer *chain, int n, VkDeviceSize from = 0, VkDeviceSize to = 0, VkDeviceSize len = LEN)
{
    F(vkAllocateCommandBuffers); F(vkBeginCommandBuffer); F(vkEndCommandBuffer); F(vkCmdCopyBuffer); F(vkCmdPipelineBarrier);
    VkCommandBuffer c;
    VkCommandBufferAllocateInfo ai = { VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO, 0, pool, VK_COMMAND_BUFFER_LEVEL_PRIMARY, 1 };
    VkCommandBufferBeginInfo bi = { VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO, 0, VK_COMMAND_BUFFER_USAGE_SIMULTANEOUS_USE_BIT };
    VkMemoryBarrier mb = { VK_STRUCTURE_TYPE_MEMORY_BARRIER, 0, VK_ACCESS_TRANSFER_WRITE_BIT, VK_ACCESS_TRANSFER_READ_BIT };
    VkBufferCopy r = { from, to, len };
    if (vkAllocateCommandBuffers(dev, &ai, &c) || vkBeginCommandBuffer(c, &bi)) _exit(1);
    for (int i = 0; i + 1 < n; i++) {
        vkCmdCopyBuffer(c, chain[i], chain[i + 1], 1, &r);
        vkCmdPipelineBarrier(c, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_PIPELINE_STAGE_TRANSFER_BIT, 0, 1, &mb, 0, 0, 0, 0);
    }
    MUST(vkEndCommandBuffer(c), "command buffer, %d copies", n - 1);
    return c;
}
static uint32_t wrong(const Buf &b, uint32_t seed, VkDeviceSize n = LEN) { uint32_t w = 0; for (uint32_t i = 0; i < n / 4; i++) w += b.cpu[i] != i * 2654435761u + seed; return w; }
static void fill(const Buf &b, uint32_t seed) { for (uint32_t i = 0; i < LEN / 4; i++) b.cpu[i] = i * 2654435761u + seed; }
static VkSemaphore sem(bool timeline)
{
    F(vkCreateSemaphore); VkSemaphore s;
    VkSemaphoreTypeCreateInfo t = { VK_STRUCTURE_TYPE_SEMAPHORE_TYPE_CREATE_INFO, 0, VK_SEMAPHORE_TYPE_TIMELINE, 0 };
    VkSemaphoreCreateInfo ci = { VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO, timeline ? &t : nullptr };
    if (vkCreateSemaphore(dev, &ci, 0, &s)) _exit(1);
    return s;
}
static VkResult submit(VkCommandBuffer c, VkSemaphore w, uint64_t wv, VkSemaphore s, uint64_t sv, VkFence f)
{
    F(vkQueueSubmit);
    VkPipelineStageFlags st = VK_PIPELINE_STAGE_ALL_COMMANDS_BIT;
    VkTimelineSemaphoreSubmitInfo t = { VK_STRUCTURE_TYPE_TIMELINE_SEMAPHORE_SUBMIT_INFO, 0, w ? 1u : 0, &wv, s ? 1u : 0, &sv };
    VkSubmitInfo si = { VK_STRUCTURE_TYPE_SUBMIT_INFO, &t, w ? 1u : 0, &w, &st, c ? 1u : 0, &c, s ? 1u : 0, &s };
    return vkQueueSubmit(queue, 1, &si, f);
}
// Images whose size is no multiple of 2 MiB: each in memory of exactly the size it asks for, alone, as a dedicated one, and two in one memory.
static void images()
{
    F(vkCreateImage); F(vkGetImageMemoryRequirements); F(vkBindImageMemory); F(vkAllocateMemory); F(vkDestroyImage); F(vkFreeMemory);
    static const struct { uint32_t w, h, mips; VkFormat f; const char *n; } s[] = {
        { 1920, 1080, 1, VK_FORMAT_B8G8R8A8_UNORM, "bgra8" }, { 2560, 1440, 1, VK_FORMAT_B8G8R8A8_UNORM, "bgra8" }, { 3840, 2160, 1, VK_FORMAT_B8G8R8A8_UNORM, "bgra8" },
        { 1200, 800, 1, VK_FORMAT_B8G8R8A8_UNORM, "bgra8" }, { 1024, 1024, 1, VK_FORMAT_B8G8R8A8_UNORM, "bgra8" }, { 1366, 768, 1, VK_FORMAT_B8G8R8A8_UNORM, "bgra8" },
        { 2560, 1440, 12, VK_FORMAT_B8G8R8A8_UNORM, "bgra8" }, { 3840, 2160, 1, VK_FORMAT_R16G16B16A16_SFLOAT, "rgba16f" }, { 2560, 1440, 1, VK_FORMAT_D32_SFLOAT, "d32" },
        { 1001, 777, 1, VK_FORMAT_R32G32B32A32_SFLOAT, "rgba32f" }, { 640, 480, 1, VK_FORMAT_B8G8R8A8_UNORM, "bgra8" },
        // with stencil, on cards with a PTE kind for it: a third plane (nvk_image's stencil_copy_temp), bound on its own
        { 1001, 777, 1, VK_FORMAT_D32_SFLOAT_S8_UINT, "d32s8" }, { 256, 256, 1, VK_FORMAT_D32_SFLOAT_S8_UINT, "d32s8" }, { 2560, 1440, 1, VK_FORMAT_D32_SFLOAT_S8_UINT, "d32s8" } };
    for (auto &x : s) {
        bool z = x.f == VK_FORMAT_D32_SFLOAT || x.f == VK_FORMAT_D32_SFLOAT_S8_UINT; VkImage i[4]; VkDeviceMemory m[3]; VkMemoryRequirements q; VkResult r = VK_SUCCESS; int n0 = nMaps_, b0 = beyond_, s0 = shared_; mostBeyond_ = 0;
        VkImageCreateInfo ci = { VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO, 0, 0, VK_IMAGE_TYPE_2D, x.f, { x.w, x.h, 1 }, x.mips, 1, VK_SAMPLE_COUNT_1_BIT, VK_IMAGE_TILING_OPTIMAL,
            VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT | (VkImageUsageFlags)(z ? VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT : VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT) };
        for (VkImage &k : i) if (!r) r = vkCreateImage(dev, &ci, 0, &k);
        if (r) { T(0, "image %ux%u %s: result %d", x.w, x.h, x.n, r); continue; }
        vkGetImageMemoryRequirements(dev, i[0], &q); VkDeviceSize second = (q.size + q.alignment - 1) & ~(q.alignment - 1);
        VkMemoryDedicatedAllocateInfo de = { VK_STRUCTURE_TYPE_MEMORY_DEDICATED_ALLOCATE_INFO, 0, i[1] };
        VkMemoryAllocateInfo ai = { VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, 0, q.size, typeFor(q.memoryTypeBits, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT, VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT) };
        r = vkAllocateMemory(dev, &ai, 0, &m[0]); ai.pNext = &de; if (!r) r = vkAllocateMemory(dev, &ai, 0, &m[1]); ai.pNext = 0; ai.allocationSize = second + q.size; if (!r) r = vkAllocateMemory(dev, &ai, 0, &m[2]);
        if (!r) r = vkBindImageMemory(dev, i[0], m[0], 0); if (!r) r = vkBindImageMemory(dev, i[1], m[1], 0); if (!r) r = vkBindImageMemory(dev, i[2], m[2], 0); if (!r) r = vkBindImageMemory(dev, i[3], m[2], second);
        T(!r && beyond_ == b0 && shared_ == s0 && nMaps_ > n0, "image %ux%u %s, %u levels, %llu KiB: result %d, %d mappings, %d beyond the memory (by %llu KiB at most), %d on another's page", x.w, x.h, x.n, x.mips,
          (unsigned long long)q.size / 1024, r, nMaps_ - n0, beyond_ - b0, (unsigned long long)mostBeyond_ / 1024, shared_ - s0);
        for (VkImage k : i) vkDestroyImage(dev, k, 0); for (VkDeviceMemory k : m) vkFreeMemory(dev, k, 0);
    }
}
static void vulkan(const char *path)
{
    void *h = dlopen(path, RTLD_NOW | RTLD_LOCAL);
    if (!h) { printf("FAIL dlopen %s\n", dlerror()); _exit(1); }
    gipa = (decltype(gipa))dlsym(h, "vk_icdGetInstanceProcAddr");
    { PFN_vkCreateInstance ci = (PFN_vkCreateInstance)gipa(0, "vkCreateInstance");
      VkApplicationInfo app = { VK_STRUCTURE_TYPE_APPLICATION_INFO, 0, "nvktest", 1, 0, 0, VK_API_VERSION_1_3 };
      VkInstanceCreateInfo ii = { VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO, 0, 0, &app };
      MUST(ci(&ii, 0, &inst), "instance"); }
    F(vkEnumeratePhysicalDevices); F(vkGetPhysicalDeviceProperties); F(vkGetPhysicalDeviceMemoryProperties); F(vkGetPhysicalDeviceFeatures); F(vkCreateDevice); F(vkGetPhysicalDeviceQueueFamilyProperties);
    gdpa = (PFN_vkGetDeviceProcAddr)gipa(inst, "vkGetDeviceProcAddr");
    uint32_t n = 1; VkPhysicalDeviceProperties p; VkPhysicalDeviceFeatures ft;
    MUST(vkEnumeratePhysicalDevices(inst, &n, &pd), "GPUs"); T(n == 1, "%u GPU", n); if (n != 1) _exit(1);
    vkGetPhysicalDeviceProperties(pd, &p); vkGetPhysicalDeviceMemoryProperties(pd, &mp); vkGetPhysicalDeviceFeatures(pd, &ft);
    printf("     %s, Vulkan %u.%u.%u, sparse %u\n", p.deviceName, VK_API_VERSION_MAJOR(p.apiVersion), VK_API_VERSION_MINOR(p.apiVersion), VK_API_VERSION_PATCH(p.apiVersion), ft.sparseBinding);
    uint32_t both = 0;
    for (uint32_t i = 0; i < mp.memoryTypeCount; i++) both += (mp.memoryTypes[i].propertyFlags & 3) == 3;
    T(!both && mp.memoryTypeCount, "%u memory types, none both video and mappable", mp.memoryTypeCount);
    VkQueueFamilyProperties qf[8]; n = 8; vkGetPhysicalDeviceQueueFamilyProperties(pd, &n, qf);
    uint32_t fam = 0; for (uint32_t i = 0; i < n; i++) if (!(qf[i].queueFlags & (VK_QUEUE_COMPUTE_BIT | VK_QUEUE_GRAPHICS_BIT))) fam = i;
    T(fam > 0, "%u queue families, transfers on %u", n, fam);
    float one = 1; VkDeviceQueueCreateInfo q[2] = { { VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO, 0, 0, 0, 1, &one }, { VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO, 0, 0, fam, 1, &one } };
    VkPhysicalDeviceTimelineSemaphoreFeatures tl = { VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_TIMELINE_SEMAPHORE_FEATURES, 0, 1 };
    VkPhysicalDeviceFeatures on = {}; on.sparseBinding = ft.sparseBinding; on.sparseResidencyBuffer = ft.sparseResidencyBuffer;
    bool sparse = ft.sparseBinding && qf[fam].queueFlags & VK_QUEUE_SPARSE_BINDING_BIT;
    VkDeviceCreateInfo di = { VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO, &tl, 0, 2, q, 0, 0, 0, 0, &on };
    MUST(vkCreateDevice(pd, &di, 0, &dev), "device");
    F(vkGetDeviceQueue); F(vkCreateCommandPool); F(vkCreateFence); F(vkWaitForFences); F(vkResetFences); F(vkQueueWaitIdle); F(vkSignalSemaphore); F(vkGetSemaphoreCounterValue);
    vkGetDeviceQueue(dev, fam, 0, &queue);
    VkCommandPoolCreateInfo pi = { VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO, 0, 0, fam }; MUST(vkCreateCommandPool(dev, &pi, 0, &pool), "command pool");
    VkFenceCreateInfo fi = { VK_STRUCTURE_TYPE_FENCE_CREATE_INFO }; VkFence f; MUST(vkCreateFence(dev, &fi, 0, &f), "fence");
    const uint64_t S = 5000000000ull;

    Buf a = buffer(true), v = buffer(false), b = buffer(true);
    VkBuffer chain[] = { a.b, v.b, b.b };
    VkCommandBuffer c = copies(chain, 3);
    fill(a, 1); memset(b.cpu, 0, LEN);
    MUST(submit(c, 0, 0, 0, 0, f), "submit"); MUST(vkWaitForFences(dev, 1, &f, 1, S), "fence signalled");
    T(!wrong(b, 1), "system to video to system memory: %u wrong words", wrong(b, 1));

    VkResult r = VK_SUCCESS; uint32_t w = 0;
    VkSemaphore s = sem(false);
    for (uint32_t i = 0; i < 100 && !r; i++) {     // the same binary semaphore and fence again and again
        fill(a, 100 + i); vkResetFences(dev, 1, &f);
        if (!(r = submit(c, 0, 0, s, 0, 0)) && !(r = submit(0, s, 0, 0, 0, f))) r = vkWaitForFences(dev, 1, &f, 1, S);
        w += wrong(b, 100 + i);
    }
    T(!r && !w, "100 rounds with one binary semaphore and one fence: result %d, %u wrong words", r, w);

    VkSemaphore t = sem(true); uint64_t val = 0;    // waits for a value that the CPU gives later
    fill(a, 7); memset(b.cpu, 0, LEN); vkResetFences(dev, 1, &f);
    r = submit(c, t, 5, t, 6, f); usleep(30000); vkGetSemaphoreCounterValue(dev, t, &val);
    T(!r && val == 0 && b.cpu[1] == 0, "timeline wait before its signal: result %d, value %llu", r, (unsigned long long)val);
    VkSemaphoreSignalInfo sg = { VK_STRUCTURE_TYPE_SEMAPHORE_SIGNAL_INFO, 0, t, 5 }; vkSignalSemaphore(dev, &sg);
    r = vkWaitForFences(dev, 1, &f, 1, S); vkGetSemaphoreCounterValue(dev, t, &val);
    T(!r && val == 6 && !wrong(b, 7), "then signalled: result %d, value %llu, %u wrong words", r, (unsigned long long)val, wrong(b, 7));

    if (sparse) {
        F(vkCreateBuffer); F(vkGetBufferMemoryRequirements); F(vkQueueBindSparse); F(vkFreeMemory); F(vkDestroyBuffer);
        VkBuffer sb; VkMemoryRequirements rq;
        VkBufferCreateInfo ci = { VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO, 0, VK_BUFFER_CREATE_SPARSE_BINDING_BIT | (ft.sparseResidencyBuffer ? VK_BUFFER_CREATE_SPARSE_RESIDENCY_BIT : 0u), LEN, VK_BUFFER_USAGE_TRANSFER_SRC_BIT | VK_BUFFER_USAGE_TRANSFER_DST_BIT };
        MUST(vkCreateBuffer(dev, &ci, 0, &sb), "sparse buffer"); vkGetBufferMemoryRequirements(dev, sb, &rq);
        VkDeviceMemory m[2] = { memory(rq.memoryTypeBits, rq.size, false), memory(rq.memoryTypeBits, rq.size, false) };
        VkBuffer up[] = { a.b, sb }, down[] = { sb, b.b };
        VkCommandBuffer cu = copies(up, 2), cd = copies(down, 2);
        auto bind = [&](VkDeviceMemory x) {
            VkSparseMemoryBind mb = { 0, rq.size, x, 0, 0 }; VkSparseBufferMemoryBindInfo bi = { sb, 1, &mb };
            VkBindSparseInfo si = { VK_STRUCTURE_TYPE_BIND_SPARSE_INFO }; si.bufferBindCount = 1; si.pBufferBinds = &bi;
            vkResetFences(dev, 1, &f); VkResult q = vkQueueBindSparse(queue, 1, &si, f); return q ? q : vkWaitForFences(dev, 1, &f, 1, S);
        };
        auto go = [&](VkCommandBuffer x) { vkResetFences(dev, 1, &f); VkResult q = submit(x, 0, 0, 0, 0, f); return q ? q : vkWaitForFences(dev, 1, &f, 1, S); };
        VkResult r1 = bind(m[0]); fill(a, 21); VkResult r2 = go(cu);
        VkResult r3 = bind(m[1]); fill(a, 22); VkResult r4 = go(cu);       // over the first binding, without an unbind
        VkResult r5 = go(cd); uint32_t w2 = wrong(b, 22);
        VkResult r6 = bind(m[0]), r7 = go(cd); uint32_t w1 = wrong(b, 21);
        T(!r1 && !r2 && !r3 && !r4 && !r5 && !r6 && !r7 && !w1 && !w2, "sparse buffer bound to one memory, the other, the first: results %d %d %d %d %d %d %d, %u %u wrong words", r1, r2, r3, r4, r5, r6, r7, w2, w1);
        if (ft.sparseResidencyBuffer) { VkResult r8 = bind(0), r9 = go(cd); uint32_t z = 0; for (uint32_t i = 0; i < LEN / 4; i++) z += b.cpu[i] != 0;
        T(!r8 && !r9 && !z, "unbound it reads 0: results %d %d, %u words not 0", r8, r9, z); }
        vkDestroyBuffer(dev, sb, 0); vkFreeMemory(dev, m[0], 0); vkFreeMemory(dev, m[1], 0);
    } else printf("skip sparse buffers\n");

    images();
    T(!beyond_ && !shared_, "all %d mappings inside their memory and on pages of their own", nMaps_);

    F(vkDestroyBuffer); F(vkFreeMemory); F(vkDestroySemaphore); F(vkDestroyFence); F(vkDestroyCommandPool); F(vkDestroyDevice);
    MUST(vkQueueWaitIdle(queue), "queue idle");
    for (Buf *x : { &a, &v, &b }) { vkDestroyBuffer(dev, x->b, 0); vkFreeMemory(dev, x->m, 0); }
    vkDestroySemaphore(dev, s, 0); vkDestroySemaphore(dev, t, 0); vkDestroyFence(dev, f, 0); vkDestroyCommandPool(dev, pool, 0); vkDestroyDevice(dev, 0);
    ((PFN_vkDestroyInstance)gipa(inst, "vkDestroyInstance"))(inst, 0);
    T(within(clean), "nothing left in the kernel client or RM");
}
extern "C" int nvkwork_main(int, char **);
#ifdef MODEL_SO       // as a library to preload into another Vulkan program (test/build-so.sh): the model is up before main
__attribute__((constructor)) static void attach(void) { model_lenient = 1; start(); }
#endif
extern "C" int model_dumps, model_refuse, nvkwork_nodata;
extern "C" void (*nvkwork_hook)(int);
int main(int argc, char **argv)
{
    if (argc < 3 || strcmp(argv[2], "work")) setenv("MODEL_COPY_QUEUE", "1", 0);    // the checks here look at copied data; nvkwork gets what a build offers
    // nvktest DRIVER.so work PART: the program for the card (work/nvkwork.c); its data checks fail here where shaders would have to run
    if (argc > 3 && !strcmp(argv[2], "work")) {
        verbose = getenv("V") != nullptr; alarm(120); model_lenient = 1; start();
        atexit([] { printf("model: %d failed checks, %d dead channels, clean at the end: %d\n", (int)fails, model_dumps, (int)within(clean)); fflush(stdout); });
        if (getenv("MODEL_FAIL")) model_fail_op = model_ops + atoi(getenv("MODEL_FAIL"));     // the n-th call into RM from here on fails
        nvkwork_hook = [](int on) { model_refuse = on ? 0x2c0 : 0; };      // the next dispatch is refused, and RM kills the channel
        nvkwork_nodata = getenv("NODATA") != nullptr;       // go on after data that only a shader could have made
        setenv("NVKWORK_PREFIX", "work", 1);
        argv[2] = argv[1]; argv[1] = argv[0];
        return nvkwork_main(argc - 1, argv + 1);
    }
    if (const char *f = getenv("FAMILY")) model_turing = !strcmp(f, "ampere") ? 2 : !strcmp(f, "turing");    // the card the model is (as clientcheck)
    verbose = getenv("V") != nullptr; alarm(120); setvbuf(stdout, 0, _IOLBF, 0);
    if (argc < 2) return 2;
    model_lenient = 1; start(); vulkan(argv[1]);
    printf("nvktest: %s, %d failed steps, %d failed checks, %d methods and launches the model only took in\n", bad_ || fails ? "FAILED" : "ok", bad_, (int)fails, model_ignored);
    return bad_ || fails ? 1 : 0;
}
