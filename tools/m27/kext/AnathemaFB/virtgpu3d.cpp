// AnathemaVirtGPU: virtio-gpu 3D (VIRTIO_GPU_F_VIRGL with CONTEXT_INIT and RESOURCE_BLOB) for user space, so Mesa's
// Venus Vulkan driver can run on the host's GPU (QEMU -device virtio-vga-gl/virtio-gpu-gl-pci,venus=on,blob=on,
// hostmem=...). The device side (queue, requests) is hw_virtio.cpp; this file is what Linux's virtgpu DRM driver gives
// Mesa, behind an IOUserClient (AnathemaVirtGPU.h has the interface):
//   capsets (GET_CAPSET_INFO/GET_CAPSET), one context per connection (CTX_CREATE with the capset in context_init),
//   blob resources in guest memory or host memory (RESOURCE_CREATE_BLOB), host blobs mapped into the host-visible
//   region (RESOURCE_MAP_BLOB) and from there into the client's task, command streams (SUBMIT_3D) on the context's
//   rings, each with a fence (FLAG_FENCE | FLAG_INFO_RING_IDX); a fence completes when the device returns its request,
//   which it does when the host's timeline reaches it. Timeline sync objects (64-bit counters) live here: a submission
//   names the counters its fence sets, and clients wait on them (Mesa's vn_renderer_sync is exactly that).
// Written from the OASIS VIRTIO 1.2 specification (5.7) and Linux's public virtgpu uapi header for the semantics.
// No GPL code.
//
// Robustness against a buggy or hostile client: every handle is checked against the connection's own tables, sizes
// and counts are bounded before anything is allocated, user memory is only read through IOMemoryDescriptor, the
// connection's resources, syncs and context are torn down when it closes or its task dies, and a context is only
// destroyed on the host after its fences came back (or 5 s passed: then it is destroyed anyway and its fences are
// left to complete, or never, without touching the connection's memory).
// Known limit: the client gets the host-visible pages of its blobs mapped. A task that vm_remap()s that mapping keeps
// the pages after the blob is destroyed, and the region's offsets are reused by later blobs (its own or another
// client's). Linux ties the mapping's lifetime to the object; macOS gives a kext no hook for remapped device memory.
#include "virtio_gpu.h"
#include "AnathemaVirtGPU.h"
#include <IOKit/IOUserClient.h>
#include <kern/clock.h>
#include <mach/mach_time.h>

using namespace vgpu;

void vgSetQueueVector(VGPU *g, uint16_t vector);
uint16_t vgQueueVector(VGPU *g);

namespace {
struct ReqCapsetInfo { Hdr h; uint32_t index, pad; } __attribute__((packed));
struct RespCapsetInfo { Hdr h; uint32_t id, maxVer, maxSize, pad; } __attribute__((packed));
struct ReqCapset { Hdr h; uint32_t id, version; } __attribute__((packed));
struct ReqCtxCreate { Hdr h; uint32_t nlen, contextInit; char name[64]; } __attribute__((packed));
struct ReqCtxRes { Hdr h; uint32_t id, pad; } __attribute__((packed));
struct ReqSubmit { Hdr h; uint32_t size, pad; } __attribute__((packed));
struct ReqBlob { Hdr h; uint32_t id, blobMem, blobFlags, nr; uint64_t blobId, size; } __attribute__((packed));
struct ReqMapBlob { Hdr h; uint32_t id, pad; uint64_t offset; } __attribute__((packed));
struct RespMapInfo { Hdr h; uint32_t mapInfo, pad; } __attribute__((packed));
struct ReqResource { Hdr h; uint32_t id, pad; } __attribute__((packed));

// a guest blob's memory entries must fit one request's indirect table: 64 MiB is 16384 pages, 256 KiB of entries
enum { MAX_RES = 65536, MAX_SYNCS = 65536, MAX_GUEST_BLOB = 64u << 20 };
const uint64_t MAX_GUEST_TOTAL = 1ull << 30;
const uint64_t MAX_BLOB = 1ull << 36;
} // namespace

// ---- device-level 3D state (under g->lock unless said) -------------------------------------------------------

static void ctxUnref(VCtx *c)
{
	if (c && !--c->refs) IODelete(c, VCtx, 1);
}

static void syncUnref(VSync *s)
{
	if (s && !--s->refs) IODelete(s, VSync, 1);
}

static void resUnref(VRes *r)
{
	if (r && !--r->refs) IODelete(r, VRes, 1);
}

static void holesReset(VGPU *g)
{
	g->holeCount = 0;
	if (g->shmLen) g->holes[g->holeCount++] = {0, g->shmLen};
}

// first fit, page aligned; ~0 when the region is full
static uint64_t holeAlloc(VGPU *g, uint64_t len)
{
	for (uint32_t i = 0; i < g->holeCount; i++) {
		if (g->holes[i].len < len) continue;
		uint64_t off = g->holes[i].off;
		g->holes[i].off += len;
		g->holes[i].len -= len;
		if (!g->holes[i].len) {
			memmove(&g->holes[i], &g->holes[i + 1], (g->holeCount - i - 1) * sizeof g->holes[0]);
			g->holeCount--;
		}
		return off;
	}
	return ~0ull;
}

static void holeFree(VGPU *g, uint64_t off, uint64_t len)
{
	uint32_t i = 0;
	while (i < g->holeCount && g->holes[i].off < off) i++;
	bool left = i > 0 && g->holes[i - 1].off + g->holes[i - 1].len == off;
	bool right = i < g->holeCount && off + len == g->holes[i].off;
	if (left && right) {
		g->holes[i - 1].len += len + g->holes[i].len;
		memmove(&g->holes[i], &g->holes[i + 1], (g->holeCount - i - 1) * sizeof g->holes[0]);
		g->holeCount--;
	} else if (left) {
		g->holes[i - 1].len += len;
	} else if (right) {
		g->holes[i].off = off;
		g->holes[i].len += len;
	} else if (g->holeCount < VGPU_MAX_HOLES) {
		memmove(&g->holes[i + 1], &g->holes[i], (g->holeCount - i) * sizeof g->holes[0]);
		g->holes[i] = {off, len};
		g->holeCount++;
	} else {
		FB_LOG("virtgpu: host-visible map full of holes, %llu bytes at 0x%llx lost", len, off);
	}
}

// after every bring-up: capsets, an empty host-visible map, the interrupt vector again
void vg3dDeviceUp(VGPU *g)
{
	uint32_t n = *(volatile uint32_t *)(g->devcfg + 12);
	g->numCapsets = 0;
	for (uint32_t i = 0; i < n && g->numCapsets < VGPU_MAX_CAPSETS; i++) {
		ReqCapsetInfo rq = {};
		rq.h = vgHdr(GET_CAPSET_INFO);
		rq.index = i;
		RespCapsetInfo rs = {};
		if (!vgCommand(g, &rq, sizeof rq, sizeof rs, OK_CAPSET_INFO, "capset info", &rs)) continue;
		g->capsets[g->numCapsets].id = rs.id;
		g->capsets[g->numCapsets].maxVer = rs.maxVer;
		g->capsets[g->numCapsets].maxSize = rs.maxSize;
		g->numCapsets++;
		FB_LOG("virtgpu: capset %u: id %u, max version %u, max size %u", i, rs.id, rs.maxVer, rs.maxSize);
	}
	IOLockLock(g->lock);
	if (!g->holes) g->holes = IONew(VGPU::Hole, VGPU_MAX_HOLES);
	if (g->holes) holesReset(g);
	else g->shmLen = 0;
	IOLockUnlock(g->lock);
	if (g->irqMode == VGPU_IRQ_MSI) vgSetQueueVector(g, 0);
}

