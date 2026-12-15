// virtio-gpu backend (QEMU -device virtio-vga or virtio-gpu-pci, 1af4:1050), 2D only, one framebuffer per output.
// It exists so a VM gets what the firmware framebuffer cannot give: mode changes, more than one display, and later
// display-change events (the guest follows the host window size).
// Written from the OASIS VIRTIO 1.2 specification: 4.1 (PCI transport), 2.7 (split virtqueues), 5.7 (GPU device).
// No GPL code.
//
// Two levels of state. VGPU is the device: register windows, the control queue, the command lock; the framebuffer
// on output 0 sets it up and every framebuffer shares it (reference counted). VHead is one output (scanout): its
// framebuffer memory (guest RAM, one physically contiguous block that IOFramebuffer hands out as the aperture), the
// host resource on it, and a lock held through a mode change.
//
// With blob resources (VIRTIO_GPU_F_RESOURCE_BLOB; QEMU: virtio-vga,blob=true, guest RAM in a memfd backend and
// /dev/udmabuf on the host) the host scans out of guest memory directly: one blob per output over its framebuffer,
// a mode change is one SET_SCANOUT_BLOB with the row length, and a refresh is a flush with no copy. Without them,
// each mode is a 2D resource backed by the same memory, and every refresh copies the frame to the host first.
//
// The host only sees what is flushed. WindowServer writes straight into the aperture (no display-pipe transaction
// runs), so AnathemaFB refreshes on a timer: each output keeps a shadow of what the host was last shown, compares
// the framebuffer with it in bands of rows, and flushes only the rows that changed (nothing at all when idle). The
// display pipe (AnathemaGA) also calls "AnathemaFBFlush" after a frame it copies in.
//
// Commands. Flushes (and 2D transfers) are queued without waiting: the queue has ASYNC_SLOTS request/response
// slots, reclaimed from the used ring as later submissions come by. Setup and mode changes wait for their own
// command, reaping whatever else completes meanwhile. Nothing spins a vCPU on a refresh.
#include "hw.h"
#include <IOKit/IOLocks.h>

namespace {
enum { CAP_COMMON = 1, CAP_NOTIFY = 2, CAP_ISR = 3, CAP_DEVICE = 4 };
// virtio_pci_common_cfg
enum {
	C_DFSEL = 0x00, C_DF = 0x04, C_GFSEL = 0x08, C_GF = 0x0c, C_NUMQ = 0x12, C_STATUS = 0x14,
	C_QSEL = 0x16, C_QSIZE = 0x18, C_QMSIX = 0x1a, C_QEN = 0x1c, C_QNOFF = 0x1e, C_QDESC = 0x20, C_QDRV = 0x28,
	C_QDEV = 0x30,
};
enum { ST_ACK = 1, ST_DRIVER = 2, ST_DRIVER_OK = 4, ST_FEATURES_OK = 8 };
enum : uint32_t {
	GET_DISPLAY_INFO = 0x0100, RES_CREATE_2D = 0x0101, RES_UNREF = 0x0102, SET_SCANOUT = 0x0103,
	RES_FLUSH = 0x0104, XFER_TO_HOST_2D = 0x0105, RES_ATTACH = 0x0106, RES_DETACH = 0x0107, GET_EDID = 0x010a,
	RES_CREATE_BLOB = 0x010c, SET_SCANOUT_BLOB = 0x010d,
	OK_NODATA = 0x1100, OK_DISPLAY_INFO = 0x1101, OK_EDID = 0x1104,
};
enum { FMT_B8G8R8X8 = 2 };     // the byte order of IOFramebuffer's 32-bit direct pixels (xRGB, little-endian)
enum { F_EDID = 1, F_BLOB = 3 };   // device feature bits
enum { BLOB_MEM_GUEST = 1 };
enum { QSIZE = 64, USED_OFF = 2048 };
enum { REQ = 0, RESP = 2048 }; // offsets in the command page (the synchronous command: descriptors 0 and 1)
enum { ASYNC_SLOTS = 31, SLOT_REQ = 96, SLOT_RESP = 32 };   // async slot i (1..31): descriptors 2i, 2i+1
static const uint32_t ALL_SLOTS = 0xfffffffeu;               // bits 1..31 (1u << 32 is undefined, and clang made it a trap)
enum { BAND = 16 };            // rows compared (and flushed) together
enum { MAX_HEADS = 16 };

struct Hdr { uint32_t type, flags; uint64_t fence; uint32_t ctx; uint8_t ring, pad[3]; } __attribute__((packed));
struct Rect { uint32_t x, y, w, h; } __attribute__((packed));
struct Desc { uint64_t addr; uint32_t len; uint16_t flags, next; } __attribute__((packed));
struct DisplayOne { Rect r; uint32_t enabled, flags; } __attribute__((packed));
struct RespDisplayInfo { Hdr h; DisplayOne pm[16]; } __attribute__((packed));
struct ReqCreate2D { Hdr h; uint32_t id, format, width, height; } __attribute__((packed));
struct ReqAttach { Hdr h; uint32_t id, nr; uint64_t addr; uint32_t len, pad; } __attribute__((packed));
struct ReqResource { Hdr h; uint32_t id, pad; } __attribute__((packed));
struct ReqScanout { Hdr h; Rect r; uint32_t scanout, id; } __attribute__((packed));
struct ReqXfer { Hdr h; Rect r; uint64_t offset; uint32_t id, pad; } __attribute__((packed));
struct ReqFlush { Hdr h; Rect r; uint32_t id, pad; } __attribute__((packed));
struct ReqEdid { Hdr h; uint32_t scanout, pad; } __attribute__((packed));
struct RespEdid { Hdr h; uint32_t size, pad; uint8_t edid[1024]; } __attribute__((packed));
struct ReqCreateBlob {
	Hdr h; uint32_t id, blobMem, blobFlags, nr; uint64_t blobId, size;
	uint64_t addr; uint32_t len, pad;      // the one memory entry
} __attribute__((packed));
struct ReqScanoutBlob {
	Hdr h; Rect r; uint32_t scanout, id, width, height, format, pad, strides[4], offsets[4];
} __attribute__((packed));
} // namespace

