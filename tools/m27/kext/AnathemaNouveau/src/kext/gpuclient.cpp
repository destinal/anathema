// gpuclient.cpp: the GPU user client (AnathemaGPU.h, docs/GPU-INTERFACE.md) on AnathemaNouveauGPU.
//
// A thin IOUserClient around one AGPUConn (gpuconn.cpp, where the interface's logic lives so the host tests run it),
// and the OS calls gpuconn.h asks for, on IOKit: copyin, wired system memory (IOBufferMemoryDescriptor), user ranges
// and IOSurfaces (IOMemoryDescriptor, prepared), CPU mappings. The opening rules, the class's shape and the
// mapping options are NVClean's gpuclient.cpp (destinal agent/nvclean-accel 33bf77d, MIT).
//
// IOSurface import (BO_FROM_IOSURFACE) is built only with -DANV_IOSURFACE_IMPORT and the symbols below: the surface
// getters it uses are known exports of IOSurface.kext (getMemoryDescriptor, getPlaneAddressFormat,
// getCompressionTypeOfPlane: gpu-cleanroom spec 17; AnathemaGA uses getMemoryDescriptor), but the lookup by ID
// (IOSurfaceRoot::lookupSurface, named in spec 12 without its signature or reference rule) and the trace-ID getter
// are not written down anywhere we may read. Without them AGPU_FEATURE_IOSURFACE stays clear and the call returns
// kIOReturnUnsupported; gpuconn.cpp's cache and checks are host-tested with fake surfaces.
// SPDX-License-Identifier: MIT
#include <IOKit/IOLib.h>
#include <IOKit/IOUserClient.h>
#include <IOKit/IOBufferMemoryDescriptor.h>
#include <sys/kauth.h>
#include <libkern/copyio.h>
#include "kext.h"
#include "gpu.h"
#include "gpuconn.h"
#include "driver_id.h"

static_assert(sizeof(IOUserClient) == 0xd8, "IOUserClient size differs from the 27.3 KDK");

// GM20x addresses 40 bits of system memory (nvkm's gm200 mmu dma_bits)
static const uint64_t kDmaMask = 0x000000FFFFFFF000ULL;

// ---- the OS calls of gpuconn.h -----------------------------------------------------------------------------------------
struct agpu_os_mem { IOMemoryDescriptor *md; };

extern "C" int agpu_os_copyin(void *, uint64_t uaddr, void *dst, uint64_t len)
{
    return copyin((user_addr_t)uaddr, dst, (size_t)len);
}

static agpu_os_mem *wrap(IOMemoryDescriptor *md)
{
    agpu_os_mem *m = IONew(agpu_os_mem, 1);
    if (!m) { md->complete(); md->release(); return nullptr; }
    m->md = md;
    return m;
}

// The pages of a prepared descriptor, refused if any is beyond what the GPU addresses.
static bool listPages(IOMemoryDescriptor *md, uint64_t size, uint64_t *pages)
{
    for (uint64_t off = 0; off < size; off += 4096) {
        addr64_t pa = md->getPhysicalSegment(off, nullptr, kIOMemoryMapperNone);
        if (!pa || (pa & ~kDmaMask & ~0xfffULL)) return false;
        pages[off / 4096] = pa & ~0xfffULL;
    }
    return true;
}

extern "C" agpu_os_mem *agpu_os_sysmem_alloc(uint64_t size, uint64_t *pages)
{
    IOBufferMemoryDescriptor *b = IOBufferMemoryDescriptor::inTaskWithPhysicalMask(kernel_task,
                                      kIODirectionInOut | kIOMemoryKernelUserShared, size, kDmaMask);
    if (!b) return nullptr;
    if (b->prepare() != kIOReturnSuccess) { b->release(); return nullptr; }
    bzero(b->getBytesNoCopy(), size);
    if (!listPages(b, size, pages)) { b->complete(); b->release(); return nullptr; }
    return wrap(b);
}

extern "C" IOReturn agpu_os_user_wire(void *task, uint64_t addr, uint64_t size, agpu_os_mem **out, uint64_t *pages)
{
    IOMemoryDescriptor *md = IOMemoryDescriptor::withAddressRange(addr, size, kIODirectionInOut, (task_t)task);
    if (!md) return kIOReturnNoMemory;
    IOReturn rc = md->prepare();
    if (rc) { md->release(); return rc == kIOReturnVMError ? kIOReturnBadArgument : rc; }
    if (!listPages(md, size, pages)) { md->complete(); md->release(); return kIOReturnNoResources; }
    return (*out = wrap(md)) ? kIOReturnSuccess : kIOReturnNoMemory;
}

