// flipcopy.cpp: display-pipe frames copied by the copy engine (flipcopy.h).
//
// The methods are MAXWELL_DMA_COPY_A's (0xb0b5). Upstream nouveau ships no clb0b5.h; the copy-engine method layout
// used here is the one NVIDIA's open class header cla0b5.h (KEPLER_DMA_COPY_A, MIT, in upstream/.../nvhw/class) gives,
// which the Maxwell class keeps at the same offsets for every method below (pitch-linear copies, the remap constants,
// LAUNCH_DMA): one more fact only the card can prove (TESTPLAN). The copy carries no semaphore of its own: the kernel's
// completion push after it (anv_gpu_chan_push: a host semaphore release with WFI, then a non-stall interrupt) is
// released only once the engine has finished, and LAUNCH_DMA's FLUSH_ENABLE makes the copy's writes visible first.
// SPDX-License-Identifier: MIT
#include <IOKit/IOLib.h>
#include "../os/mk.h"
#include "flipcopy.h"
#include "gpuconn.h"
#include "../../upstream/linux/drivers/gpu/drm/nouveau/include/nvhw/drf.h"
#include "../../upstream/linux/drivers/gpu/drm/nouveau/include/nvhw/class/cla0b5.h"

// host-interface method header (incrementing methods), as anv_gpu.c's mthd (cl906f.h DMA SEC_OP INC_METHOD)
static inline uint32_t mthd(uint32_t method, uint32_t count)
{
    return 0x20000000u | (count & 0x1fff) << 16 | kFcSubchannel << 13 | (method >> 2 & 0xfff);
}

static uint32_t launch(bool first, bool remap)
{
    return (uint32_t)(NVVAL(NVA0B5, LAUNCH_DMA, DATA_TRANSFER_TYPE, first ? NVA0B5_LAUNCH_DMA_DATA_TRANSFER_TYPE_NON_PIPELINED
                                                                           : NVA0B5_LAUNCH_DMA_DATA_TRANSFER_TYPE_PIPELINED) |
                      NVDEF(NVA0B5, LAUNCH_DMA, FLUSH_ENABLE, TRUE) | NVDEF(NVA0B5, LAUNCH_DMA, SEMAPHORE_TYPE, NONE) |
                      NVDEF(NVA0B5, LAUNCH_DMA, INTERRUPT_TYPE, NONE) |
                      NVDEF(NVA0B5, LAUNCH_DMA, SRC_MEMORY_LAYOUT, PITCH) |
                      NVDEF(NVA0B5, LAUNCH_DMA, DST_MEMORY_LAYOUT, PITCH) |
                      NVDEF(NVA0B5, LAUNCH_DMA, MULTI_LINE_ENABLE, TRUE) |
                      (remap ? NVDEF(NVA0B5, LAUNCH_DMA, REMAP_ENABLE, TRUE) : NVDEF(NVA0B5, LAUNCH_DMA, REMAP_ENABLE, FALSE)) |
                      NVDEF(NVA0B5, LAUNCH_DMA, SRC_TYPE, VIRTUAL) | NVDEF(NVA0B5, LAUNCH_DMA, DST_TYPE, VIRTUAL));
}

// OFFSET_IN_UPPER .. LINE_COUNT (0x400-0x41c) in one incrementing method, then LAUNCH_DMA
static uint32_t rect(uint32_t *o, uint64_t in, uint32_t pitchIn, uint64_t out, uint32_t pitchOut, uint32_t len,
                     uint32_t lines, bool first, bool remap)
{
    uint32_t n = 0;
    o[n++] = mthd(NVA0B5_OFFSET_IN_UPPER, 8);
    o[n++] = (uint32_t)NVVAL(NVA0B5, OFFSET_IN_UPPER, UPPER, (uint32_t)(in >> 32));
    o[n++] = (uint32_t)in;
    o[n++] = (uint32_t)NVVAL(NVA0B5, OFFSET_OUT_UPPER, UPPER, (uint32_t)(out >> 32));
    o[n++] = (uint32_t)out;
    o[n++] = pitchIn;
    o[n++] = pitchOut;
    o[n++] = len;           // bytes; with remap, elements (one 4-byte component each here)
    o[n++] = lines;
    o[n++] = mthd(NVA0B5_LAUNCH_DMA, 1);
    o[n++] = launch(first, remap);
    return n;
}