struct VGPU {
	IOPCIDevice *pci;
	IOMemoryMap *bar[6];
	volatile uint8_t *common, *notify, *devcfg;
	uint32_t notifyMul;
	uint16_t notifyOff;
	bool edid, blob;
	uint32_t scanouts;
	IOBufferMemoryDescriptor *qmem, *cmem, *amem;
	uint8_t *qva, *cva, *ava;
	uint64_t qpa, cpa, apa;
	uint32_t slotBusy;               // bit i: async slot i is on the queue
	bool syncDone;
	uint16_t qsize, availIdx, usedIdx;
	IOLock *lock;                    // one command at a time
	volatile SInt32 nextRes;
	uint32_t refs;                   // framebuffers sharing this device
	bool asleep;                     // S3: the device is off until the first output wakes it
	IOLock *wakeLock;
	DisplayOne display[16];
};

struct VHead {
	uint32_t index;                  // the scanout
	IOBufferMemoryDescriptor *fbmem;
	uint8_t *fbva;
	uint64_t fbpa, fbLen;
	IOLock *modeLock;                // held through a mode change; the refresh skips a frame meanwhile
	uint32_t blobRes;                // blob: the one resource over fbmem
	uint32_t res;                    // the resource on the scanout (blob: blobRes)
	uint32_t resW, resH;             // what a refresh covers: 2D, the resource (row length in pixels); blob, the mode
	uint32_t modeW, modeH, stride;   // the mode on the scanout
	uint8_t *shadow;                 // what the host was last shown (stride * modeH bytes)
	uint64_t shadowLen;
	bool fullNext;                   // the next refresh sends the whole frame (after a mode change)
};

static uint8_t c8(VGPU *g, int o) { return *(volatile uint8_t *)(g->common + o); }
static uint16_t c16(VGPU *g, int o) { return *(volatile uint16_t *)(g->common + o); }
static uint32_t c32(VGPU *g, int o) { return *(volatile uint32_t *)(g->common + o); }
static void w8(VGPU *g, int o, uint8_t v) { *(volatile uint8_t *)(g->common + o) = v; }
static void w16(VGPU *g, int o, uint16_t v) { *(volatile uint16_t *)(g->common + o) = v; }
static void w32(VGPU *g, int o, uint32_t v) { *(volatile uint32_t *)(g->common + o) = v; }
static void w64(VGPU *g, int o, uint64_t v) { w32(g, o, (uint32_t)v); w32(g, o + 4, (uint32_t)(v >> 32)); }

static IOBufferMemoryDescriptor *dmaAlloc(uint64_t len, uint8_t **va, uint64_t *pa)
{
	IOBufferMemoryDescriptor *m = IOBufferMemoryDescriptor::inTaskWithPhysicalMask(
	    kernel_task, kIODirectionInOut | kIOMemoryPhysicallyContiguous, (vm_size_t)len, 0x000FFFFFFFFFF000ULL);
	if (!m) return nullptr;
	if (m->prepare() != kIOReturnSuccess) { m->release(); return nullptr; }
	*va = (uint8_t *)m->getBytesNoCopy();
	*pa = m->getPhysicalSegment(0, nullptr, kIOMemoryMapperNone);
	bzero(*va, (size_t)len);
	return m;
}

