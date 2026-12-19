// SPDX-License-Identifier: MIT
//
// The GPU user client (src/kext/gpuconn.cpp + gpusync.cpp over glue/anv_gpu.c) on the fake GM204, through the same
// dispatch the IOUserClient uses: every selector of AnathemaGPU.h with good and bad arguments, page-table entries read
// back from instance memory, GPFIFO entries and GP_PUT as the channel's memory and USERD hold them, completions when
// the fake plays the GPU (it walks the GPFIFO, executes the kernel's semaphore release and raises the non-stall
// interrupt), and a channel nvkm recovers after an MMU fault. The OS calls the user client needs (gpuconn.h agpu_os_*)
// are implemented here on the host's DMA arena; IOSurfaces are a small table of fake surfaces.
//
// PTE format used to check entries (nvkm's gf100 writer, subdev/mmu/vmmgf100.c): bit 0 valid, address >> 8 from bit 4,
// bit 32 volatile, aperture 34:33 (0 VRAM, 2 coherent system memory), kind 43:36; a gm200 sparse entry is VOL alone.
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <pthread.h>
#include <time.h>
#include <unistd.h>
#include <initializer_list>
extern "C" {
#include "host.h"
#include "tests.h"
}
#include "gpuconn.h"
#include "gpusync.h"

// ---- the OS side, on the host ------------------------------------------------------------------------------------------
struct agpu_os_mem { mk_dma *dma; int surface; };

static int g_sys_allocs, g_sys_frees, g_surface_wires, g_surface_releases;

extern "C" int agpu_os_copyin(void *task, uint64_t uaddr, void *dst, uint64_t len)
{
    (void)task;
    if (!uaddr) return -1;
    memcpy(dst, (const void *)(uintptr_t)uaddr, len);
    return 0;
}

extern "C" agpu_os_mem *agpu_os_sysmem_alloc(uint64_t size, uint64_t *pages)
{
    mk_dma *d = mk_dma_alloc(size, 0, MK_CACHE_DEFAULT, 64);
    if (!d) return nullptr;
    memset(mk_dma_va(d), 0, size);
    for (uint64_t i = 0; i < size / 4096; i++) pages[i] = mk_dma_page(d, i);
    agpu_os_mem *m = (agpu_os_mem *)calloc(1, sizeof(*m));
    m->dma = d;
    g_sys_allocs++;
    return m;
}

// "user memory": regions the test allocated from the DMA arena (the host has no other physical addresses)
static mk_dma *g_user[8];
static int g_nuser;

extern "C" IOReturn agpu_os_user_wire(void *task, uint64_t addr, uint64_t size, agpu_os_mem **out, uint64_t *pages)
{
    (void)task;
    for (int r = 0; r < g_nuser; r++) {
        uint64_t va = (uint64_t)(uintptr_t)mk_dma_va(g_user[r]);
        if (addr >= va && addr + size <= va + 64 * 4096) {
            for (uint64_t i = 0; i < size / 4096; i++) pages[i] = mk_dma_page(g_user[r], (addr - va) / 4096 + i);
            *out = (agpu_os_mem *)calloc(1, sizeof(agpu_os_mem));
            return kIOReturnSuccess;
        }
    }
    return kIOReturnBadArgument;
}

struct HostSurface { uint32_t id; uint64_t trace; mk_dma *d; uint32_t pages; int format, compression; };
static HostSurface g_surf[4];

static HostSurface *surface(uint32_t id)
{
    for (auto &s : g_surf) if (s.id == id && s.d) return &s;
    return nullptr;
}

extern "C" IOReturn agpu_os_surface_lookup(void *task, uint32_t id, uint32_t plane, uint64_t *trace, uint64_t *size)
{
    (void)task;
    HostSurface *s = surface(id);
    if (!s) return kIOReturnNotFound;
    if (plane || s->format || s->compression) return kIOReturnBadArgument;    // linear, uncompressed only
    *trace = s->trace;
    *size = s->pages * 4096ull;
    return kIOReturnSuccess;
}

extern "C" IOReturn agpu_os_surface_wire(void *task, uint32_t id, uint32_t plane, agpu_os_mem **out, uint64_t **pages,
                                         uint64_t *npages)
{
    (void)task; (void)plane;
    HostSurface *s = surface(id);
    if (!s) return kIOReturnNotFound;
    *pages = IONew(uint64_t, s->pages);
    for (uint32_t i = 0; i < s->pages; i++) (*pages)[i] = mk_dma_page(s->d, i);
    *npages = s->pages;
    *out = (agpu_os_mem *)calloc(1, sizeof(agpu_os_mem));
    (*out)->surface = 1;
    g_surface_wires++;
    return kIOReturnSuccess;
}

extern "C" bool agpu_os_has_iosurface(void) { return true; }

extern "C" void agpu_os_mem_release(agpu_os_mem *m)
{
    if (m->dma) { mk_dma_free(m->dma); g_sys_frees++; }
    if (m->surface) g_surface_releases++;
    free(m);
}

// ---- calling the user client ---------------------------------------------------------------------------------------------
static IOReturn call(AGPUConn *c, uint32_t sel, std::initializer_list<uint64_t> in, const void *sin, uint32_t sinLen,
                     uint64_t *out, uint32_t nout, void *sout, uint32_t *soutLen)
{
    AGPUArgs a = {};
    uint64_t scal[4] = {};
    uint32_t i = 0;
    for (uint64_t v : in) scal[i++] = v;
    a.scalarInput = scal;
    a.scalarInputCount = i;
    a.structureInput = sin;
    a.structureInputSize = sinLen;
    a.scalarOutput = out;
    a.scalarOutputCount = nout;
    a.structureOutput = sout;
    a.structureOutputSize = soutLen ? *soutLen : 0;
    IOReturn rc = c->dispatch(sel, &a);
    if (soutLen) *soutLen = a.structureOutputSize;
    return rc;
}