uint32_t fc_build_push(uint32_t *o, uint64_t srcVa, uint32_t srcPitch, uint32_t w, uint32_t h, uint64_t dstVa,
                       uint32_t dstPitch, uint32_t dstW, uint32_t dstH, uint32_t *clears)
{
    uint32_t n = 0, nc = 0;
    if (w > dstW) w = dstW;
    if (h > dstH) h = dstH;
    // what the frame does not cover is black, as the CPU copy leaves it: a constant 0 written through the remap unit
    struct { uint32_t x, y, cw, ch; } r[2];
    uint32_t nr = 0;
    if (w < dstW && h) r[nr++] = { w, 0, dstW - w, h };
    if (h < dstH) r[nr++] = { 0, h, dstW, dstH - h };
    if (nr) {
        o[n++] = mthd(NVA0B5_SET_REMAP_CONST_A, 3);
        o[n++] = 0;
        o[n++] = 0;
        o[n++] = (uint32_t)(NVDEF(NVA0B5, SET_REMAP_COMPONENTS, DST_X, CONST_A) |
                            NVDEF(NVA0B5, SET_REMAP_COMPONENTS, DST_Y, NO_WRITE) |
                            NVDEF(NVA0B5, SET_REMAP_COMPONENTS, DST_Z, NO_WRITE) |
                            NVDEF(NVA0B5, SET_REMAP_COMPONENTS, DST_W, NO_WRITE) |
                            NVDEF(NVA0B5, SET_REMAP_COMPONENTS, COMPONENT_SIZE, FOUR) |
                            NVDEF(NVA0B5, SET_REMAP_COMPONENTS, NUM_SRC_COMPONENTS, ONE) |
                            NVDEF(NVA0B5, SET_REMAP_COMPONENTS, NUM_DST_COMPONENTS, ONE));
        for (uint32_t i = 0; i < nr; i++) {
            uint64_t at = dstVa + (uint64_t)r[i].y * dstPitch + (uint64_t)r[i].x * 4;
            n += rect(o + n, at, dstPitch, at, dstPitch, r[i].cw, r[i].ch, n == 4, true);
            nc++;
        }
    }
    if (w && h) n += rect(o + n, srcVa, srcPitch, dstVa, dstPitch, w * 4, h, n == 0, false);
    if (clears) *clears = nc;
    return n;
}

// ---- the object ---------------------------------------------------------------------------------------------------------
FlipCopy *FlipCopy::create(anv_device *dev, const FcOsOps &os)
{
    FlipCopy *f = (FlipCopy *)IOMallocZero(sizeof(FlipCopy));
    if (!f) return nullptr;
    f->dev = dev;
    f->os = os;
    return f;
}

void FlipCopy::destroy()
{
    down(false, 0);
    IOFree(this, sizeof(*this));
}

bool FlipCopy::frameOk(const AnaScanoutFrame &f, const anv_surface &d)
{
    // 8-bit BGRA/BGRX (and CoreDisplay's unnamed 32-bit 0) into an A8R8G8B8 surface: the same bytes. 10-bit frames
    // need their channels cut to 8 bits, which only the CPU copy does.
    bool fmt = f.format == 'BGRA' || f.format == 'BGRX' || f.format == 0;
    return fmt && !d.format && !f.addressFormat && !f.compression && f.w && f.h && f.stride >= f.w * 4 &&
           f.stride < (1u << 31) && f.md && f.surface && d.width && d.height && d.pitch >= d.width * 4 && d.priv;
}

bool FlipCopy::idle(uint64_t seq) const { return !kc || !seq || agpu_kchan_done(kc, seq); }