static void dmaFree(IOBufferMemoryDescriptor *&m)
{
	if (!m) return;
	m->complete();
	m->release();
	m = nullptr;
}

static bool mapCap(VGPU *g, uint8_t bar, uint32_t off, volatile uint8_t **out)
{
	if (bar > 5) return false;
	if (!g->bar[bar]) {
		g->bar[bar] = g->pci->mapDeviceMemoryWithRegister((UInt8)(kIOPCIConfigBaseAddress0 + bar * 4), kIOMapInhibitCache);
		if (!g->bar[bar]) return false;
	}
	if (off >= g->bar[bar]->getLength()) return false;
	*out = (volatile uint8_t *)g->bar[bar]->getVirtualAddress() + off;
	return true;
}

// the vendor capabilities (ID 0x09) name the BAR and offset of each register window; walked by hand from the
// capability pointer, in whatever order the device links them
static bool findCaps(VGPU *g)
{
	uint8_t p = g->pci->configRead8(0x34) & 0xfc;
	for (int guard = 0; p && guard < 48; guard++) {
		uint8_t id = g->pci->configRead8(p), next = g->pci->configRead8(p + 1);
		if (id == 0x09) {
			uint8_t type = g->pci->configRead8(p + 3), bar = g->pci->configRead8(p + 4);
			uint32_t off = g->pci->configRead32(p + 8);
			if (type == CAP_COMMON && !g->common) mapCap(g, bar, off, &g->common);
			else if (type == CAP_DEVICE && !g->devcfg) mapCap(g, bar, off, &g->devcfg);
			else if (type == CAP_NOTIFY && !g->notify && mapCap(g, bar, off, &g->notify))
				g->notifyMul = g->pci->configRead32(p + 16);
		}
		p = next & 0xfc;
	}
	return g->common && g->notify && g->devcfg;
}

static bool setupControlQueue(VGPU *g)
{
	w16(g, C_QSEL, 0);
	uint16_t n = c16(g, C_QSIZE);
	if (!n) return false;
	if (n < QSIZE) return false;                // descriptors 0..63: the sync chain and 31 async ones
	g->qsize = QSIZE;
	w16(g, C_QSIZE, g->qsize);
	// one page: descriptors at 0, the driver (avail) ring after them, the device (used) ring at 2048
	if (!g->qmem) g->qmem = dmaAlloc(4096, &g->qva, &g->qpa);     // kept over a system sleep
	if (!g->qmem) return false;
	bzero(g->qva, 4096);
	g->availIdx = g->usedIdx = 0;
	g->slotBusy = 0;
	w64(g, C_QDESC, g->qpa);
	w64(g, C_QDRV, g->qpa + 16u * g->qsize);
	w64(g, C_QDEV, g->qpa + USED_OFF);
	w16(g, C_QMSIX, 0xffff);
	g->notifyOff = c16(g, C_QNOFF);
	w16(g, C_QEN, 1);
	return true;
}

// the used ring: the synchronous chain (head 0) sets syncDone, an async chain frees its slot. Under g->lock.
static void reap(VGPU *g)
{
	volatile uint16_t *usedIdx = (volatile uint16_t *)(g->qva + USED_OFF + 2);
	volatile uint32_t *ring = (volatile uint32_t *)(g->qva + USED_OFF + 4);
	while (g->usedIdx != *usedIdx) {
		uint32_t id = ring[2 * (g->usedIdx % g->qsize)];
		if (id == 0) g->syncDone = true;
		else if (id / 2 <= ASYNC_SLOTS) g->slotBusy &= ~(1u << (id / 2));
		g->usedIdx++;
	}
}

static void post(VGPU *g, uint16_t head)
{
	volatile uint16_t *avail = (volatile uint16_t *)(g->qva + 16u * g->qsize);
	avail[2 + g->availIdx % g->qsize] = head;
	__sync_synchronize();
	avail[1] = ++g->availIdx;
	__sync_synchronize();
	*(volatile uint16_t *)(g->notify + (uint32_t)g->notifyOff * g->notifyMul) = 0;
}