static IOReturn getparam(AGPUConn *c, uint64_t p, uint64_t *v) { return call(c, AGPU_GETPARAM, {p}, nullptr, 0, v, 1, nullptr, nullptr); }
static uint32_t syncNew(AGPUConn *c, uint64_t init)
{
    uint64_t h = 0;
    return call(c, AGPU_SYNC_CREATE, {init}, nullptr, 0, &h, 1, nullptr, nullptr) ? 0 : (uint32_t)h;
}
static uint64_t syncValue(AGPUConn *c, uint32_t h)
{
    uint64_t v = ~0ull;
    uint32_t len = 8;
    call(c, AGPU_SYNC_QUERY, {}, &h, 4, nullptr, 0, &v, &len);
    return v;
}
static IOReturn syncSignal(AGPUConn *c, uint32_t h, uint64_t v)
{
    agpu_sync_point p = { h, 0, v };
    return call(c, AGPU_SYNC_SIGNAL, {}, &p, sizeof(p), nullptr, 0, nullptr, nullptr);
}
static IOReturn syncWait(AGPUConn *c, const agpu_sync_point *p, uint32_t n, uint32_t flags, uint64_t timeout, uint64_t *first)
{
    struct { agpu_sync_wait w; agpu_sync_point p[8]; } a = {};
    a.w.timeout_ns = timeout; a.w.flags = flags; a.w.count = n;
    memcpy(a.p, p, n * sizeof(*p));
    uint64_t f = ~0ull;
    IOReturn rc = call(c, AGPU_SYNC_WAIT, {}, &a, sizeof(a.w) + n * sizeof(*p), &f, 1, nullptr, nullptr);
    if (first) *first = f;
    return rc;
}
static IOReturn boNew(AGPUConn *c, uint32_t domain, uint64_t size, uint32_t kind, agpu_bo_new *o)
{
    agpu_bo_new a = {};
    a.info.domain = domain; a.info.size = size; a.info.tile_flags = kind << 8;
    uint32_t len = sizeof(*o);
    return call(c, AGPU_BO_NEW, {}, &a, sizeof(a), nullptr, 0, o, &len);
}
static IOReturn bind(AGPUConn *c, const agpu_vm_bind_op *ops, uint32_t n, uint32_t flags = 0,
                     const agpu_sync *w = nullptr, uint32_t nw = 0, const agpu_sync *s = nullptr, uint32_t ns = 0)
{
    agpu_vm_bind b = {};
    b.op_count = n; b.flags = flags; b.wait_count = nw; b.sig_count = ns;
    b.wait_ptr = (uintptr_t)w; b.sig_ptr = (uintptr_t)s; b.op_ptr = (uintptr_t)ops;
    return call(c, AGPU_VM_BIND, {}, &b, sizeof(b), nullptr, 0, nullptr, nullptr);
}
static agpu_vm_bind_op mapOp(uint32_t bo, uint64_t va, uint64_t off, uint64_t range, uint32_t flags = 0)
{
    agpu_vm_bind_op o = {};
    o.op = AGPU_VM_BIND_OP_MAP; o.flags = flags; o.handle = bo; o.addr = va; o.bo_offset = off; o.range = range;
    return o;
}
static agpu_vm_bind_op unmapOp(uint64_t va, uint64_t range, uint32_t flags = 0)
{
    agpu_vm_bind_op o = {};
    o.op = AGPU_VM_BIND_OP_UNMAP; o.flags = flags; o.addr = va; o.range = range;
    return o;
}
static IOReturn exec(AGPUConn *c, uint32_t ch, const agpu_exec_push *p, uint32_t n, const agpu_sync *s = nullptr,
                     uint32_t ns = 0, const agpu_sync *w = nullptr, uint32_t nw = 0)
{
    agpu_exec e = {};
    e.channel = ch; e.push_count = n; e.wait_count = nw; e.sig_count = ns;
    e.push_ptr = (uintptr_t)p; e.sig_ptr = (uintptr_t)s; e.wait_ptr = (uintptr_t)w;
    return call(c, AGPU_EXEC, {}, &e, sizeof(e), nullptr, 0, nullptr, nullptr);
}

// what the PTE says
struct Pte { int found, shift; uint64_t raw; bool valid, vol; int aper, kind; uint64_t addr; };
static Pte pte(AGPUConn *c, uint64_t va)
{
    Pte p = {};
    uint64_t v = 0;
    int r = anv_gpu_debug_pte(c->nvConn(), va, &v, &p.shift);
    p.found = r;
    p.raw = v;
    p.valid = v & 1;
    p.vol = (v >> 32) & 1;
    p.aper = (v >> 33) & 3;
    p.kind = (v >> 36) & 0xff;
    p.addr = (v & 0xfffffff0ull) << 8;
    return p;
}

static char what[512];
#define CHECK(ok, ...) do { snprintf(what, sizeof(what), __VA_ARGS__); t_result((ok), what, nullptr); } while (0)

// ---- the fake plays the GPU: GPFIFO entries from GP_GET to GP_PUT -------------------------------------------------------
struct GpuRun {
    int entries;
    uint64_t va[16]; uint32_t len[16]; bool sync[16]; bool kernel[16];
    int setObjects; uint32_t setObjSubch[8], setObjClass[8];
    int releases; uint64_t relAddr; uint32_t relPayload, relOp;
    int nonstall;
};

static GpuRun runGpu(anv_gpu_chan *ch, bool interrupt = true)
{
    GpuRun r = {};
    anv_gpu_chan_debug d;
    anv_gpu_debug_chan(ch, &d);
    uint32_t sa = 0, sb = 0, sc = 0;
    for (uint32_t i = d.gp_get; i != d.gp_put; i = (i + 1) % ANV_GPU_GPFIFO_ENTRIES) {
        uint32_t e0 = d.gpfifo[i * 2], e1 = d.gpfifo[i * 2 + 1];
        uint64_t va = (e0 & ~3u) | (uint64_t)(e1 & 0xff) << 32;
        uint32_t len = ((e1 >> 10) & 0x1fffff) * 4;
        if (r.entries < 16) { r.va[r.entries] = va; r.len[r.entries] = len; r.sync[r.entries] = e1 >> 31; }
        bool kern = va >= d.block_va && va + len <= d.block_va + d.block_size;
        if (r.entries < 16) r.kernel[r.entries] = kern;
        r.entries++;
        if (!kern) continue;    // a user push: its methods are in user memory, not modelled
        const uint32_t *m = (const uint32_t *)(d.block + (va - d.block_va));
        for (uint32_t k = 0; k < len / 4;) {
            uint32_t hdr = m[k++], cnt = (hdr >> 16) & 0x1fff, sub = (hdr >> 13) & 7, mt = (hdr & 0xfff) << 2;
            if ((hdr >> 29) != 1) break;    // only incrementing methods are used
            for (uint32_t j = 0; j < cnt && k < len / 4; j++, mt += 4) {
                uint32_t data = m[k++];
                switch (mt) {
                case 0x0000: if (r.setObjects < 8) { r.setObjSubch[r.setObjects] = sub; r.setObjClass[r.setObjects] = data; } r.setObjects++; break;
                case 0x0010: sa = data; break;
                case 0x0014: sb = data; break;
                case 0x0018: sc = data; break;
                case 0x001c:
                    r.releases++; r.relAddr = (uint64_t)(sa & 0xff) << 32 | sb; r.relPayload = sc; r.relOp = data;
                    if ((data & 0xf) == 2 && r.relAddr >= d.block_va && r.relAddr + 4 <= d.block_va + d.block_size)
                        *(volatile uint32_t *)(d.block + (r.relAddr - d.block_va)) = sc;
                    break;
                case 0x0020: r.nonstall++; break;
                }
            }
        }
    }
    anv_gpu_debug_set_gp_get(ch, d.gp_put);
    if (interrupt && r.nonstall) fake_fifo_nonstall();
    return r;
}

static uint64_t nowMs(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return t.tv_sec * 1000ull + t.tv_nsec / 1000000; }