void vg3dDeviceLost(VGPU *g)
{
	FB_LOG("virtgpu: the device was set up again: every 3D context is gone");
}

// a fenced submission came back (or was abandoned): its ring has reached the fence, its syncs go up to their values,
// the resources it kept busy are idle unless a later fence has them
void vg3dComplete(VGPU *g, VReq *r)
{
	VFence *f = r->fence;
	if (!f) return;
	VCtx *c = f->ctx;
	if (r->respType != OK_NODATA) {
		c->errors++;
		if (r->respType) FB_LOG("virtgpu: context %u ring %u fence %llu: response 0x%x", c->id, f->ring, f->id, r->respType);
	}
	if (f->ring < 64 && c->ringDone[f->ring] < f->id) c->ringDone[f->ring] = f->id;
	if (g->fenceChains) g->fenceChains--;
	if (c->destroyed && g->strandedChains) g->strandedChains--;
	c->fencesDone++;
	if (c->pending) c->pending--;
	for (uint32_t i = 0; i < f->nsig; i++) {
		if (f->sig[i]->value < f->val[i]) f->sig[i]->value = f->val[i];
		syncUnref(f->sig[i]);
	}
	for (uint32_t i = 0; i < f->nbusy; i++) {
		if (f->busy[i]->busyFence == f->id) f->busy[i]->busyFence = 0;
		resUnref(f->busy[i]);
	}
	if (f->sig) IODelete(f->sig, VSync *, f->nsig);
	if (f->val) IODelete(f->val, uint64_t, f->nsig);
	if (f->busy) IODelete(f->busy, VRes *, f->nbusy);
	ctxUnref(c);
	IODelete(f, VFence, 1);
	r->fence = nullptr;
	IOLockWakeup(g->lock, &g->event, false);
}

// copy user memory of the calling client's task
static IOReturn fromUser(task_t task, uint64_t addr, void *dst, uint64_t len)
{
	if (!len) return kIOReturnSuccess;
	IOMemoryDescriptor *md = IOMemoryDescriptor::withAddressRange(addr, len, kIODirectionOut, task);
	if (!md) return kIOReturnVMError;
	IOReturn rc = md->prepare();
	if (rc == kIOReturnSuccess) {
		if (md->readBytes(0, dst, len) != len) rc = kIOReturnVMError;
		md->complete();
	}
	md->release();
	return rc;
}

// a wired kernel copy of a user command stream, for the device to read
// wired kernel memory for the device to read, in as few physical runs as the allocator gives (contiguous first)
static IOBufferMemoryDescriptor *devBuffer(uint64_t len)
{
	IOBufferMemoryDescriptor *b = IOBufferMemoryDescriptor::inTaskWithPhysicalMask(
	    kernel_task, kIODirectionOut | kIOMemoryPhysicallyContiguous, (vm_size_t)len, 0x000FFFFFFFFFF000ULL);
	if (!b) b = IOBufferMemoryDescriptor::inTaskWithOptions(kernel_task, kIODirectionOut, (vm_size_t)len, PAGE_SIZE);
	return b;
}

static IOBufferMemoryDescriptor *cmdFromUser(task_t task, uint64_t addr, uint32_t len, IOReturn *rc)
{
	IOBufferMemoryDescriptor *b = devBuffer(len);
	if (!b) { *rc = kIOReturnNoMemory; return nullptr; }
	if ((*rc = b->prepare()) != kIOReturnSuccess) { b->release(); return nullptr; }
	if ((*rc = fromUser(task, addr, b->getBytesNoCopy(), len)) != kIOReturnSuccess) {
		b->complete();
		b->release();
		return nullptr;
	}
	return b;
}

// ---- the service ------------------------------------------------------------------------------------------------

class AnathemaVirtGPU : public IOService {
	OSDeclareDefaultStructors(AnathemaVirtGPU)
public:
	VGPU *g;
	IOWorkLoop *wl;
	IOFilterInterruptEventSource *irq;
	bool setupIrq();
	void stopIrq();
	static bool irqFilter(OSObject *owner, IOFilterInterruptEventSource *src);
	static void irqAction(OSObject *owner, IOInterruptEventSource *src, int count);
	IOReturn newUserClient(task_t owningTask, void *securityID, UInt32 type, OSDictionary *properties,
	                       IOUserClient **handler) override;
	void free() override;
};
OSDefineMetaClassAndStructors(AnathemaVirtGPU, IOService)

bool AnathemaVirtGPU::irqFilter(OSObject *owner, IOFilterInterruptEventSource *)
{
	VGPU *g = ((AnathemaVirtGPU *)owner)->g;
	if (g->irqMode == VGPU_IRQ_INTX) {
		// the ISR register clears on read and lowers the line; 0 means another device on a shared line
		if (!g->isr || !(*g->isr & 3)) return false;
	}
	g->irqCount++;
	return true;
}

void AnathemaVirtGPU::irqAction(OSObject *owner, IOInterruptEventSource *, int)
{
	VGPU *g = ((AnathemaVirtGPU *)owner)->g;
	IOLockLock(g->lock);
	vgReap(g);
	IOLockUnlock(g->lock);
}

static bool msixEnabled(IOPCIDevice *pci)
{
	uint8_t p = pci->configRead8(0x34) & 0xfc;
	for (int guard = 0; p && guard < 48; guard++) {
		if (pci->configRead8(p) == 0x11) return pci->configRead16(p + 2) & 0x8000;
		p = pci->configRead8(p + 1) & 0xfc;
	}
	return false;
}

// A message-signalled interrupt where the PCI family offers one (virtio-pci has MSI-X only; the device then needs
// the queue's vector, table entry 0), else the INTx line with the ISR register. Without either, waits poll.
bool AnathemaVirtGPU::setupIrq()
{
	IOPCIDevice *pci = g->pci;
	wl = IOWorkLoop::workLoop();
	if (!wl) return false;
	int msiIndex = -1, type = 0;
	for (int i = 0; pci->getInterruptType(i, &type) == kIOReturnSuccess; i++)
		if (type & kIOInterruptTypePCIMessaged) { msiIndex = i; break; }
	for (int attempt = 0; attempt < 2; attempt++) {
		bool msi = attempt == 0 && msiIndex >= 0;
		if (attempt == 0 && !msi) continue;
		g->irqMode = msi ? VGPU_IRQ_MSI : VGPU_IRQ_INTX;
		if (msi) vgSetQueueVector(g, 0);
		else vgSetQueueVector(g, 0xffff);
		irq = IOFilterInterruptEventSource::filterInterruptEventSource(this, irqAction, irqFilter, pci, msi ? msiIndex : 0);
		if (!irq || wl->addEventSource(irq) != kIOReturnSuccess) {
			OSSafeReleaseNULL(irq);
			continue;
		}
		irq->enable();
		if (msi && (!msixEnabled(pci) || vgQueueVector(g) != 0)) {
			FB_LOG("virtgpu: MSI-X index %d not usable (enabled %d, vector 0x%x), trying INTx", msiIndex,
			       msixEnabled(pci), vgQueueVector(g));
			irq->disable();
			wl->removeEventSource(irq);
			OSSafeReleaseNULL(irq);
			continue;
		}
		FB_LOG("virtgpu: interrupts: %s (index %d)", msi ? "MSI-X" : "INTx", msi ? msiIndex : 0);
		return true;
	}
	g->irqMode = VGPU_IRQ_POLL;
	vgSetQueueVector(g, 0xffff);
	FB_LOG("virtgpu: no interrupt, waits poll");
	return false;
}

void AnathemaVirtGPU::stopIrq()
{
	if (irq) {
		irq->disable();
		if (wl) wl->removeEventSource(irq);
		OSSafeReleaseNULL(irq);
	}
	if (g) g->irqMode = VGPU_IRQ_POLL;
	OSSafeReleaseNULL(wl);
}