// one request, one response, waited for: descriptors 0 and 1 and the command page. The response is copied out to
// `out` under the lock (every output shares the command page).
static bool command(VGPU *g, const void *req, uint32_t reqLen, uint32_t respLen, uint32_t want, const char *what,
                    void *out = nullptr)
{
	IOLockLock(g->lock);
	memcpy(g->cva + REQ, req, reqLen);
	bzero(g->cva + RESP, respLen);
	Desc *d = (Desc *)g->qva;
	d[0].addr = g->cpa + REQ;  d[0].len = reqLen;  d[0].flags = 1; d[0].next = 1;   // NEXT
	d[1].addr = g->cpa + RESP; d[1].len = respLen; d[1].flags = 2; d[1].next = 0;   // WRITE
	g->syncDone = false;
	post(g, 0);
	uint32_t spins = 0;
	for (reap(g); !g->syncDone && spins++ < 400000; reap(g)) IODelay(5);      // up to 2 s
	bool done = g->syncDone;
	uint32_t type = ((Hdr *)(g->cva + RESP))->type;
	if (done && type == want && out) memcpy(out, g->cva + RESP, respLen);
	IOLockUnlock(g->lock);
	if (!done || type != want) {
		FB_LOG("virtio: %s %s (response 0x%x)", what, done ? "refused" : "timed out", type);
		return false;
	}
	return true;
}

// queued and not waited for (flush, transfer). A response is still required by the device; nobody reads it.
// When every slot is in flight the request waits for one (the host is behind, so a refresh can wait too).
static bool submit(VGPU *g, const void *req, uint32_t reqLen)
{
	if (reqLen > SLOT_REQ) return false;
	IOLockLock(g->lock);
	reap(g);
	uint32_t spins = 0;
	while (g->slotBusy == ALL_SLOTS && spins++ < 200000) { IODelay(5); reap(g); }
	uint32_t slot = 0;
	for (uint32_t i = 1; i <= ASYNC_SLOTS; i++)
		if (!(g->slotBusy & (1u << i))) { slot = i; break; }
	if (!slot) { IOLockUnlock(g->lock); FB_LOG("virtio: queue stuck"); return false; }
	uint64_t off = (uint64_t)(slot - 1) * (SLOT_REQ + SLOT_RESP);
	memcpy(g->ava + off, req, reqLen);
	Desc *d = (Desc *)g->qva;
	d[2 * slot].addr = g->apa + off;            d[2 * slot].len = reqLen;
	d[2 * slot].flags = 1;                      d[2 * slot].next = (uint16_t)(2 * slot + 1);
	d[2 * slot + 1].addr = g->apa + off + SLOT_REQ; d[2 * slot + 1].len = SLOT_RESP;
	d[2 * slot + 1].flags = 2;                  d[2 * slot + 1].next = 0;
	g->slotBusy |= 1u << slot;
	post(g, (uint16_t)(2 * slot));
	IOLockUnlock(g->lock);
	return true;
}

static Hdr hdr(uint32_t type) { Hdr h = {}; h.type = type; return h; }
static uint32_t newResourceId(VGPU *g) { return (uint32_t)OSIncrementAtomic(&g->nextRes) + 1; }

static bool displayInfo(VGPU *g)
{
	Hdr rq = hdr(GET_DISPLAY_INFO);
	RespDisplayInfo *r = IONew(RespDisplayInfo, 1);
	if (!r) return false;
	bool ok = command(g, &rq, sizeof rq, sizeof(RespDisplayInfo), OK_DISPLAY_INFO, "display info", r);
	if (ok) memcpy(g->display, r->pm, sizeof g->display);
	IODelete(r, RespDisplayInfo, 1);
	return ok;
}

static void syntheticTiming(FBMode &m, uint32_t w, uint32_t h)
{
	m = FBMode{};
	m.srcW = m.hActive = (uint16_t)w;
	m.srcH = m.vActive = (uint16_t)h;
	m.hBlank = (uint16_t)(w / 5); m.hSyncOff = (uint16_t)(w / 40); m.hSyncW = (uint16_t)(w / 20);
	m.vBlank = (uint16_t)(h / 25 + 3); m.vSyncOff = 3; m.vSyncW = 5;
	m.pclkKHz = (uint32_t)((uint64_t)(w + m.hBlank) * (h + m.vBlank) * 60 / 1000);
}

// Rows are padded to 256 bytes: WindowServer rounds the row length up whatever the framebuffer reports (at 1234
// pixels wide it wrote longer rows than 1234 * 4 and the picture sheared). A 2D host resource has no stride of its
// own, so it is as wide as the padded row and the scanout shows only the mode's part; a blob scanout takes the
// row length directly.
uint32_t virtioStride(uint32_t width) { return (width * 4 + 255) & ~255u; }