// ---- the tests ------------------------------------------------------------------------------------------------------------
static void params(AGPUConn *c)
{
    uint64_t v = 0, f = 0;
    IOReturn rc = getparam(c, AGPU_PARAM_ABI_VERSION, &v);
    CHECK(!rc && v == 0x10000, "GETPARAM(ABI_VERSION) = %#llx (1.0)", (unsigned long long)v);
    getparam(c, AGPU_PARAM_FEATURES, &f);
    const uint64_t want = AGPU_FEATURE_SPARSE | AGPU_FEATURE_ASYNC_BIND | AGPU_FEATURE_TILED | AGPU_FEATURE_VRAM_USED |
                          AGPU_FEATURE_COPY_QUEUE | AGPU_FEATURE_SYNC_TIMELINE | AGPU_FEATURE_SYNC_EXPORT |
                          AGPU_FEATURE_SYNC_TRANSFER | AGPU_FEATURE_WAIT_SUBMITTED | AGPU_FEATURE_BO_EXPORT |
                          AGPU_FEATURE_IOSURFACE | AGPU_FEATURE_USER_MEMORY | AGPU_FEATURE_EXEC |
                          AGPU_FEATURE_SURFACE_WRITE_FENCE;
    CHECK(f == want, "GETPARAM(FEATURES) = %#llx: sparse, async bind, tiled, VRAM used, copy queue, sync timeline/export/"
          "transfer/wait-submitted, BO export, IOSurface (host fake), user memory, EXEC, surface write fences; no "
          "compression, ZCULL (nvkm gives no ZCULL geometry), video, user submit, fixed maps", (unsigned long long)f);
    uint64_t drv = 0, ven = 0, dev = 0, chip = 0, fb = 0, bits = 0, gp = 0, bar = 0, t1 = 0, t2 = 0, tile = 0, bus = 0;
    getparam(c, AGPU_PARAM_DRIVER, &drv); getparam(c, AGPU_PARAM_PCI_VENDOR, &ven); getparam(c, AGPU_PARAM_PCI_DEVICE, &dev);
    getparam(c, AGPU_PARAM_CHIPSET_ID, &chip); getparam(c, AGPU_PARAM_FB_SIZE, &fb); getparam(c, AGPU_PARAM_VA_BITS, &bits);
    getparam(c, AGPU_PARAM_GPFIFO_ENTRIES, &gp); getparam(c, AGPU_PARAM_VRAM_BAR_SIZE, &bar);
    getparam(c, AGPU_PARAM_HAS_VMA_TILEMODE, &tile); getparam(c, AGPU_PARAM_BUS_TYPE, &bus);
    getparam(c, AGPU_PARAM_PTIMER_TIME, &t1); getparam(c, AGPU_PARAM_PTIMER_TIME, &t2);
    CHECK(drv == AGPU_DRIVER_NOUVEAU && ven == 0x10de && dev == 0x13c2 && chip == 0x124 && fb == 4ull << 30 && bits == 40 &&
          gp == 1024 && bar > 0 && bar <= FAKE_BAR1_SIZE && tile == 1 && bus == 2 && t2 > t1,
          "GETPARAM: driver %llu, %04llx:%04llx, chipset %#llx, FB %llu MiB, %llu VA bits, %llu GPFIFO entries, BAR1 %llu MiB, "
          "PTIMER moves", (unsigned long long)drv, (unsigned long long)ven, (unsigned long long)dev, (unsigned long long)chip,
          (unsigned long long)(fb >> 20), (unsigned long long)bits, (unsigned long long)gp, (unsigned long long)(bar >> 20));
    IOReturn ru = getparam(c, AGPU_PARAM_GRAPH_UNITS, &v);
    CHECK(!ru && v == (4ull | 13ull << 8 | 8ull << 32),
          "GRAPH_UNITS = %#llx: gr up on the fake (stand-in firmware): 4 GPCs (7:0), 13 TPCs (23:8), 8 ROPs (above 32), "
          "from gr's one-time init", (unsigned long long)v);
    CHECK(getparam(c, 0x1234, &v) == kIOReturnBadArgument &&
          call(c, AGPU_GETPARAM, {1, 2}, nullptr, 0, &v, 1, nullptr, nullptr) == kIOReturnBadArgument,
          "an unknown parameter and wrong argument counts are bad arguments");

    agpu_device_info di = {};
    uint32_t len = sizeof(di);
    IOReturn r2 = call(c, AGPU_DEVICE_INFO, {}, nullptr, 0, nullptr, 0, &di, &len);
    CHECK(!r2 && di.chipset == 0x124 && !strcmp(di.chip, "GM204") && !strcmp(di.name, "NVIDIA GM204 (10de:13c2)") &&
          di.vendor_id == 0x10de && di.device_id == 0x13c2 && di.subsystem_vendor_id == 0x10de && di.subsystem_id == 0x3160 &&
          di.pci_bus == 1 && di.vram_size == 4ull << 30 && di.revision == 0xa1 && di.gpc_count == 4 && di.tpc_count == 13,
          "DEVICE_INFO: \"%s\", chip %s, subsystem %04x:%04x, bus %u, rev %#x, %llu MiB, %u GPCs, %u TPCs", di.name, di.chip,
          di.subsystem_vendor_id, di.subsystem_id, di.pci_bus, di.revision, (unsigned long long)(di.vram_size >> 20),
          di.gpc_count, di.tpc_count);

    uint32_t cls[8] = {};
    len = sizeof(cls);
    r2 = call(c, AGPU_CLASS_LIST, {AGPU_ENGINE_COPY | AGPU_ENGINE_3D | AGPU_ENGINE_COMPUTE | AGPU_ENGINE_2D | AGPU_ENGINE_M2MF},
              nullptr, 0, nullptr, 0, cls, &len);
    CHECK(!r2 && len == 20 && cls[0] == 0xb0b5 && cls[1] == 0x902d && cls[2] == 0xa140 && cls[3] == 0xb197 &&
          cls[4] == 0xb1c0,
          "CLASS_LIST(copy|3D|compute|2D|M2MF) = {%#x, %#x, %#x, %#x, %#x} (%u bytes): copy, then gr's own table: 2D, "
          "inline-to-memory, Maxwell 3D (MAXWELL_B), compute (MAXWELL_COMPUTE_B)", cls[0], cls[1], cls[2], cls[3], cls[4],
          len);
    len = sizeof(cls);
    r2 = call(c, AGPU_CLASS_LIST, {AGPU_ENGINE_3D | AGPU_ENGINE_COMPUTE}, nullptr, 0, nullptr, 0, cls, &len);
    CHECK(!r2 && len == 8 && cls[0] == 0xb197 && cls[1] == 0xb1c0, "CLASS_LIST(3D|compute) = {%#x, %#x}", cls[0], cls[1]);
    agpu_zcull_info z;
    len = sizeof(z);
    CHECK(call(c, AGPU_GET_ZCULL_INFO, {}, nullptr, 0, nullptr, 0, &z, &len) == kIOReturnUnsupported,
          "GET_ZCULL_INFO stays unsupported with gr up: nvkm gives no ZCULL geometry (only FECS's image size), so the "
          "feature bit is off too");
    AGPUArgs none = {};
    CHECK(c->dispatch(0x7f, &none) == kIOReturnBadArgument && c->dispatch(AGPU_SELECTOR_LIMIT, &none) == kIOReturnBadArgument,
          "unknown selectors are refused");
}