extern "C" void agpu_os_mem_release(agpu_os_mem *m)
{
    if (!m) return;
    m->md->complete();
    m->md->release();
    IODelete(m, agpu_os_mem, 1);
}

#ifdef ANV_IOSURFACE_IMPORT
#if !defined(ANV_IOSURFACE_LOOKUP_SYM) || !defined(ANV_IOSURFACE_TRACE_SYM)
#error "ANV_IOSURFACE_IMPORT needs ANV_IOSURFACE_LOOKUP_SYM and ANV_IOSURFACE_TRACE_SYM (see the file comment)"
#endif
// IOSurface.kext's exports (spec 17 3a; AnathemaGA.cpp). The lookup is assumed to take the surface ID and the caller's
// task and to return a retained surface or null; confirm against the dirty team's note before building with it.
extern "C" IOMemoryDescriptor *sfc_getMemoryDescriptor(const void *s) asm("__ZNK9IOSurface19getMemoryDescriptorEv");
extern "C" uint32_t sfc_getPlaneAddressFormat(const void *s, uint32_t plane) asm("__ZNK9IOSurface21getPlaneAddressFormatEj");
extern "C" uint32_t sfc_getCompressionTypeOfPlane(const void *s, uint32_t plane) asm("__ZNK9IOSurface25getCompressionTypeOfPlaneEj");
extern "C" OSObject *sfc_lookup(IOService *root, uint32_t id, task_t task) asm(ANV_IOSURFACE_LOOKUP_SYM);
extern "C" uint64_t sfc_getTraceID(const void *s) asm(ANV_IOSURFACE_TRACE_SYM);

static IOService *surfaceRoot(void)
{
    static IOService *root;
    if (!root) {
        OSDictionary *m = IOService::serviceMatching("IOSurfaceRoot");
        if (m) { root = IOService::copyMatchingService(m); m->release(); }
    }
    return root;
}

static OSObject *lookup(void *task, uint32_t id, uint32_t plane, IOReturn *rc)
{
    IOService *root = surfaceRoot();
    OSObject *s = root ? sfc_lookup(root, id, (task_t)task) : nullptr;
    *rc = kIOReturnSuccess;
    if (!s) { *rc = kIOReturnNotFound; return nullptr; }
    // 1.0 imports whole surfaces only (plane 0); linear and uncompressed, as Apple's own mapper requires (spec 17 3a)
    if (plane || sfc_getPlaneAddressFormat(s, 0) || sfc_getCompressionTypeOfPlane(s, 0)) {
        s->release();
        *rc = kIOReturnBadArgument;
        return nullptr;
    }
    return s;
}

extern "C" bool agpu_os_has_iosurface(void) { return surfaceRoot() != nullptr; }

extern "C" IOReturn agpu_os_surface_lookup(void *task, uint32_t id, uint32_t plane, uint64_t *trace, uint64_t *size)
{
    IOReturn rc;
    OSObject *s = lookup(task, id, plane, &rc);
    if (!s) return rc;
    IOMemoryDescriptor *md = sfc_getMemoryDescriptor(s);
    *trace = sfc_getTraceID(s);
    *size = md ? md->getLength() : 0;
    s->release();
    return md ? kIOReturnSuccess : kIOReturnNotFound;
}

extern "C" IOReturn agpu_os_surface_wire(void *task, uint32_t id, uint32_t plane, agpu_os_mem **out, uint64_t **pages,
                                         uint64_t *npages)
{
    IOReturn rc;
    OSObject *s = lookup(task, id, plane, &rc);
    if (!s) return rc;
    IOMemoryDescriptor *md = sfc_getMemoryDescriptor(s);
    if (md) md->retain();
    s->release();
    if (!md) return kIOReturnNotFound;
    uint64_t size = md->getLength();
    if (!size || (size & 4095) || (rc = md->prepare())) { md->release(); return rc ? rc : kIOReturnBadArgument; }
    *npages = size / 4096;
    *pages = IONew(uint64_t, *npages);
    if (!*pages || !listPages(md, size, *pages)) {
        if (*pages) IODelete(*pages, uint64_t, *npages);
        *pages = nullptr;
        md->complete(); md->release();
        return kIOReturnNoResources;
    }
    return (*out = wrap(md)) ? kIOReturnSuccess : kIOReturnNoMemory;
}
#else
extern "C" bool agpu_os_has_iosurface(void) { return false; }
extern "C" IOReturn agpu_os_surface_lookup(void *, uint32_t, uint32_t, uint64_t *, uint64_t *) { return kIOReturnUnsupported; }
extern "C" IOReturn agpu_os_surface_wire(void *, uint32_t, uint32_t, agpu_os_mem **, uint64_t **, uint64_t *)
{
    return kIOReturnUnsupported;
}
#endif