static VHead *headOf(FBHW *h) { return (VHead *)h->vhead; }

static bool headAlloc(FBHW *h, uint32_t index)
{
	VHead *v = IONew(VHead, 1);
	if (!v) return false;
	bzero(v, sizeof *v);
	v->index = index;
	v->modeLock = IOLockAlloc();
	h->vhead = v;
	h->head = index;
	return v->modeLock != nullptr;
}

// reset, features and the control queue
static bool bringUp(VGPU *g)
{
	w8(g, C_STATUS, 0);
	for (int i = 0; i < 1000 && c8(g, C_STATUS); i++) IODelay(10);
	w8(g, C_STATUS, ST_ACK);
	w8(g, C_STATUS, ST_ACK | ST_DRIVER);
	w32(g, C_DFSEL, 0); uint32_t f0 = c32(g, C_DF);
	w32(g, C_DFSEL, 1); uint32_t f1 = c32(g, C_DF);
	if (!(f1 & 1)) { FB_LOG("virtio: not a virtio 1.0 device (features %08x:%08x)", f1, f0); return false; }
	g->edid = f0 & (1u << F_EDID);
	g->blob = f0 & (1u << F_BLOB);
	w32(g, C_GFSEL, 0); w32(g, C_GF, (g->edid ? (1u << F_EDID) : 0) | (g->blob ? (1u << F_BLOB) : 0));
	w32(g, C_GFSEL, 1); w32(g, C_GF, 1);                      // VIRTIO_F_VERSION_1
	w8(g, C_STATUS, ST_ACK | ST_DRIVER | ST_FEATURES_OK);
	if (!(c8(g, C_STATUS) & ST_FEATURES_OK)) { FB_LOG("virtio: features refused"); return false; }
	if (!setupControlQueue(g)) { FB_LOG("virtio: no control queue"); return false; }
	w8(g, C_STATUS, ST_ACK | ST_DRIVER | ST_FEATURES_OK | ST_DRIVER_OK);
	return true;
}

// output 0: sets the device up (reset, features, control queue, display info)
bool virtioProbe(FBHW *h)
{
	VGPU *g = IONew(VGPU, 1);
	if (!g) return false;
	bzero(g, sizeof *g);
	g->pci = h->pci;
	g->refs = 1;
	h->virt = g;
	if (!headAlloc(h, 0)) return false;
	h->pci->setMemoryEnable(true);
	h->pci->setBusMasterEnable(true);
	if (!findCaps(g)) { FB_LOG("virtio: no common/notify/device capability"); return false; }
	if (!bringUp(g)) return false;
	g->scanouts = *(volatile uint32_t *)(g->devcfg + 8);
	if (g->scanouts > MAX_HEADS) g->scanouts = MAX_HEADS;
	g->cmem = dmaAlloc(4096, &g->cva, &g->cpa);
	g->amem = dmaAlloc(round_page(ASYNC_SLOTS * (SLOT_REQ + SLOT_RESP)), &g->ava, &g->apa);
	g->lock = IOLockAlloc();
	g->wakeLock = IOLockAlloc();
	if (!g->cmem || !g->amem || !g->lock || !g->wakeLock) return false;
	if (!displayInfo(g)) return false;
	FB_LOG("virtio: %u scanouts, edid %d, blob %d, scanout 0 %ux%u (%s)", g->scanouts, g->edid, g->blob,
	       g->display[0].r.w, g->display[0].r.h, g->display[0].enabled ? "enabled" : "disabled");
	return true;
}

static bool setMode(FBHW *h, uint32_t idx, bool clear);

uint32_t virtioScanouts(FBHW *h)
{
	VGPU *g = (VGPU *)h->virt;
	return g ? g->scanouts : 0;
}

// outputs 1..n-1: a framebuffer made by output 0's, sharing its device
bool virtioAttachHead(FBHW *h, FBHW *primary, uint32_t index)
{
	VGPU *g = (VGPU *)primary->virt;
	if (!g || index >= g->scanouts) return false;
	h->kind = kFBVirtio;
	h->pci = primary->pci;
	h->deviceID = primary->deviceID;
	h->flags = primary->flags;
	h->virt = g;
	g->refs++;
	return headAlloc(h, index);
}