static void syncs(AGPUConn *c, AGPUConn *c2)
{
    uint32_t a = syncNew(c, 5), b = syncNew(c, 0);
    CHECK(a && b && syncValue(c, a) == 5 && syncValue(c, b) == 0, "SYNC_CREATE with initial values 5 and 0; SYNC_QUERY reads them");
    syncSignal(c, a, 7);
    uint64_t v7 = syncValue(c, a);
    syncSignal(c, a, 3);
    CHECK(v7 == 7 && syncValue(c, a) == 7, "SYNC_SIGNAL moves a timeline up (7), never down (signal 3 leaves 7)");
    uint32_t hs[2] = { a, b };
    CHECK(!call(c, AGPU_SYNC_RESET, {}, hs, 4, nullptr, 0, nullptr, nullptr) && syncValue(c, a) == 0,
          "SYNC_RESET puts it back to 0");

    agpu_sync_point p[2] = { { a, 0, 1 }, { b, 0, 2 } };
    uint64_t first = 0, t0 = nowMs();
    IOReturn rc = syncWait(c, p, 2, 0, 20000000, &first);
    uint64_t dt = nowMs() - t0;
    CHECK(rc == kIOReturnTimeout && dt >= 15 && dt < 1000, "SYNC_WAIT(any) with nothing reached times out after its 20 ms (%llu ms)",
          (unsigned long long)dt);
    CHECK(syncWait(c, p, 2, 0, 0, nullptr) == kIOReturnTimeout, "SYNC_WAIT with timeout 0 polls");
    syncSignal(c, b, 2);
    rc = syncWait(c, p, 2, 0, 0, &first);
    CHECK(!rc && first == 1, "SYNC_WAIT(any) returns the index of the reached point (%llu)", (unsigned long long)first);
    CHECK(syncWait(c, p, 2, AGPU_SYNC_WAIT_ALL, 10000000, nullptr) == kIOReturnTimeout, "SYNC_WAIT(all) with one point missing times out");

    // a waiter sleeping in the kernel is woken by a signal from another thread
    struct Th { AGPUConn *c; uint32_t h; } th = { c, a };
    pthread_t t;
    pthread_create(&t, nullptr, [](void *x) -> void * { Th *th = (Th *)x; usleep(30000); syncSignal(th->c, th->h, 1); return nullptr; }, &th);
    t0 = nowMs();
    rc = syncWait(c, p, 2, AGPU_SYNC_WAIT_ALL, UINT64_MAX, nullptr);
    dt = nowMs() - t0;
    pthread_join(t, nullptr);
    CHECK(!rc && dt >= 20, "SYNC_WAIT(all, for ever) sleeps until another thread signals the last point (%llu ms)", (unsigned long long)dt);

    agpu_sync_point bad = { 999, 0, 1 };
    struct { agpu_sync_wait w; agpu_sync_point p; } badf = { { 0, 4, 1 }, { a, 0, 1 } };
    uint64_t f;
    CHECK(syncWait(c, &bad, 1, 0, 0, nullptr) == kIOReturnNotFound &&
          call(c, AGPU_SYNC_WAIT, {}, &badf, sizeof(badf), &f, 1, nullptr, nullptr) == kIOReturnBadArgument &&
          syncSignal(c, 999, 1) == kIOReturnNotFound,
          "bad handles are not found; unknown wait flags are bad arguments");

    // transfer: dst follows src; a binary destination is reset first
    uint32_t src = syncNew(c, 0), dst = syncNew(c, 0), bin = syncNew(c, 1);
    agpu_sync_transfer tr = { src, dst, 3, 10, 0, 0 };
    rc = call(c, AGPU_SYNC_TRANSFER, {}, &tr, sizeof(tr), nullptr, 0, nullptr, nullptr);
    agpu_sync_point sub = { dst, 0, 10 };
    IOReturn subNo = syncWait(c, &sub, 1, AGPU_SYNC_WAIT_SUBMITTED, 0, nullptr);
    uint64_t before = syncValue(c, dst);
    syncSignal(c, src, 3);
    CHECK(!rc && before == 0 && syncValue(c, dst) == 10 && subNo == kIOReturnTimeout,
          "SYNC_TRANSFER: dst goes to 10 when src reaches 3 (not before)");
    agpu_sync_transfer tb = { src, bin, 4, 0, 0, 0 };
    call(c, AGPU_SYNC_TRANSFER, {}, &tb, sizeof(tb), nullptr, 0, nullptr, nullptr);
    uint64_t reset = syncValue(c, bin);
    syncSignal(c, src, 4);
    CHECK(reset == 0 && syncValue(c, bin) == 1, "SYNC_TRANSFER to the binary point (0): dst is reset, then signalled at 1");

    // WAIT_SUBMITTED: a point is "submitted" once a signal for it is known to come
    uint32_t s2 = syncNew(c, 0), s3 = syncNew(c, 0);
    agpu_sync_point ps = { s3, 0, 5 };
    IOReturn r1 = syncWait(c, &ps, 1, AGPU_SYNC_WAIT_SUBMITTED, 0, nullptr);
    agpu_sync_transfer t3 = { s2, s3, 1, 5, 0, 0 };
    call(c, AGPU_SYNC_TRANSFER, {}, &t3, sizeof(t3), nullptr, 0, nullptr, nullptr);
    syncSignal(c, s2, 0);
    IOReturn r2 = syncWait(c, &ps, 1, AGPU_SYNC_WAIT_SUBMITTED, 0, nullptr);
    CHECK(r1 == kIOReturnTimeout && r2 == kIOReturnTimeout,
          "SYNC_WAIT(SUBMITTED): nothing known to come for the point yet: timeout");

    // export / import across connections
    agpu_token tok = {};
    uint32_t len = sizeof(tok);
    rc = call(c, AGPU_SYNC_EXPORT, {a}, nullptr, 0, nullptr, 0, &tok, &len);
    uint64_t h2 = 0;
    IOReturn ri = call(c2, AGPU_SYNC_IMPORT, {}, &tok, sizeof(tok), &h2, 1, nullptr, nullptr);
    syncSignal(c2, (uint32_t)h2, 42);
    uint64_t seen = syncValue(c, a);
    call(c, AGPU_SYNC_DESTROY, {a}, nullptr, 0, nullptr, 0, nullptr, nullptr);
    uint64_t h3 = 0;
    IOReturn ri2 = call(c2, AGPU_SYNC_IMPORT, {}, &tok, sizeof(tok), &h3, 1, nullptr, nullptr);
    agpu_token junk = {};
    junk.bytes[0] = 1;
    uint64_t hj;
    CHECK(!rc && !ri && h2 && seen == 42 && !ri2 && h3 && h3 != h2 &&
          call(c2, AGPU_SYNC_IMPORT, {}, &junk, sizeof(junk), &hj, 1, nullptr, nullptr) == kIOReturnNotFound &&
          call(c, AGPU_SYNC_DESTROY, {a}, nullptr, 0, nullptr, 0, nullptr, nullptr) == kIOReturnNotFound,
          "SYNC_EXPORT/IMPORT: the token names the object in another connection (a signal there shows here); it stays "
          "valid while any connection holds it; unknown tokens and destroyed handles are not found");
}