void AnathemaVirtGPU::free()
{
	stopIrq();
	IOService::free();
}

void vg3dPublish(IOService *fb, VGPU *g)
{
	if (!g->virgl || g->service) return;
	AnathemaVirtGPU *s = OSTypeAlloc(AnathemaVirtGPU);
	if (!s) return;
	s->g = g;
	if (!s->init() || !s->attach(fb)) { s->release(); return; }
	if (!s->start(fb)) { s->detach(fb); s->release(); return; }
	s->setupIrq();
	char ids[64] = "";
	for (uint32_t i = 0; i < g->numCapsets; i++) {
		char one[12];
		snprintf(one, sizeof one, "%s%u", i ? "," : "", g->capsets[i].id);
		strlcat(ids, one, sizeof ids);
	}
	s->setProperty("capsets", ids);
	s->setProperty("hostmem", g->shmLen, 64);
	s->setProperty("context-init", g->ctxInit);
	s->setProperty("interrupts", g->irqMode == VGPU_IRQ_MSI ? "MSI-X" : g->irqMode == VGPU_IRQ_INTX ? "INTx" : "polled");
	g->service = s;
	s->registerService();
	FB_LOG("virtgpu: 3D published: capsets %s, host-visible %llu MiB, context init %d", ids, g->shmLen >> 20, g->ctxInit);
}

void vg3dUnpublish(VGPU *g)
{
	AnathemaVirtGPU *s = (AnathemaVirtGPU *)g->service;
	if (!s) return;
	g->service = nullptr;
	s->stopIrq();
	s->terminate(kIOServiceSynchronous);
	s->release();
}

// sleeps on the device's completion event until done() holds, the deadline passes, the client closes or the thread
// is aborted. Under g->lock. Polls the queue as well (a lost interrupt costs 2 ms, not a hang).
template <typename F> static IOReturn waitUntil(VGPU *g, uint64_t timeoutNs, volatile bool *closing, F done)
{
	uint64_t end = ~0ull;
	if (timeoutNs != ~0ull) {
		uint64_t abs;
		nanoseconds_to_absolutetime(timeoutNs, &abs);
		end = mach_absolute_time() + abs;
		if (end < abs) end = ~0ull;
	}
	for (;;) {
		vgReap(g);
		if (done()) return kIOReturnSuccess;
		if (*closing) return kIOReturnAborted;
		uint64_t now = mach_absolute_time();
		if (now >= end) return kIOReturnTimeout;
		uint64_t step;
		clock_interval_to_deadline(g->irqMode == VGPU_IRQ_POLL ? 200 : 2000, kMicrosecondScale, &step);
		if (step > end) step = end;
		if (IOLockSleepDeadline(g->lock, &g->event, step, THREAD_ABORTSAFE) == THREAD_INTERRUPTED)
			return kIOReturnAborted;
	}
}

// ---- the user client ----------------------------------------------------------------------------------------------

struct ResEntry {
	VRes *res;
	uint32_t blobMem, blobFlags, gen;
	uint64_t size;                   // what the client asked for
	uint64_t span;                   // page rounded
	IOBufferMemoryDescriptor *guest; // GUEST / HOST3D_GUEST: the guest pages
	IOMemoryDescriptor *hostMd;      // mapped host blob: the host-visible pages
	IOMemoryMap *map;                // the mapping in the client's task
	uint64_t shmOff;                 // where in the host-visible region (valid when hostMd)
};

class AnathemaVirtGPUUserClient : public IOUserClient {
	OSDeclareDefaultStructors(AnathemaVirtGPUUserClient)
	task_t task;
	AnathemaVirtGPU *svc;
	VGPU *g;
	IOLock *lock;                    // the tables below
	VCtx *ctx;
	uint32_t numRings;
	ResEntry **res;                  // handle - 1
	uint32_t resCap;
	VSync **syncs;                   // handle - 1
	uint32_t syncCap;
	uint64_t guestBytes;
	uint32_t active;                 // calls in progress
	volatile bool closing;

	ResEntry *resGet(uint32_t h) { return h && h <= resCap ? res[h - 1] : nullptr; }
	VSync *syncGet(uint32_t h) { return h && h <= syncCap ? syncs[h - 1] : nullptr; }
	template <typename T> bool grow(T **&arr, uint32_t &cap, uint32_t max);
	void destroyRes(ResEntry *e);
	void teardown();
	bool ctxAlive() { return ctx && ctx->gen == g->generation && !ctx->lost; }

	IOReturn getParam(uint64_t p, uint64_t *v);
	IOReturn getCaps(uint32_t id, uint32_t ver, void *out, uint32_t *size);
	IOReturn contextInit(const anvgpu_ctx_param *p, uint32_t n);
	IOReturn createBlob(const anvgpu_create_blob *a, anvgpu_create_blob_out *out);
	IOReturn mapRes(uint32_t h, uint64_t *addr, uint64_t *size);
	IOReturn unmapRes(uint32_t h);
	IOReturn execbuffer(const anvgpu_execbuffer *e, uint64_t *fence);
	IOReturn waitRes(uint32_t h, uint32_t flags);
	IOReturn resInfo(uint32_t h, uint64_t *out);
	IOReturn resDestroy(uint32_t h);
	IOReturn syncCreate(uint64_t initial, uint64_t *h);
	IOReturn syncDestroy(uint32_t h);
	IOReturn syncSignal(const anvgpu_sync_point *p, uint32_t n);
	IOReturn syncQuery(const uint32_t *h, uint64_t *v, uint32_t n);
	IOReturn syncReset(const uint32_t *h, uint32_t n);
	IOReturn syncWait(const anvgpu_sync_wait *w, const anvgpu_sync_point *p, uint64_t *first);
	IOReturn dispatch(uint32_t selector, IOExternalMethodArguments *a);

public:
	bool initWithTask(task_t owningTask, void *securityID, UInt32 type, OSDictionary *properties) override;
	bool start(IOService *provider) override;
	IOReturn clientClose() override;
	void free() override;
	IOReturn externalMethod(uint32_t selector, IOExternalMethodArguments *args, IOExternalMethodDispatch *dispatch,
	                        OSObject *target, void *reference) override;
};
OSDefineMetaClassAndStructors(AnathemaVirtGPUUserClient, IOUserClient)

IOReturn AnathemaVirtGPU::newUserClient(task_t owningTask, void *securityID, UInt32 type, OSDictionary *properties,
                                        IOUserClient **handler)
{
	if (type != 0) return kIOReturnBadArgument;
	AnathemaVirtGPUUserClient *c = OSTypeAlloc(AnathemaVirtGPUUserClient);
	if (!c) return kIOReturnNoMemory;
	if (!c->initWithTask(owningTask, securityID, type, properties) || !c->attach(this)) {
		c->release();
		return kIOReturnError;
	}
	if (!c->start(this)) {
		c->detach(this);
		c->release();
		return kIOReturnError;
	}
	*handler = c;
	return kIOReturnSuccess;
}

bool AnathemaVirtGPUUserClient::initWithTask(task_t owningTask, void *securityID, UInt32 type, OSDictionary *properties)
{
	if (!IOUserClient::initWithTask(owningTask, securityID, type, properties)) return false;
	task = owningTask;
	lock = IOLockAlloc();
	return lock != nullptr;
}

bool AnathemaVirtGPUUserClient::start(IOService *provider)
{
	svc = OSDynamicCast(AnathemaVirtGPU, provider);
	if (!svc || !svc->g || !IOUserClient::start(provider)) return false;
	g = svc->g;
	return true;
}