// the output's EDID, with its serial number set to the output index: QEMU gives every output the same EDID, and
// macOS tells displays apart (and keeps their arrangement) by vendor, product and serial
static void readEdid(FBHW *h)
{
	VGPU *g = (VGPU *)h->virt;
	h->edidLen = 0;
	if (!g->edid) return;
	ReqEdid rq = {};
	rq.h = hdr(GET_EDID);
	rq.scanout = h->head;
	RespEdid *r = IONew(RespEdid, 1);
	if (!r) return;
	if (command(g, &rq, sizeof rq, sizeof(RespEdid), OK_EDID, "edid", r)) {
		uint32_t n = r->size < sizeof h->edid ? r->size : sizeof h->edid;
		memcpy(h->edid, r->edid, n);
		if (edidValid(h->edid)) {
			h->edidLen = n >= 256 && h->edid[126] ? 256 : 128;
			uint32_t serial = 0x414e0000u | h->head;          // "AN" + output
			memcpy(h->edid + 12, &serial, 4);
			uint8_t sum = 0;
			for (int i = 0; i < 127; i++) sum += h->edid[i];
			h->edid[127] = (uint8_t)(0x100 - sum);
		}
	}
	IODelete(r, RespEdid, 1);
}

// one resource over the output's framebuffer memory, for every mode (where the device has blobs)
static void createBlob(VGPU *g, VHead *v)
{
	v->blobRes = v->res = 0;
	if (!g->blob) return;
	ReqCreateBlob b = {};
	b.h = hdr(RES_CREATE_BLOB); b.id = newResourceId(g);
	b.blobMem = BLOB_MEM_GUEST; b.nr = 1; b.size = v->fbLen; b.addr = v->fbpa; b.len = (uint32_t)v->fbLen;
	if (command(g, &b, sizeof b, sizeof(Hdr), OK_NODATA, "create blob")) v->blobRes = v->res = b.id;
}

// modes, framebuffer memory and (blob) the output's resource, then the first mode on the scanout
bool virtioStart(FBHW *h)
{
	VGPU *g = (VGPU *)h->virt;
	VHead *v = headOf(h);
	readEdid(h);
	FBMode em[8], pref = {};
	uint32_t n = h->edidLen ? edidModes(h->edid, h->edidLen, em, 8, &pref) : 0;
	// mode 1 (the default): the host's preferred size from the EDID. QEMU builds that EDID from its window, which is
	// still the firmware's 640x480 VGA screen when this runs (xres/yres only seed it), so anything smaller than
	// 1024x768 means "not chosen yet" and the default is 1920x1080. The window then grows to the mode the guest sets.
	// (Following the window as it changes needs the display-change event: not handled yet.)
	if (pref.srcW && pref.srcH && pref.srcW * pref.srcH >= 1024u * 768 && pref.srcW <= 3840 && pref.srcH <= 2160)
		h->native = pref;
	else
		syntheticTiming(h->native, 1920, 1080);
	h->native.preferred = 1;
	// the framebuffer: as large as the default mode, which is also the largest one offered (a VM window shows a
	// bigger mode scaled down; WindowServer picked 3840x2160 when it was offered)
	uint64_t len = round_page((uint64_t)virtioStride(h->native.srcW) * h->native.srcH);
	v->fbmem = dmaAlloc(len, &v->fbva, &v->fbpa);
	if (!v->fbmem) {
		FB_LOG("virtio: output %u: no contiguous framebuffer memory (%llu KiB)", v->index, len >> 10);
		return false;
	}
	v->fbLen = len;
	v->shadow = (uint8_t *)IOMallocPageable((vm_size_t)len, PAGE_SIZE);
	v->shadowLen = v->shadow ? len : 0;
	h->apertureBase = v->fbpa;
	h->apertureLen = h->surfMax = v->fbLen;
	h->surfOffset = 0;
	h->stride = virtioStride(h->native.srcW);
	createBlob(g, v);
	h->modeCount = 0;
	h->modes[h->modeCount++] = h->native;
	for (uint32_t i = 0; i < n && h->modeCount < FB_MAX_MODES; i++) {
		if (em[i].srcW == h->native.srcW && em[i].srcH == h->native.srcH) continue;
		if (em[i].srcW > h->native.srcW || em[i].srcH > h->native.srcH) continue;
		em[i].preferred = 0;
		h->modes[h->modeCount++] = em[i];
	}
	addStdModes(h, h->native, false, h->native.srcW, h->native.srcH, h->surfMax);
	h->curMode = (uint32_t)-1;
	if (!virtioSetMode(h, 0)) return false;
	FB_LOG("virtio: output %u: EDID %u bytes, %u modes, %s, framebuffer %llu KiB at 0x%llx", v->index, h->edidLen,
	       h->modeCount, v->blobRes ? "blob" : "2D", v->fbLen >> 10, (unsigned long long)v->fbpa);
	return true;
}