static void memory(AGPUConn *c, AGPUConn *c2, struct anv_device *dev)
{
    agpu_bo_new o = {};
    agpu_vm_bind_op op = mapOp(1, 0x100000, 0, 0x1000);
    agpu_channel_alloc ca = {};
    uint32_t len = sizeof(ca);
    ca.tt_ctxdma_handle = AGPU_ENGINE_RUNLIST_CE;
    CHECK(boNew(c, AGPU_BO_DOMAIN_VRAM, 4096, 0, &o) == kIOReturnNotReady && bind(c, &op, 1) == kIOReturnNotReady &&
          call(c, AGPU_CHANNEL_ALLOC, {}, &ca, sizeof(ca), nullptr, 0, &ca, &len) == kIOReturnNotReady,
          "BO_NEW, VM_BIND and CHANNEL_ALLOC before VM_INIT: not ready");
    agpu_vm_init vi = { 1ull << 39, 1ull << 39 }, small = { 1ull << 39, 4096 };
    IOReturn bad = call(c2, AGPU_VM_INIT, {}, &small, sizeof(small), nullptr, 0, nullptr, nullptr);
    IOReturn rc = call(c, AGPU_VM_INIT, {}, &vi, sizeof(vi), nullptr, 0, nullptr, nullptr);
    IOReturn again = call(c, AGPU_VM_INIT, {}, &vi, sizeof(vi), nullptr, 0, nullptr, nullptr);
    IOReturn rc2 = call(c2, AGPU_VM_INIT, {}, &vi, sizeof(vi), nullptr, 0, nullptr, nullptr);
    CHECK(!rc && !rc2 && again == kIOReturnBadArgument && bad == kIOReturnBadArgument,
          "VM_INIT {1<<39, 1<<39} (NVK's), once per connection; a kernel range too small for channels is refused");

    uint64_t used0 = 0, used1 = 0;
    getparam(c, AGPU_PARAM_VRAM_USED, &used0);
    agpu_bo_new vr = {}, gt = {}, tiled = {};
    rc = boNew(c, AGPU_BO_DOMAIN_VRAM | AGPU_BO_DOMAIN_MAPPABLE, 1 << 20, 0, &vr);
    IOReturn rcg = boNew(c, AGPU_BO_DOMAIN_GART, 64 << 10, 0, &gt);
    IOReturn rct = boNew(c, AGPU_BO_DOMAIN_VRAM, 256 << 10, 0xfe, &tiled);
    getparam(c, AGPU_PARAM_VRAM_USED, &used1);
    CHECK(!rc && vr.info.handle && vr.info.domain == (AGPU_BO_DOMAIN_VRAM | AGPU_BO_DOMAIN_MAPPABLE) && vr.info.size == 1 << 20 &&
          vr.info.map_handle == vr.info.handle && !rcg && gt.info.domain == AGPU_BO_DOMAIN_GART && !rct &&
          tiled.info.tile_flags == 0xfe00 && used1 - used0 >= (1 << 20) + (256 << 10),
          "BO_NEW: VRAM (1 MiB, handle %u), GART (64 KiB, handle %u), VRAM with kind 0xfe; VRAM_USED grew by %llu KiB",
          vr.info.handle, gt.info.handle, (unsigned long long)((used1 - used0) >> 10));
    agpu_bo_info bi = {};
    len = sizeof(bi);
    rc = call(c, AGPU_BO_INFO, {vr.info.handle}, nullptr, 0, nullptr, 0, &bi, &len);
    CHECK(!rc && bi.size == vr.info.size && bi.domain == vr.info.domain && bi.handle == vr.info.handle,
          "BO_INFO matches BO_NEW's answer");
    CHECK(boNew(c, 0x40, 4096, 0, &o) == kIOReturnBadArgument && boNew(c, 0, 4096, 0, &o) == kIOReturnBadArgument &&
          boNew(c, AGPU_BO_DOMAIN_VRAM, 0, 0, &o) == kIOReturnBadArgument &&
          boNew(c, AGPU_BO_DOMAIN_VRAM, 4096, 0xff, &o) != kIOReturnSuccess &&
          call(c, AGPU_BO_INFO, {77}, nullptr, 0, nullptr, 0, &bi, &len) == kIOReturnNotFound &&
          call(c, AGPU_BO_CPU_PREP, {vr.info.handle, 0}, nullptr, 0, nullptr, 0, nullptr, nullptr) == kIOReturnSuccess,
          "BO_NEW refuses unknown domains, no domain, size 0 and an invalid kind; BO_INFO of a bad handle; BO_CPU_PREP returns at once");

    // CPU mappings: VRAM through BAR1, whose PTE points at the BO's VRAM
    agpu_os_mem *sys = nullptr;
    uint64_t phys = 0, size = 0, ppte = 0;
    int shift = 0;
    rc = c->memoryForType(vr.info.handle, &sys, &phys, &size);
    uint64_t vram = anv_gpu_debug_bo_vram(c->nvBo(vr.info.handle));
    int pr = anv_gpu_debug_bar1_pte(dev, phys - FAKE_BAR1_PHYS, &ppte, &shift);
    CHECK(!rc && !sys && phys >= FAKE_BAR1_PHYS && phys + size <= FAKE_BAR1_PHYS + FAKE_BAR1_SIZE && size == 1 << 20 && !pr &&
          (ppte & 1) && ((ppte & 0xfffffff0ull) << 8) == vram && ((ppte >> 33) & 3) == 0,
          "map of the VRAM BO: BAR1 range %#llx (+%llu KiB) whose PTE maps VRAM %#llx", (unsigned long long)phys,
          (unsigned long long)(size >> 10), (unsigned long long)vram);
    rc = c->memoryForType(gt.info.handle, &sys, &phys, &size);
    CHECK(!rc && sys && sys->dma && !phys && c->memoryForType(99, &sys, &phys, &size) == kIOReturnNotFound,
          "map of the GART BO: its own wired pages (mapped cached); an unknown map handle is not found");

    // VM_BIND
    const uint64_t VA = 0x200000000ull;
    agpu_vm_bind_op ops[3] = { mapOp(vr.info.handle, VA, 0x1000, 0x10000), mapOp(vr.info.handle, VA + 0x100000, 0x20000, 0x40000),
                               mapOp(gt.info.handle, VA + 0x200000, 0, 0x10000) };
    rc = bind(c, ops, 3);
    Pte p0 = pte(c, VA), p1 = pte(c, VA + 0xf000), pb = pte(c, VA + 0x100000), pg = pte(c, VA + 0x201000), pn = pte(c, VA + 0x10000);
    anv_gpu_chan_debug none;
    (void)none;
    CHECK(!rc && p0.valid && p0.shift == 12 && p0.addr == vram + 0x1000 && p0.aper == 0 && p1.valid && p1.addr == vram + 0x10000 &&
          pb.valid && pb.shift == 17 && pb.addr == vram + 0x20000 && pg.valid && pg.shift == 12 && pg.aper == 2 && pg.vol &&
          !pn.valid,
          "VM_BIND MAP: 4 KiB PTEs to VRAM+0x1000.., 128 KiB PTEs for an aligned range (VRAM+0x20000), system-memory PTEs "
          "(aperture 2, volatile) for the GART BO; the page after a mapping stays invalid");
    agpu_vm_bind_op kop = mapOp(tiled.info.handle, VA + 0x400000, 0, 0x20000, 0xfe);
    rc = bind(c, &kop, 1);
    Pte pk = pte(c, VA + 0x400000);
    CHECK(!rc && pk.valid && pk.kind == 0xfe && pk.shift == 17, "VM_BIND MAP with kind 0xfe in flags: the PTE carries kind %#x", pk.kind);
    agpu_vm_bind_op ov = mapOp(gt.info.handle, VA + 0x8000, 0, 0x1000), mis = mapOp(gt.info.handle, VA + 0x900000, 0x800, 0x1000),
                    nob = mapOp(55, VA + 0x900000, 0, 0x1000), big = mapOp(gt.info.handle, VA + 0x900000, 0, 0x20000),
                    kern = mapOp(gt.info.handle, 1ull << 39, 0, 0x1000);
    CHECK(bind(c, &ov, 1) == kIOReturnExclusiveAccess && bind(c, &mis, 1) == kIOReturnBadArgument &&
          bind(c, &nob, 1) == kIOReturnNotFound && bind(c, &big, 1) == kIOReturnBadArgument &&
          bind(c, &kern, 1) == kIOReturnBadArgument,
          "VM_BIND refuses a map over a mapping, misalignment, a bad handle, a range past the BO and the kernel's range");

    // partial unmap: the middle page goes, both sides stay mapped
    agpu_vm_bind_op um = unmapOp(VA + 0x4000, 0x1000);
    rc = bind(c, &um, 1);
    Pte l = pte(c, VA + 0x3000), mid = pte(c, VA + 0x4000), r = pte(c, VA + 0x5000);
    CHECK(!rc && l.valid && l.addr == vram + 0x4000 && !mid.valid && r.valid && r.addr == vram + 0x6000,
          "VM_BIND UNMAP of one page inside a mapping: it is invalid, the pages either side keep their addresses");

    // sparse
    const uint64_t SP = 0x300000000ull;
    agpu_vm_bind_op sp = mapOp(0, SP, 0, 0x400000, AGPU_VM_BIND_SPARSE);
    rc = bind(c, &sp, 1);
    Pte s0 = pte(c, SP + 0x1000);
    agpu_vm_bind_op in = mapOp(vr.info.handle, SP + 0x20000, 0, 0x20000);
    IOReturn rin = bind(c, &in, 1);
    Pte s1 = pte(c, SP + 0x20000);
    agpu_vm_bind_op uin = unmapOp(SP + 0x20000, 0x20000);
    IOReturn run = bind(c, &uin, 1);
    Pte s2 = pte(c, SP + 0x20000);
    agpu_vm_bind_op sp2 = mapOp(0, SP + 0x100000, 0, 0x1000, AGPU_VM_BIND_SPARSE);
    IOReturn dup = bind(c, &sp2, 1);
    agpu_vm_bind_op uns = unmapOp(SP, 0x400000, AGPU_VM_BIND_SPARSE);
    IOReturn rus = bind(c, &uns, 1);
    Pte s3 = pte(c, SP + 0x20000);
    CHECK(!rc && !s0.valid && (s0.vol || s0.found == 1) && !rin && s1.valid && s1.addr == vram && !run && !s2.valid &&
          (s2.vol || s2.found == 1) && dup == kIOReturnExclusiveAccess && !rus && !s3.valid && !s3.vol && s3.found != 1,
          "sparse: MAP SPARSE gives sparse entries (VOL, not valid; raw %#llx), a MAP inside is valid, an UNMAP inside "
          "makes it sparse again (raw %#llx), a second sparse range over it is refused, UNMAP SPARSE leaves invalid entries",
          (unsigned long long)s0.raw, (unsigned long long)s2.raw);

    // asynchronous binds: after their waits, signals when done; synchronous ones refuse syncs
    uint32_t w = syncNew(c, 0), s = syncNew(c, 0);
    agpu_sync ws = { AGPU_SYNC_TIMELINE, w, 2 }, ss = { AGPU_SYNC_BINARY, s, 0 };
    agpu_vm_bind_op aop = mapOp(gt.info.handle, VA + 0x800000, 0, 0x1000);
    IOReturn sync = bind(c, &aop, 1, 0, &ws, 1, nullptr, 0);
    struct Th { AGPUConn *c; uint32_t h; } th = { c, w };
    pthread_t t;
    pthread_create(&t, nullptr, [](void *x) -> void * { Th *th = (Th *)x; usleep(20000); syncSignal(th->c, th->h, 2); return nullptr; }, &th);
    uint64_t t0 = nowMs();
    rc = bind(c, &aop, 1, AGPU_VM_BIND_RUN_ASYNC, &ws, 1, &ss, 1);
    uint64_t dt = nowMs() - t0;
    pthread_join(t, nullptr);
    CHECK(sync == kIOReturnBadArgument && !rc && dt >= 10 && pte(c, VA + 0x800000).valid && syncValue(c, s) == 1,
          "VM_BIND RUN_ASYNC runs after its wait (%llu ms) and signals its binary sync; without RUN_ASYNC syncs are refused",
          (unsigned long long)dt);

    // BO_CLOSE while mapped: freed by the last unmap
    agpu_bo_new tmp = {};
    boNew(c, AGPU_BO_DOMAIN_GART, 8192, 0, &tmp);
    agpu_vm_bind_op top = mapOp(tmp.info.handle, VA + 0xa00000, 0, 0x2000);
    bind(c, &top, 1);
    int frees0 = g_sys_frees;
    call(c, AGPU_BO_CLOSE, {tmp.info.handle}, nullptr, 0, nullptr, 0, nullptr, nullptr);
    int frees1 = g_sys_frees;
    bool still = pte(c, VA + 0xa00000).valid;
    agpu_vm_bind_op tum = unmapOp(VA + 0xa00000, 0x2000);
    bind(c, &tum, 1);
    CHECK(frees1 == frees0 && still && g_sys_frees == frees0 + 1 &&
          call(c, AGPU_BO_CLOSE, {tmp.info.handle}, nullptr, 0, nullptr, 0, nullptr, nullptr) == kIOReturnNotFound,
          "BO_CLOSE of a mapped BO: the handle goes, the memory stays mapped until the last unmap frees it");

    // export / import
    agpu_token tok = {};
    len = sizeof(tok);
    rc = call(c, AGPU_BO_EXPORT, {vr.info.handle}, nullptr, 0, nullptr, 0, &tok, &len);
    agpu_bo_info imp = {};
    len = sizeof(imp);
    IOReturn ri = call(c2, AGPU_BO_IMPORT, {}, &tok, sizeof(tok), nullptr, 0, &imp, &len);
    agpu_vm_bind_op iop = mapOp(imp.handle, 0x400000000ull, 0, 0x10000);
    IOReturn rb = bind(c2, &iop, 1);
    Pte ip = pte(c2, 0x400000000ull);
    agpu_bo_new ns = {};
    boNew(c, AGPU_BO_DOMAIN_GART | AGPU_BO_DOMAIN_NO_SHARE, 4096, 0, &ns);
    agpu_token tk2;
    len = sizeof(tk2);
    IOReturn rns = call(c, AGPU_BO_EXPORT, {ns.info.handle}, nullptr, 0, nullptr, 0, &tk2, &len);
    agpu_token junk = {};
    len = sizeof(imp);
    agpu_bo_info junkInfo;
    CHECK(!rc && !ri && imp.size == vr.info.size && imp.domain == vr.info.domain && !rb && ip.valid && ip.addr == vram &&
          rns == kIOReturnBadArgument &&
          call(c2, AGPU_BO_IMPORT, {}, &junk, sizeof(junk), nullptr, 0, &junkInfo, &len) == kIOReturnNotFound,
          "BO_EXPORT/IMPORT: another connection gets a handle to the same VRAM and maps it (PTE -> VRAM %#llx); NO_SHARE "
          "refuses export; an unknown token is not found", (unsigned long long)ip.addr);

    // user memory
    mk_dma *um_ = mk_dma_alloc(64 * 4096, 0, MK_CACHE_DEFAULT, 64);
    g_user[g_nuser++] = um_;
    agpu_bo_from_user fu = { (uint64_t)(uintptr_t)mk_dma_va(um_) + 0x2000, 0x4000 };
    agpu_bo_info ui = {};
    len = sizeof(ui);
    rc = call(c, AGPU_BO_FROM_USER, {}, &fu, sizeof(fu), nullptr, 0, &ui, &len);
    agpu_vm_bind_op uop = mapOp(ui.handle, VA + 0xc00000, 0, 0x4000);
    rb = bind(c, &uop, 1);
    Pte upte = pte(c, VA + 0xc01000);
    agpu_bo_from_user fbad = { fu.address + 1, 0x1000 };
    len = sizeof(ui);
    agpu_bo_info ui2;
    CHECK(!rc && ui.size == 0x4000 && (ui.domain & AGPU_BO_DOMAIN_USER) && !rb && upte.valid && upte.aper == 2 &&
          upte.addr == mk_dma_page(um_, 3) &&
          call(c, AGPU_BO_FROM_USER, {}, &fbad, sizeof(fbad), nullptr, 0, &ui2, &len) == kIOReturnBadArgument,
          "BO_FROM_USER wraps the caller's pages: its PTE maps the user page's physical address; a misaligned range is refused");

    // IOSurfaces: cached per (ID, trace ID) and connection, released 1 s after the last use. (The host's timers run on
    // virtual time: a 1 s timer fires at once and moves the clock on by 1 s, so "within 1 s" cannot be shown here;
    // that the release waited 1 s of that clock can.)
    g_surf[0] = { 7, 1001, mk_dma_alloc(16 * 4096, 0, MK_CACHE_DEFAULT, 64), 16, 0, 0 };
    g_surf[1] = { 8, 1002, mk_dma_alloc(4096, 0, MK_CACHE_DEFAULT, 64), 1, 1, 0 };     // tiled
    agpu_bo_from_iosurface fs = { 7, 0, 0 };
    agpu_bo_info s1i = {}, s2i = {};
    len = sizeof(s1i);
    IOReturn rs1 = call(c, AGPU_BO_FROM_IOSURFACE, {}, &fs, sizeof(fs), nullptr, 0, &s1i, &len);
    IOReturn rs2 = call(c, AGPU_BO_FROM_IOSURFACE, {}, &fs, sizeof(fs), nullptr, 0, &s2i, &len);
    int wires = g_surface_wires;
    call(c, AGPU_BO_CLOSE, {s1i.handle}, nullptr, 0, nullptr, 0, nullptr, nullptr);
    usleep(20000);
    int relOne = g_surface_releases;
    uint64_t closedAt = mk_now_ns();
    call(c, AGPU_BO_CLOSE, {s2i.handle}, nullptr, 0, nullptr, 0, nullptr, nullptr);
    for (int i = 0; i < 200 && g_surface_releases == relOne; i++) usleep(5000);
    uint64_t idle = mk_now_ns() - closedAt;
    int rel1 = g_surface_releases;
    g_surf[0].trace = 2001;      // the ID recycled for a new surface
    IOReturn rs4 = call(c, AGPU_BO_FROM_IOSURFACE, {}, &fs, sizeof(fs), nullptr, 0, &s1i, &len);
    agpu_bo_from_iosurface tiledS = { 8, 0, 0 }, unknown = { 9, 0, 0 };
    CHECK(!rs1 && !rs2 && s1i.handle && s2i.handle && s1i.handle != s2i.handle && (s2i.domain & AGPU_BO_DOMAIN_IOSURFACE) &&
          s2i.size == 16 * 4096 && wires == 1 && relOne == 0 && rel1 == 1 && idle >= 1000000000ull && !rs4 &&
          g_surface_wires == 2 &&
          call(c, AGPU_BO_FROM_IOSURFACE, {}, &tiledS, sizeof(tiledS), nullptr, 0, &s2i, &len) == kIOReturnBadArgument &&
          call(c, AGPU_BO_FROM_IOSURFACE, {}, &unknown, sizeof(unknown), nullptr, 0, &s2i, &len) == kIOReturnNotFound,
          "BO_FROM_IOSURFACE: two imports share one wiring, kept while a handle is open, released %llu ms (host clock) "
          "after the last close; a recycled ID (new trace ID) wires anew; a non-linear plane is refused; an unknown ID "
          "is not found", (unsigned long long)(idle / 1000000));

    // a struct of the wrong size
    agpu_vm_init vbad[2] = {};
    CHECK(call(c, AGPU_VM_INIT, {}, vbad, sizeof(vbad), nullptr, 0, nullptr, nullptr) == kIOReturnBadArgument &&
          call(c, AGPU_BO_NEW, {}, &o, sizeof(o) - 4, nullptr, 0, &o, &len) == kIOReturnBadArgument,
          "structures longer or shorter than version 1.0's are refused");
}