int FlipCopy::window()
{
    for (int i = 0; i < (int)(kFcMaxSurfaces + kFcMaxTargets); i++)
        if (!windowUsed[i]) { windowUsed[i] = true; return i; }
    return -1;
}

IOReturn FlipCopy::up(uint64_t now)
{
    if (failures >= kFcMaxRestarts) return kIOReturnNotReady;
    if (failures && now - failedAt < kFcRetryNs) return kIOReturnNotReady;
    const char *what = "open";
    int e = anv_gpu_open(dev, &conn);
    uint64_t pages[kFcPushSlots * kFcSlotBytes / 4096];
    const uint64_t pushSize = (uint64_t)kFcPushSlots * kFcSlotBytes;
    if (!e) { what = "VM"; e = anv_gpu_vm_init(conn, kFcKernelVa, kFcKernelSize); }
    if (!e) {
        what = "push buffer";
        pushDma = mk_dma_alloc(pushSize, 0, MK_CACHE_DEFAULT, 40);
        if (!pushDma) e = AGPU_ENOMEM;
        for (uint64_t i = 0; !e && i < pushSize / 4096; i++) pages[i] = mk_dma_page((mk_dma *)pushDma, i);
        if (!e) {
            pushCpu = (uint32_t *)mk_dma_va((mk_dma *)pushDma);
            bzero(pushCpu, pushSize);
            e = anv_gpu_bo_pages(conn, pages, pushSize / 4096, 1, &pushBo);
        }
        if (!e) e = anv_gpu_map(conn, pushBo, 0, kFcPushVa, pushSize, 0);
    }
    if (!e) {
        what = "copy channel";
        const uint32_t cls = kFcClass, sub = kFcSubchannel;
        e = anv_gpu_chan_alloc(conn, AGPU_ENGINE_RUNLIST_CE, &cls, &sub, 1, &ch);
    }
    if (!e) {
        what = "completion";
        kc = agpu_kchan_open(dev, ch);
        if (!kc) e = AGPU_ENOMEM;
    }
    if (e) {
        mk_log("display copies: no copy channel (%s: %d); frames are copied by the CPU", what, e);
        down(true, now);
        return kIOReturnNotReady;
    }
    if (st.restarts++ || failures) mk_log("display copies: copy channel made again (%u failure(s) so far)", failures);
    nextSlot = 0;
    bzero(slotSeq, sizeof(slotSeq));
    return kIOReturnSuccess;
}

// The channel goes first (nvkm kills it if it has not finished in kFcCloseWaitNs, or at once after a failure), so no
// copy can touch a page by the time it is unmapped and unwired.
void FlipCopy::down(bool failed, uint64_t now)
{
    if (kc) agpu_kchan_close(kc, failed ? 0 : kFcCloseWaitNs);
    kc = nullptr;
    if (ch) anv_gpu_chan_free(conn, ch);
    ch = nullptr;
    for (auto &s : src) if (s.used) freeSrc(s);
    for (auto &d : dst) if (d.used) freeDst(d);
    if (pushBo) {
        anv_gpu_unmap(conn, kFcPushVa, (uint64_t)kFcPushSlots * kFcSlotBytes);
        anv_gpu_bo_free(conn, pushBo);
    }
    pushBo = nullptr;
    if (pushDma) mk_dma_free((mk_dma *)pushDma);
    pushDma = nullptr;
    pushCpu = nullptr;
    if (conn) anv_gpu_close(conn);
    conn = nullptr;
    if (failed) {
        failures++;
        failedAt = now;
        st.failures++;
        if (failures >= kFcMaxRestarts)
            mk_log("display copies: the copy channel failed %u times: frames are copied by the CPU from now on", failures);
    }
}

void FlipCopy::freeSrc(Src &s)
{
    if (s.bo) {
        anv_gpu_unmap(conn, s.va, s.size);
        anv_gpu_bo_free(conn, s.bo);
    }
    os.unwire(os.ctx, &s.w);
    windowUsed[s.window] = false;
    st.unwires++;
    s = Src();
}