// Blob: the same blob, scanned out at the new size and row length. 2D: a new resource of the padded width backed by
// the framebuffer memory goes on the scanout first, then the old one is released (the refresh takes the resource
// id under the mode lock, so it never flushes a released resource).
bool virtioSetMode(FBHW *h, uint32_t idx) { return setMode(h, idx, true); }

static bool setMode(FBHW *h, uint32_t idx, bool clear)
{
	VGPU *g = (VGPU *)h->virt;
	VHead *v = headOf(h);
	const FBMode &m = h->modes[idx];
	uint32_t stride = virtioStride(m.srcW);
	uint64_t bytes = (uint64_t)stride * m.srcH;
	if (bytes > v->fbLen) return false;
	IOLockLock(v->modeLock);
	bool ok = false;
	if (clear) bzero(v->fbva, (size_t)bytes);
	if (v->blobRes) {
		ReqScanoutBlob s = {};
		s.h = hdr(SET_SCANOUT_BLOB); s.r.w = m.srcW; s.r.h = m.srcH; s.scanout = v->index; s.id = v->blobRes;
		s.width = m.srcW; s.height = m.srcH; s.format = FMT_B8G8R8X8; s.strides[0] = stride;
		if ((ok = command(g, &s, sizeof s, sizeof(Hdr), OK_NODATA, "set scanout blob"))) {
			v->resW = m.srcW;
			v->resH = m.srcH;
		}
	} else do {
		uint32_t id = newResourceId(g), old = v->res;
		ReqCreate2D c = {};
		c.h = hdr(RES_CREATE_2D); c.id = id; c.format = FMT_B8G8R8X8; c.width = stride / 4; c.height = m.srcH;
		if (!command(g, &c, sizeof c, sizeof(Hdr), OK_NODATA, "create resource")) break;
		ReqAttach a = {};
		a.h = hdr(RES_ATTACH); a.id = id; a.nr = 1; a.addr = v->fbpa; a.len = (uint32_t)round_page(bytes);
		if (!command(g, &a, sizeof a, sizeof(Hdr), OK_NODATA, "attach backing")) break;
		ReqScanout s = {};
		s.h = hdr(SET_SCANOUT); s.r.w = m.srcW; s.r.h = m.srcH; s.scanout = v->index; s.id = id;
		if (!command(g, &s, sizeof s, sizeof(Hdr), OK_NODATA, "set scanout")) break;
		v->res = id; v->resW = stride / 4; v->resH = m.srcH;
		if (old) {
			ReqResource r = {};
			r.h = hdr(RES_DETACH); r.id = old;
			command(g, &r, sizeof r, sizeof(Hdr), OK_NODATA, "detach backing");
			r.h = hdr(RES_UNREF);
			command(g, &r, sizeof r, sizeof(Hdr), OK_NODATA, "unref resource");
		}
		ok = true;
	} while (0);
	if (ok) {
		h->stride = stride;
		h->curMode = idx;
		v->modeW = m.srcW; v->modeH = m.srcH; v->stride = stride;
		v->fullNext = true;
	}
	IOLockUnlock(v->modeLock);
	if (ok) virtioRefresh(h);
	return ok;
}

// rows y0..y1 of the output to the host, queued: 2D copies them into the host resource first, a blob is read in place
static bool sendRows(VGPU *g, VHead *v, uint32_t res, uint32_t y0, uint32_t y1)
{
	if (!v->blobRes) {
		ReqXfer x = {};
		x.h = hdr(XFER_TO_HOST_2D); x.r.y = y0; x.r.w = v->modeW; x.r.h = y1 - y0;
		x.offset = (uint64_t)y0 * v->stride; x.id = res;
		if (!submit(g, &x, sizeof x)) return false;
	}
	ReqFlush f = {};
	f.h = hdr(RES_FLUSH); f.r.y = y0; f.r.w = v->modeW; f.r.h = y1 - y0; f.id = res;
	return submit(g, &f, sizeof f);
}

// the whole output: the display pipe calls it after a frame it copied in
bool virtioFlush(FBHW *h)
{
	VHead *v = headOf(h);
	if (!v) return false;
	IOLockLock(v->modeLock);
	v->fullNext = true;
	IOLockUnlock(v->modeLock);
	return virtioRefresh(h);
}

