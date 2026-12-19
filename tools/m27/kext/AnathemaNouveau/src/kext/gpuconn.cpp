// gpuconn.cpp: one connection of the GPU user client (gpuconn.h), on the nvkm side's anv_gpu.h.
//
// Taken from NVClean's user client (destinal/anathema branch agent/nvclean-accel, commit 33bf77d,
// tools/m27/kext/NVClean/src/kext/gpuclient.cpp, MIT): the completion thread, the handle tables, the sync calls,
// VM_BIND's bookkeeping (partial unmaps, overlaps, a closed BO freed by its last unmap), EXEC and the dispatch are
// that file's code with nvc_accel_* -> anv_gpu_*. Changes from it, so that fixes can flow both ways:
//   - It is not an IOUserClient: gpuclient.cpp wraps an AGPUConn and supplies the OS calls of gpuconn.h (copyin,
//     wired memory, IOSurfaces), so that this file builds and runs in the host tests. Dispatch takes AGPUArgs.
//   - The device is a parameter (anv_device), not NVClean's global; no nvc_mock mode.
//   - Buffer objects: a handle (Bo) refers to a reference-counted BoMem, so BO_EXPORT/BO_IMPORT can share one BO
//     across connections with 128-bit tokens (as gpusync does for syncs); system memory comes from
//     agpu_os_sysmem_alloc instead of an IOBufferMemoryDescriptor here.
//   - New calls: BO_EXPORT, BO_IMPORT, BO_FROM_USER, BO_FROM_IOSURFACE (with the per-connection IOSurface cache: by
//     surface ID and trace ID, released 1 s after its last use), BO_NEW's NO_SHARE and domain checks.
//   - toIOReturn knows AGPU_EEXIST (the nvkm side refuses overlapping sparse ranges itself).
//   - getParam answers GPFIFO_ENTRIES, VA_BITS, VA_KERNEL_START through the nvkm side and adds this file's feature
//     bits to the nvkm side's.
//   - SURFACE_WRITE_FENCE (AnathemaGPU 1.1): the surface fence registry (surffence.cpp) the display waits on.
// SPDX-License-Identifier: MIT
#include <IOKit/IOLib.h>
#include <IOKit/IOLocks.h>
#include <kern/clock.h>
#include "gpuconn.h"
#include "gpusync.h"
#include "surffence.h"

static const uint32_t kSyncMax = 256, kPushMax = 512, kBindOpsMax = 4096, kHandlesMax = 1u << 20;
static const uint64_t kSurfaceIdleNs = 1000000000ULL;     // an unused IOSurface import is released after 1 s

static IOReturn toIOReturn(int e)
{
    switch (e) {
    case AGPU_OK: return kIOReturnSuccess;
    case AGPU_EINVAL: return kIOReturnBadArgument;
    case AGPU_ENOMEM: return kIOReturnNoMemory;
    case AGPU_ENOSPC: return kIOReturnNoResources;
    case AGPU_ENODEV: return kIOReturnNoDevice;
    case AGPU_ENOSYS: return kIOReturnUnsupported;
    case AGPU_EBUSY: return kIOReturnBusy;
    case AGPU_ENOTREADY: return kIOReturnNotReady;
    case AGPU_EEXIST: return kIOReturnExclusiveAccess;
    default: return kIOReturnIOError;
    }
}

// ---- channel completion: one thread for the whole device ----------------------------------------------------------
// Each EXEC ends with a semaphore release and a non-stall interrupt the kernel appends (anv_gpu.c). nvkm's non-stall
// event wakes this thread (anv_gpu_set_notify); it reads the released values and whether nvkm killed the channel.
// While work is out it also wakes every 2 ms on its own, which bounds a wakeup lost between its check and its sleep
// (the event comes from the interrupt thread, which may not take this lock) and covers a GPU that never interrupts.
struct Chan {
    anv_gpu_chan *nv;
    GFenceCtx *fence;
    uint64_t submitted;     // last completion value pushed
    IOLock *lock;           // pushes are in order per channel
    Chan *nextLive;         // the poller's list
    bool lost;
};

static IOLock *pollLock;
static Chan *liveChans;
static bool pollRunning;
static int pollEvent;

static void pollThread(void *)
{
    IOLockLock(pollLock);
    for (;;) {
        bool busy = false;
        for (Chan *c = liveChans; c; c = c->nextLive) {
            uint64_t done = anv_gpu_chan_completed(c->nv);
            gsync_fence_complete(c->fence, done);
            if (!c->lost && anv_gpu_chan_error(c->nv)) { c->lost = true; gsync_fence_lost(c->fence); }
            if (!c->lost && done < c->submitted) busy = true;
        }
        if (busy) {
            uint64_t deadline;
            clock_interval_to_deadline(2, kMillisecondScale, &deadline);
            IOLockSleepDeadline(pollLock, &pollEvent, deadline, THREAD_UNINT);
        } else {
            IOLockSleep(pollLock, &pollEvent, THREAD_UNINT);
        }
    }
}

// from the GPU's interrupt thread at each non-stall interrupt: wake the thread above, nothing else
static void pollNotify(void) { if (pollLock) IOLockWakeup(pollLock, &pollEvent, false); }

static bool pollInit(anv_device *dev)
{
    if (!pollLock) pollLock = IOLockAlloc();
    if (!pollLock) return false;
    anv_gpu_set_notify(dev, pollNotify);
    IOLockLock(pollLock);
    bool start = !pollRunning;
    pollRunning = true;
    IOLockUnlock(pollLock);
    if (start && mk_thread_start(pollThread, nullptr)) {
        IOLockLock(pollLock);
        pollRunning = false;
        IOLockUnlock(pollLock);
        return false;
    }
    return true;
}

static void pollAdd(Chan *c)
{
    IOLockLock(pollLock);
    c->nextLive = liveChans;
    liveChans = c;
    IOLockUnlock(pollLock);
}

static void pollRemove(Chan *c)
{
    IOLockLock(pollLock);
    for (Chan **pp = &liveChans; *pp; pp = &(*pp)->nextLive)
        if (*pp == c) { *pp = c->nextLive; break; }
    IOLockUnlock(pollLock);
}

static void pollKick(void)
{
    IOLockLock(pollLock);
    IOLockWakeup(pollLock, &pollEvent, false);
    IOLockUnlock(pollLock);
}

// ---- system sleep: the device's gate (gpuconn.h) -------------------------------------------------------------------
// One card per driver, so one gate. Lock order: gateLock before a connection's lock, pollLock after both.
static IOLock *gateLock;
static volatile bool gateClosed;
static bool gateDead;
static uint32_t gateInside;
static int gateEvent;
static AGPUConn *allConns;
static uint64_t gateWaitNs = kAGPUGateWaitNs;

static bool gateInit(void)
{
    if (!gateLock) gateLock = IOLockAlloc();
    return gateLock != nullptr;
}

static uint64_t deadlineIn(uint64_t ns)
{
    uint64_t d;
    clock_interval_to_deadline((uint32_t)(ns / 1000000 ? ns / 1000000 : 1), kMillisecondScale, &d);
    return d;
}

// A call that reaches nvkm or the GPU goes through here. kIOReturnSuccess: inside (gateLeave after);
// kIOReturnNotReady: still asleep after waitNs (UINT64_MAX: until the wake); kIOReturnNoDevice: the wake failed
// (deadOk: go on anyway, for calls that only free).
static IOReturn gateEnter(uint64_t waitNs, bool deadOk = false)
{
    if (!gateLock) return kIOReturnSuccess;
    IOLockLock(gateLock);
    uint64_t deadline = waitNs == UINT64_MAX ? 0 : deadlineIn(waitNs);
    while (gateClosed && !gateDead) {
        int w = waitNs == UINT64_MAX ? IOLockSleep(gateLock, &gateEvent, THREAD_UNINT)
                                     : IOLockSleepDeadline(gateLock, &gateEvent, deadline, THREAD_UNINT);
        if (w == THREAD_TIMED_OUT && gateClosed && !gateDead) { IOLockUnlock(gateLock); return kIOReturnNotReady; }
    }
    if (gateDead && !deadOk) { IOLockUnlock(gateLock); return kIOReturnNoDevice; }
    gateInside++;
    IOLockUnlock(gateLock);
    return kIOReturnSuccess;
}

static void gateLeave(void)
{
    if (!gateLock) return;
    IOLockLock(gateLock);
    if (!--gateInside) IOLockWakeup(gateLock, &gateInside, false);
    IOLockUnlock(gateLock);
}