template <typename T> bool AnathemaVirtGPUUserClient::grow(T **&arr, uint32_t &cap, uint32_t max)
{
	if (cap >= max) return false;
	uint32_t n = cap ? cap * 2 : 64;
	if (n > max) n = max;
	T **a = IONew(T *, n);
	if (!a) return false;
	bzero(a, sizeof(T *) * n);
	if (arr) {
		memcpy(a, arr, sizeof(T *) * cap);
		IODelete(arr, T *, cap);
	}
	arr = a;
	cap = n;
	return true;
}

IOReturn AnathemaVirtGPUUserClient::getParam(uint64_t p, uint64_t *v)
{
	switch (p) {
	case ANVGPU_PARAM_3D_FEATURES: *v = g->virgl; break;
	case ANVGPU_PARAM_CAPSET_QUERY_FIX: *v = 1; break;
	case ANVGPU_PARAM_RESOURCE_BLOB: *v = g->blob; break;
	case ANVGPU_PARAM_HOST_VISIBLE: *v = g->shmLen != 0; break;
	case ANVGPU_PARAM_CROSS_DEVICE: *v = 0; break;
	case ANVGPU_PARAM_CONTEXT_INIT: *v = g->ctxInit; break;
	case ANVGPU_PARAM_SUPPORTED_CAPSET_IDS: {
		uint64_t m = 0;
		for (uint32_t i = 0; i < g->numCapsets; i++)
			if (g->capsets[i].id < 64) m |= 1ull << g->capsets[i].id;
		*v = m;
		break;
	}
	case ANVGPU_PARAM_ABI: *v = ANVGPU_ABI; break;
	case ANVGPU_PARAM_HOSTMEM_SIZE: *v = g->shmLen; break;
	case ANVGPU_PARAM_IRQ_MODE: *v = (uint64_t)g->irqMode; break;
	case ANVGPU_PARAM_FENCES_DONE:
		IOLockLock(g->lock);
		*v = ctx ? ctx->fencesDone : 0;
		IOLockUnlock(g->lock);
		break;
	case ANVGPU_PARAM_INTERRUPTS: *v = g->irqCount; break;
	default: return kIOReturnBadArgument;
	}
	return kIOReturnSuccess;
}

IOReturn AnathemaVirtGPUUserClient::getCaps(uint32_t id, uint32_t ver, void *out, uint32_t *size)
{
	uint32_t i = 0;
	while (i < g->numCapsets && g->capsets[i].id != id) i++;
	if (i == g->numCapsets) return kIOReturnNotFound;
	uint32_t maxSize = g->capsets[i].maxSize;
	if (ver > g->capsets[i].maxVer) return kIOReturnBadArgument;
	if (maxSize + sizeof(Hdr) > RESP_MAX) {
		FB_LOG("virtgpu: capset %u is %u bytes, more than a response page holds", id, maxSize);
		return kIOReturnNoSpace;
	}
	ReqCapset rq = {};
	rq.h = vgHdr(GET_CAPSET);
	rq.id = id;
	rq.version = ver;
	uint8_t *buf = IONew(uint8_t, RESP_MAX);
	if (!buf) return kIOReturnNoMemory;
	bool ok = vgCommand(g, &rq, sizeof rq, (uint32_t)sizeof(Hdr) + maxSize, OK_CAPSET, "capset", buf);
	if (ok) {
		if (*size > maxSize) *size = maxSize;
		memcpy(out, buf + sizeof(Hdr), *size);
	}
	IODelete(buf, uint8_t, RESP_MAX);
	return ok ? kIOReturnSuccess : kIOReturnIOError;
}

IOReturn AnathemaVirtGPUUserClient::contextInit(const anvgpu_ctx_param *p, uint32_t n)
{
	if (!g->virgl) return kIOReturnUnsupported;
	uint32_t capset = 0, rings = 0;
	for (uint32_t i = 0; i < n; i++) {
		switch (p[i].param) {
		case ANVGPU_CTX_CAPSET_ID: {
			uint32_t k = 0;
			while (k < g->numCapsets && g->capsets[k].id != p[i].value) k++;
			if (k == g->numCapsets || !g->ctxInit) return kIOReturnBadArgument;
			capset = (uint32_t)p[i].value;
			break;
		}
		case ANVGPU_CTX_NUM_RINGS:
			if (p[i].value > ANVGPU_MAX_RINGS) return kIOReturnBadArgument;
			rings = (uint32_t)p[i].value;
			break;
		case ANVGPU_CTX_POLL_RINGS_MASK:
			break;                   // no events: waits are on sync objects
		default:
			return kIOReturnBadArgument;
		}
	}
	IOLockLock(lock);
	if (ctx) { IOLockUnlock(lock); return kIOReturnExclusiveAccess; }
	VCtx *c = IONew(VCtx, 1);
	if (!c) { IOLockUnlock(lock); return kIOReturnNoMemory; }
	bzero(c, sizeof *c);
	c->refs = 1;
	c->id = (uint32_t)OSIncrementAtomic(&g->nextCtx) + 1;
	c->gen = g->generation;
	ReqCtxCreate rq = {};
	rq.h = vgHdr(CTX_CREATE, c->id);
	rq.contextInit = capset & 0xff;
	snprintf(rq.name, sizeof rq.name, "anvgpu-%u", c->id);
	rq.nlen = (uint32_t)strlen(rq.name);
	if (!vgCommand(g, &rq, sizeof rq, sizeof(Hdr), OK_NODATA, "context create")) {
		IODelete(c, VCtx, 1);
		IOLockUnlock(lock);
		return kIOReturnIOError;
	}
	ctx = c;
	numRings = rings;
	IOLockUnlock(lock);
	return kIOReturnSuccess;
}