// the refresh timer: the bands of rows that differ from the shadow go to the host as one span (none when idle)
bool virtioRefresh(FBHW *h)
{
	VGPU *g = (VGPU *)h->virt;
	VHead *v = headOf(h);
	if (!g || !v || !v->res || g->asleep) return false;
	if (!IOLockTryLock(v->modeLock)) return true;            // a mode change is running: the next tick shows it
	uint32_t res = v->res, mh = v->modeH, stride = v->stride;
	bool full = v->fullNext || !v->shadow;
	v->fullNext = false;
	uint32_t y0 = ~0u, y1 = 0;
	if (mh && stride) {
		if (full) {
			y0 = 0; y1 = mh;
			if (v->shadow) memcpy(v->shadow, v->fbva, (size_t)stride * mh);
		} else {
			for (uint32_t y = 0; y < mh; y += BAND) {
				uint32_t rows = mh - y < BAND ? mh - y : BAND;
				size_t off = (size_t)y * stride, len = (size_t)rows * stride;
				if (memcmp(v->fbva + off, v->shadow + off, len) == 0) continue;
				memcpy(v->shadow + off, v->fbva + off, len);
				if (y0 == ~0u) y0 = y;
				y1 = y + rows;
			}
		}
	}
	bool ok = true;
	if (y0 != ~0u) ok = sendRows(g, v, res, y0, y1);
	IOLockUnlock(v->modeLock);
	return ok;
}

// the BAR the firmware console draws into: virtio-vga's VGA memory (BAR0) on output 0; virtio-gpu-pci has none
bool virtioOwnsConsole(FBHW *h, uint64_t consoleBase)
{
	if (h->head != 0) return false;
	if (h->pci->configRead8(kIOPCIConfigClassCode + 2) != 0x03 || h->pci->configRead8(kIOPCIConfigClassCode + 1) != 0x00)
		return false;
	IODeviceMemory *b0 = h->pci->getDeviceMemoryWithRegister(kIOPCIConfigBaseAddress0);
	return b0 && consoleBase >= b0->getPhysicalAddress() && consoleBase < b0->getPhysicalAddress() + b0->getLength();
}

// output 0 resets the device (every output goes dark); another output only leaves its scanout
void virtioStop(FBHW *h)
{
	VGPU *g = (VGPU *)h->virt;
	VHead *v = headOf(h);
	if (!g || !g->common) return;
	if (h->head == 0) {
		w8(g, C_STATUS, 0);
	} else if (v) {
		ReqScanout s = {};
		s.h = hdr(SET_SCANOUT); s.scanout = v->index; s.id = 0;
		command(g, &s, sizeof s, sizeof(Hdr), OK_NODATA, "disable scanout");
	}
}

// S3, each output in turn: nothing is sent from here on
void virtioSleep(FBHW *h)
{
	VGPU *g = (VGPU *)h->virt;
	VHead *v = headOf(h);
	if (!g || !v) return;
	IOLockLock(g->wakeLock);
	g->asleep = true;
	IOLockUnlock(g->wakeLock);
	IOLockLock(v->modeLock);                                 // a refresh that had begun is through
	IOLockUnlock(v->modeLock);
}

// The host has forgotten everything: the first output to wake sets the device up, each one makes its resource again.
// The picture is still in our memory and goes out whole.
bool virtioWake(FBHW *h)
{
	VGPU *g = (VGPU *)h->virt;
	VHead *v = headOf(h);
	if (!g || !v) return false;
	IOLockLock(g->wakeLock);
	bool ok = true;
	if (g->asleep) {
		g->pci->setMemoryEnable(true);
		g->pci->setBusMasterEnable(true);
		ok = bringUp(g);
		g->asleep = !ok;
	}
	IOLockUnlock(g->wakeLock);
	if (!ok) return false;
	createBlob(g, v);
	return setMode(h, h->curMode, false);
}

void virtioFree(FBHW *h)
{
	VGPU *g = (VGPU *)h->virt;
	VHead *v = headOf(h);
	if (v) {
		dmaFree(v->fbmem);
		if (v->shadow) IOFreePageable(v->shadow, (vm_size_t)v->shadowLen);
		if (v->modeLock) IOLockFree(v->modeLock);
		IODelete(v, VHead, 1);
		h->vhead = nullptr;
	}
	if (!g) return;
	h->virt = nullptr;
	if (--g->refs) return;
	for (int i = 0; i < 6; i++) OSSafeReleaseNULL(g->bar[i]);
	dmaFree(g->qmem);
	dmaFree(g->cmem);
	dmaFree(g->amem);
	if (g->lock) IOLockFree(g->lock);
	if (g->wakeLock) IOLockFree(g->wakeLock);
	IODelete(g, VGPU, 1);
}