bool agpu_gate_closed(void) { return gateClosed; }
void agpu_set_gate_wait(uint64_t ns) { gateWaitNs = ns ? ns : kAGPUGateWaitNs; }

// ---- kernel-owned channels (gpuconn.h) ------------------------------------------------------------------------------
struct AGPUKChan { Chan c; };

AGPUKChan *agpu_kchan_open(anv_device *dev, anv_gpu_chan *nv)
{
    if (!gsync_init() || !pollInit(dev)) return nullptr;
    AGPUKChan *k = (AGPUKChan *)IOMallocZero(sizeof(AGPUKChan));
    if (!k) return nullptr;
    k->c.nv = nv;
    k->c.fence = gsync_fence_ctx_create();
    k->c.lock = IOLockAlloc();
    if (!k->c.fence || !k->c.lock) {
        if (k->c.fence) gsync_fence_ctx_destroy(k->c.fence);
        if (k->c.lock) IOLockFree(k->c.lock);
        IOFree(k, sizeof(*k));
        return nullptr;
    }
    pollAdd(&k->c);
    return k;
}

IOReturn agpu_kchan_push(AGPUKChan *k, const agpu_exec_push *p, uint32_t n, uint64_t *seq)
{
    Chan *c = &k->c;
    IOReturn rc = kIOReturnSuccess;
    IOLockLock(c->lock);
    if (c->lost || anv_gpu_chan_error(c->nv)) rc = kIOReturnNoDevice;
    else if (gateClosed) rc = kIOReturnNotReady;            // asleep (the display's worker is parked then anyway)
    else if (anv_gpu_chan_room(c->nv) < n + 2) rc = kIOReturnBusy;
    else {
        int err = anv_gpu_chan_push(c->nv, p, n, seq);
        if (err) rc = toIOReturn(err);
        else c->submitted = *seq;
    }
    IOLockUnlock(c->lock);
    if (!rc) pollKick();
    return rc;
}

IOReturn agpu_kchan_wait(AGPUKChan *k, uint64_t seq, uint64_t timeout_ns)
{
    IOReturn rc = gsync_fence_wait(k->c.fence, seq, timeout_ns);
    if (rc == kIOReturnSuccess && gsync_fence_completed(k->c.fence) < seq) rc = kIOReturnNoDevice;   // lost
    if (rc == kIOReturnAborted) rc = gsync_fence_is_lost(k->c.fence) ? kIOReturnNoDevice : kIOReturnAborted;
    return rc;
}

bool agpu_kchan_done(AGPUKChan *k, uint64_t seq)
{
    return anv_gpu_chan_completed(k->c.nv) >= seq || anv_gpu_chan_error(k->c.nv) || gsync_fence_is_lost(k->c.fence);
}

bool agpu_kchan_lost(AGPUKChan *k) { return gsync_fence_is_lost(k->c.fence) || anv_gpu_chan_error(k->c.nv); }

void agpu_kchan_close(AGPUKChan *k, uint64_t timeout_ns)
{
    if (!k) return;
    Chan *c = &k->c;
    pollRemove(c);
    for (uint64_t t = 0; c->submitted && t < timeout_ns && !agpu_kchan_done(k, c->submitted); t += 1000000) IOSleep(1);
    gsync_fence_ctx_destroy(c->fence);
    IOLockFree(c->lock);
    IOFree(k, sizeof(*k));
}

// ---- buffer objects ---------------------------------------------------------------------------------------------------
// The memory, shared by every handle to it in any connection (BO_IMPORT) and by a connection's IOSurface cache.
struct BoMem {
    int32_t refs;
    anv_gpu_bo *nv;
    agpu_os_mem *os;                // system memory: the wired pages (and the CPU view)
    uint64_t size;
    uint32_t domain, tileMode, tileFlags;
    bool noShare, exported;
    uint8_t token[16];
    BoMem *nextExported;
};

// A handle in one connection.
struct Bo {
    BoMem *m;
    Surf *surf;                     // BO_FROM_IOSURFACE: the cache entry it holds a use of
    uint32_t binds;                 // VA mappings of it: freed only when 0 and closed
    bool closed;
};

// One wired IOSurface plane of this connection.
struct Surf {
    Surf *next;
    uint32_t id, plane;
    uint64_t trace;
    BoMem *m;
    uint32_t users;                 // handles using it
    uint64_t idleSince;             // when users went to 0
};

struct Bind { uint64_t va, size, boOffset; Bo *bo; uint32_t kind; };

static IOLock *boLock;              // BoMem references and the export list
static BoMem *exportedBos;

static BoMem *boMemNew(void)
{
    BoMem *m = (BoMem *)IOMallocZero(sizeof(BoMem));
    if (m) m->refs = 1;
    return m;
}

static void boMemRef(BoMem *m) { IOLockLock(boLock); m->refs++; IOLockUnlock(boLock); }

static void boMemUnref(BoMem *m)
{
    if (!m) return;
    IOLockLock(boLock);
    bool last = --m->refs == 0;
    if (last && m->exported)
        for (BoMem **pp = &exportedBos; *pp; pp = &(*pp)->nextExported)
            if (*pp == m) { *pp = m->nextExported; break; }
    IOLockUnlock(boLock);
    if (!last) return;
    anv_gpu_bo_free(nullptr, m->nv);
    if (m->os) agpu_os_mem_release(m->os);
    IOFree(m, sizeof(*m));
}

template <typename T> uint32_t Table<T>::put(T *p)
{
    for (uint32_t i = 0; i < cap; i++) if (!v[i]) { v[i] = p; return i + 1; }
    uint32_t ncap = cap ? cap * 2 : 64;
    if (ncap > kHandlesMax) return 0;
    T **n = IONew(T *, ncap);
    if (!n) return 0;
    bzero(n, ncap * sizeof(T *));
    if (v) { memcpy(n, v, cap * sizeof(T *)); IODelete(v, T *, cap); }
    v = n;
    uint32_t h = cap + 1;
    cap = ncap;
    v[h - 1] = p;
    return h;
}

template <typename T> void Table<T>::destroy() { if (v) IODelete(v, T *, cap); v = nullptr; cap = 0; }

// ---- the connection ---------------------------------------------------------------------------------------------------
uint64_t AGPUConn::features(anv_device *dev)
{
    uint64_t f = anv_gpu_features(dev);
    if (!f) return 0;
    f |= AGPU_FEATURE_SYNC_TIMELINE | AGPU_FEATURE_SYNC_EXPORT | AGPU_FEATURE_SYNC_TRANSFER |
         AGPU_FEATURE_WAIT_SUBMITTED | AGPU_FEATURE_ASYNC_BIND | AGPU_FEATURE_BO_EXPORT | AGPU_FEATURE_USER_MEMORY;
    if (agpu_os_has_iosurface()) f |= AGPU_FEATURE_IOSURFACE;
    f |= AGPU_FEATURE_SURFACE_WRITE_FENCE;          // 1.1: the display waits for these (fb.cpp)
    return f;
}

AGPUConn *AGPUConn::create(anv_device *dev, void *task, IOReturn *rc)
{
    *rc = kIOReturnNoMemory;
    if (!anv_gpu_ready(dev)) { *rc = kIOReturnNotReady; return nullptr; }
    if (!boLock) boLock = IOLockAlloc();
    if (!boLock || !gsync_init() || !sfr_init() || !pollInit(dev)) return nullptr;
    if (!gateInit()) return nullptr;
    AGPUConn *c = (AGPUConn *)IOMallocZero(sizeof(AGPUConn));
    if (!c) return nullptr;
    c->dev = dev;
    c->task = task;
    c->sfrOwner = sfr_owner_new();
    c->lock = IOLockAlloc();
    c->surfTimer = mk_timer_alloc(surfTimerFired, c);
    IOReturn g = gateEnter(gateWaitNs);        // an open during a sleep waits for the wake
    int e = g ? AGPU_OK : c->lock && c->surfTimer ? anv_gpu_open(dev, &c->conn) : AGPU_ENOMEM;
    if (!g) gateLeave();
    if (g || e) {
        if (c->surfTimer) mk_timer_free(c->surfTimer);
        if (c->lock) IOLockFree(c->lock);
        IOFree(c, sizeof(*c));
        *rc = g ? g : toIOReturn(e);
        return nullptr;
    }
    IOLockLock(gateLock);
    c->nextConn = allConns;
    allConns = c;
    IOLockUnlock(gateLock);
    *rc = kIOReturnSuccess;
    return c;
}