void FlipCopy::freeDst(Dst &d)
{
    if (d.bo) {
        anv_gpu_unmap(conn, d.va, d.size);
        anv_gpu_bo_free(conn, d.bo);
    }
    windowUsed[d.window] = false;
    st.targetUnmaps++;
    d = Dst();
}

void FlipCopy::dropSrc(Src &s)
{
    if (idle(s.lastSeq)) freeSrc(s);
    else s.gone = true;
}

void FlipCopy::dropDst(Dst &d)
{
    if (idle(d.lastSeq)) freeDst(d);
    else d.gone = true;
}

void FlipCopy::reapGone()
{
    for (auto &s : src) if (s.used && s.gone && idle(s.lastSeq)) freeSrc(s);
    for (auto &d : dst) if (d.used && d.gone && idle(d.lastSeq)) freeDst(d);
}

void FlipCopy::collect(uint64_t now, bool all)
{
    for (auto &s : src)
        if (s.used && !s.gone && (all || now - s.lastUse >= kFcIdleNs)) dropSrc(s);
    reapGone();
}

void FlipCopy::forget(const anv_surface &s)
{
    for (auto &d : dst)
        if (d.used && !d.gone && d.vram == s.vram && d.priv == s.priv) dropDst(d);
}

FlipCopy::Src *FlipCopy::source(const AnaScanoutFrame &f, uint64_t trace, uint64_t now, IOReturn *rc)
{
    for (auto &s : src) {
        if (s.used && !s.gone && s.sid == f.sid && s.trace == trace && s.obj == (const void *)f.surface &&
            s.md == (const void *)f.md) {
            s.lastUse = now;
            st.hits++;
            return &s;
        }
    }
    st.misses++;
    Src *slot = nullptr, *lru = nullptr;
    for (auto &s : src) {
        if (!s.used) { slot = &s; break; }
        if (!s.gone && idle(s.lastSeq) && (!lru || s.lastUse < lru->lastUse)) lru = &s;
    }
    if (!slot && lru) {
        freeSrc(*lru);
        st.evictions++;
        slot = lru;
    }
    if (!slot) { *rc = kIOReturnBusy; return nullptr; }
    int win = window();
    if (win < 0) { *rc = kIOReturnBusy; return nullptr; }
    FcWired w = {};
    IOReturn r = os.wire(os.ctx, f, &w);
    if (r || !w.npages) {
        if (!r) os.unwire(os.ctx, &w);
        windowUsed[win] = false;
        *rc = kIOReturnUnsupported;
        return nullptr;
    }
    st.wires++;
    Src &s = *slot;
    s = Src();
    s.used = true;
    s.sid = f.sid;
    s.trace = trace;
    s.obj = f.surface;
    s.md = f.md;
    s.w = w;
    s.window = (uint32_t)win;
    s.va = kFcMapBase + (uint64_t)win * kFcMapWindow;
    s.size = w.npages * 4096;
    s.lastUse = now;
    int e = s.size <= kFcMapWindow ? anv_gpu_bo_pages(conn, w.pages, w.npages, 1, &s.bo) : AGPU_EINVAL;
    if (!e) {
        e = anv_gpu_map(conn, s.bo, 0, s.va, s.size, 0);
        if (e) { anv_gpu_bo_free(conn, s.bo); s.bo = nullptr; }
    }
    if (e) {
        freeSrc(s);
        *rc = e == AGPU_ENOMEM ? kIOReturnNoMemory : kIOReturnUnsupported;
        return nullptr;
    }
    return &s;
}