// ---- the user client ------------------------------------------------------------------------------------------------------
class AnathemaNouveauGPUClient : public IOUserClient {
    OSDeclareDefaultStructors(AnathemaNouveauGPUClient)
    friend class AnathemaNouveauGPU;
    task_t task;
    IOLock *lock;               // conn against deviceDown
    AGPUConn *conn;
    uint32_t calls;
    AnathemaNouveauGPUClient *next;
    bool down;

public:
    bool init(task_t owningTask, anv_device *dev, IOReturn *rc);
    IOReturn clientClose() override;
    void free() override;
    IOReturn externalMethod(uint32_t selector, IOExternalMethodArguments *args, IOExternalMethodDispatch *dispatch,
                            OSObject *target, void *reference) override;
    IOReturn clientMemoryForType(UInt32 type, IOOptionBits *options, IOMemoryDescriptor **memory) override;
    void end();
    bool enter(AGPUConn **c);
    void leave();
    static void deviceDown(void);
};
OSDefineMetaClassAndStructors(AnathemaNouveauGPUClient, IOUserClient)

// Every open client, so that a device going down ends their connections first (nvkm must have no clients left).
static IOLock *gClientsLock;
static AnathemaNouveauGPUClient *gClients;

bool AnathemaNouveauGPUClient::init(task_t owningTask, anv_device *dev, IOReturn *rc)
{
    *rc = kIOReturnNoMemory;
    if (!IOUserClient::initWithTask(owningTask, nullptr, AGPU_CLIENT_TYPE, nullptr)) return false;
    task = owningTask;
    if (task) task_reference(task);
    if (!(lock = IOLockAlloc())) return false;
    conn = AGPUConn::create(dev, task, rc);
    return conn != nullptr;
}

// Root, WindowServer's user (88) and the console user's tasks, as AnathemaVirtGPU decides it (NVClean's rule).
IOReturn AnathemaNouveauGPU::newUserClient(task_t owningTask, void *securityID, UInt32 type, OSDictionary *properties,
                                           IOUserClient **handler)
{
    if (type != AGPU_CLIENT_TYPE) return IOService::newUserClient(owningTask, securityID, type, properties, handler);
    if (!up || !dev || !anv_gpu_ready(dev)) return kIOReturnNotReady;
    uid_t uid = kauth_cred_getuid(kauth_cred_get());
    if (uid != 0 && uid != 88 && IOUserClient::clientHasPrivilege(owningTask, kIOClientPrivilegeLocalUser) != kIOReturnSuccess)
        return kIOReturnNotPrivileged;
    if (!gClientsLock) gClientsLock = IOLockAlloc();
    if (!gClientsLock) return kIOReturnNoMemory;
    AnathemaNouveauGPUClient *c = OSTypeAlloc(AnathemaNouveauGPUClient);
    if (!c) return kIOReturnNoMemory;
    IOReturn rc;
    if (!c->init(owningTask, dev, &rc)) { c->release(); return rc ? rc : kIOReturnError; }
    if (!c->attach(this)) { c->release(); return kIOReturnError; }
    if (!c->start(this)) { c->detach(this); c->release(); return kIOReturnError; }
    IOLockLock(gClientsLock);
    c->next = gClients;
    gClients = c;
    IOLockUnlock(gClientsLock);
    *handler = c;
    return kIOReturnSuccess;
}

void AnathemaNouveauGPU::publishInterface()
{
    if (!dev || !anv_gpu_ready(dev)) return;
    setProperty(AGPU_SERVICE_PROPERTY, (unsigned long long)AGPU_ABI_MAJOR, 32);
    setProperty("IOUserClientClass", "AnathemaNouveauGPUClient");
    setProperty(DRV_PROP("GPUFeatures"), (unsigned long long)AGPUConn::features(dev), 64);
}

void AnathemaNouveauGPU::endClients() { AnathemaNouveauGPUClient::deviceDown(); }