// ---- system sleep ------------------------------------------------------------------------------------------------
bool AGPUConn::holdsVram()
{
    bool v = false;
    IOLockLock(lock);
    for (uint32_t i = 0; i < bos.cap && !v; i++)
        if (Bo *b = bos.v[i]) v = (b->m->domain & AGPU_BO_DOMAIN_VRAM) != 0;
    IOLockUnlock(lock);
    return v;
}

// Every channel of the connection as a dead one: its bound points signalled as lost, its next EXEC kIOReturnNoDevice;
// kill: nvkm stops it and keeps it off its runlist. How many were not lost before.
uint32_t AGPUConn::loseChannels(bool kill)
{
    uint32_t n = 0;
    IOLockLock(lock);
    for (uint32_t i = 0; i < chans.cap; i++) {
        Chan *c = chans.v[i];
        if (!c || c->lost) continue;
        c->lost = true;
        gsync_fence_lost(c->fence);
        if (kill) anv_gpu_chan_kill(c->nv);
        n++;
    }
    IOLockUnlock(lock);
    return n;
}

bool agpu_sleep(anv_device *dev, uint64_t callsNs, uint64_t drainNs, AGPUSleepReport *r)
{
    (void)dev;
    *r = AGPUSleepReport();
    if (!gateInit()) return false;
    IOLockLock(gateLock);
    gateClosed = true;
    r->calls = gateInside;
    for (AGPUConn *c = allConns; c; c = c->nextConn) r->conns++;
    uint64_t deadline = deadlineIn(callsNs);
    while (gateInside && IOLockSleepDeadline(gateLock, &gateInside, deadline, THREAD_UNINT) != THREAD_TIMED_OUT) {}
    r->stuckCalls = gateInside;
    IOLockUnlock(gateLock);
    gsync_kick();               // waits that might have been for work that now never comes see the gate
    if (r->stuckCalls) {
        mk_log("sleep: %u GPU user-client calls still running after %llu ms", r->stuckCalls,
               (unsigned long long)(callsNs / 1000000));
        return false;
    }
    if (!pollLock) return true;
    // the work out, every channel (users' and the kernel's), given drainNs to finish
    uint64_t t0 = mk_now_ns();
    for (bool first = true;; first = false) {
        uint32_t busy = 0;
        IOLockLock(pollLock);
        for (Chan *c = liveChans; c; c = c->nextLive) {
            uint64_t done = anv_gpu_chan_completed(c->nv);
            gsync_fence_complete(c->fence, done);
            if (!c->lost && !anv_gpu_chan_error(c->nv) && done < c->submitted) busy++;
        }
        if (first) r->chans = busy;
        bool over = !busy || mk_now_ns() - t0 >= drainNs;
        if (over) {
            for (Chan *c = liveChans; c && busy; c = c->nextLive) {
                if (c->lost || anv_gpu_chan_error(c->nv) || anv_gpu_chan_completed(c->nv) >= c->submitted) continue;
                c->lost = true;
                gsync_fence_lost(c->fence);
                anv_gpu_chan_kill(c->nv);
                r->killed++;
            }
        }
        IOLockUnlock(pollLock);
        if (over) break;
        IOSleep(1);
    }
    r->drained = r->chans - r->killed;
    r->drainNs = mk_now_ns() - t0;
    return true;
}

void agpu_wake(anv_device *dev, bool up, bool vramLost, AGPUSleepReport *r)
{
    (void)dev;
    if (!gateInit()) return;
    IOLockLock(gateLock);
    for (AGPUConn *c = allConns; c; c = c->nextConn) {
        if (c->lost || (up && !(vramLost && c->holdsVram()))) continue;
        c->lost = true;
        r->lostConns++;
        r->lostChans += c->loseChannels(up);      // a device that stayed down is not touched
    }
    if (!up) gateDead = true;
    gateClosed = false;
    IOLockWakeup(gateLock, &gateEvent, false);
    IOLockUnlock(gateLock);
    if (r->lostConns) gsync_kick();
}

anv_gpu_chan *AGPUConn::nvChan(uint32_t h) { Chan *c = chans.get(h); return c ? c->nv : nullptr; }
anv_gpu_bo *AGPUConn::nvBo(uint32_t h) { Bo *b = bos.get(h); return b ? b->m->nv : nullptr; }

IOReturn AGPUConn::getParam(uint64_t p, uint64_t *v)
{
    switch (p) {
    case AGPU_PARAM_ABI_VERSION: *v = AGPU_ABI_VERSION; return kIOReturnSuccess;
    case AGPU_PARAM_FEATURES: *v = features(dev); return kIOReturnSuccess;
    case AGPU_PARAM_DRIVER: *v = AGPU_DRIVER_NOUVEAU; return kIOReturnSuccess;
    case AGPU_PARAM_EXEC_PUSH_MAX: *v = kPushMax; return kIOReturnSuccess;
    case AGPU_PARAM_SYNC_MAX: *v = kSyncMax; return kIOReturnSuccess;
    case AGPU_PARAM_BIND_OPS_MAX: *v = kBindOpsMax; return kIOReturnSuccess;
    case AGPU_PARAM_BIND_ALIGN: *v = 4096; return kIOReturnSuccess;
    case AGPU_PARAM_SURFACE_FENCE_BUDGET_NS: *v = kSurfaceFenceBudgetNs; return kIOReturnSuccess;
    case AGPU_PARAM_SURFACE_FENCE_PENALTY_NS: *v = kSfrPenaltyNs; return kIOReturnSuccess;
    default: {
        if (!conn) return kIOReturnNoDevice;
        IOReturn g = gateEnter(gateWaitNs);
        if (g) return g;
        IOReturn rc = toIOReturn(anv_gpu_getparam(conn, p, v));
        gateLeave();
        return rc;
    }
    }
}

// ---- syncs ---------------------------------------------------------------------------------------------------------
IOReturn AGPUConn::syncWait(const agpu_sync_wait *w, const agpu_sync_point *p, uint64_t *first)
{
    GSyncWaitPoint pts[kSyncMax];
    IOReturn rc = kIOReturnSuccess;
    uint32_t i, got = 0, hit = 0;
    IOLockLock(lock);
    for (i = 0; i < w->count; i++) {
        GSync *s = syncs.get(p[i].handle);
        if (!s) { rc = kIOReturnNotFound; break; }
        gsync_ref(s);
        pts[i].s = s;
        pts[i].value = p[i].value;
        got++;
    }
    IOLockUnlock(lock);
    if (!rc) {
        uint32_t f = (w->flags & AGPU_SYNC_WAIT_ALL ? GSYNC_WAIT_ALL : 0) |
                     (w->flags & AGPU_SYNC_WAIT_SUBMITTED ? GSYNC_WAIT_SUBMITTED : 0);
        rc = gsync_wait(pts, got, f, w->timeout_ns, &hit, &closing);
        *first = hit;
    }
    for (i = 0; i < got; i++) gsync_unref(pts[i].s);
    return rc;
}

IOReturn AGPUConn::syncTransfer(const agpu_sync_transfer *t)
{
    IOLockLock(lock);
    GSync *src = syncs.get(t->src_handle), *dst = syncs.get(t->dst_handle);
    if (!src || !dst || t->flags) { IOLockUnlock(lock); return src && dst ? kIOReturnBadArgument : kIOReturnNotFound; }
    gsync_ref(src); gsync_ref(dst);
    IOLockUnlock(lock);
    uint64_t dp = t->dst_point ? t->dst_point : 1, sp = t->src_point ? t->src_point : 1;
    if (!t->dst_point) gsync_reset(dst);        // a binary destination takes the new payload alone
    gsync_transfer(dst, dp, src, sp);
    gsync_unref(src); gsync_unref(dst);
    return kIOReturnSuccess;
}

IOReturn AGPUConn::syncExport(uint64_t h, agpu_token *out)
{
    IOLockLock(lock);
    GSync *s = syncs.get(h);
    if (s) gsync_export(s, out->bytes);
    IOLockUnlock(lock);
    return s ? kIOReturnSuccess : kIOReturnNotFound;
}

IOReturn AGPUConn::syncImport(const agpu_token *t, uint64_t *h)
{
    GSync *s = gsync_import(t->bytes);
    if (!s) return kIOReturnNotFound;
    IOLockLock(lock);
    uint32_t n = syncs.put(s);
    IOLockUnlock(lock);
    if (!n) { gsync_unref(s); return kIOReturnNoMemory; }
    *h = n;
    return kIOReturnSuccess;
}