IOReturn AnathemaVirtGPUUserClient::createBlob(const anvgpu_create_blob *a, anvgpu_create_blob_out *out)
{
	if (!g->blob) return kIOReturnUnsupported;
	bool guest = a->blob_mem == ANVGPU_BLOB_MEM_GUEST || a->blob_mem == ANVGPU_BLOB_MEM_HOST3D_GUEST;
	bool host = a->blob_mem == ANVGPU_BLOB_MEM_HOST3D || a->blob_mem == ANVGPU_BLOB_MEM_HOST3D_GUEST;
	if (!guest && !host) return kIOReturnBadArgument;
	if (a->blob_flags & ~7u) return kIOReturnBadArgument;
	if (!a->size || a->size > MAX_BLOB) return kIOReturnBadArgument;
	if (a->blob_mem == ANVGPU_BLOB_MEM_GUEST && a->blob_id) return kIOReturnBadArgument;
	if (a->cmd_size > ANVGPU_EXEC_MAX_CMD || (a->cmd_size & 3)) return kIOReturnBadArgument;
	if ((host || a->cmd_size) && !ctxAlive()) return kIOReturnNotReady;
	uint64_t span = round_page(a->size);
	if (guest && span > MAX_GUEST_BLOB) return kIOReturnNoResources;

	IOReturn rc = kIOReturnSuccess;
	// the command stream that makes the host object (Venus: vkAllocateMemory), queued before the blob
	if (a->cmd_size) {
		IOBufferMemoryDescriptor *cmd = cmdFromUser(task, a->cmd, a->cmd_size, &rc);
		if (!cmd) return rc;
		ReqSubmit s = {};
		s.h = vgHdr(SUBMIT_3D, ctx->id);
		s.size = a->cmd_size;
		bool ok = vgCommand(g, &s, sizeof s, sizeof(Hdr), OK_NODATA, "submit (blob)", nullptr, cmd, a->cmd_size);
		cmd->complete();
		cmd->release();
		if (!ok) return kIOReturnIOError;
	}

	ResEntry *e = IONew(ResEntry, 1);
	VRes *vr = IONew(VRes, 1);
	if (!e || !vr) {
		if (e) IODelete(e, ResEntry, 1);
		if (vr) IODelete(vr, VRes, 1);
		return kIOReturnNoMemory;
	}
	bzero(e, sizeof *e);
	bzero(vr, sizeof *vr);
	vr->refs = 1;
	vr->id = vgNewResourceId(g);
	e->res = vr;
	e->blobMem = a->blob_mem;
	e->blobFlags = a->blob_flags;
	e->size = a->size;
	e->span = span;
	e->gen = g->generation;

	IOBufferMemoryDescriptor *entries = nullptr;
	uint32_t nr = 0;
	if (guest) {
		IOLockLock(lock);
		bool room = guestBytes + span <= MAX_GUEST_TOTAL;
		if (room) guestBytes += span;
		IOLockUnlock(lock);
		if (!room) { rc = kIOReturnNoResources; goto fail; }
		e->guest = IOBufferMemoryDescriptor::inTaskWithPhysicalMask(kernel_task, kIODirectionInOut, span,
		                                                             0x000FFFFFFFFFF000ULL);
		if (!e->guest || e->guest->prepare() != kIOReturnSuccess) { OSSafeReleaseNULL(e->guest); rc = kIOReturnNoMemory; goto fail; }
		bzero(e->guest->getBytesNoCopy(), span);
		// the pages as the device's memory entries, runs merged
		uint32_t runs = 0;
		for (int pass = 0; pass < 2; pass++) {
			MemEntry *m = pass ? (MemEntry *)entries->getBytesNoCopy() : nullptr;
			uint64_t off = 0, rp = 0, rl = 0;
			runs = 0;
			while (off < span) {
				IOByteCount len = 0;
				uint64_t pa = e->guest->getPhysicalSegment(off, &len, kIOMemoryMapperNone);
				if (!pa || !len) break;
				if (len > span - off) len = (IOByteCount)(span - off);
				if (rl && rp + rl == pa && rl + len < 0x80000000ull) rl += len;
				else {
					if (rl) { if (m) m[runs] = {rp, (uint32_t)rl, 0}; runs++; }
					rp = pa; rl = len;
				}
				off += len;
			}
			if (rl) { if (m) m[runs] = {rp, (uint32_t)rl, 0}; runs++; }
			if (!pass) {
				entries = devBuffer((uint64_t)runs * sizeof(MemEntry));
				if (!entries || entries->prepare() != kIOReturnSuccess) { OSSafeReleaseNULL(entries); rc = kIOReturnNoMemory; goto fail; }
			}
		}
		nr = runs;
	}
	{
		ReqBlob b = {};
		b.h = vgHdr(RES_CREATE_BLOB, host && ctx ? ctx->id : 0);
		b.id = vr->id;
		b.blobMem = a->blob_mem;
		b.blobFlags = a->blob_flags;
		b.nr = nr;
		b.blobId = a->blob_id;
		b.size = a->size;
		bool ok = vgCommand(g, &b, sizeof b, sizeof(Hdr), OK_NODATA, "create blob", nullptr, entries,
		                    (uint64_t)nr * sizeof(MemEntry));
		if (entries) { entries->complete(); OSSafeReleaseNULL(entries); }
		if (!ok) { rc = kIOReturnIOError; goto fail; }
	}
	if (ctxAlive()) {
		ReqCtxRes at = {};
		at.h = vgHdr(CTX_ATTACH, ctx->id);
		at.id = vr->id;
		vgCommand(g, &at, sizeof at, sizeof(Hdr), OK_NODATA, "attach resource");
	}
	IOLockLock(lock);
	{
		uint32_t h = 0;
		for (uint32_t i = 0; i < resCap && !h; i++)
			if (!res[i]) h = i + 1;
		if (!h && grow(res, resCap, MAX_RES)) {
			for (uint32_t i = 0; i < resCap && !h; i++)
				if (!res[i]) h = i + 1;
		}
		if (h) {
			res[h - 1] = e;
			out->handle = h;
			out->res_id = vr->id;
		}
		IOLockUnlock(lock);
		if (h) return kIOReturnSuccess;
		rc = kIOReturnNoResources;
		destroyRes(e);               // made on the host: taken down again
		return rc;
	}
fail:
	if (entries) { entries->complete(); entries->release(); }
	if (e->guest) {
		e->guest->complete();
		OSSafeReleaseNULL(e->guest);
	}
	if (guest) {
		IOLockLock(lock);
		guestBytes -= span;
		IOLockUnlock(lock);
	}
	IOLockLock(g->lock);
	resUnref(vr);
	IOLockUnlock(g->lock);
	IODelete(e, ResEntry, 1);
	return rc;
}

// the host side of a blob goes away after the client's view of it: user mapping, host-visible mapping, the context's
// attachment, the resource; guest pages are freed only once the device has let go of them
void AnathemaVirtGPUUserClient::destroyRes(ResEntry *e)
{
	bool live = e->gen == g->generation;
	OSSafeReleaseNULL(e->map);
	if (e->hostMd) {
		if (live) {
			ReqResource u = {};
			u.h = vgHdr(RES_UNMAP_BLOB, ctx ? ctx->id : 0);
			u.id = e->res->id;
			bool ok = vgCommand(g, &u, sizeof u, sizeof(Hdr), OK_NODATA, "unmap blob");
			IOLockLock(g->lock);
			if (ok && e->gen == g->generation) holeFree(g, e->shmOff, e->span);
			IOLockUnlock(g->lock);
		}
		OSSafeReleaseNULL(e->hostMd);
	}
	if (live) {
		ReqResource r = {};
		if (ctxAlive()) {
			r.h = vgHdr(CTX_DETACH, ctx->id);
			r.id = e->res->id;
			vgCommand(g, &r, sizeof r, sizeof(Hdr), OK_NODATA, "detach resource");
		}
		r.h = vgHdr(RES_UNREF);
		r.id = e->res->id;
		if (!vgCommand(g, &r, sizeof r, sizeof(Hdr), OK_NODATA, "unref blob") && e->guest) {
			// the device may still use the pages: they are kept (leaked) rather than reused under it
			FB_LOG("virtgpu: resource %u: guest pages kept, the device did not let go of them", e->res->id);
			e->guest = nullptr;
		}
	}
	if (e->guest) {
		e->guest->complete();
		OSSafeReleaseNULL(e->guest);
		IOLockLock(lock);
		guestBytes -= e->span;
		IOLockUnlock(lock);
	}
	IOLockLock(g->lock);
	resUnref(e->res);
	IOLockUnlock(g->lock);
	IODelete(e, ResEntry, 1);
}