static void channels(AGPUConn *c, AGPUConn *c2, struct fake_gpu *g)
{
    agpu_channel_alloc ca = {};
    uint32_t len = sizeof(ca);
    ca.fb_ctxdma_handle = ~0u;
    ca.tt_ctxdma_handle = AGPU_ENGINE_RUNLIST_GR;
    ca.nr_subchan = 2;
    ca.subchan[0].handle = 1;
    ca.subchan[0].grclass = 0xb197;
    ca.subchan[1].handle = 2;
    ca.subchan[1].grclass = 0xb1c0;
    IOReturn gr = call(c, AGPU_CHANNEL_ALLOC, {}, &ca, sizeof(ca), nullptr, 0, &ca, &len);
    anv_gpu_chan *grch = gr ? nullptr : c->nvChan(ca.channel);
    const struct fake_falcon_stats *fs = fake_falcon_stats();
    CHECK(!gr && grch && fs->fecs_methods > 0,
          "CHANNEL_ALLOC on the GR runlist with MAXWELL_B (subchannel 0) and MAXWELL_COMPUTE_B (1): %#x, channel %u; nvkm "
          "built the golden context through FECS (%d methods answered by the fake)", gr, ca.channel, fs->fecs_methods);
    if (!gr) {
        CHECK(call(c, AGPU_CHANNEL_FREE, {(uint64_t)ca.channel}, nullptr, 0, nullptr, 0, nullptr, nullptr) ==
              kIOReturnSuccess, "and the GR channel is freed");
    }
    memset(&ca, 0, sizeof(ca));
    ca.fb_ctxdma_handle = ~0u;
    ca.tt_ctxdma_handle = AGPU_ENGINE_RUNLIST_NVDEC;
    IOReturn nvdec = call(c, AGPU_CHANNEL_ALLOC, {}, &ca, sizeof(ca), nullptr, 0, &ca, &len);
    ca.tt_ctxdma_handle = AGPU_ENGINE_RUNLIST_CE;
    ca.nr_subchan = 1;
    ca.subchan[0].handle = 4;
    ca.subchan[0].grclass = 0xb197;
    IOReturn no3d = call(c, AGPU_CHANNEL_ALLOC, {}, &ca, sizeof(ca), nullptr, 0, &ca, &len);
    CHECK(nvdec == kIOReturnUnsupported && no3d == kIOReturnBadArgument,
          "CHANNEL_ALLOC on the NVDEC runlist is unsupported (video not built); a 3D class on a copy channel is refused");

    ca.subchan[0].grclass = 0xb0b5;
    IOReturn rc = call(c, AGPU_CHANNEL_ALLOC, {}, &ca, sizeof(ca), nullptr, 0, &ca, &len);
    anv_gpu_chan *ch = c->nvChan(ca.channel);
    anv_gpu_chan_debug d = {};
    if (ch) anv_gpu_debug_chan(ch, &d);
    uint32_t rl = fake_reg_get(g, 0x002274);
    CHECK(!rc && ca.channel > 0 && ch && d.gpfifo_va >= (1ull << 39) && d.inst && (rl >> 20) == 1 && (rl & 0xfffff) >= 1 &&
          fake_reg_get(g, 0x800000 + d.chid * 8) == (0x80000000u | (uint32_t)(d.inst >> 12)),
          "CHANNEL_ALLOC on the copy runlist with MAXWELL_DMA_COPY_A on subchannel 4: channel %d (nvkm chid %d), GPFIFO at "
          "%#llx in the kernel range, runlist %u (CE0's, not GR's) submitted with %u entr%s, instance block %#llx bound",
          ca.channel, d.chid, (unsigned long long)d.gpfifo_va, rl >> 20, rl & 0xfffff, (rl & 0xfffff) == 1 ? "y" : "ies", (unsigned long long)d.inst);

    // EXEC: GPFIFO entries, GP_PUT, the kernel's completion push
    uint32_t sig = syncNew(c, 0);
    agpu_exec_push p[2] = { { 0x200001000ull, 0x40, 0 }, { 0x200002000ull, 0x100, AGPU_EXEC_PUSH_NO_PREFETCH } };
    agpu_sync s = { AGPU_SYNC_TIMELINE, sig, 1 };
    rc = exec(c, ca.channel, p, 2, &s, 1);
    anv_gpu_debug_chan(ch, &d);
    agpu_sync_point sp = { sig, 0, 1 };
    IOReturn notyet = syncWait(c, &sp, 1, 0, 0, nullptr), submitted = syncWait(c, &sp, 1, AGPU_SYNC_WAIT_SUBMITTED, 0, nullptr);
    GpuRun r = runGpu(ch);
    IOReturn done = syncWait(c, &sp, 1, 0, 1000000000ull, nullptr);
    CHECK(!rc && d.gp_put == 4 && r.entries == 4 && r.kernel[0] && r.setObjects == 1 && r.setObjSubch[0] == 4 &&
          r.setObjClass[0] == 0xb0b5 && r.va[1] == p[0].va && r.len[1] == 0x40 && !r.sync[1] && r.va[2] == p[1].va &&
          r.len[2] == 0x100 && r.sync[2] && r.kernel[3] && r.releases == 1 && r.relAddr == d.sem_va && r.relPayload == 1 &&
          (r.relOp & 0x0110000f) == 0x01000002 && r.nonstall == 1,
          "EXEC: GP_PUT %u; GPFIFO = prologue (SET_OBJECT 0xb0b5 on subchannel 4), the 2 pushes (VA, length, NO_PREFETCH "
          "-> SYNC_WAIT), the kernel push (4-byte semaphore release of 1 at the completion value, WFI, then NON_STALL_INTERRUPT)",
          d.gp_put);
    CHECK(notyet == kIOReturnTimeout && !submitted && !done && syncValue(c, sig) == 1,
          "the signal point is submitted at once (WAIT_SUBMITTED), reached only when the fake GPU has released the "
          "semaphore and raised the non-stall interrupt");

    // completions in order, several EXECs in flight
    agpu_sync s2 = { AGPU_SYNC_TIMELINE, sig, 2 }, s3 = { AGPU_SYNC_TIMELINE, sig, 3 };
    exec(c, ca.channel, p, 1, &s2, 1);
    exec(c, ca.channel, nullptr, 0, &s3, 1);
    anv_gpu_debug_chan(ch, &d);
    r = runGpu(ch);
    agpu_sync_point sp3 = { sig, 0, 3 };
    done = syncWait(c, &sp3, 1, 0, 1000000000ull, nullptr);
    CHECK(d.gp_put == 7 && r.entries == 3 && r.releases == 2 && r.relPayload == 3 && !done && anv_gpu_chan_completed(ch) == 3,
          "two EXECs (one with no push) in flight: 3 more entries, completion values 2 and 3, the timeline reaches 3");

    // an EXEC that waits on a sync: held on the CPU until the wait is reached
    uint32_t gate = syncNew(c, 0);
    agpu_sync wgate = { AGPU_SYNC_BINARY, gate, 0 };
    struct Th { AGPUConn *c; uint32_t h; } th = { c, gate };
    pthread_t t;
    pthread_create(&t, nullptr, [](void *x) -> void * { Th *th = (Th *)x; usleep(20000); syncSignal(th->c, th->h, 1); return nullptr; }, &th);
    uint64_t t0 = nowMs();
    rc = exec(c, ca.channel, p, 1, nullptr, 0, &wgate, 1);
    uint64_t dt = nowMs() - t0;
    pthread_join(t, nullptr);
    runGpu(ch, false);
    CHECK(!rc && dt >= 10, "EXEC with a wait: the entries are written only once the wait is reached (%llu ms)", (unsigned long long)dt);

    agpu_exec_push badp = { 0x200001002ull, 0x40, 0 };
    agpu_sync bads = { 7, sig, 1 };
    CHECK(exec(c, ca.channel, &badp, 1) == kIOReturnBadArgument && exec(c, 99, p, 1) == kIOReturnNotFound &&
          exec(c, ca.channel, p, 1, &bads, 1) == kIOReturnBadArgument,
          "EXEC refuses unaligned pushes, bad channels and bad sync types");

    // a second connection's channel, then an MMU fault on the first one's: nvkm recovers it, the first gets NoDevice
    agpu_channel_alloc cb = ca;
    len = sizeof(cb);
    IOReturn rcb = call(c2, AGPU_CHANNEL_ALLOC, {}, &cb, sizeof(cb), nullptr, 0, &cb, &len);
    uint32_t lostSig = syncNew(c, 0);
    agpu_sync ls = { AGPU_SYNC_BINARY, lostSig, 0 };
    exec(c, ca.channel, p, 1, &ls, 1);              // never completed by the fake GPU
    anv_gpu_debug_chan(ch, &d);
    fake_fifo_mmu_fault(0x15, d.inst);
    int dead = 0;
    for (int i = 0; i < 200 && !(dead = anv_gpu_chan_error(ch)); i++) usleep(5000);
    agpu_sync_point lp = { lostSig, 0, 1 };
    IOReturn lostDone = syncWait(c, &lp, 1, 0, 1000000000ull, nullptr);
    IOReturn after = exec(c, ca.channel, p, 1);
    uint32_t sig2 = syncNew(c2, 0);
    agpu_sync s2b = { AGPU_SYNC_TIMELINE, sig2, 1 };
    IOReturn other = exec(c2, cb.channel, p, 1, &s2b, 1);
    runGpu(c2->nvChan(cb.channel));
    agpu_sync_point op2 = { sig2, 0, 1 };
    IOReturn otherDone = syncWait(c2, &op2, 1, 0, 1000000000ull, nullptr);
    CHECK(!rcb && dead && !lostDone && after == kIOReturnNoDevice && !other && !otherDone,
          "MMU fault on the channel's instance block: nvkm recovers it (errored), its pending signal is released, its next "
          "EXEC returns kIOReturnNoDevice; the other connection's channel still runs");

    IOReturn f1 = call(c, AGPU_CHANNEL_FREE, {(uint64_t)ca.channel}, nullptr, 0, nullptr, 0, nullptr, nullptr);
    IOReturn f2 = call(c, AGPU_CHANNEL_FREE, {(uint64_t)ca.channel}, nullptr, 0, nullptr, 0, nullptr, nullptr);
    CHECK(!f1 && f2 == kIOReturnNotFound && !c->nvChan(ca.channel), "CHANNEL_FREE, and a second free of the same handle is not found");
}