// ---- memory --------------------------------------------------------------------------------------------------------
IOReturn AGPUConn::vmInit(const agpu_vm_init *a)
{
    IOLockLock(lock);
    if (vmReady) { IOLockUnlock(lock); return kIOReturnBadArgument; }
    int e = anv_gpu_vm_init(conn, a->kernel_managed_addr, a->kernel_managed_size);
    if (!e) vmReady = true;
    IOLockUnlock(lock);
    return toIOReturn(e);
}

// A new handle for m (which it takes over a reference of); out filled as BO_INFO would.
IOReturn AGPUConn::boAdd(BoMem *m, agpu_bo_info *out, uint32_t *handle)
{
    Bo *b = (Bo *)IOMallocZero(sizeof(Bo));
    if (!b) { boMemUnref(m); return kIOReturnNoMemory; }
    b->m = m;
    IOLockLock(lock);
    uint32_t h = bos.put(b);
    IOLockUnlock(lock);
    if (!h) { boRelease(b); return kIOReturnNoMemory; }
    if (handle) *handle = h;
    if (out) {
        bzero(out, sizeof(*out));
        out->handle = h; out->domain = m->domain; out->size = m->size; out->map_handle = h;
        out->tile_mode = m->tileMode; out->tile_flags = m->tileFlags;
    }
    return kIOReturnSuccess;
}

IOReturn AGPUConn::boNew(agpu_bo_new *a)
{
    agpu_bo_info *i = &a->info;
    const uint32_t known = AGPU_BO_DOMAIN_VRAM | AGPU_BO_DOMAIN_GART | AGPU_BO_DOMAIN_MAPPABLE |
                           AGPU_BO_DOMAIN_COHERENT | AGPU_BO_DOMAIN_NO_SHARE;
    uint64_t size = (i->size + 4095) & ~4095ULL, align = a->align ? a->align : 4096;
    uint32_t kind = (i->tile_flags >> 8) & 0xff;
    BoMem *m;
    int e;
    if (!size || size > (1ULL << 40) || (align & (align - 1)) || !(i->domain & (AGPU_BO_DOMAIN_VRAM | AGPU_BO_DOMAIN_GART)) ||
        (i->domain & ~known))
        return kIOReturnBadArgument;
    if (!vmReady) return kIOReturnNotReady;
    m = boMemNew();
    if (!m) return kIOReturnNoMemory;
    m->size = size; m->tileMode = i->tile_mode; m->tileFlags = i->tile_flags;
    m->noShare = (i->domain & AGPU_BO_DOMAIN_NO_SHARE) != 0;
    if (i->domain & AGPU_BO_DOMAIN_VRAM) {
        // VRAM first, as nouveau's VRAM|GART: system memory only when VRAM is full
        e = anv_gpu_bo_vram(conn, size, align, kind, (i->domain & AGPU_BO_DOMAIN_MAPPABLE) != 0, &m->nv);
        m->domain = AGPU_BO_DOMAIN_VRAM;
        if (e == AGPU_ENOSPC && (i->domain & AGPU_BO_DOMAIN_GART)) e = AGPU_ENOSPC + 100;   // fall through below
    } else {
        e = AGPU_ENOSPC + 100;
    }
    if (e == AGPU_ENOSPC + 100) {
        // System memory: wired pages from the OS, described to nvkm page by page; the same pages are the CPU view
        uint64_t n = size / 4096, *pages = IONew(uint64_t, n);
        e = AGPU_ENOMEM;
        if (pages) {
            if ((m->os = agpu_os_sysmem_alloc(size, pages))) e = anv_gpu_bo_pages(conn, pages, n, 1, &m->nv);
            IODelete(pages, uint64_t, n);
        }
        m->domain = AGPU_BO_DOMAIN_GART;
    }
    if (e) {
        boMemUnref(m);
        return toIOReturn(e);
    }
    m->domain |= i->domain & (AGPU_BO_DOMAIN_MAPPABLE | AGPU_BO_DOMAIN_NO_SHARE);
    uint32_t h = 0;
    IOReturn rc = boAdd(m, nullptr, &h);
    if (rc) return rc;
    i->handle = h;
    i->domain = m->domain;
    i->size = size;
    i->offset = 0;
    i->map_handle = h;
    return kIOReturnSuccess;
}

void AGPUConn::boRelease(Bo *b)
{
    if (b->surf) surfPut(b->surf);
    boMemUnref(b->m);
    IOFree(b, sizeof(*b));
}

IOReturn AGPUConn::boInfo(uint64_t h, agpu_bo_info *out)
{
    IOLockLock(lock);
    Bo *b = bos.get(h);
    if (b) {
        bzero(out, sizeof(*out));
        out->handle = (uint32_t)h; out->domain = b->m->domain; out->size = b->m->size; out->map_handle = h;
        out->tile_mode = b->m->tileMode; out->tile_flags = b->m->tileFlags;
    }
    IOLockUnlock(lock);
    return b ? kIOReturnSuccess : kIOReturnNotFound;
}

IOReturn AGPUConn::boClose(uint64_t h)
{
    IOLockLock(lock);
    Bo *b = bos.take(h);
    bool now = b && !b->binds;
    if (b) b->closed = true;
    IOLockUnlock(lock);
    if (!b) return kIOReturnNotFound;
    if (now) boRelease(b);      // else the last unmap of it frees it
    return kIOReturnSuccess;
}

// Tokens name the memory while any handle to it lives (as gsync_export for syncs): 16 random bytes, unique.
IOReturn AGPUConn::boExport(uint64_t h, agpu_token *out)
{
    IOLockLock(lock);
    Bo *b = bos.get(h);
    BoMem *m = b ? b->m : nullptr;
    IOLockUnlock(lock);
    if (!m) return kIOReturnNotFound;
    if (m->noShare) return kIOReturnBadArgument;
    IOLockLock(boLock);
    if (!m->exported) {
        bool unique;
        do {
            mk_random(m->token, sizeof(m->token));
            unique = true;
            for (BoMem *e = exportedBos; e; e = e->nextExported)
                if (!memcmp(e->token, m->token, 16)) unique = false;
        } while (!unique);
        m->exported = true;
        m->nextExported = exportedBos;
        exportedBos = m;
    }
    memcpy(out->bytes, m->token, 16);
    IOLockUnlock(boLock);
    return kIOReturnSuccess;
}

IOReturn AGPUConn::boImport(const agpu_token *t, agpu_bo_info *out)
{
    BoMem *found = nullptr;
    IOLockLock(boLock);
    for (BoMem *e = exportedBos; e; e = e->nextExported)
        if (!memcmp(e->token, t->bytes, 16)) { found = e; found->refs++; break; }
    IOLockUnlock(boLock);
    if (!found) return kIOReturnNotFound;
    return boAdd(found, out);
}

IOReturn AGPUConn::boFromUser(const agpu_bo_from_user *u, agpu_bo_info *out)
{
    if ((u->address | u->size) & 4095 || !u->size || u->size > (1ULL << 40) || u->address + u->size < u->address)
        return kIOReturnBadArgument;
    BoMem *m = boMemNew();
    uint64_t n = u->size / 4096, *pages = m ? IONew(uint64_t, n) : nullptr;
    if (!pages) { if (m) IOFree(m, sizeof(*m)); return kIOReturnNoMemory; }
    IOReturn rc = agpu_os_user_wire(task, u->address, u->size, &m->os, pages);
    if (!rc) rc = toIOReturn(anv_gpu_bo_pages(conn, pages, n, 1, &m->nv));
    IODelete(pages, uint64_t, n);
    if (rc) { boMemUnref(m); return rc; }
    m->size = u->size;
    m->domain = AGPU_BO_DOMAIN_GART | AGPU_BO_DOMAIN_MAPPABLE | AGPU_BO_DOMAIN_USER;
    return boAdd(m, out);
}

