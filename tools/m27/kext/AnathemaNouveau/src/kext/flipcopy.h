// flipcopy.h: display-pipe frames copied by the copy engine (docs/DESIGN.md 2.3 and 7, item 7), without IOKit, so the
// host tests run it on the fake GM204.
//
// One FlipCopy per card, owned by the display worker (fb.cpp) and used only on that thread. It keeps a kernel GPU
// connection of its own (glue/anv_gpu.h: an nvkm client, a VM, one GM20x copy channel, MAXWELL_DMA_COPY_A 0xb0b5 on the
// copy runlist), maps into that VM the wired pages of the IOSurfaces it is given (system memory) and the head's VRAM
// pipe surfaces, and copies a frame with one pitch-linear copy-engine launch (plus clears of what the frame does not
// cover). The worker then waits for the copy's completion value (the user client's completion thread, woken by nvkm's
// non-stall interrupt; bounded), and only then flips: the display never shows a half-copied surface, and nothing
// waits on WindowServer's thread.
//
// What is cached, and when it goes:
//   - IOSurface mappings, keyed by (surface ID, trace ID if the caller knows it, the IOSurface object, its memory
//     descriptor). The OS side's wire() keeps the object and the descriptor referenced and the pages wired, so the key
//     cannot name another surface while the entry lives. An entry goes when it has not been used for kFcIdleNs, when
//     the cache is full (least recently used first), at flush() (the pipe stopped presenting: pipestate's release, a
//     mode set) and at destroy(); never while a copy that reads it may still run (its last copy's completion value
//     must be reached, or the channel be dead or freed first).
//   - VRAM pipe-surface mappings, keyed by the surface's VRAM address and its glue handle. The BO holds a reference to
//     the memory (anv_gpu_bo_surface), so VRAM freed by the display is never handed out again while the copy channel
//     could write it. forget() drops one when the worker frees the surface (pipestate's reap).
//
// Fallback: the caller copies with the CPU (and logs, rate-limited) whenever copy() does not return kIOReturnSuccess:
// no channel (not made yet, could not be made, or given up), a format the copy engine cannot convert (10-bit frames are
// cut to 8 bits by the CPU copy), a surface that cannot be wired or mapped, a dead channel (nvkm recovered it after a
// fault), or a copy that did not complete in time. After a channel failure the GPU state is torn down (the channel is
// freed before any page is unwired) and made again at most kFcMaxRestarts times, kFcRetryNs apart.
// SPDX-License-Identifier: MIT
#ifndef ANV_FLIPCOPY_H
#define ANV_FLIPCOPY_H
#include <stdint.h>
#include <IOKit/IOReturn.h>
#include "../../glue/anv_gpu.h"
#include "../../glue/anv_disp.h"
#include "fb.h"

struct AGPUKChan;

// The frame's memory as the OS side wires it (fb.cpp: the IOSurface's memory descriptor, prepared).
struct FcWired {
    uint64_t *pages;            // physical address of each 4 KiB page (IONew(uint64_t, npages))
    uint64_t npages;
    void *cookie;               // whatever wire() keeps (references, the prepared descriptor)
};
struct FcOsOps {
    void *ctx;
    // Wire the frame's whole memory (f.md, from offset 0) and list its pages. Anything but success: CPU copy.
    IOReturn (*wire)(void *ctx, const AnaScanoutFrame &f, FcWired *out);
    // Undo wire(): unwire, drop the references, IODelete the page list.
    void (*unwire)(void *ctx, FcWired *w);
};

enum : uint32_t {
    kFcSubchannel = 4,          // the copy object's subchannel (as the user client's copy channels)
    kFcClass = 0xb0b5,          // MAXWELL_DMA_COPY_A (gm200 ce)
    kFcMaxSurfaces = 16,        // IOSurfaces cached (WindowServer cycles a few per display)
    kFcMaxTargets = 16,         // VRAM pipe surfaces mapped (two per head, plus ones of an old mode not yet freed)
    kFcPushSlots = 64,          // push-buffer slots, one per frame
    kFcSlotBytes = 512,
    kFcMaxRestarts = 3,
};
static const uint64_t kFcIdleNs = 1000000000ULL;     // an IOSurface mapping not used this long is dropped
static const uint64_t kFcRetryNs = 10000000000ULL;   // a failed channel is made again at most this often
static const uint64_t kFcCloseWaitNs = 20000000ULL;  // work still out when the channel is torn down
// GPU VA layout of the kernel VM: the push buffer, then one 1 GiB window per mapping (a 16384 x 16384 32-bit
// surface at most), then the range nvkm puts the channel's own memory in.
static const uint64_t kFcPushVa = 0x100000ULL;
static const uint64_t kFcMapBase = 1ULL << 32, kFcMapWindow = 1ULL << 30;
static const uint64_t kFcKernelVa = 1ULL << 39, kFcKernelSize = 64ULL << 20;