void gpu_tests(struct anv_device *dev, struct fake_gpu *g)
{
    printf("# --- the GPU user client (AnathemaGPU 1.0) ---\n");
    int allocs0 = g_sys_allocs;
    uint64_t dma0 = host_dma_bytes;
    IOReturn rc1, rc2;
    AGPUConn *c = AGPUConn::create(dev, nullptr, &rc1), *c2 = AGPUConn::create(dev, nullptr, &rc2);
    CHECK(c && c2 && !rc1 && !rc2, "two connections open (an nvkm client and device object each)");
    if (!c || !c2) return;
    params(c);
    syncs(c, c2);
    memory(c, c2, dev);
    channels(c, c2, g);
    c->destroy();
    c2->destroy();
    for (int i = 0; i < g_nuser; i++) mk_dma_free(g_user[i]);
    g_nuser = 0;
    for (auto &s : g_surf) if (s.d) { mk_dma_free(s.d); s.d = nullptr; }
    CHECK(g_sys_frees - 0 >= g_sys_allocs - allocs0 && g_surface_releases == g_surface_wires && host_dma_bytes == dma0,
          "closing both connections frees every channel, mapping, BO, wired page and surface wiring (%llu DMA bytes still held)",
          (unsigned long long)(host_dma_bytes - dma0));
}