// The IOSurface cache: one wired plane per (surface ID, trace ID, plane) and connection, kept 1 s after its last
// handle is released, so a surface imported every frame is wired once.
IOReturn AGPUConn::boFromSurface(const agpu_bo_from_iosurface *s, agpu_bo_info *out)
{
    uint64_t trace = 0, size = 0;
    if (s->reserved) return kIOReturnBadArgument;
    if (!agpu_os_has_iosurface()) return kIOReturnUnsupported;
    IOReturn rc = agpu_os_surface_lookup(task, s->surface_id, s->plane, &trace, &size);
    if (rc) return rc;
    IOLockLock(lock);
    Surf *e = surfs;
    while (e && !(e->id == s->surface_id && e->plane == s->plane && e->trace == trace)) e = e->next;
    if (e) { e->users++; boMemRef(e->m); }
    IOLockUnlock(lock);
    if (!e) {
        BoMem *m = boMemNew();
        uint64_t *pages = nullptr, n = 0;
        e = (Surf *)IOMallocZero(sizeof(Surf));
        if (!m || !e) { if (m) IOFree(m, sizeof(*m)); if (e) IOFree(e, sizeof(*e)); return kIOReturnNoMemory; }
        rc = agpu_os_surface_wire(task, s->surface_id, s->plane, &m->os, &pages, &n);
        if (!rc) rc = toIOReturn(anv_gpu_bo_pages(conn, pages, n, 1, &m->nv));
        if (pages) IODelete(pages, uint64_t, n);
        if (rc) { boMemUnref(m); IOFree(e, sizeof(*e)); return rc; }
        m->size = n * 4096;
        m->domain = AGPU_BO_DOMAIN_GART | AGPU_BO_DOMAIN_MAPPABLE | AGPU_BO_DOMAIN_IOSURFACE;
        e->id = s->surface_id; e->plane = s->plane; e->trace = trace; e->m = m; e->users = 1;
        boMemRef(m);                    // one for the cache, one for the handle below
        IOLockLock(lock);
        e->next = surfs;
        surfs = e;
        IOLockUnlock(lock);
    }
    // the handle holds a use of the cache entry; boAdd takes over the reference taken above
    Bo *b = (Bo *)IOMallocZero(sizeof(Bo));
    if (!b) { surfPut(e); boMemUnref(e->m); return kIOReturnNoMemory; }
    b->m = e->m;
    b->surf = e;
    IOLockLock(lock);
    uint32_t h = bos.put(b);
    IOLockUnlock(lock);
    if (!h) { boRelease(b); return kIOReturnNoMemory; }
    bzero(out, sizeof(*out));
    out->handle = h; out->domain = e->m->domain; out->size = e->m->size; out->map_handle = h;
    return kIOReturnSuccess;
}

void AGPUConn::surfPut(Surf *s)
{
    IOLockLock(lock);
    if (!--s->users) s->idleSince = mk_now_ns();
    IOLockUnlock(lock);
    mk_timer_arm(surfTimer, kSurfaceIdleNs / 1000 + 1000);
}

// Releases the cache entries unused for 1 s (all unused ones with all), and re-arms itself while any wait.
void AGPUConn::surfCollect(bool all)
{
    Surf *dead = nullptr;
    bool more = false;
    uint64_t now = mk_now_ns();
    IOLockLock(lock);
    for (Surf **pp = &surfs; *pp;) {
        Surf *s = *pp;
        if (!s->users && (all || now - s->idleSince >= kSurfaceIdleNs)) {
            *pp = s->next;
            s->next = dead;
            dead = s;
        } else {
            if (!s->users) more = true;
            pp = &s->next;
        }
    }
    IOLockUnlock(lock);
    while (Surf *s = dead) {
        dead = s->next;
        boMemUnref(s->m);
        IOFree(s, sizeof(*s));
    }
    if (more && !all) mk_timer_arm(surfTimer, kSurfaceIdleNs / 1000 + 1000);
}

void AGPUConn::surfTimerFired(void *arg) { ((AGPUConn *)arg)->surfCollect(false); }

// IOConnectMapMemory64(type = map_handle): system memory as it is (cached), VRAM through its BAR1 range.
IOReturn AGPUConn::memoryForType(uint32_t type, agpu_os_mem **sys, uint64_t *bar1Phys, uint64_t *bar1Size)
{
    *sys = nullptr;
    *bar1Phys = *bar1Size = 0;
    IOReturn g = gateEnter(gateWaitNs);        // a BAR1 mapping is made through nvkm
    if (g) return g;
    IOReturn rc = memoryForTypeLocked(type, sys, bar1Phys, bar1Size);
    gateLeave();
    return rc;
}

IOReturn AGPUConn::memoryForTypeLocked(uint32_t type, agpu_os_mem **sys, uint64_t *bar1Phys, uint64_t *bar1Size)
{
    IOLockLock(lock);
    Bo *b = bos.get(type);
    IOReturn rc = kIOReturnNotFound;
    if (b && b->m->os) {
        *sys = b->m->os;
        rc = kIOReturnSuccess;
    } else if (b) {
        int e = anv_gpu_bo_bar1(conn, b->m->nv, bar1Phys, bar1Size);
        rc = e ? toIOReturn(e) : kIOReturnSuccess;
    }
    IOLockUnlock(lock);
    return rc;
}

// ---- VM_BIND ---------------------------------------------------------------------------------------------------------
// Bindings are kept so that unmaps of part of one work (the nvkm side unmaps whole ranges: the rest is mapped again),
// overlaps are refused, and a closed BO is freed by its last unmap.
IOReturn AGPUConn::unmapRange(uint64_t va, uint64_t size)
{
    uint64_t end = va + size;
    for (uint32_t i = 0; i < nbinds;) {
        Bind b = binds[i];
        uint64_t bend = b.va + b.size;
        if (bend <= va || b.va >= end) { i++; continue; }
        int e = anv_gpu_unmap(conn, b.va, b.size);
        if (e) return toIOReturn(e);
        binds[i] = binds[--nbinds];
        // what is left of it on either side is mapped again
        if (b.va < va && !anv_gpu_map(conn, b.bo->m->nv, b.boOffset, b.va, va - b.va, b.kind) && nbinds < bindCap)
            binds[nbinds++] = { b.va, va - b.va, b.boOffset, b.bo, b.kind }, b.bo->binds++;
        if (bend > end && !anv_gpu_map(conn, b.bo->m->nv, b.boOffset + (end - b.va), end, bend - end, b.kind) && nbinds < bindCap)
            binds[nbinds++] = { end, bend - end, b.boOffset + (end - b.va), b.bo, b.kind }, b.bo->binds++;
        if (!--b.bo->binds && b.bo->closed) boRelease(b.bo);
    }
    return kIOReturnSuccess;
}

IOReturn AGPUConn::bindOne(const agpu_vm_bind_op *op)
{
    if ((op->addr | op->range | op->bo_offset) & 4095 || !op->range || op->addr + op->range < op->addr) return kIOReturnBadArgument;
    if (op->op == AGPU_VM_BIND_OP_UNMAP) {
        IOReturn rc = unmapRange(op->addr, op->range);
        if (!rc && (op->flags & AGPU_VM_BIND_SPARSE)) rc = toIOReturn(anv_gpu_sparse(conn, op->addr, op->range, 0));
        return rc;
    }
    if (op->op != AGPU_VM_BIND_OP_MAP) return kIOReturnBadArgument;
    if (op->flags & AGPU_VM_BIND_SPARSE) return toIOReturn(anv_gpu_sparse(conn, op->addr, op->range, 1));
    Bo *b = bos.get(op->handle);
    if (!b) return kIOReturnNotFound;
    if (op->bo_offset + op->range > b->m->size || op->bo_offset + op->range < op->bo_offset) return kIOReturnBadArgument;
    for (uint32_t i = 0; i < nbinds; i++)
        if (binds[i].va < op->addr + op->range && op->addr < binds[i].va + binds[i].size) return kIOReturnExclusiveAccess;
    if (nbinds + 2 > bindCap) {         // +2: an unmap in the middle of a binding makes two
        uint32_t ncap = bindCap ? bindCap * 2 : 256;
        Bind *n = IONew(Bind, ncap);
        if (!n) return kIOReturnNoMemory;
        if (binds) { memcpy(n, binds, nbinds * sizeof(Bind)); IODelete(binds, Bind, bindCap); }
        binds = n;
        bindCap = ncap;
    }
    uint32_t kind = op->flags & AGPU_VM_BIND_KIND_MASK;
    int e = anv_gpu_map(conn, b->m->nv, op->bo_offset, op->addr, op->range, kind);
    if (e) return toIOReturn(e);
    binds[nbinds++] = { op->addr, op->range, op->bo_offset, b, kind };
    b->binds++;
    return kIOReturnSuccess;
}