class FlipCopy {
public:
    // Never touches the GPU: the channel is made on the first copy (on the worker). nullptr: no memory.
    static FlipCopy *create(anv_device *dev, const FcOsOps &os);
    // Waits (kFcCloseWaitNs at most) for a copy still out, frees the channel, then every mapping and wiring.
    void destroy();

    // Copies frame f into dst (a VRAM pipe surface) and waits for the copy's completion value, at most timeoutNs.
    // kIOReturnSuccess: the copy is done; the caller may flip to dst. Anything else: nothing was copied that the
    // caller can rely on; it copies with the CPU (kIOReturnUnsupported: this frame only; kIOReturnNoDevice /
    // kIOReturnTimeout: the channel failed and is torn down; kIOReturnNotReady: no channel now).
    IOReturn copy(const AnaScanoutFrame &f, uint64_t trace, const anv_surface &dst, uint64_t timeoutNs, uint64_t now);
    // Whether the copy engine would take this frame for dst at all (format, sizes): false -> CPU copy.
    static bool frameOk(const AnaScanoutFrame &f, const anv_surface &dst);
    // dst is being freed: its mapping goes (after the last copy into it has completed or the channel is gone).
    void forget(const anv_surface &s);
    // IOSurface mappings idle for kFcIdleNs go (all: every one not in use).
    void collect(uint64_t now, bool all);
    void flush() { collect(0, true); }
    bool channelUp() const { return kc != nullptr; }
    bool givenUp() const { return failures >= kFcMaxRestarts; }

    struct Stats {
        uint64_t copies, hits, misses, wires, unwires, evictions, targetMaps, targetUnmaps, clears, failures, restarts;
    } st;
    // for the tests: the channel, and the last push written (CPU view, GPU VA, dwords)
    anv_gpu_chan *nvChan() const { return ch; }
    anv_gpu_conn *nvConn() const { return conn; }
    const uint32_t *lastPush(uint64_t *va, uint32_t *dwords) const;
    uint64_t surfaceVa(uint32_t sid) const;         // the GPU VA an IOSurface is mapped at (0: not cached)
    uint64_t targetVa(const anv_surface &s) const;  // the GPU VA a pipe surface is mapped at (0: not mapped)

private:
    // gone: dropped while a copy might still use it (no key any more); freed once that copy is done or the channel gone
    struct Src {
        bool used, gone;
        uint32_t sid;
        uint64_t trace;
        const void *obj, *md;
        FcWired w;
        anv_gpu_bo *bo;
        uint64_t va, size, lastUse, lastSeq;
        uint32_t window;
    };
    struct Dst {
        bool used, gone;
        uint64_t vram;
        const void *priv;
        anv_gpu_bo *bo;
        uint64_t va, size, lastSeq;
        uint32_t window;
    };
    anv_device *dev;
    FcOsOps os;
    anv_gpu_conn *conn;
    anv_gpu_chan *ch;
    AGPUKChan *kc;
    void *pushDma;                  // mk_dma
    uint32_t *pushCpu;
    anv_gpu_bo *pushBo;
    uint32_t nextSlot;
    uint64_t slotSeq[kFcPushSlots];
    uint64_t lastSeq;
    uint32_t lastSlot, lastDwords;
    uint32_t failures;
    uint64_t failedAt;
    bool windowUsed[kFcMaxSurfaces + kFcMaxTargets];
    Src src[kFcMaxSurfaces];
    Dst dst[kFcMaxTargets];

    IOReturn up(uint64_t now);
    void down(bool failed, uint64_t now);
    bool idle(uint64_t seq) const;
    int window();
    Src *source(const AnaScanoutFrame &f, uint64_t trace, uint64_t now, IOReturn *rc);
    Dst *target(const anv_surface &s, IOReturn *rc);
    void dropSrc(Src &s);
    void dropDst(Dst &d);
    void freeSrc(Src &s);
    void freeDst(Dst &d);
    void reapGone();
};

// The push-buffer methods of one frame, written to out (at most kFcSlotBytes / 4 dwords): the clears of what the
// frame does not cover (copy-engine remap with a constant 0) and the pitch-linear copy of the rows that fit. Returns
// the dword count; *clears: how many clear launches it holds. Exposed for the tests.
uint32_t fc_build_push(uint32_t *out, uint64_t srcVa, uint32_t srcPitch, uint32_t w, uint32_t h, uint64_t dstVa,
                       uint32_t dstPitch, uint32_t dstW, uint32_t dstH, uint32_t *clears);
#endif
