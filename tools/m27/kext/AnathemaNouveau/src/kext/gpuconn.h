// gpuconn.h: one connection of the GPU user client (AnathemaGPU.h, docs/GPU-INTERFACE.md), without IOKit.
//
// The user client's logic lives here so that the host tests run it on Linux: argument checks, handle tables,
// lifetime rules, sync objects (gpusync), buffer-object export tokens, the IOSurface import cache, VM_BIND
// bookkeeping, EXEC and the completion thread, over the nvkm side (glue/anv_gpu.h). Most of it is NVClean's
// gpuclient.cpp (destinal agent/nvclean-accel 33bf77d), see gpuconn.cpp. gpuclient.cpp wraps one AGPUConn in an
// IOUserClient and supplies the few OS calls below on IOKit; tests/host supplies them on libc.
//
// It needs only IOLib-level calls (IOLock, IOMalloc, IOSleep), which the host tests provide too (tests/host/iokit).
// SPDX-License-Identifier: MIT
#ifndef ANV_GPUCONN_H
#define ANV_GPUCONN_H
#include <stdint.h>
#include <IOKit/IOReturn.h>
#include <IOKit/IOLocks.h>
#include "../../glue/anv_gpu.h"

// SURFACE_WRITE_FENCE (AnathemaGPU 1.1): how long the display waits for a frame's write fences, from show (fb.cpp), as
// GETPARAM SURFACE_FENCE_BUDGET_NS answers it. Three refresh periods at 60 Hz, well inside the accelerator family's
// 300 ms transaction watchdog (gpu-cleanroom spec 15 2.3). The penalty is the registry's (surffence.h kSfrPenaltyNs).
static const uint64_t kSurfaceFenceBudgetNs = 50000000ULL;

// ---- what the OS supplies ------------------------------------------------------------------------------------------
// Wired system memory: the kext's IOMemoryDescriptor (its own buffer, a user range, an IOSurface's), the tests'
// arena pages. Released from any thread, possibly after the connection that made it is gone (exported BOs).
struct agpu_os_mem;
extern "C" {
// Copy len bytes from the calling task's address uaddr. 0 on success.
int agpu_os_copyin(void *task, uint64_t uaddr, void *dst, uint64_t len);
// Zeroed wired memory for a system-memory BO, mappable into a task; the physical address of each 4 KiB page into
// pages[size / 4096]. nullptr: no memory.
agpu_os_mem *agpu_os_sysmem_alloc(uint64_t size, uint64_t *pages);
// Wire [addr, addr + size) of task (page-aligned) and list its pages.
IOReturn agpu_os_user_wire(void *task, uint64_t addr, uint64_t size, agpu_os_mem **out, uint64_t *pages);
// IOSurface by ID: check the plane is linear and uncompressed and give its trace ID (surface IDs are recycled, the
// trace ID tells a new surface from an old one) and its size. kIOReturnUnsupported when this build cannot look
// surfaces up, kIOReturnNotFound for an unknown ID, kIOReturnBadArgument for a refused plane.
IOReturn agpu_os_surface_lookup(void *task, uint32_t id, uint32_t plane, uint64_t *trace, uint64_t *size);
// Wire the surface's memory descriptor and list its pages (*pages allocated with IONew(uint64_t, *npages)).
IOReturn agpu_os_surface_wire(void *task, uint32_t id, uint32_t plane, agpu_os_mem **out, uint64_t **pages,
                              uint64_t *npages);
bool agpu_os_has_iosurface(void);
void agpu_os_mem_release(agpu_os_mem *m);
}

// ---- kernel-owned channels ------------------------------------------------------------------------------------------
// A channel the kernel itself drives (the display's copy channel, flipcopy.cpp), completed by the same thread as the
// user client's channels: nvkm's non-stall interrupt wakes it, so waits sleep instead of polling. The caller owns the
// nvkm channel and pushes into it only through agpu_kchan_push (pushes are ordered per channel).
struct AGPUKChan;
// nullptr: no memory, or the completion thread could not start
AGPUKChan *agpu_kchan_open(anv_device *dev, anv_gpu_chan *nv);
// One GPFIFO entry per push plus the completion release; *seq: the completion value to wait for.
// kIOReturnNoDevice: the channel is dead (nvkm recovered it); kIOReturnBusy: no room in the ring.
IOReturn agpu_kchan_push(AGPUKChan *k, const agpu_exec_push *p, uint32_t n, uint64_t *seq);
// kIOReturnSuccess (seq completed), kIOReturnTimeout, kIOReturnNoDevice (the channel died before completing it)
IOReturn agpu_kchan_wait(AGPUKChan *k, uint64_t seq, uint64_t timeout_ns);
bool agpu_kchan_done(AGPUKChan *k, uint64_t seq);       // completed, or the channel is dead (nothing runs any more)
bool agpu_kchan_lost(AGPUKChan *k);
// Work still out gets up to timeout_ns to finish (the channel's nvkm object is the caller's to free after this).
void agpu_kchan_close(AGPUKChan *k, uint64_t timeout_ns);