IOReturn AGPUConn::vmBind(const agpu_vm_bind *a)
{
    if (!vmReady) return kIOReturnNotReady;
    if (a->op_count > kBindOpsMax || a->wait_count > kSyncMax || a->sig_count > kSyncMax) return kIOReturnBadArgument;
    // Asynchronous binds run in the caller, after their waits: in order with everything else this connection binds,
    // which is what Vulkan's sparse-binding queue needs. (A bind worker can take them later without a change here.)
    bool async = a->flags & AGPU_VM_BIND_RUN_ASYNC;
    if (!async && (a->wait_count || a->sig_count)) return kIOReturnBadArgument;
    agpu_sync ws[kSyncMax], ss[kSyncMax];
    GSync *wr[kSyncMax], *sr[kSyncMax];
    if (!getSyncs(a->wait_ptr, a->wait_count, ws, wr)) return kIOReturnBadArgument;
    if (!getSyncs(a->sig_ptr, a->sig_count, ss, sr)) { for (uint32_t i = 0; i < a->wait_count; i++) gsync_unref(wr[i]); return kIOReturnBadArgument; }
    IOReturn rc = kIOReturnSuccess;
    if (a->wait_count) {
        GSyncWaitPoint p[kSyncMax];
        for (uint32_t i = 0; i < a->wait_count; i++) { p[i].s = wr[i]; p[i].value = ws[i].flags & AGPU_SYNC_TIMELINE ? ws[i].timeline_value : 1; }
        rc = gsync_wait(p, a->wait_count, GSYNC_WAIT_ALL, UINT64_MAX, nullptr, &closing);
    }
    for (uint32_t i = 0; !rc && i < a->op_count; i += 64) {
        agpu_vm_bind_op ops[64];
        uint32_t n = a->op_count - i < 64 ? a->op_count - i : 64;
        if (agpu_os_copyin(task, a->op_ptr + i * sizeof(agpu_vm_bind_op), ops, n * sizeof(agpu_vm_bind_op))) { rc = kIOReturnBadArgument; break; }
        IOLockLock(lock);
        for (uint32_t k = 0; !rc && k < n; k++) rc = bindOne(&ops[k]);
        IOLockUnlock(lock);
    }
    if (!rc)
        for (uint32_t i = 0; i < a->sig_count; i++) gsync_signal(sr[i], ss[i].flags & AGPU_SYNC_TIMELINE ? ss[i].timeline_value : 1);
    for (uint32_t i = 0; i < a->wait_count; i++) gsync_unref(wr[i]);
    for (uint32_t i = 0; i < a->sig_count; i++) gsync_unref(sr[i]);
    return rc;
}

// Reads n agpu_sync from the caller and references their objects; false (nothing referenced) on any bad one.
bool AGPUConn::getSyncs(uint64_t ptr, uint32_t n, agpu_sync *out, GSync **refs)
{
    if (!n) return true;
    if (agpu_os_copyin(task, ptr, out, n * sizeof(agpu_sync))) return false;
    IOLockLock(lock);
    uint32_t i;
    for (i = 0; i < n; i++) {
        uint32_t t = out[i].flags & AGPU_SYNC_TYPE_MASK;
        GSync *s = syncs.get(out[i].handle);
        if (!s || (t != AGPU_SYNC_BINARY && t != AGPU_SYNC_TIMELINE) || (t == AGPU_SYNC_TIMELINE && !out[i].timeline_value)) break;
        gsync_ref(s);
        refs[i] = s;
    }
    IOLockUnlock(lock);
    if (i == n) return true;
    while (i--) gsync_unref(refs[i]);
    return false;
}

// ---- channels and EXEC -------------------------------------------------------------------------------------------------
IOReturn AGPUConn::chanAlloc(agpu_channel_alloc *a)
{
    uint32_t classes[8], subch[8], n = a->nr_subchan;
    if (lost) return kIOReturnNoDevice;
    if (!vmReady) return kIOReturnNotReady;
    if (n > 8) return kIOReturnBadArgument;
    for (uint32_t i = 0; i < n; i++) { classes[i] = a->subchan[i].grclass; subch[i] = a->subchan[i].handle; }
    Chan *c = (Chan *)IOMallocZero(sizeof(Chan));
    if (!c) return kIOReturnNoMemory;
    c->lock = IOLockAlloc();
    c->fence = gsync_fence_ctx_create();
    int e = c->lock && c->fence ? anv_gpu_chan_alloc(conn, a->tt_ctxdma_handle, classes, subch, n, &c->nv) : AGPU_ENOMEM;
    if (e) {
        if (c->fence) gsync_fence_ctx_destroy(c->fence);
        if (c->lock) IOLockFree(c->lock);
        IOFree(c, sizeof(*c));
        return toIOReturn(e);
    }
    IOLockLock(lock);
    uint32_t h = chans.put(c);
    IOLockUnlock(lock);
    if (!h) { chanDestroy(c); return kIOReturnNoMemory; }
    pollAdd(c);
    a->channel = (int32_t)h;
    return kIOReturnSuccess;
}

// Work still out finishes first (bounded); a channel that does not finish is killed with its nvkm objects.
void AGPUConn::chanDestroy(Chan *c)
{
    pollRemove(c);
    if (c->submitted && !c->lost) {
        gsync_fence_complete(c->fence, anv_gpu_chan_completed(c->nv));
        for (int i = 0; i < 5000 && anv_gpu_chan_completed(c->nv) < c->submitted && !anv_gpu_chan_error(c->nv); i++)
            IOSleep(1);
    }
    anv_gpu_chan_free(conn, c->nv);
    gsync_fence_ctx_destroy(c->fence);
    IOLockFree(c->lock);
    IOFree(c, sizeof(*c));
}

IOReturn AGPUConn::chanFree(uint64_t h)
{
    IOLockLock(lock);
    Chan *c = chans.take(h);
    IOLockUnlock(lock);
    if (!c) return kIOReturnNotFound;
    chanDestroy(c);
    return kIOReturnSuccess;
}

IOReturn AGPUConn::exec(const agpu_exec *e)
{
    if (e->push_count > kPushMax || e->wait_count > kSyncMax || e->sig_count > kSyncMax) return kIOReturnBadArgument;
    agpu_sync ws[kSyncMax], ss[kSyncMax];
    GSync *wr[kSyncMax], *sr[kSyncMax];
    agpu_exec_push *push = nullptr;
    IOReturn rc = kIOReturnSuccess;
    uint64_t seq = 0;

    IOLockLock(lock);
    Chan *c = chans.get(e->channel);
    IOLockUnlock(lock);         // a channel is freed only by CHANNEL_FREE or close, never during this call (active)
    if (!c) return kIOReturnNotFound;
    if (lost || c->lost || anv_gpu_chan_error(c->nv)) return kIOReturnNoDevice;
    if (e->push_count) {
        push = IONew(agpu_exec_push, e->push_count);
        if (!push) return kIOReturnNoMemory;
        if (agpu_os_copyin(task, e->push_ptr, push, e->push_count * sizeof(*push))) { IODelete(push, agpu_exec_push, e->push_count); return kIOReturnBadArgument; }
        for (uint32_t i = 0; i < e->push_count; i++)
            if ((push[i].va | push[i].va_len) & 3 || !push[i].va_len || push[i].va_len >= (1u << 23)) rc = kIOReturnBadArgument;
    }
    if (!rc && !getSyncs(e->wait_ptr, e->wait_count, ws, wr)) rc = kIOReturnBadArgument;
    if (!rc && !getSyncs(e->sig_ptr, e->sig_count, ss, sr)) {
        for (uint32_t i = 0; i < e->wait_count; i++) gsync_unref(wr[i]);
        rc = kIOReturnBadArgument;
    }
    if (rc) { if (push) IODelete(push, agpu_exec_push, e->push_count); return rc; }

    // Waits: every fence a wait names exists already (NVK's submit thread holds back waits for unsubmitted points),
    // so this sleeps at most until earlier GPU work completes. Version 1 waits on the CPU; GPU semaphore acquires for
    // waits on this device's own channels come later without a change to the interface.
    if (e->wait_count) {
        GSyncWaitPoint p[kSyncMax];
        for (uint32_t i = 0; i < e->wait_count; i++) { p[i].s = wr[i]; p[i].value = ws[i].flags & AGPU_SYNC_TIMELINE ? ws[i].timeline_value : 1; }
        rc = gsync_wait(p, e->wait_count, GSYNC_WAIT_ALL, UINT64_MAX, nullptr, &closing);
    }
    // the push reaches the GPU: not while it sleeps (the waits above may span a sleep; they touch no GPU)
    bool inGate = false;
    if (!rc && !(rc = gateEnter(gateWaitNs))) inGate = true;
    if (!rc && (lost || c->lost)) rc = kIOReturnNoDevice;     // lost while waiting for the wake
    if (!rc) {
        IOLockLock(c->lock);
        // room in the ring: one entry per push plus the prologue and the kernel's completion entry
        while (!rc && anv_gpu_chan_room(c->nv) < e->push_count + 2) {
            if (anv_gpu_chan_error(c->nv) || closing) rc = kIOReturnNoDevice;
            else if (gateClosed) rc = kIOReturnNotReady;        // a sleep starts: nothing was pushed
            else IOSleep(1);
        }
        if (!rc) {
            int err = anv_gpu_chan_push(c->nv, push, e->push_count, &seq);
            if (err) rc = toIOReturn(err);
            else c->submitted = seq;
        }
        IOLockUnlock(c->lock);
    }
    if (inGate) gateLeave();
    if (!rc) {
        for (uint32_t i = 0; i < e->sig_count; i++)
            gsync_bind(sr[i], ss[i].flags & AGPU_SYNC_TIMELINE ? ss[i].timeline_value : 1, c->fence, seq);
        pollKick();
    }
    for (uint32_t i = 0; i < e->wait_count; i++) gsync_unref(wr[i]);
    for (uint32_t i = 0; i < e->sig_count; i++) gsync_unref(sr[i]);
    if (push) IODelete(push, agpu_exec_push, e->push_count);
    return rc;
}