FlipCopy::Dst *FlipCopy::target(const anv_surface &t, IOReturn *rc)
{
    for (auto &d : dst)
        if (d.used && !d.gone && d.vram == t.vram && d.priv == t.priv) return &d;
    Dst *slot = nullptr;
    for (auto &d : dst) if (!d.used) { slot = &d; break; }
    int win = slot ? window() : -1;
    if (win < 0) { *rc = kIOReturnBusy; return nullptr; }
    Dst &d = *slot;
    d = Dst();
    d.used = true;
    d.vram = t.vram;
    d.priv = t.priv;
    d.window = (uint32_t)win;
    d.va = kFcMapBase + (uint64_t)win * kFcMapWindow;
    d.size = t.size;
    int e = t.size <= kFcMapWindow ? anv_gpu_bo_surface(conn, &t, &d.bo) : AGPU_EINVAL;
    if (!e) {
        e = anv_gpu_map(conn, d.bo, 0, d.va, d.size, 0);
        if (e) { anv_gpu_bo_free(conn, d.bo); d.bo = nullptr; }
    }
    if (e) {
        freeDst(d);
        *rc = kIOReturnUnsupported;
        return nullptr;
    }
    st.targetMaps++;
    return &d;
}

IOReturn FlipCopy::copy(const AnaScanoutFrame &f, uint64_t trace, const anv_surface &d, uint64_t timeoutNs, uint64_t now)
{
    if (!frameOk(f, d)) return kIOReturnUnsupported;
    if (!kc) {
        IOReturn r = up(now);
        if (r) return r;
    }
    if (agpu_kchan_lost(kc)) { down(true, now); return kIOReturnNoDevice; }
    reapGone();
    IOReturn rc = kIOReturnSuccess;
    Src *s = source(f, trace, now, &rc);
    if (!s) return rc;
    Dst *t = target(d, &rc);
    if (!t) return rc;
    uint32_t slot = nextSlot % kFcPushSlots;
    if (!idle(slotSeq[slot])) return kIOReturnBusy;

    // the rows that lie inside the surface's memory, as the CPU copy counts them
    uint32_t px = f.w < d.width ? f.w : d.width, rows = f.h < d.height ? f.h : d.height;
    uint64_t avail = f.mdOffset < s->size ? s->size - f.mdOffset : 0;
    uint64_t fit = avail >= (uint64_t)px * 4 ? (avail - (uint64_t)px * 4) / f.stride + 1 : 0;
    if (fit < rows) rows = (uint32_t)fit;

    uint32_t *o = pushCpu + slot * (kFcSlotBytes / 4), clears = 0;
    uint32_t n = fc_build_push(o, s->va + f.mdOffset, f.stride, px, rows, t->va, d.pitch, d.width, d.height, &clears);
    agpu_exec_push p = {};
    p.va = kFcPushVa + (uint64_t)slot * kFcSlotBytes;
    p.va_len = n * 4;
    uint64_t seq = 0;
    rc = agpu_kchan_push(kc, &p, 1, &seq);
    if (rc == kIOReturnNoDevice) { down(true, now); return rc; }
    if (rc) return rc;
    nextSlot++;
    slotSeq[slot] = seq;
    s->lastSeq = t->lastSeq = lastSeq = seq;
    lastSlot = slot;
    lastDwords = n;
    st.clears += clears;
    // the flip waits for this: on the worker, bounded; a copy that does not finish takes the channel down with it
    rc = agpu_kchan_wait(kc, seq, timeoutNs);
    if (rc) {
        down(true, now);
        return rc == kIOReturnTimeout ? kIOReturnTimeout : kIOReturnNoDevice;
    }
    st.copies++;
    return kIOReturnSuccess;
}

const uint32_t *FlipCopy::lastPush(uint64_t *va, uint32_t *dwords) const
{
    if (!pushCpu || !lastDwords) return nullptr;
    *va = kFcPushVa + (uint64_t)lastSlot * kFcSlotBytes;
    *dwords = lastDwords;
    return pushCpu + lastSlot * (kFcSlotBytes / 4);
}

uint64_t FlipCopy::surfaceVa(uint32_t sid) const
{
    for (auto &s : src) if (s.used && !s.gone && s.sid == sid) return s.va;
    return 0;
}

uint64_t FlipCopy::targetVa(const anv_surface &t) const
{
    for (auto &d : dst) if (d.used && !d.gone && d.vram == t.vram && d.priv == t.priv) return d.va;
    return 0;
}