// The arguments of one IOConnectCallMethod, as IOExternalMethodArguments carries them.
struct AGPUArgs {
    const uint64_t *scalarInput;
    uint32_t scalarInputCount;
    const void *structureInput;
    uint32_t structureInputSize;
    uint64_t *scalarOutput;
    uint32_t scalarOutputCount;
    void *structureOutput;
    uint32_t structureOutputSize;
    bool descriptors;               // a structure came as a memory descriptor (refused: every structure is small)
};

struct Chan;
struct Bo;
struct BoMem;
struct Surf;
struct GSync;
struct agpu_sync;
struct Bind;
template <typename T> struct Table {
    T **v = nullptr;
    uint32_t cap = 0;
    T *get(uint64_t h) const { return h && h <= cap ? v[h - 1] : nullptr; }
    uint32_t put(T *p);
    T *take(uint64_t h) { T *p = get(h); if (p) v[h - 1] = nullptr; return p; }
    void destroy();
};

class AGPUConn {
public:
    // dev: the device (anv_gpu_ready); task: the caller's task (agpu_os_*). nullptr: no device or no memory.
    static AGPUConn *create(anv_device *dev, void *task, IOReturn *rc);
    // Ends the connection: calls in it finish (waits return kIOReturnNotAttached), channels idle (bounded) or are
    // killed, everything it has is freed; later calls return kIOReturnNotAttached. The object itself stays.
    void close() { teardown(); }
    // close, and free the object.
    void destroy();
    IOReturn dispatch(uint32_t selector, AGPUArgs *a);
    // IOConnectMapMemory64(type): system memory (*sys, to map cached) or a BAR1 range (to map write-combined).
    IOReturn memoryForType(uint32_t type, agpu_os_mem **sys, uint64_t *bar1Phys, uint64_t *bar1Size);
    static uint64_t features(anv_device *dev);
    // for the tests: the nvkm side of a handle
    anv_gpu_conn *nvConn() const { return conn; }
    anv_gpu_chan *nvChan(uint32_t h);
    anv_gpu_bo *nvBo(uint32_t h);

private:
    anv_device *dev;
    void *task;
    IOLock *lock;
    anv_gpu_conn *conn;
    bool vmReady;
    Table<GSync> syncs;
    Table<Bo> bos;
    Table<Chan> chans;
    Bind *binds;
    uint32_t nbinds, bindCap;
    Surf *surfs;                    // the IOSurface import cache (per connection)
    mk_timer *surfTimer;
    uint32_t active;
    volatile bool closing;
    uint64_t sfrOwner;              // this connection in the surface fence registry (surffence.h)

    IOReturn run(uint32_t sel, AGPUArgs *a);
    IOReturn getParam(uint64_t p, uint64_t *v);
    IOReturn syncWait(const agpu_sync_wait *w, const agpu_sync_point *p, uint64_t *first);
    IOReturn syncTransfer(const agpu_sync_transfer *t);
    IOReturn syncExport(uint64_t h, agpu_token *out);
    IOReturn syncImport(const agpu_token *t, uint64_t *h);
    IOReturn vmInit(const agpu_vm_init *a);
    IOReturn boNew(agpu_bo_new *a);
    IOReturn boInfo(uint64_t h, agpu_bo_info *out);
    IOReturn boClose(uint64_t h);
    IOReturn boExport(uint64_t h, agpu_token *out);
    IOReturn boImport(const agpu_token *t, agpu_bo_info *out);
    IOReturn boFromUser(const agpu_bo_from_user *u, agpu_bo_info *out);
    IOReturn boFromSurface(const agpu_bo_from_iosurface *s, agpu_bo_info *out);
    IOReturn boAdd(BoMem *m, agpu_bo_info *out, uint32_t *handle = nullptr);
    void boRelease(Bo *b);
    IOReturn vmBind(const agpu_vm_bind *a);
    IOReturn bindOne(const agpu_vm_bind_op *op);
    IOReturn unmapRange(uint64_t va, uint64_t size);
    IOReturn chanAlloc(agpu_channel_alloc *a);
    IOReturn chanFree(uint64_t h);
    void chanDestroy(Chan *c);
    IOReturn exec(const agpu_exec *e);
    IOReturn surfaceWriteFence(const agpu_surface_write_fence *f, uint32_t n);
    bool getSyncs(uint64_t ptr, uint32_t n, agpu_sync *out, GSync **refs);
    void surfPut(Surf *s);
    void surfCollect(bool all);
    static void surfTimerFired(void *arg);
    void teardown();
};
#endif