// ---- surface write fences (AnathemaGPU 1.1, GPU-INTERFACE.md 6a) ---------------------------------------------------
// All entries are checked before any is applied (a failed call changes nothing). Which surfaces a caller may name: with
// IOSurface lookup in this build, those it can look up in its own task (BO_FROM_IOSURFACE's check, which also gives
// the trace ID). Without it (the default build: IOSurfaceRoot::lookupSurface is not in any header we may use) the ID is
// taken from a caller the open rules let in (root, WindowServer, the console user); what a wrong one can do is bounded
// by the display side: it waits at most a frame budget, and a writer that made a frame give up is not waited for
// again for a second (surffence.h kSfrPenaltyNs).
IOReturn AGPUConn::surfaceWriteFence(const agpu_surface_write_fence *f, uint32_t n)
{
    GSync *refs[kSyncMax];
    uint64_t traces[kSyncMax];
    IOReturn rc = kIOReturnSuccess;
    uint32_t got = 0;
    for (uint32_t i = 0; i < n && !rc; i++) {
        const agpu_surface_write_fence &e = f[i];
        uint32_t type = e.sync.flags & AGPU_SYNC_TYPE_MASK;
        traces[i] = 0;
        if (!e.surface_id || e.plane || (e.sync.flags & ~AGPU_SYNC_TYPE_MASK) ||
            (type != AGPU_SYNC_BINARY && type != AGPU_SYNC_TIMELINE) ||
            (e.sync.handle && type == AGPU_SYNC_TIMELINE && !e.sync.timeline_value)) {
            rc = kIOReturnBadArgument;
            break;
        }
        if (agpu_os_has_iosurface()) {
            uint64_t size = 0;
            rc = agpu_os_surface_lookup(task, e.surface_id, 0, &traces[i], &size);
            if (rc) break;
        }
        if (!e.sync.handle) continue;
        IOLockLock(lock);
        GSync *s = syncs.get(e.sync.handle);
        if (s) gsync_ref(s);
        IOLockUnlock(lock);
        if (!s) { rc = kIOReturnNotFound; break; }
        refs[got++] = s;
    }
    uint64_t now = mk_now_ns();
    for (uint32_t i = 0, k = 0; !rc && i < n; i++) {
        const agpu_surface_write_fence &e = f[i];
        if (!e.sync.handle) { sfr_clear(sfrOwner, e.surface_id); continue; }
        uint64_t point = (e.sync.flags & AGPU_SYNC_TYPE_MASK) == AGPU_SYNC_TIMELINE ? e.sync.timeline_value : 1;
        rc = sfr_set(sfrOwner, e.surface_id, traces[i], refs[k++], point, now);
    }
    for (uint32_t k = 0; k < got; k++) gsync_unref(refs[k]);
    return rc;
}

// ---- dispatch ----------------------------------------------------------------------------------------------------------
// Structures may grow at their end in a minor version: a caller's shorter structure is taken with the rest zero, a
// longer one is refused. (Every structure here is in its first version: exactly its size.)
template <typename T> static bool fits(uint32_t len) { return len == sizeof(T); }