IOReturn AnathemaVirtGPUUserClient::mapRes(uint32_t h, uint64_t *addr, uint64_t *size)
{
	IOLockLock(lock);
	ResEntry *e = resGet(h);
	IOReturn rc = kIOReturnSuccess;
	if (!e) rc = kIOReturnBadArgument;
	else if (!(e->blobFlags & ANVGPU_BLOB_FLAG_MAPPABLE)) rc = kIOReturnNotWritable;
	else if (e->gen != g->generation) rc = kIOReturnNotResponding;
	if (rc || e->map) {
		if (!rc) { *addr = e->map->getAddress(); *size = e->span; }
		IOLockUnlock(lock);
		return rc;
	}
	// (the table lock is held through the device commands: a concurrent destroy of this handle waits for it)
	if (e->blobMem == ANVGPU_BLOB_MEM_GUEST) {
		e->map = e->guest->createMappingInTask(task, 0, kIOMapAnywhere);
	} else {
		if (!e->hostMd) {
			if (!g->shmLen || !ctxAlive()) { IOLockUnlock(lock); return kIOReturnUnsupported; }
			IOLockLock(g->lock);
			uint64_t off = holeAlloc(g, e->span);
			IOLockUnlock(g->lock);
			if (off == ~0ull) { IOLockUnlock(lock); return kIOReturnNoResources; }
			ReqMapBlob m = {};
			m.h = vgHdr(RES_MAP_BLOB, ctx->id);
			m.id = e->res->id;
			m.offset = off;
			RespMapInfo mi = {};
			if (!vgCommand(g, &m, sizeof m, sizeof mi, OK_MAP_INFO, "map blob", &mi)) {
				IOLockLock(g->lock);
				holeFree(g, off, e->span);
				IOLockUnlock(g->lock);
				IOLockUnlock(lock);
				return kIOReturnIOError;
			}
			e->hostMd = IOMemoryDescriptor::withPhysicalAddress(g->shmPhys + off, e->span, kIODirectionInOut);
			e->shmOff = off;
			if (!e->hostMd) { IOLockUnlock(lock); return kIOReturnNoMemory; }      // unmapped on destroy
			uint32_t cache = mi.mapInfo & MAP_CACHE_MASK;
			e->hostMd->setTag(cache);
		}
		uint32_t cache = (uint32_t)e->hostMd->getTag();
		IOOptionBits opt = kIOMapAnywhere | (cache == MAP_CACHE_WC ? kIOMapWriteCombineCache :
		                                     cache == MAP_CACHE_UNCACHED ? kIOMapInhibitCache : kIOMapCopybackCache);
		e->map = e->hostMd->createMappingInTask(task, 0, opt);
	}
	if (!e->map) rc = kIOReturnVMError;
	else { *addr = e->map->getAddress(); *size = e->span; }
	IOLockUnlock(lock);
	return rc;
}

IOReturn AnathemaVirtGPUUserClient::unmapRes(uint32_t h)
{
	IOLockLock(lock);
	ResEntry *e = resGet(h);
	if (e) OSSafeReleaseNULL(e->map);
	IOLockUnlock(lock);
	return e ? kIOReturnSuccess : kIOReturnBadArgument;
}

IOReturn AnathemaVirtGPUUserClient::execbuffer(const anvgpu_execbuffer *x, uint64_t *fenceOut)
{
	if (x->flags & ~(uint32_t)ANVGPU_EXEC_RING_IDX) return kIOReturnBadArgument;
	if (x->cmd_size > ANVGPU_EXEC_MAX_CMD || (x->cmd_size & 3)) return kIOReturnBadArgument;
	if (x->num_bos > ANVGPU_EXEC_MAX_BOS || x->num_out_syncs > ANVGPU_EXEC_MAX_SYNCS) return kIOReturnBadArgument;
	uint32_t ring = (x->flags & ANVGPU_EXEC_RING_IDX) ? x->ring_idx : 0;
	IOReturn rc = kIOReturnSuccess;
	uint32_t *bos = nullptr;
	anvgpu_sync_point *pts = nullptr;
	IOBufferMemoryDescriptor *cmd = nullptr;
	VFence *f = nullptr;
	uint8_t inlineCmd[REQ_INLINE];
	bool small = x->cmd_size <= REQ_INLINE - sizeof(ReqSubmit);

	// room on the queue first (and without the table lock: what frees room may be another thread's submission)
	IOLockLock(g->lock);
	rc = ctx ? waitUntil(g, 5000000000ull, &closing, [&] {
		return ctx->pending < FENCE_MAX_PER_CTX && g->fenceChains < FENCE_MAX_CHAINS;
	}) : kIOReturnNotReady;
	IOLockUnlock(g->lock);
	if (rc == kIOReturnTimeout) {
		FB_LOG("virtgpu: context %u: no room for a fence (%u of its own, %u in all, %u stranded)", ctx->id, ctx->pending,
		       g->fenceChains, g->strandedChains);
		return kIOReturnNoResources;
	}
	if (rc) return rc;
	if (small) rc = fromUser(task, x->cmd, inlineCmd, x->cmd_size);
	else cmd = cmdFromUser(task, x->cmd, x->cmd_size, &rc);
	if (rc) return rc;
	if (x->num_bos) {
		bos = IONew(uint32_t, x->num_bos);
		if (!bos) { rc = kIOReturnNoMemory; goto out; }
		if ((rc = fromUser(task, x->bos, bos, (uint64_t)x->num_bos * 4))) goto out;
	}
	if (x->num_out_syncs) {
		pts = IONew(anvgpu_sync_point, x->num_out_syncs);
		if (!pts) { rc = kIOReturnNoMemory; goto out; }
		if ((rc = fromUser(task, x->out_syncs, pts, (uint64_t)x->num_out_syncs * sizeof *pts))) goto out;
	}
	f = IONew(VFence, 1);
	if (!f) { rc = kIOReturnNoMemory; goto out; }
	bzero(f, sizeof *f);
	if (x->num_out_syncs) {
		f->sig = IONew(VSync *, x->num_out_syncs);
		f->val = IONew(uint64_t, x->num_out_syncs);
		if (!f->sig || !f->val) { rc = kIOReturnNoMemory; goto out; }
		bzero(f->sig, sizeof(VSync *) * x->num_out_syncs);
	}
	if (x->num_bos) {
		f->busy = IONew(VRes *, x->num_bos);
		if (!f->busy) { rc = kIOReturnNoMemory; goto out; }
		bzero(f->busy, sizeof(VRes *) * x->num_bos);
	}

	// the handles, checked and taken under the table lock; the fence is made and queued under the device lock
	IOLockLock(lock);
	if (!ctxAlive()) rc = ctx ? kIOReturnNotResponding : kIOReturnNotReady;
	else if (numRings ? ring >= numRings : ring != 0) rc = kIOReturnBadArgument;
	for (uint32_t i = 0; !rc && i < x->num_out_syncs; i++)
		if (!syncGet(pts[i].handle)) rc = kIOReturnBadArgument;
	for (uint32_t i = 0; !rc && i < x->num_bos; i++)
		if (!resGet(bos[i])) rc = kIOReturnBadArgument;
	if (!rc) {
		IOLockLock(g->lock);
		for (uint32_t i = 0; i < x->num_out_syncs; i++) {
			f->sig[i] = syncGet(pts[i].handle);
			f->sig[i]->refs++;
			f->val[i] = pts[i].value;
		}
		f->nsig = x->num_out_syncs;
		for (uint32_t i = 0; i < x->num_bos; i++) {
			f->busy[i] = resGet(bos[i])->res;
			f->busy[i]->refs++;
		}
		f->nbusy = x->num_bos;
		f->ctx = ctx;
		ctx->refs++;
		f->ring = ring;
		IOLockUnlock(lock);
		VReq *r = vgReqGet(g);
		f->id = ++g->nextFence;
		ReqSubmit *s = (ReqSubmit *)r->va;
		bzero(s, sizeof *s);
		s->h = vgHdr(SUBMIT_3D, ctx->id);
		s->h.flags = FLAG_FENCE | (numRings ? FLAG_RING_IDX : 0);
		s->h.fence = f->id;
		s->h.ring = (uint8_t)ring;
		s->size = x->cmd_size;
		if (small) memcpy(r->va + sizeof *s, inlineCmd, x->cmd_size);
		r->reqLen = (uint32_t)sizeof *s + (small ? x->cmd_size : 0);
		r->respLen = sizeof(Hdr);
		if (cmd) { r->extra = cmd; r->extraLen = x->cmd_size; cmd = nullptr; }
		r->kind = K_FENCE;
		r->fence = f;
		for (uint32_t i = 0; i < f->nbusy; i++) f->busy[i]->busyFence = f->id;
		ctx->pending++;
		*fenceOut = f->id;
		f = nullptr;                 // the request owns it now
		if (!vgPost(g, r)) {
			// not queued (the device went away): finished as failed, so its syncs still go up
			r->respType = 0;
			vg3dComplete(g, r);
			vgReqPut(g, r);
			rc = kIOReturnNotResponding;
		}
		IOLockUnlock(g->lock);
	} else {
		IOLockUnlock(lock);
	}
out:
	if (f) {
		if (f->sig) IODelete(f->sig, VSync *, x->num_out_syncs);
		if (f->val) IODelete(f->val, uint64_t, x->num_out_syncs);
		if (f->busy) IODelete(f->busy, VRes *, x->num_bos);
		IODelete(f, VFence, 1);
	}
	if (cmd) { cmd->complete(); cmd->release(); }
	if (bos) IODelete(bos, uint32_t, x->num_bos);
	if (pts) IODelete(pts, anvgpu_sync_point, x->num_out_syncs);
	return rc;
}