// Ends the connection (its channels idle or are killed, its memory is freed): no new calls, the ones inside are woken
// and finish, then the object goes once no thread can still reach it.
void AnathemaNouveauGPUClient::end()
{
    IOLockLock(lock);
    down = true;
    AGPUConn *c = conn;
    IOLockUnlock(lock);
    if (!c) return;
    c->close();
    IOLockLock(lock);
    while (calls) IOLockSleep(lock, &calls, THREAD_UNINT);
    conn = nullptr;
    IOLockUnlock(lock);
    c->destroy();
}

// A call takes the connection for its duration; false: it is gone.
bool AnathemaNouveauGPUClient::enter(AGPUConn **c)
{
    IOLockLock(lock);
    *c = down ? nullptr : conn;
    if (*c) calls++;
    IOLockUnlock(lock);
    return *c != nullptr;
}

void AnathemaNouveauGPUClient::leave()
{
    IOLockLock(lock);
    if (!--calls && down) IOLockWakeup(lock, &calls, false);
    IOLockUnlock(lock);
}

void AnathemaNouveauGPUClient::deviceDown(void)
{
    if (!gClientsLock) return;
    for (;;) {
        IOLockLock(gClientsLock);
        AnathemaNouveauGPUClient *c = gClients;
        if (c) { gClients = c->next; c->next = nullptr; c->retain(); }
        IOLockUnlock(gClientsLock);
        if (!c) break;
        c->end();
        c->release();
    }
}

IOReturn AnathemaNouveauGPUClient::externalMethod(uint32_t selector, IOExternalMethodArguments *args,
                                                  IOExternalMethodDispatch *, OSObject *, void *)
{
    AGPUConn *c;
    if (!enter(&c)) return kIOReturnNoDevice;
    AGPUArgs a = {};
    a.scalarInput = args->scalarInput;
    a.scalarInputCount = args->scalarInputCount;
    a.structureInput = args->structureInput;
    a.structureInputSize = args->structureInputSize;
    a.scalarOutput = args->scalarOutput;
    a.scalarOutputCount = args->scalarOutputCount;
    a.structureOutput = args->structureOutput;
    a.structureOutputSize = args->structureOutputSize;
    a.descriptors = args->structureInputDescriptor || args->structureOutputDescriptor;
    IOReturn rc = c->dispatch(selector, &a);
    leave();
    args->structureOutputSize = a.structureOutputSize;
    return rc;
}

// IOConnectMapMemory64(type = map_handle). Cache mode set here: BAR1 write-combined, system memory cached.
IOReturn AnathemaNouveauGPUClient::clientMemoryForType(UInt32 type, IOOptionBits *options, IOMemoryDescriptor **memory)
{
    AGPUConn *c;
    if (!enter(&c)) return kIOReturnNoDevice;
    agpu_os_mem *sys = nullptr;
    uint64_t phys = 0, size = 0;
    IOMemoryDescriptor *md = nullptr;
    IOReturn rc = c->memoryForType(type, &sys, &phys, &size);
    if (!rc && sys) {
        md = sys->md;               // the BO keeps it while the handle lives; the mapping holds its own reference
        md->retain();
        *options = kIOMapDefaultCache;
    } else if (!rc) {
        md = IOMemoryDescriptor::withAddressRange(phys, size, kIODirectionInOut | kIOMemoryMapperNone, TASK_NULL);
        if (!md) rc = kIOReturnNoMemory;
        *options = kIOMapWriteCombineCache;
    }
    leave();
    if (rc) return rc;
    *memory = md;       // IOUserClient releases it after making the mapping
    return kIOReturnSuccess;
}

IOReturn AnathemaNouveauGPUClient::clientClose()
{
    if (gClientsLock) {
        IOLockLock(gClientsLock);
        for (AnathemaNouveauGPUClient **pp = &gClients; *pp; pp = &(*pp)->next)
            if (*pp == this) { *pp = next; break; }
        IOLockUnlock(gClientsLock);
    }
    end();
    if (!isInactive()) terminate();
    return kIOReturnSuccess;
}

void AnathemaNouveauGPUClient::free()
{
    if (lock && conn) {
        if (gClientsLock) {
            IOLockLock(gClientsLock);
            for (AnathemaNouveauGPUClient **pp = &gClients; *pp; pp = &(*pp)->next)
                if (*pp == this) { *pp = next; break; }
            IOLockUnlock(gClientsLock);
        }
        end();
    }
    if (lock) IOLockFree(lock);
    if (task) task_deallocate(task);
    IOUserClient::free();
}