IOReturn AGPUConn::run(uint32_t sel, AGPUArgs *a)
{
    const uint64_t *in = a->scalarInput;
    uint64_t *out = a->scalarOutput;
    uint32_t nin = a->scalarInputCount, nout = a->scalarOutputCount;
    const void *sin = a->structureInput;
    uint32_t sinLen = a->structureInputSize;
    void *sout = a->structureOutput;
    uint32_t soutLen = a->structureOutputSize;
    if (a->descriptors) return kIOReturnBadArgument;

    switch (sel) {
    case AGPU_GETPARAM:
        if (nin != 1 || nout != 1) return kIOReturnBadArgument;
        return getParam(in[0], &out[0]);
    case AGPU_DEVICE_INFO:
        if (!sout || !fits<agpu_device_info>(soutLen)) return kIOReturnBadArgument;
        return toIOReturn(anv_gpu_device_info(conn, (agpu_device_info *)sout));
    case AGPU_CLASS_LIST: {
        uint32_t n = 0;
        if (nin != 1 || !sout || soutLen % 4) return kIOReturnBadArgument;
        IOReturn rc = toIOReturn(anv_gpu_class_list(conn, (uint32_t)in[0], (uint32_t *)sout, soutLen / 4, &n));
        a->structureOutputSize = n * 4;
        return rc;
    }
    case AGPU_GET_ZCULL_INFO:
        if (!sout || !fits<agpu_zcull_info>(soutLen)) return kIOReturnBadArgument;
        return toIOReturn(anv_gpu_zcull_info(conn, (agpu_zcull_info *)sout));
    case AGPU_SYNC_CREATE: {
        if (nin != 1 || nout != 1) return kIOReturnBadArgument;
        GSync *s = gsync_create(in[0]);
        if (!s) return kIOReturnNoMemory;
        IOLockLock(lock);
        uint32_t h = syncs.put(s);
        IOLockUnlock(lock);
        if (!h) { gsync_unref(s); return kIOReturnNoMemory; }
        out[0] = h;
        return kIOReturnSuccess;
    }
    case AGPU_SYNC_DESTROY: {
        if (nin != 1) return kIOReturnBadArgument;
        IOLockLock(lock);
        GSync *s = syncs.take(in[0]);
        IOLockUnlock(lock);
        if (!s) return kIOReturnNotFound;
        gsync_unref(s);
        return kIOReturnSuccess;
    }
    case AGPU_SYNC_SIGNAL:
    case AGPU_SYNC_RESET:
    case AGPU_SYNC_QUERY: {
        uint32_t esz = sel == AGPU_SYNC_SIGNAL ? sizeof(agpu_sync_point) : 4, n = sinLen / esz;
        if (!sinLen || sinLen % esz || n > kSyncMax) return kIOReturnBadArgument;
        if (sel == AGPU_SYNC_QUERY && (!sout || soutLen != n * 8)) return kIOReturnBadArgument;
        GSync *refs[kSyncMax];
        IOLockLock(lock);
        uint32_t i;
        for (i = 0; i < n; i++) {
            uint32_t h = sel == AGPU_SYNC_SIGNAL ? ((const agpu_sync_point *)sin)[i].handle : ((const uint32_t *)sin)[i];
            if (!(refs[i] = syncs.get(h))) break;
            gsync_ref(refs[i]);
        }
        IOLockUnlock(lock);
        if (i == n)
            for (uint32_t k = 0; k < n; k++) {
                if (sel == AGPU_SYNC_SIGNAL) gsync_signal(refs[k], ((const agpu_sync_point *)sin)[k].value);
                else if (sel == AGPU_SYNC_RESET) gsync_reset(refs[k]);
                else ((uint64_t *)sout)[k] = gsync_value(refs[k]);
            }
        for (uint32_t k = 0; k < i; k++) gsync_unref(refs[k]);
        return i == n ? kIOReturnSuccess : kIOReturnNotFound;
    }
    case AGPU_SYNC_WAIT: {
        if (sinLen < sizeof(agpu_sync_wait) || nout != 1) return kIOReturnBadArgument;
        const agpu_sync_wait *w = (const agpu_sync_wait *)sin;
        if (w->count > kSyncMax || sinLen != sizeof *w + w->count * sizeof(agpu_sync_point) ||
            (w->flags & ~(AGPU_SYNC_WAIT_ALL | AGPU_SYNC_WAIT_SUBMITTED)))
            return kIOReturnBadArgument;
        out[0] = 0;
        return syncWait(w, (const agpu_sync_point *)(w + 1), &out[0]);
    }
    case AGPU_SYNC_TRANSFER:
        if (!fits<agpu_sync_transfer>(sinLen)) return kIOReturnBadArgument;
        return syncTransfer((const agpu_sync_transfer *)sin);
    case AGPU_SYNC_EXPORT:
        if (nin != 1 || !sout || !fits<agpu_token>(soutLen)) return kIOReturnBadArgument;
        return syncExport(in[0], (agpu_token *)sout);
    case AGPU_SYNC_IMPORT:
        if (!fits<agpu_token>(sinLen) || nout != 1) return kIOReturnBadArgument;
        return syncImport((const agpu_token *)sin, &out[0]);
    case AGPU_VM_INIT:
        if (!fits<agpu_vm_init>(sinLen)) return kIOReturnBadArgument;
        return vmInit((const agpu_vm_init *)sin);
    case AGPU_VM_BIND:
        if (!fits<agpu_vm_bind>(sinLen)) return kIOReturnBadArgument;
        return vmBind((const agpu_vm_bind *)sin);
    case AGPU_BO_NEW:
        if (!fits<agpu_bo_new>(sinLen) || !sout || !fits<agpu_bo_new>(soutLen)) return kIOReturnBadArgument;
        memcpy(sout, sin, sizeof(agpu_bo_new));
        return boNew((agpu_bo_new *)sout);
    case AGPU_BO_INFO:
        if (nin != 1 || !sout || !fits<agpu_bo_info>(soutLen)) return kIOReturnBadArgument;
        return boInfo(in[0], (agpu_bo_info *)sout);
    case AGPU_BO_CLOSE:
        if (nin != 1) return kIOReturnBadArgument;
        return boClose(in[0]);
    case AGPU_BO_CPU_PREP: {
        // VM_BIND model: the kernel does not know which BOs a job uses (as nouveau with VM_BIND). Nothing to wait for.
        if (nin != 2) return kIOReturnBadArgument;
        IOLockLock(lock);
        bool found = bos.get(in[0]) != nullptr;
        IOLockUnlock(lock);
        return found ? kIOReturnSuccess : kIOReturnNotFound;
    }
    case AGPU_CHANNEL_ALLOC:
        if (!fits<agpu_channel_alloc>(sinLen) || !sout || !fits<agpu_channel_alloc>(soutLen)) return kIOReturnBadArgument;
        memcpy(sout, sin, sizeof(agpu_channel_alloc));
        return chanAlloc((agpu_channel_alloc *)sout);
    case AGPU_CHANNEL_FREE:
        if (nin != 1) return kIOReturnBadArgument;
        return chanFree(in[0]);
    case AGPU_EXEC:
        if (!fits<agpu_exec>(sinLen)) return kIOReturnBadArgument;
        return exec((const agpu_exec *)sin);
    case AGPU_BO_EXPORT:
        if (nin != 1 || !sout || !fits<agpu_token>(soutLen)) return kIOReturnBadArgument;
        return boExport(in[0], (agpu_token *)sout);
    case AGPU_BO_IMPORT:
        if (!fits<agpu_token>(sinLen) || !sout || !fits<agpu_bo_info>(soutLen)) return kIOReturnBadArgument;
        return boImport((const agpu_token *)sin, (agpu_bo_info *)sout);
    case AGPU_BO_FROM_IOSURFACE:
        if (!fits<agpu_bo_from_iosurface>(sinLen) || !sout || !fits<agpu_bo_info>(soutLen)) return kIOReturnBadArgument;
        return boFromSurface((const agpu_bo_from_iosurface *)sin, (agpu_bo_info *)sout);
    case AGPU_BO_FROM_USER:
        if (!fits<agpu_bo_from_user>(sinLen) || !sout || !fits<agpu_bo_info>(soutLen)) return kIOReturnBadArgument;
        return boFromUser((const agpu_bo_from_user *)sin, (agpu_bo_info *)sout);
    case AGPU_SURFACE_WRITE_FENCE: {
        uint32_t esz = sizeof(agpu_surface_write_fence), n = sinLen / esz;
        if (!sinLen || sinLen % esz || n > kSyncMax) return kIOReturnBadArgument;
        return surfaceWriteFence((const agpu_surface_write_fence *)sin, n);
    }
    default:
        return kIOReturnBadArgument;
    }
}

// The calls that reach nvkm or the GPU as a whole (gpuconn.h, system sleep); deadOk: they only free, and still run
// after a wake that failed. GETPARAM and EXEC pass the gate inside, around their nvkm part only.
static bool gated(uint32_t sel, bool *deadOk)
{
    *deadOk = sel == AGPU_BO_CLOSE || sel == AGPU_CHANNEL_FREE;
    switch (sel) {
    case AGPU_VM_INIT: case AGPU_VM_BIND: case AGPU_BO_NEW: case AGPU_BO_CLOSE: case AGPU_BO_FROM_IOSURFACE:
    case AGPU_BO_FROM_USER: case AGPU_CHANNEL_ALLOC: case AGPU_CHANNEL_FREE:
        return true;
    default:
        return false;
    }
}

IOReturn AGPUConn::dispatch(uint32_t selector, AGPUArgs *args)
{
    if (selector >= AGPU_SELECTOR_LIMIT) return kIOReturnBadArgument;
    IOLockLock(lock);
    if (closing) { IOLockUnlock(lock); return kIOReturnNotAttached; }
    active++;
    IOLockUnlock(lock);
    bool deadOk, g = gated(selector, &deadOk);
    IOReturn rc = g ? gateEnter(gateWaitNs, deadOk) : kIOReturnSuccess;
    if (!rc) {
        rc = run(selector, args);
        if (g) gateLeave();
    }
    IOLockLock(lock);
    if (!--active && closing) IOLockWakeup(lock, &active, false);
    IOLockUnlock(lock);
    return rc;
}

// Channels first (their work finishes or is killed), then the VA space's bindings, BOs, the IOSurface cache and
// syncs, then the nvkm client.
void AGPUConn::teardown()
{
    IOLockLock(lock);
    if (closing) { IOLockUnlock(lock); return; }
    closing = true;
    IOLockUnlock(lock);
    gsync_kick();
    IOLockLock(lock);
    while (active) IOLockSleep(lock, &active, THREAD_UNINT);
    IOLockUnlock(lock);
    // what follows frees nvkm objects: not while the GPU sleeps (the wake always opens the gate, also a failed one)
    gateEnter(UINT64_MAX, true);
    for (uint32_t i = 0; i < chans.cap; i++) if (Chan *c = chans.take(i + 1)) chanDestroy(c);
    while (nbinds) {
        Bind b = binds[--nbinds];
        anv_gpu_unmap(conn, b.va, b.size);
        if (!--b.bo->binds && b.bo->closed) boRelease(b.bo);
    }
    for (uint32_t i = 0; i < bos.cap; i++) if (Bo *b = bos.take(i + 1)) boRelease(b);
    mk_timer_cancel_wait(surfTimer);
    surfCollect(true);
    sfr_drop_owner(sfrOwner);       // the display no longer waits for this connection's writes
    for (uint32_t i = 0; i < syncs.cap; i++) if (GSync *s = syncs.take(i + 1)) gsync_unref(s);
    if (conn) { anv_gpu_close(conn); conn = nullptr; }
    gateLeave();
}

void AGPUConn::destroy()
{
    teardown();
    IOLockLock(gateLock);
    for (AGPUConn **pp = &allConns; *pp; pp = &(*pp)->nextConn)
        if (*pp == this) { *pp = nextConn; break; }
    IOLockUnlock(gateLock);
    chans.destroy(); bos.destroy(); syncs.destroy();
    if (binds) IODelete(binds, Bind, bindCap);
    mk_timer_free(surfTimer);
    IOLockFree(lock);
    IOFree(this, sizeof(*this));
}