IOReturn AnathemaVirtGPUUserClient::waitRes(uint32_t h, uint32_t flags)
{
	IOLockLock(lock);
	ResEntry *e = resGet(h);
	VRes *r = e ? e->res : nullptr;
	if (r) {
		IOLockLock(g->lock);
		r->refs++;
		IOLockUnlock(g->lock);
	}
	IOLockUnlock(lock);
	if (!r) return kIOReturnBadArgument;
	IOLockLock(g->lock);
	IOReturn rc;
	if (flags & ANVGPU_WAIT_NOWAIT) {
		vgReap(g);
		rc = r->busyFence ? kIOReturnBusy : kIOReturnSuccess;
	} else {
		rc = waitUntil(g, 15000000000ull, &closing, [&] { return r->busyFence == 0; });
		if (rc == kIOReturnTimeout) rc = kIOReturnBusy;
	}
	resUnref(r);
	IOLockUnlock(g->lock);
	return rc;
}

IOReturn AnathemaVirtGPUUserClient::resInfo(uint32_t h, uint64_t *out)
{
	IOLockLock(lock);
	ResEntry *e = resGet(h);
	if (e) {
		out[0] = e->res->id;
		out[1] = e->size;
		out[2] = e->blobMem;
		out[3] = e->blobFlags;
	}
	IOLockUnlock(lock);
	return e ? kIOReturnSuccess : kIOReturnBadArgument;
}

IOReturn AnathemaVirtGPUUserClient::resDestroy(uint32_t h)
{
	IOLockLock(lock);
	ResEntry *e = resGet(h);
	if (e) res[h - 1] = nullptr;
	IOLockUnlock(lock);
	if (!e) return kIOReturnBadArgument;
	destroyRes(e);
	return kIOReturnSuccess;
}

IOReturn AnathemaVirtGPUUserClient::syncCreate(uint64_t initial, uint64_t *out)
{
	VSync *s = IONew(VSync, 1);
	if (!s) return kIOReturnNoMemory;
	s->refs = 1;
	s->value = initial;
	IOLockLock(lock);
	uint32_t h = 0;
	for (uint32_t i = 0; i < syncCap && !h; i++)
		if (!syncs[i]) h = i + 1;
	if (!h && grow(syncs, syncCap, MAX_SYNCS)) {
		for (uint32_t i = 0; i < syncCap && !h; i++)
			if (!syncs[i]) h = i + 1;
	}
	if (h) syncs[h - 1] = s;
	IOLockUnlock(lock);
	if (!h) {
		IODelete(s, VSync, 1);
		return kIOReturnNoResources;
	}
	*out = h;
	return kIOReturnSuccess;
}

IOReturn AnathemaVirtGPUUserClient::syncDestroy(uint32_t h)
{
	IOLockLock(lock);
	VSync *s = syncGet(h);
	if (s) {
		syncs[h - 1] = nullptr;
		IOLockLock(g->lock);
		syncUnref(s);
		IOLockUnlock(g->lock);
	}
	IOLockUnlock(lock);
	return s ? kIOReturnSuccess : kIOReturnBadArgument;
}

IOReturn AnathemaVirtGPUUserClient::syncSignal(const anvgpu_sync_point *p, uint32_t n)
{
	IOLockLock(lock);
	for (uint32_t i = 0; i < n; i++)
		if (!syncGet(p[i].handle)) { IOLockUnlock(lock); return kIOReturnBadArgument; }
	IOLockLock(g->lock);
	for (uint32_t i = 0; i < n; i++) {
		VSync *s = syncGet(p[i].handle);
		if (s->value < p[i].value) s->value = p[i].value;
	}
	IOLockWakeup(g->lock, &g->event, false);
	IOLockUnlock(g->lock);
	IOLockUnlock(lock);
	return kIOReturnSuccess;
}

IOReturn AnathemaVirtGPUUserClient::syncQuery(const uint32_t *h, uint64_t *v, uint32_t n)
{
	IOLockLock(lock);
	for (uint32_t i = 0; i < n; i++)
		if (!syncGet(h[i])) { IOLockUnlock(lock); return kIOReturnBadArgument; }
	IOLockLock(g->lock);
	vgReap(g);
	for (uint32_t i = 0; i < n; i++) v[i] = syncGet(h[i])->value;
	IOLockUnlock(g->lock);
	IOLockUnlock(lock);
	return kIOReturnSuccess;
}

IOReturn AnathemaVirtGPUUserClient::syncReset(const uint32_t *h, uint32_t n)
{
	IOLockLock(lock);
	for (uint32_t i = 0; i < n; i++)
		if (!syncGet(h[i])) { IOLockUnlock(lock); return kIOReturnBadArgument; }
	IOLockLock(g->lock);
	for (uint32_t i = 0; i < n; i++) syncGet(h[i])->value = 0;
	IOLockUnlock(g->lock);
	IOLockUnlock(lock);
	return kIOReturnSuccess;
}

IOReturn AnathemaVirtGPUUserClient::syncWait(const anvgpu_sync_wait *w, const anvgpu_sync_point *p, uint64_t *first)
{
	uint32_t n = w->count;
	if (!n) return kIOReturnSuccess;
	VSync **s = IONew(VSync *, n);
	if (!s) return kIOReturnNoMemory;
	IOReturn rc = kIOReturnSuccess;
	IOLockLock(lock);
	for (uint32_t i = 0; i < n && !rc; i++)
		if (!syncGet(p[i].handle)) rc = kIOReturnBadArgument;
	if (!rc) {
		IOLockLock(g->lock);
		for (uint32_t i = 0; i < n; i++) {
			s[i] = syncGet(p[i].handle);
			s[i]->refs++;
		}
		IOLockUnlock(g->lock);
	}
	IOLockUnlock(lock);
	if (rc) { IODelete(s, VSync *, n); return rc; }
	bool all = w->flags & ANVGPU_SYNC_WAIT_ALL;
	IOLockLock(g->lock);
	rc = waitUntil(g, w->timeout_ns, &closing, [&] {
		for (uint32_t i = 0; i < n; i++) {
			bool ok = s[i]->value >= p[i].value;
			if (ok && !all) { *first = i; return true; }
			if (!ok && all) return false;
		}
		*first = 0;
		return all;
	});
	for (uint32_t i = 0; i < n; i++) syncUnref(s[i]);
	IOLockUnlock(g->lock);
	IODelete(s, VSync *, n);
	return rc;
}

IOReturn AnathemaVirtGPUUserClient::dispatch(uint32_t sel, IOExternalMethodArguments *a)
{
	const uint64_t *in = a->scalarInput;
	uint64_t *out = a->scalarOutput;
	uint32_t nin = a->scalarInputCount, nout = a->scalarOutputCount;
	const void *sin = a->structureInput;
	uint32_t sinLen = a->structureInputSize;
	if (a->structureInputDescriptor) return kIOReturnBadArgument;      // every input fits in 4 KiB
	switch (sel) {
	case ANVGPU_GETPARAM:
		if (nin != 1 || nout != 1) return kIOReturnBadArgument;
		return getParam(in[0], &out[0]);
	case ANVGPU_GET_CAPS: {
		if (nin != 2 || a->structureOutputDescriptor || !a->structureOutput) return kIOReturnBadArgument;
		uint32_t size = a->structureOutputSize;
		if (in[0] > 0xffffffffull || in[1] > 0xffffffffull) return kIOReturnBadArgument;
		IOReturn rc = getCaps((uint32_t)in[0], (uint32_t)in[1], a->structureOutput, &size);
		a->structureOutputSize = size;
		return rc;
	}
	case ANVGPU_CONTEXT_INIT:
		if (!sinLen || sinLen % sizeof(anvgpu_ctx_param) || sinLen > 8 * sizeof(anvgpu_ctx_param)) return kIOReturnBadArgument;
		return contextInit((const anvgpu_ctx_param *)sin, sinLen / sizeof(anvgpu_ctx_param));
	case ANVGPU_CREATE_BLOB:
		if (sinLen != sizeof(anvgpu_create_blob) || a->structureOutputSize < sizeof(anvgpu_create_blob_out) ||
		    !a->structureOutput)
			return kIOReturnBadArgument;
		a->structureOutputSize = sizeof(anvgpu_create_blob_out);
		return createBlob((const anvgpu_create_blob *)sin, (anvgpu_create_blob_out *)a->structureOutput);
	case ANVGPU_MAP:
		if (nin != 1 || nout != 2 || in[0] > 0xffffffffull) return kIOReturnBadArgument;
		return mapRes((uint32_t)in[0], &out[0], &out[1]);
	case ANVGPU_UNMAP:
		if (nin != 1 || in[0] > 0xffffffffull) return kIOReturnBadArgument;
		return unmapRes((uint32_t)in[0]);
	case ANVGPU_EXECBUFFER:
		if (sinLen != sizeof(anvgpu_execbuffer) || nout != 1) return kIOReturnBadArgument;
		return execbuffer((const anvgpu_execbuffer *)sin, &out[0]);
	case ANVGPU_WAIT:
		if (nin != 2 || in[0] > 0xffffffffull) return kIOReturnBadArgument;
		return waitRes((uint32_t)in[0], (uint32_t)in[1]);
	case ANVGPU_RESOURCE_INFO:
		if (nin != 1 || nout != 4 || in[0] > 0xffffffffull) return kIOReturnBadArgument;
		return resInfo((uint32_t)in[0], out);
	case ANVGPU_RESOURCE_DESTROY:
		if (nin != 1 || in[0] > 0xffffffffull) return kIOReturnBadArgument;
		return resDestroy((uint32_t)in[0]);
	case ANVGPU_SYNC_CREATE:
		if (nin != 1 || nout != 1) return kIOReturnBadArgument;
		return syncCreate(in[0], &out[0]);
	case ANVGPU_SYNC_DESTROY:
		if (nin != 1 || in[0] > 0xffffffffull) return kIOReturnBadArgument;
		return syncDestroy((uint32_t)in[0]);
	case ANVGPU_SYNC_SIGNAL:
		if (!sinLen || sinLen % sizeof(anvgpu_sync_point)) return kIOReturnBadArgument;
		return syncSignal((const anvgpu_sync_point *)sin, sinLen / sizeof(anvgpu_sync_point));
	case ANVGPU_SYNC_QUERY:
		if (!sinLen || sinLen % 4 || !a->structureOutput || a->structureOutputSize != sinLen * 2) return kIOReturnBadArgument;
		return syncQuery((const uint32_t *)sin, (uint64_t *)a->structureOutput, sinLen / 4);
	case ANVGPU_SYNC_RESET:
		if (!sinLen || sinLen % 4) return kIOReturnBadArgument;
		return syncReset((const uint32_t *)sin, sinLen / 4);
	case ANVGPU_SYNC_WAIT: {
		if (sinLen < sizeof(anvgpu_sync_wait) || nout != 1) return kIOReturnBadArgument;
		const anvgpu_sync_wait *w = (const anvgpu_sync_wait *)sin;
		if (w->count > ANVGPU_EXEC_MAX_SYNCS || sinLen != sizeof *w + w->count * sizeof(anvgpu_sync_point))
			return kIOReturnBadArgument;
		out[0] = 0;
		return syncWait(w, (const anvgpu_sync_point *)(w + 1), &out[0]);
	}
	default:
		return kIOReturnBadArgument;
	}
}

IOReturn AnathemaVirtGPUUserClient::externalMethod(uint32_t selector, IOExternalMethodArguments *args,
                                                   IOExternalMethodDispatch *, OSObject *, void *)
{
	if (selector >= ANVGPU_SELECTOR_COUNT || !g) return kIOReturnBadArgument;
	IOLockLock(lock);
	if (closing) { IOLockUnlock(lock); return kIOReturnNotAttached; }
	active++;
	IOLockUnlock(lock);
	IOReturn rc = dispatch(selector, args);
	IOLockLock(lock);
	if (!--active && closing) IOLockWakeup(lock, &active, false);
	IOLockUnlock(lock);
	return rc;
}

// The connection's objects, in the order the host wants them gone: resources (user mappings, host mappings,
// attachments), syncs, then the context once its fences are back.
void AnathemaVirtGPUUserClient::teardown()
{
	IOLockLock(lock);
	if (closing) { IOLockUnlock(lock); return; }
	closing = true;
	IOLockLock(g->lock);
	IOLockWakeup(g->lock, &g->event, false);           // waiters see closing and leave
	IOLockUnlock(g->lock);
	while (active) IOLockSleep(lock, &active, THREAD_UNINT);
	IOLockUnlock(lock);
	for (uint32_t i = 0; i < resCap; i++) {
		if (!res[i]) continue;
		ResEntry *e = res[i];
		res[i] = nullptr;
		destroyRes(e);
	}
	IOLockLock(g->lock);
	for (uint32_t i = 0; i < syncCap; i++) {
		if (syncs[i]) syncUnref(syncs[i]);
		syncs[i] = nullptr;
	}
	if (ctx) {
		volatile bool never = false;
		IOReturn rc = waitUntil(g, 5000000000ull, &never, [&] { return ctx->pending == 0; });
		if (rc) {
			// the host keeps those chains for ever (a ring without a queue, a hung GPU): counted, never reused
			ctx->destroyed = true;
			g->strandedChains += ctx->pending;
			FB_LOG("virtgpu: context %u: %u fences still out at close, %u chains stranded in all", ctx->id,
			       ctx->pending, g->strandedChains);
		}
	}
	VCtx *c = ctx;
	ctx = nullptr;
	IOLockUnlock(g->lock);
	if (c) {
		if (c->gen == g->generation) {
			ReqResource d = {};
			d.h = vgHdr(CTX_DESTROY, c->id);
			vgCommand(g, &d, sizeof(Hdr), sizeof(Hdr), OK_NODATA, "context destroy");
		}
		IOLockLock(g->lock);
		ctxUnref(c);
		IOLockUnlock(g->lock);
	}
}

IOReturn AnathemaVirtGPUUserClient::clientClose()
{
	if (g) teardown();
	if (!isInactive()) terminate();
	return kIOReturnSuccess;
}

void AnathemaVirtGPUUserClient::free()
{
	if (g && !closing) teardown();
	if (res) IODelete(res, ResEntry *, resCap);
	if (syncs) IODelete(syncs, VSync *, syncCap);
	if (lock) IOLockFree(lock);
	IOUserClient::free();
}
