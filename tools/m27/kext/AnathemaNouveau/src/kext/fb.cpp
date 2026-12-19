// fb.cpp: AnathemaNouveauFB, one IOFramebuffer per display head of the card (docs/DESIGN.md 1.1, 2.1), driven through
// glue/anv_disp.h.
//
// Head 0 is the personality (IOFramebuffer match category, score 61000 over IONDRVFramebuffer's 20000). Its probe
// takes only GM200/GM204/GM206 (PMC_BOOT_0) on macOS 27.3 with boot-arg anv=1; anything else stays IONDRV's. Its start
// creates the GPU core (gpu.cpp) next to it under the same IOPCIDevice, and once nvkm is up the framebuffers of the
// other heads, all before anything may open them: the accelerator's display machine and the AGDC list only the
// framebuffers that exist when they start, so the PCI device gets "AnathemaHeads" when the list is complete.
//
// Two ways to start:
//  1. The card shows the boot screen (UEFI GOP in BAR1): head 0 starts on it at once, as IONDRV would. nvkm moves BAR1
//     to page tables, so drawing on the boot screen is held from before nvkm starts (NVClean's hand-over); the native
//     mode is lit on a fresh surface, the console moves there, and only then may a waiting open go on. Anything that
//     fails shuts nvkm down (BAR1 linear again) and leaves the boot screen: never a black screen from us.
//  2. No boot screen on the card (a secondary card, the VFIO guest with std VGA): the heads start offline and light
//     when nvkm is up and a display is connected.
// Opens (enableController) wait for the start, at most the start limit plus 15 s.
//
// The display pipe (AnathemaAccel's AnathemaGA and AnathemaAGDC, DESIGN.md 1.2, 2.2-2.3): every head answers the
// AnaScanoutOps contract (fb.h). Frames from WindowServer's pipe are IOSurfaces in system memory, which this display
// engine does not scan out, so each one is copied into one of two pipe surfaces of the head in VRAM by the card's copy
// engine (a kernel copy channel, flipcopy.h), and the head's base channel is flipped to it once the copy's completion
// value is reached (one flip in flight per head; the IOSurface of the frame on screen is kept until the next flip
// lands). The CPU copy stays as the fallback (no channel, a 10-bit frame, a failed channel; boot-arg anv_cecopy=0
// forces it). The copy and the flip run on the card's worker, never on the caller's thread. The accelerator's VBL
// comes from nvkm's vblank event through the 'vbl ' registrations below.
//
// Display work (mode sets, hot-plug, vblank enables) runs on one worker thread per card, so nvkm's display calls never
// overlap. Callers on WindowServer's paths post a job and wait a bounded time; nothing here waits unbounded on such a
// path, and no lock that IOFramebuffer's callers take is held across an nvkm call.
//
// From NVClean's fb.cpp (summythq/anathema agent/nvclean 4033433, MIT: boot-screen hold, console move, enableController
// wait and power table, connection attributes) and AnathemaFB.cpp (destinal/anathema agent/gpu-display-pipe, MIT: the
// multi-output framebuffer set, mode and timing answers).
// SPDX-License-Identifier: MIT
#include <IOKit/graphics/IOFramebuffer.h>
#include <IOKit/IOPlatformExpert.h>
#include <IOKit/IODeviceMemory.h>
#include <IOKit/IOLib.h>
#include <IOKit/IOWorkLoop.h>
#include <IOKit/IOMemoryDescriptor.h>
#include <libkern/version.h>
#include <pexpert/pexpert.h>
#include "kext.h"
#include "gpu.h"
#include "edid.h"
#include "barcheck.h"
#include "driver_id.h"
#include "fb.h"
#include "pipestate.h"
#include "surffence.h"
#include "gpuconn.h"
#include "flipcopy.h"
#include "dispqueue.h"
#include "dispsleep.h"
#include "../../glue/anv_disp.h"

// The instance sizes of the classes we subclass or call, from the 27.3 kernel debug kit (as NVClean). Headers that
// disagree would put our members over the superclass's: refuse to build, and check the running kernel's in probe().
static_assert(sizeof(IOService) == 0x88, "IOService size differs from the 27.3 KDK");
static_assert(sizeof(IOFramebuffer) == 0x1d0, "IOFramebuffer size differs from the 27.3 KDK");
static_assert(sizeof(IOPCIDevice) == 0xb8, "IOPCIDevice size differs from the 27.3 KDK");

enum : IODisplayModeID { kBootModeID = 0x1000, kOfflineModeID = 0x1001 };
enum { kMaxHeads = 8, kMaxOutputs = 16, kMaxModes = 32, kMaxVbl = 4, kEdidMax = 512 };
static const uint32_t kOfflineW = 640, kOfflineH = 480;
static const uint32_t kModesetWaitMs = 10000;   // WindowServer's thread waits this long for a mode set at most
// Display-pipe frames: the worker waits this long for the previous flip before it drops a frame; a flip not latched
// after kFlipGiveUpMs counts as done (the accelerator's transaction must complete: its watchdog is 300 ms, spec 15 2.3);
// while a flip is in flight the worker also looks every kFlipPollUs, in case no vblank event comes.
static const uint32_t kFlipWaitMs = 50, kFlipGiveUpMs = 500, kFlipPollUs = 8000;
// A frame's content (the GPU writes into its IOSurface, surffence.h): the worker waits at most kFrameBudgetMs from
// show() for them, in slices, letting other display work run in between; then the frame is shown as it is and the
// late writer is not waited for again for a second. The budget is what GETPARAM SURFACE_FENCE_BUDGET_NS tells user
// space (AnathemaGPU 1.1, gpuconn.h).
static const uint32_t kFrameBudgetMs = (uint32_t)(kSurfaceFenceBudgetNs / 1000000);
static const uint64_t kContentSliceNs = 2000000;
// The copy engine's copy of a frame: the worker waits this long for its completion value before it flips; a copy that
// takes longer fails the channel over to the CPU copy (flipcopy.h). A 3840x2160 frame over PCIe 3 takes a few ms.
static const uint64_t kCopyWaitNs = 30000000ULL;
static_assert(kFlipGiveUpMs * 1000000ULL == kPsFrameGiveUpNs, "pipestate.h gives frames up after the same time");
enum { kErrTimedOut = -60, kErrNoDev = -19, kErrInval = -22, kErrCanceled = -89, kErrBusy = -16 };

class AnathemaNouveauFB;

// A piece of display work for the card's worker thread (dispqueue.h). Static jobs (hot-plug, vblank enables) are
// embedded in Disp and queued at most once; the others are allocated by a waiter. The sleep jobs: dispsleep.h.
typedef DqJob DispJob;
enum { kJobModeset = 1, kJobHotplug, kJobVblank, kJobPresent, kJobFlipCheck, kJobReap, kJobCursor,
       kJobSleep, kJobSleepCopy, kJobWake, kJobDark };
// System sleep: the sleep job waits for what is queued before it at most this long; the wake job (relighting every
// head, DP training included) at most kWakeJobMs; a framebuffer powered on before the GPU core's wake has finished
// waits for it at most kFbWakeWaitMs (on IOFramebuffer's work loop).
static const uint32_t kSleepJobMs = 5000, kWakeJobMs = 20000, kFbWakeWaitMs = 25000;
enum : uint32_t { kGammaMax = 1024 };     // entries per channel setGammaTable takes (the output LUT resamples to 1024)

// What the card's framebuffers share: the device, the outputs, the worker. Owned by head 0.
struct Disp {
    IOPCIDevice *pci;
    AnathemaNouveauGPU *gpu;
    anv_device *dev;                    // set when nvkm is up
    bool bootScreen;                    // start path 1
    gpu_bar bars[3];
    AnathemaNouveauFB *fb[kMaxHeads];   // by head; fb[0] is the owner
    uint32_t nfb;
    anv_output out[kMaxOutputs];        // as anv_disp_outputs lists them; out[i].index (the DCB index) is what
    uint32_t nout;                      // anv_disp_* take and the hot-plug callback gives; i is ours (bit i of masks)
    DispQueue q;                        // the worker (dispqueue.h)
    DispJob hotplugJob, vblJob, flipJob, reapJob;
    volatile uint32_t hotplugMask;      // outputs with a hot-plug event not yet handled
    mk_timer *vblTimer;                 // setInterruptState may come with a spin lock held: the job is queued from here
    mk_timer *flipTimer;                // looks at flips in flight again (when no vblank event says so)
    FlipCopy *fc;                       // the copy channel for pipe frames (worker only; made on the first frame)
    bool cpuCopiesOnly;                 // boot-arg anv_cecopy=0
    // the hardware cursor and gamma: IOFramebuffer's calls record and arm this timer (they may come with a spin lock
    // held), the timer queues cursorJob, the worker applies every head's pending state (cursorRun)
    mk_timer *cursorTimer;
    DispJob cursorJob;
    bool hwCursor;                      // boot-arg anv_hwcursor=0: IOFramebuffer draws the cursor in software
    bool cursorPremult;                 // boot-arg anv_cursor_premult=0: the image's colour is not premultiplied
    volatile bool callbacks;
    // system sleep (docs/DESIGN.md 6.1): told: the GPU core's sleep has begun (frames declined) until the wake job;
    // down: the wake failed, nvkm is down: no display call any more, the heads offline
    volatile bool told, down;
    bool noSleep;                       // boot-arg anv_nosleep=1: the framebuffers keep the system from sleeping
};

// One connector's state as probed: which output answered, its EDID and the modes the output can carry.
struct Probe {
    bool connected;
    int output;                         // position in Disp::out, -1 none
    uint8_t edid[kEdidMax];
    uint32_t edidLen;
    anv_mode modes[kMaxModes];
    uint32_t nmodes;
    int preferred;
    EdidInfo info;
};

class AnathemaNouveauFB : public IOFramebuffer {
    OSDeclareDefaultStructors(AnathemaNouveauFB)
    friend struct DispOps;
    Disp *d;
    bool isOwner;
    uint32_t head;
    // The state below is read by IOFramebuffer's callers and changed by the start thread and the worker, under lock;
    // the lock is never held across an nvkm call or a wait.
    IOLock *lock;
    int connector, output;              // assigned connector, output (position in Disp::out) driving it; -1 none
    bool lit, onBoot, opened;
    mk_screen boot;
    anv_mode modes[kMaxModes];
    uint32_t nmodes, shownCount;
    int preferred;
    IODisplayModeID cur;
    uint32_t widthMM, heightMM;
    uint8_t edid[kEdidMax];
    uint32_t edidLen;
    // The head's VRAM surfaces (console and pipe surfaces), the frames handed over and the flips, with the rule for when
    // a surface may be freed (pipestate.h). Everything in it is under lock; the worker frees what reap() gives it.
    PipeState ps;
    IONotifier *modeNotifier;           // our own WillChange/DidChange handler (the family's hold on a surface ends)
    volatile bool flipOut;              // a flip is in flight (read without the lock by the vblank paths)
    mk_dma *placeholder;                // what an offline head's aperture is
    char outName[24];
    // interrupt registrations: IOFramebuffer's own and the accelerator's 'vbl ', IOFramebuffer's 'dci '
    struct Reg { IOFBInterruptProc proc; OSObject *target; void *ref; bool used, on; };
    IOSimpleLock *irqLock;
    Reg vbl[kMaxVbl], conn;
    bool connPending;
    volatile int dispatching;
    volatile uint64_t dispatcher;
    bool vblHw;                         // the worker's view of nvkm's vblank enable for this head
    uint64_t vblCount;
    // Gamma (setGammaTable) and the hardware cursor (setCursorImage/setCursorState): recorded under curLock, a spin
    // lock, and applied by the worker (cursorRun): never an nvkm call or a wait on the caller's thread, never a thread
    // or a thread call per event. The glue keeps both per head and sends them again with every mode set.
    IOSimpleLock *curLock;
    uint16_t *gamma, *gammaWork;        // 3 x kGammaMax 16-bit entries: pending (curLock), the worker's copy
    uint32_t gammaCount;
    bool gammaDirty;
    uint32_t *curBuf[3];                // ANV_CURSOR_MAX^2 A8R8G8B8 each: one ready, one being uploaded, one being filled
    uint32_t curW[3], curH[3];
    int curReady, curUsing, curFilling; // indices into curBuf, -1 none (curLock)
    bool curImgDirty, curStateDirty;
    int32_t cursorX, cursorY;
    bool cursorVisible;

    // Display-pipe frames (AnaScanoutOps, fb.h): in ps. The worker makes the pipe surfaces and sends the flips; the
    // ops (on the accelerator's threads) only hand frames over.
    AnaScanoutEventFn *evFn;            // (lock) the accelerator's frame-done event
    void *evArg;
    DispJob presentJob;
    mk_timer *announceTimer;

    // system sleep: what the head showed (dispsleep.h), IOFramebuffer's power state as it last set it, the
    // WillSleep/DidWake notifications seen (false phase / true phase, for the record)
    DsRecord sleepRec;
    uintptr_t fbPower;
    bool powerOffSent;
    uint32_t willSleep[2], didWake[2];
    static void dsLock(void *h);
    static void dsUnlock(void *h);
    static PipeState *dsState(void *h);
    static void dsFinish(void *h, PsOut &o);
    static bool dsLit(void *h, uint32_t *output, anv_mode *mode);
    DsHeadOps dsOps() { return DsHeadOps{ this, dsLock, dsUnlock, dsState, dsFinish, dsLit }; }

    bool setUp(Disp *disp, uint32_t index);
    bool online() const { return onBoot || lit; }
    bool modeFor(IODisplayModeID id, anv_mode *m, uint32_t *pitch);
    int light(IODisplayModeID id, bool restore = true);
    void goOffline();
    void finishOut(PsOut &o, bool onWorker);
    void watchModeChanges();
    void reapNow();
    void frameEvent(uint64_t seq);
    static void psFrameRelease(void *ctx, PsFrame *fr);
    static bool psConsoleOn(void *ctx, const anv_surface *s);
    static IOReturn modeEvent(OSObject *target, void *ref, IOFramebuffer *fb, IOIndex event, void *info);
    void takeProbe(const Probe &p, int connectorIndex);
    void fireConnect(bool remember);
    void vblank();
    bool vblWanted();
    void publishMode();
    // gamma and cursor (worker)
    void cursorRun();
    void cursorKick();
    // display pipe (worker)
    void presentRun();
    void pipeShutdown();
    bool pipeBuffers(const anv_surface &con);
    bool contentWait(const PsFrame &fr);
    void flipCheck();
    void flipLanded(bool givenUp);
    bool flipSettle(uint32_t ms);
    void dropWork(const char *why);
    // display pipe (the ops)
    IOReturn showFrame(AnaScanoutFrame *f);
    bool frameIsDone(uint64_t seq);
    void pipeRelease();
    IOReturn announceMode();
    IOReturn deliverAnnounce();
    IOReturn headTiming(AnaScanoutTiming *t);
    static void announceLater(void *arg);
    static IOReturn opScanoutMemory(IOService *s, IOMemoryDescriptor **md);
    static IOReturn opShow(IOService *s, AnaScanoutFrame *f);
    static bool opDone(IOService *s, uint64_t seq);
    static void opRelease(IOService *s);
    static IOReturn opAnnounceMode(IOService *s);
    static IOReturn opTiming(IOService *s, AnaScanoutTiming *t);
    static IOReturn opSetEvents(IOService *s, AnaScanoutEventFn *fn, void *arg);
    static const AnaScanoutOps scanoutOps, scanoutOpsVbl;

public:
    IOService *probe(IOService *provider, SInt32 *score) override;
    bool start(IOService *provider) override;
    void stop(IOService *provider) override;
    void free() override;

    IOReturn enableController() override;
    IODeviceMemory *getApertureRange(IOPixelAperture aperture) override;
    IODeviceMemory *getVRAMRange() override;
    const char *getPixelFormats() override { return IO32BitDirectPixels "\0"; }
    IOItemCount getDisplayModeCount() override;
    IOReturn getDisplayModes(IODisplayModeID *ids) override;
    IOReturn getInformationForDisplayMode(IODisplayModeID id, IODisplayModeInformation *info) override;
    UInt64 getPixelFormatsForDisplayMode(IODisplayModeID, IOIndex) override { return 0; }
    IOReturn getPixelInformation(IODisplayModeID id, IOIndex depth, IOPixelAperture aperture,
                                 IOPixelInformation *info) override;
    IOReturn getCurrentDisplayMode(IODisplayModeID *id, IOIndex *depth) override;
    IOReturn setDisplayMode(IODisplayModeID id, IOIndex depth) override;
    IOReturn setStartupDisplayMode(IODisplayModeID, IOIndex) override { return kIOReturnSuccess; }
    IOReturn getStartupDisplayMode(IODisplayModeID *id, IOIndex *depth) override;
    IOReturn getTimingInfoForDisplayMode(IODisplayModeID id, IOTimingInformation *info) override;
    IOItemCount getConnectionCount() override { return 1; }
    IOReturn getAttribute(IOSelect attribute, uintptr_t *value) override;
    IOReturn setAttribute(IOSelect attribute, uintptr_t value) override;
    IOReturn getAttributeForConnection(IOIndex index, IOSelect attribute, uintptr_t *value) override;
    IOReturn setAttributeForConnection(IOIndex index, IOSelect attribute, uintptr_t value) override;
    bool hasDDCConnect(IOIndex) override;
    IOReturn getDDCBlock(IOIndex index, UInt32 block, IOSelect type, IOOptionBits options, UInt8 *data,
                         IOByteCount *length) override;
    IOReturn setGammaTable(UInt32 channelCount, UInt32 dataCount, UInt32 dataWidth, void *data) override;
    IOReturn setCursorImage(void *cursorImage) override;
    IOReturn setCursorState(SInt32 x, SInt32 y, bool visible) override;
    bool isConsoleDevice() override;
    IOReturn registerForInterruptType(IOSelect type, IOFBInterruptProc proc, OSObject *target, void *ref,
                                      void **interruptRef) override;
    IOReturn unregisterInterrupt(void *interruptRef) override;
    IOReturn setInterruptState(void *interruptRef, UInt32 state) override;
    IOReturn callPlatformFunction(const OSSymbol *name, bool wait, void *p1, void *p2, void *p3, void *p4) override;
};

OSDefineMetaClassAndStructors(AnathemaNouveauFB, IOFramebuffer)

// ---- probe --------------------------------------------------------------------------------------------------------

static bool classSizesMatch()
{
    struct { const OSMetaClass *m; unsigned built; } c[] = {
        { IOService::metaClass, sizeof(IOService) },
        { IOFramebuffer::metaClass, sizeof(IOFramebuffer) },
        { IOPCIDevice::metaClass, sizeof(IOPCIDevice) },
    };
    bool ok = true;
    for (auto &k : c) {
        if (k.m->getClassSize() == k.built) continue;
        mk_log("%s is 0x%x bytes in this kernel, 0x%x in the headers we were built with", k.m->getClassName(),
               k.m->getClassSize(), k.built);
        ok = false;
    }
    return ok;
}

// PMC_BOOT_0 (BAR0 + 0) names the chip; nvkm decodes it the same way again in its device constructor.
static uint32_t readBoot0(IOPCIDevice *pci)
{
    IOMemoryMap *m = pci->mapDeviceMemoryWithRegister(kIOPCIConfigBaseAddress0, kIOMapInhibitCache);
    if (!m) return 0xffffffff;
    uint32_t v = *(volatile uint32_t *)m->getVirtualAddress();
    m->release();
    return v;
}

IOService *AnathemaNouveauFB::probe(IOService *provider, SInt32 *score)
{
    IOPCIDevice *p = OSDynamicCast(IOPCIDevice, provider);
    if (!p) return nullptr;
    // Off unless anv=1: then nothing of the driver runs (a release collection with the kext behaves as without it).
    uint32_t on = 0;
    if (!PE_parse_boot_argn("anv", &on, sizeof(on)) || !on) {
        IOLog(DRV_TAG ": off (boot-arg anv=1 not set)\n");
        return nullptr;
    }
    mk_init();
    if ((version_major != 27 || version_minor != 3) && !mk_boot_arg(DRV_ARG("anykernel"), 0)) {
        mk_log("built for Darwin 27.3, running on %d.%d: not taking the card", version_major, version_minor);
        return nullptr;
    }
    if (!classSizesMatch()) { mk_log("not taking the card"); return nullptr; }
    p->setMemoryEnable(true);
    uint32_t b0 = readBoot0(p);
    uint32_t chipset = (b0 & 0x1ff00000) >> 20;
    uint16_t device = p->configRead16(kIOPCIConfigDeviceID);
    // GM200, GM204, GM206: the chipsets glue/ has a table for. Turing and later belong to NVClean.
    if (chipset != 0x120 && chipset != 0x124 && chipset != 0x126) {
        mk_log("10de:%04x at %02x:%02x.%x, BOOT_0 0x%08x (chipset 0x%x): not a chip this build supports", device,
               p->getBusNumber(), p->getDeviceNumber(), p->getFunctionNumber(), b0, chipset);
        return nullptr;
    }
    mk_log("10de:%04x at %02x:%02x.%x, BOOT_0 0x%08x, chipset 0x%x, kernel %s", device, p->getBusNumber(),
           p->getDeviceNumber(), p->getFunctionNumber(), b0, chipset, version);
    if (!IOFramebuffer::probe(provider, score)) return nullptr;
    isOwner = true;
    return this;
}

// ---- per-head state -----------------------------------------------------------------------------------------------

static void offlineTiming(anv_mode *m)
{
    *m = { 25175, 640, 656, 752, 800, 480, 490, 492, 525, 0, 0, 0, 0 };        // VESA DMT 640x480 at 60 Hz
    m->refresh_mhz = mode_refresh_mhz(m);
}

// The firmware does not say its timing: a plausible 60 Hz one for the boot mode (as NVClean).
static void bootTiming(const mk_screen &sc, anv_mode *m)
{
    *m = {};
    m->h_active = (uint16_t)sc.width;
    m->h_sync_start = (uint16_t)(sc.width + 48);
    m->h_sync_end = (uint16_t)(sc.width + 80);
    m->h_total = (uint16_t)(sc.width + 160);
    m->v_active = (uint16_t)sc.height;
    m->v_sync_start = (uint16_t)(sc.height + 3);
    m->v_sync_end = (uint16_t)(sc.height + 8);
    m->v_total = (uint16_t)(sc.height + 45);
    m->pclk_khz = (uint32_t)((uint64_t)m->h_total * m->v_total * 60 / 1000);
    m->refresh_mhz = 60000;
}

bool AnathemaNouveauFB::setUp(Disp *disp, uint32_t index)
{
    d = disp;
    head = index;
    connector = output = -1;
    preferred = -1;
    cur = kOfflineModeID;
    PsOps po = { this, psFrameRelease, psConsoleOn };
    ps.init(po);
    presentJob.kind = kJobPresent;
    presentJob.head = index;
    presentJob.isStatic = true;
    lock = IOLockAlloc();
    irqLock = IOSimpleLockAlloc();
    curLock = IOSimpleLockAlloc();
    announceTimer = mk_timer_alloc(announceLater, this);
    if (!lock || !irqLock || !curLock || !announceTimer) return false;
    curReady = curUsing = curFilling = -1;
    gamma = IONew(uint16_t, 3 * kGammaMax);
    gammaWork = IONew(uint16_t, 3 * kGammaMax);
    // the cursor images are allocated here, not in setCursorImage (which may come with a spin lock held)
    for (int i = 0; d->hwCursor && i < 3; i++) {
        curBuf[i] = (uint32_t *)IOMalloc(ANV_CURSOR_MAX * ANV_CURSOR_MAX * 4);
        if (!curBuf[i]) { mk_log("head %u: no memory for cursor images: software cursor", head); break; }
    }
    // an offline head still answers with a mappable aperture; contiguous, so one physical range describes it
    placeholder = mk_dma_alloc((uint64_t)kOfflineW * kOfflineH * 4, 1, MK_CACHE_WC, 64);
    if (!placeholder) mk_log("head %u: no memory for the offline surface", head);
    // the framebuffers of one GPU: IOGraphics groups them by this pair (as Apple's multi-head drivers set it)
    setProperty("IOFBDependentID", d->pci->getRegistryEntryID(), 64);
    setProperty("IOFBDependentIndex", head, 32);
    setProperty(DRV_PROP("Head"), head, 32);
    // the order AnathemaAGDC lists framebuffers in (0x980: the list position is the stream id and the pipe index), and
    // the display-pipe contract this head answers (the table itself goes through callPlatformFunction, not the registry)
    setProperty("AnathemaFBHead", head, 32);
    setProperty(kAnaScanoutVersionKey, (unsigned long long)kAnaScanoutVersion, 32);
    return true;
}

bool AnathemaNouveauFB::modeFor(IODisplayModeID id, anv_mode *m, uint32_t *pitch)
{
    bool ok = true;
    IOLockLock(lock);
    if (onBoot) {
        ok = id == kBootModeID;
        if (ok) { bootTiming(boot, m); *pitch = boot.pitch; }
    } else if (lit) {
        ok = id >= 1 && (uint32_t)id <= nmodes;
        if (ok) {
            *m = modes[id - 1];
            const anv_surface *c = ps.current();
            *pitch = id == cur && c ? c->pitch : ((uint32_t)m->h_active * 4 + 255) & ~255u;
        }
    } else {
        ok = id == kOfflineModeID;
        if (ok) { offlineTiming(m); *pitch = kOfflineW * 4; }
    }
    IOLockUnlock(lock);
    return ok;
}

void AnathemaNouveauFB::publishMode()
{
    anv_mode m;
    uint32_t pitch;
    if (!modeFor(cur, &m, &pitch)) return;
    setProperty(DRV_PROP("Mode"), (uint64_t)m.h_active << 32 | (uint64_t)m.v_active << 16 | (m.refresh_mhz / 1000), 64);
    setProperty(DRV_PROP("Online"), online());
}

// ---- the worker -----------------------------------------------------------------------------------------------------

struct DispOps {
    static void post(Disp *d, DispJob *j) { d->q.post(j); }
    static int call(Disp *d, int kind, uint32_t head, uint32_t arg, uint32_t ms, bool front = false)
    {
        return d ? d->q.call(kind, head, arg, ms, front) : kErrNoDev;
    }
    static void runCb(void *ctx, DqJob *j) { run((Disp *)ctx, j); }
    static void lateCb(void *ctx, DqJob *j);
    static void run(Disp *d, DispJob *j);
    // system sleep: the display side of the GPU core's power steps (gpu.h DisplayPowerFn)
    static int power(void *ctx, int what, int arg);
    static void sleepHeads(Disp *d);
    static int wakeHeads(Disp *d, bool clear);
    static int darkHeads(Disp *d);
    static void hotplug(Disp *d);
    static void vblankSync(Disp *d);
    static void probe(Disp *d, int connector, Probe *p);
    static AnathemaNouveauFB *headFor(Disp *d, int connector, const Probe *p);
    static void vblankCb(void *arg, uint32_t head, uint64_t time_ns);
    static void hotplugCb(void *arg, uint32_t output);
    static void vblTimer(void *arg);
    static void cursorTimer(void *arg);
    static void flipTimer(void *arg);
    static void flipChecks(Disp *d);
    static int up(void *ctx, anv_device *dev);
    static void stopWorker(Disp *d);
};

// The heads are complete (or the start ended with head 0 alone). AnathemaAccel's NVIDIA personalities ask for this
// property (IOPropertyExistsMatch AnathemaHeads), and AnathemaGA and AnathemaAGDC must start only now: the display
// machine and the AGDC list the framebuffers that exist when they start, and never look again (DESIGN.md 1.1, 1.2).
// rematch: register the PCI device again so they are matched now that it has the property (only when nvkm's display
// is up; after a failed start the card stays as it is, with no accelerator).
// AnathemaDisplayReady says which: true with rematch, false after a start that left the display down (AnathemaHeads is
// still set, so an accelerator already waiting for it stops waiting, and AnathemaGA refuses the card on the false).
static void publishHeads(IOPCIDevice *pci, uint32_t n, bool rematch)
{
    pci->setProperty("AnathemaDisplayReady", rematch);
    pci->setProperty("AnathemaHeads", (unsigned long long)n, 32);
    if (rematch) pci->registerService();
}

// a mode set that finished after its caller gave up: IOFramebuffer reads the head again
void DispOps::lateCb(void *ctx, DqJob *j)
{
    Disp *d = (Disp *)ctx;
    if (j->kind == kJobModeset && j->head < d->nfb) d->fb[j->head]->fireConnect(true);
}

void DispOps::run(Disp *d, DispJob *j)
{
    switch (j->kind) {
    case kJobModeset:
        j->result = j->head < d->nfb ? d->fb[j->head]->light((IODisplayModeID)j->arg) : kErrInval;
        vblankSync(d);
        break;
    case kJobHotplug:
        hotplug(d);
        break;
    case kJobVblank:
        vblankSync(d);
        break;
    case kJobPresent:
        if (j->head < d->nfb) d->fb[j->head]->presentRun();
        vblankSync(d);
        break;
    case kJobFlipCheck:
        flipChecks(d);
        vblankSync(d);
        break;
    case kJobReap:
        break;
    case kJobCursor:
        for (uint32_t h = 0; h < d->nfb; h++) d->fb[h]->cursorRun();
        break;
    case kJobSleep:
        if (!d->told) {
            // queued before a sleep whose wake has already run (it timed out there): nothing to do any more
            mk_log("sleep job after the wake: nothing done");
            j->result = 0;
            return;
        }
        sleepHeads(d);
        j->result = 0;
        for (uint32_t h = 0; h < d->nfb; h++) j->result += d->fb[h]->sleepRec.lit;
        return;                         // nothing reaped now: the heads are off, nvkm suspends next
    case kJobSleepCopy:
        // the copy channel of the display pipe: its last copy done (destroy waits for it, bounded), then freed with its
        // mappings; the first frame after the wake makes a new one
        if (d->fc) { d->fc->destroy(); d->fc = nullptr; }
        return;
    case kJobWake:
        j->result = wakeHeads(d, j->arg != 0);
        vblankSync(d);
        break;
    case kJobDark:
        j->result = darkHeads(d);
        return;
    }
    // what a job (or a notification on another thread) let go of: freed here, where nvkm's display calls run
    if (!d->down)
        for (uint32_t h = 0; h < d->nfb; h++) d->fb[h]->reapNow();
}

// Every head's flip in flight, looked at again; the timer comes back while one is still in flight.
void DispOps::flipChecks(Disp *d)
{
    bool pending = false;
    for (uint32_t h = 0; h < d->nfb; h++) {
        d->fb[h]->flipCheck();
        pending |= d->fb[h]->flipOut;
    }
    if (pending && d->flipTimer) mk_timer_arm(d->flipTimer, kFlipPollUs);
}

void DispOps::flipTimer(void *arg)
{
    Disp *d = (Disp *)arg;
    post(d, &d->flipJob);
}

// ---- system sleep (docs/DESIGN.md 6.1; the GPU core's power steps, gpu.cpp and power.h) ----------------------------
// The head's side of dispsleep.h's steps: its lock, its PipeState, what a call said to do, what it shows.
void AnathemaNouveauFB::dsLock(void *h) { IOLockLock(((AnathemaNouveauFB *)h)->lock); }
void AnathemaNouveauFB::dsUnlock(void *h) { IOLockUnlock(((AnathemaNouveauFB *)h)->lock); }
PipeState *AnathemaNouveauFB::dsState(void *h) { return &((AnathemaNouveauFB *)h)->ps; }
void AnathemaNouveauFB::dsFinish(void *h, PsOut &o) { ((AnathemaNouveauFB *)h)->finishOut(o, true); }
bool AnathemaNouveauFB::dsLit(void *h, uint32_t *output, anv_mode *mode)
{
    AnathemaNouveauFB *fb = (AnathemaNouveauFB *)h;      // (under its lock)
    if (!fb->lit || fb->output < 0 || fb->cur < 1 || (uint32_t)fb->cur > fb->nmodes) return false;
    *output = fb->d->out[fb->output].index;
    *mode = fb->modes[fb->cur - 1];
    return true;
}

// The sleep job (worker), after everything queued before it: every head's flip settled, frames done and released,
// the head off and its mode recorded; the queue parked, so later jobs (a mode set, hot-plug, frames) wait for the wake.
void DispOps::sleepHeads(Disp *d)
{
    for (uint32_t h = 0; h < d->nfb; h++) {
        AnathemaNouveauFB *fb = d->fb[h];
        bool lit = ds_sleep_head(d->dev, h, fb->dsOps(), kFlipWaitMs, &fb->sleepRec);
        fb->flipOut = false;
        fb->vblHw = false;              // the display client goes with nvkm's suspend: its vblank notifiers too
        if (lit)
            mk_log("head %u: asleep at %ux%u%s (off %d)", h, fb->sleepRec.mode.h_active, fb->sleepRec.mode.v_active,
                   fb->sleepRec.hadFlip ? fb->sleepRec.flipSettled ? ", its last flip landed" : ", its last flip given up" : "",
                   fb->sleepRec.offResult);
    }
    d->q.park();
}

// The wake job (a front job on the parked worker), after nvkm came back: every head that was lit lit again at its mode
// on its console surface (cleared first if VRAM lost its contents), with its gamma and cursor; one that does not light
// goes offline and fires its connect interrupt. Then the queue runs again, and every output is looked at once (a
// display unplugged or plugged while asleep). Returns heads relit | heads gone dark << 8.
int DispOps::wakeHeads(Disp *d, bool clear)
{
    int back = 0, dark = 0;
    for (uint32_t h = 0; h < d->nfb; h++) {
        AnathemaNouveauFB *fb = d->fb[h];
        bool was = fb->sleepRec.lit;
        int r = ds_wake_head(d->dev, h, fb->dsOps(), clear, &fb->sleepRec);
        if (r) {
            mk_log("head %u: not lit again after the wake (%d): offline", h, r);
            fb->goOffline();
            fb->fireConnect(true);
            dark++;
        } else if (was) {
            mk_log("head %u: lit again at %ux%u%s", h, fb->sleepRec.mode.h_active, fb->sleepRec.mode.v_active,
                   fb->sleepRec.cleared ? " (VRAM was lost: the console cleared)" : "");
            fb->publishMode();
            back++;
        }
    }
    d->told = false;
    d->q.unpark();
    d->hotplugMask = d->nout >= 32 ? ~0u : (1u << d->nout) - 1;
    post(d, &d->hotplugJob);
    post(d, &d->cursorJob);             // what setCursorState/setGammaTable recorded while asleep
    return back | dark << 8;
}

// The wake failed and nvkm stays down: no display call any more; every lit head goes offline for macOS (the
// placeholder mode and aperture) and fires its connect interrupt, so WindowServer drops the display. The surfaces stay
// allocated until the driver stops.
int DispOps::darkHeads(Disp *d)
{
    int n = 0;
    d->down = true;
    d->told = false;
    for (uint32_t h = 0; h < d->nfb; h++) {
        AnathemaNouveauFB *fb = d->fb[h];
        PsOut o;
        IOLockLock(fb->lock);
        fb->ps.wake(o);
        bool was = fb->lit;
        if (was) {
            fb->ps.reset(o);
            fb->ps.headOff(o);
            fb->lit = false;
            fb->nmodes = 0;
            fb->edidLen = 0;
            fb->preferred = -1;
            fb->cur = kOfflineModeID;
        }
        IOLockUnlock(fb->lock);
        fb->finishOut(o, true);         // (no reap: the device is down)
        if (!was) continue;
        fb->publishMode();
        fb->fireConnect(true);
        n++;
    }
    d->q.unpark();
    return n;
}

// The GPU core's power steps call this (gpu.h DisplayPowerFn).
int DispOps::power(void *ctx, int what, int arg)
{
    Disp *d = (Disp *)ctx;
    switch (what) {
    case AnathemaNouveauGPU::kPowerTell:
        d->told = true;                 // new frames are declined: the accelerator copies them into the console
        return 0;
    case AnathemaNouveauGPU::kPowerSleep: {
        int r = call(d, kJobSleep, 0, 0, kSleepJobMs);
        if (r == kDqTimedOut) mk_log("sleep: the display worker did not reach the sleep job in %u ms", kSleepJobMs);
        return r;
    }
    case AnathemaNouveauGPU::kPowerCopyOff:
        return call(d, kJobSleepCopy, 0, 0, 2000, true);
    case AnathemaNouveauGPU::kPowerWake:
        return call(d, kJobWake, 0, (uint32_t)arg, kWakeJobMs, true);
    case AnathemaNouveauGPU::kPowerDark:
        return call(d, kJobDark, 0, 0, 2000, true);
    }
    return kErrInval;
}

void DispOps::stopWorker(Disp *d)
{
    if (!d->q.stop(5000000000ULL)) mk_log("display worker still busy after 5 s");
}

// ---- callbacks from nvkm (its worker thread: may block, must not call anv_disp_* from here) ----------------------------

void DispOps::vblankCb(void *arg, uint32_t head, uint64_t)
{
    Disp *d = (Disp *)arg;
    if (!d || !d->callbacks || head >= d->nfb) return;
    d->fb[head]->vblank();
    // a flip may have landed at this vblank: the worker asks nvkm (not from here: no anv_disp_* in a callback)
    if (d->fb[head]->flipOut) post(d, &d->flipJob);
}

void DispOps::hotplugCb(void *arg, uint32_t output)
{
    Disp *d = (Disp *)arg;
    if (!d || !d->callbacks || output >= 32) return;
    for (uint32_t o = 0; o < d->nout && o < 32; o++) {
        if (d->out[o].index != output) continue;
        __sync_fetch_and_or(&d->hotplugMask, 1u << o);
        post(d, &d->hotplugJob);
        return;
    }
    mk_log("hot-plug on output %u, which nvkm did not list", output);
}

void DispOps::vblTimer(void *arg)
{
    Disp *d = (Disp *)arg;
    post(d, &d->vblJob);
}

void DispOps::cursorTimer(void *arg)
{
    Disp *d = (Disp *)arg;
    post(d, &d->cursorJob);
}

// ---- connectors ------------------------------------------------------------------------------------------------------

// Which output of a connector answers: the one hot-plug detect calls connected, preferring the one whose EDID reads
// (a DP connector has a DP and a TMDS output; a passive DP-to-HDMI adapter answers on the TMDS one). The modes are
// the EDID's detailed timings the output can carry; a connected display without EDID gets standard timings.
void DispOps::probe(Disp *d, int connector, Probe *p)
{
    static const uint32_t order[] = { ANV_OUT_DP, ANV_OUT_EDP, ANV_OUT_HDMI, ANV_OUT_DVI, ANV_OUT_ANALOG, ANV_OUT_UNKNOWN };
    memset(p, 0, sizeof(*p));
    p->output = -1;
    p->preferred = -1;
    int firstConnected = -1;
    for (uint32_t t : order) {
        for (uint32_t o = 0; o < d->nout && p->output < 0; o++) {
            const anv_output &x = d->out[o];
            if ((int)x.connector != connector || x.type != t) continue;
            int r = anv_disp_detect(d->dev, x.index);
            // an error is "unknown" (anv_output.connected -1), not a hot-plug state: the output is not taken
            d->out[o].connected = r < 0 ? -1 : r;
            if (r < 0) {
                static int logged;
                if (logged++ < 8) mk_log("%s: hot-plug detect failed (%d): state unknown, not used", x.name, r);
            }
            if (r != 1) continue;
            if (firstConnected < 0) firstConnected = (int)o;
            uint32_t len = 0;
            r = anv_disp_edid(d->dev, x.index, p->edid, kEdidMax, &len);
            if (r == 0 && edid_valid(p->edid, len)) { p->output = (int)o; p->edidLen = len; }
            else mk_log("%s: connected, EDID read -> %d (%u bytes)", x.name, r, len);
        }
    }
    if (p->output < 0) p->output = firstConnected;
    if (p->output < 0) return;
    p->connected = true;
    anv_mode all[kMaxModes];
    uint32_t n = edid_modes(p->edid, p->edidLen, all, kMaxModes, &p->info);
    bool fromEdid = n != 0;
    if (!n) n = edid_fallback_modes(all, kMaxModes);
    for (uint32_t i = 0; i < n; i++) {
        int r = anv_disp_mode_valid(d->dev, d->out[p->output].index, &all[i]);
        if (r) {
            mk_log("%s: %ux%u at %u.%03u Hz, %u kHz: refused by the output (%d)", d->out[p->output].name,
                   all[i].h_active, all[i].v_active, all[i].refresh_mhz / 1000, all[i].refresh_mhz % 1000,
                   all[i].pclk_khz, r);
            continue;
        }
        if (fromEdid && (int)i == p->info.preferred) p->preferred = (int)p->nmodes;
        p->modes[p->nmodes++] = all[i];
    }
    if (p->preferred < 0 && p->nmodes) p->preferred = fromEdid ? 0 : (int)p->nmodes - 1;
    mk_log("%s: connected, EDID %u bytes%s%s, %u of %u modes usable, preferred %ux%u, %ux%u mm",
           d->out[p->output].name, p->edidLen, p->info.name[0] ? ", " : "", p->info.name, p->nmodes, n,
           p->nmodes ? p->modes[p->preferred].h_active : 0, p->nmodes ? p->modes[p->preferred].v_active : 0,
           p->info.widthMM, p->info.heightMM);
    if (!p->nmodes) p->connected = false;
}

// The head that shows a connector: the one it was given, else the first free head its output can drive.
AnathemaNouveauFB *DispOps::headFor(Disp *d, int connector, const Probe *p)
{
    for (uint32_t h = 0; h < d->nfb; h++)
        if (d->fb[h]->connector == connector) return d->fb[h];
    uint32_t mask = 0;
    if (p && p->output >= 0) mask = d->out[p->output].heads;
    else for (uint32_t o = 0; o < d->nout; o++) if ((int)d->out[o].connector == connector) mask |= d->out[o].heads;
    for (uint32_t h = 0; h < d->nfb; h++)
        if (d->fb[h]->connector < 0 && (mask & (1u << h))) return d->fb[h];
    return nullptr;
}

void AnathemaNouveauFB::takeProbe(const Probe &p, int connectorIndex)
{
    IOLockLock(lock);
    connector = connectorIndex;
    output = p.output;
    memcpy(modes, p.modes, sizeof(anv_mode) * p.nmodes);
    nmodes = p.nmodes;
    preferred = p.preferred;
    memcpy(edid, p.edid, p.edidLen);
    edidLen = p.edidLen;
    widthMM = p.info.widthMM;
    heightMM = p.info.heightMM;
    if (output >= 0) strlcpy(outName, d->out[output].name, sizeof(outName));
    IOLockUnlock(lock);
}

// ---- lighting a head (start thread before the worker exists, the worker after) ----------------------------------------

// Lights mode id (1-based in modes[]) on a fresh surface. On failure the previous mode is lit again if there was one
// and restore says the mode list is still the one it came from (not after a display change). The old surface is not
// freed here: pipestate.h says when (the family may still hold it until the mode is announced).
int AnathemaNouveauFB::light(IODisplayModeID id, bool restore)
{
    anv_device *dev = d->dev;
    IOLockLock(lock);
    bool ok = id >= 1 && (uint32_t)id <= nmodes && output >= 0;
    anv_mode m = ok ? modes[id - 1] : anv_mode{};
    int out = output;
    bool wasLit = lit && restore && cur >= 1 && (uint32_t)cur <= nmodes && cur != id;
    anv_mode wasMode = wasLit ? modes[cur - 1] : anv_mode{};
    int oldSlot = ps.currentSlot();
    anv_surface old = ps.current() ? *ps.current() : anv_surface{};
    IOLockUnlock(lock);
    if (!ok || !dev) return kErrInval;

    char crumb[48];
    snprintf(crumb, sizeof(crumb), "modeset head %u %ux%u", head, m.h_active, m.v_active);
    mk_breadcrumb(crumb);
    anv_surface ns = {};
    int r = anv_disp_surface_alloc(dev, m.h_active, m.v_active, 0, &ns);
    if (r) {
        mk_log("head %u: no %ux%u surface (%d)", head, m.h_active, m.v_active, r);
        return r;
    }
    IOLockLock(lock);
    int slot = ps.consoleAdd(ns);
    IOLockUnlock(lock);
    if (slot < 0) {
        // every slot holds a surface something may still use (the accelerator has not let go of old modes yet)
        mk_log("head %u: %u surfaces still in use: %ux%u not set now", head, (unsigned)kPsMaxSurf, m.h_active, m.v_active);
        anv_disp_surface_free(dev, &ns);
        return kErrBusy;
    }
    if (ns.cpu) memset(ns.cpu, 0, (size_t)ns.size);
    uint64_t t0 = mk_now_ns();
    r = anv_disp_modeset(dev, head, d->out[out].index, &m, &ns);
    mk_log("head %u on %s: %ux%u at %u.%03u Hz (%u kHz), surface VRAM 0x%llx pitch %u -> %d (%llu ms)", head,
           d->out[out].name, m.h_active, m.v_active, m.refresh_mhz / 1000, m.refresh_mhz % 1000, m.pclk_khz,
           (unsigned long long)ns.vram, ns.pitch, r, (mk_now_ns() - t0) / 1000000);
    PsOut o = {};
    // whichever way it went, the head no longer shows a pipe surface, and those are the old mode's size
    IOLockLock(lock);
    ps.reset(o);
    if (r) ps.consoleFailed(slot);
    IOLockUnlock(lock);
    if (r) {
        // the head is off now; what it showed before comes back if it can
        bool back = wasLit && oldSlot >= 0 && anv_disp_modeset(dev, head, d->out[out].index, &wasMode, &old) == 0;
        IOLockLock(lock);
        if (back) ps.scanoutIs(oldSlot, o);
        else ps.headOff(o);
        lit = back;
        if (!back && !onBoot) cur = kOfflineModeID;
        IOLockUnlock(lock);
        finishOut(o, true);
        publishMode();
        if (!back && wasLit) mk_log("head %u: the previous mode did not come back either", head);
        return r;
    }
    IOLockLock(lock);
    ps.consoleLit(slot, o);
    lit = true;
    onBoot = false;
    cur = id;
    IOLockUnlock(lock);
    finishOut(o, true);
    publishMode();
    return 0;
}

// The kernel console draws on s (head 0 after the hand-over, with no WindowServer to move the console): then s is kept,
// and freed at a later reap once the console has moved on.
static bool consoleOn(const anv_surface &s)
{
    PE_Video v = {};
    if (!s.cpu || IOService::getPlatform()->getConsoleInfo(&v) != kIOReturnSuccess) return false;
    return (uint64_t)v.v_baseAddr >= (uint64_t)s.cpu && (uint64_t)v.v_baseAddr < (uint64_t)s.cpu + s.size;
}

bool AnathemaNouveauFB::psConsoleOn(void *, const anv_surface *s) { return consoleOn(*s); }

void AnathemaNouveauFB::psFrameRelease(void *, PsFrame *fr)
{
    if (fr->f.surface) fr->f.surface->release();
    if (SfrSnapshot *sn = (SfrSnapshot *)fr->fence) {
        sfr_release(sn);
        IOFree(sn, sizeof(*sn));
    }
    fr->f.surface = nullptr;
    fr->fence = nullptr;
}

void AnathemaNouveauFB::frameEvent(uint64_t seq)
{
    IOLockLock(lock);
    AnaScanoutEventFn *fn = evFn;
    void *arg = evArg;
    IOLockUnlock(lock);
    if (fn) fn(arg, kAnaScanoutEventFrameDone, seq);
}

// What a PipeState call said to do, without the lock: frames released, the frame-done event, the announce timer, and
// surfaces freed (on the worker or the start thread, where nvkm's display calls run; elsewhere the worker is asked).
void AnathemaNouveauFB::finishOut(PsOut &o, bool onWorker)
{
    ps.finish(o);
    if (o.lost) mk_log("head %u: %u frames' references lost (pipestate)", head, o.lost);
    if (o.done) frameEvent(o.done);
    if (o.announce && announceTimer) mk_timer_arm(announceTimer, kPsAnnounceDelayUs);
    if (o.reap) {
        if (onWorker) reapNow();
        else if (d && d->q.running()) DispOps::post(d, &d->reapJob);
    }
    o = PsOut();
}

void AnathemaNouveauFB::reapNow()
{
    if (!d->dev || d->down) return;
    anv_surface f[kPsMaxSurf];
    IOLockLock(lock);
    uint32_t n = ps.reap(f, kPsMaxSurf);
    IOLockUnlock(lock);
    for (uint32_t i = 0; i < n; i++) {
        if (d->fc) d->fc->forget(f[i]);
        anv_disp_surface_free(d->dev, &f[i]);
    }
}

void AnathemaNouveauFB::goOffline()
{
    if (d->dev) anv_disp_off(d->dev, head);
    PsOut o = {};
    IOLockLock(lock);
    ps.reset(o);
    ps.headOff(o);
    lit = false;
    nmodes = 0;
    edidLen = 0;
    preferred = -1;
    cur = kOfflineModeID;
    IOLockUnlock(lock);
    finishOut(o, true);
    publishMode();
}

// ---- hot-plug and vblank enables (worker) ------------------------------------------------------------------------------

void DispOps::hotplug(Disp *d)
{
    uint32_t mask = __sync_fetch_and_and(&d->hotplugMask, 0);
    if (d->down) return;
    uint32_t done = 0;              // connectors handled in this round
    Probe *p = (Probe *)IOMallocZero(sizeof(Probe));
    if (!p) return;
    for (uint32_t o = 0; o < d->nout; o++) {
        if (!(mask & (1u << o))) continue;
        int c = (int)d->out[o].connector;
        if (c < 32 && (done & (1u << c))) continue;
        if (c < 32) done |= 1u << c;
        probe(d, c, p);
        AnathemaNouveauFB *fb = headFor(d, c, p->connected ? p : nullptr);
        if (!fb) {
            if (p->connected) mk_log("%s: connected, but no free head can drive it", d->out[o].name);
            continue;
        }
        IOLockLock(fb->lock);
        bool was = fb->lit, same = was && fb->edidLen == p->edidLen && !memcmp(fb->edid, p->edid, p->edidLen);
        IOLockUnlock(fb->lock);
        if (p->connected && same) continue;                 // a pulse (DP IRQ) with the same display: nothing to do
        if (p->connected) {
            fb->takeProbe(*p, c);
            int r = fb->light(p->preferred + 1, false);
            mk_log("head %u: display %s on %s: %s", fb->head, was ? "changed" : "connected", d->out[p->output].name,
                   r ? "not lit" : "lit");
            if (r && was) fb->goOffline();
        } else if (was) {
            mk_log("head %u: display removed from %s", fb->head, fb->outName);
            fb->goOffline();
        } else {
            continue;
        }
        // This mode change did not go through IOFramebuffer's setDisplayMode, so the accelerator saw no
        // WillChange/DidChange: light/goOffline armed the announce if the family still holds the old surface.
        fb->fireConnect(true);
    }
    IOFree(p, sizeof(Probe));
    vblankSync(d);
}

bool AnathemaNouveauFB::vblWanted()
{
    bool want = false;
    IOSimpleLockLock(irqLock);
    for (auto &r : vbl) want |= r.used && r.on;
    IOSimpleLockUnlock(irqLock);
    // a flip in flight needs the vblank event too: it is when the worker asks whether the flip landed
    return (want || flipOut) && lit;
}

void DispOps::vblankSync(Disp *d)
{
    if (!d->dev || d->down) return;
    for (uint32_t h = 0; h < d->nfb; h++) {
        AnathemaNouveauFB *fb = d->fb[h];
        bool want = fb->vblWanted();
        if (want == fb->vblHw) continue;
        int r = anv_disp_vblank_enable(d->dev, h, want);
        if (!r) fb->vblHw = want;
        else mk_log("head %u: vblank %s -> %d", h, want ? "on" : "off", r);
    }
}

// ---- interrupts ---------------------------------------------------------------------------------------------------------

// From nvkm's vblank event. The family's handlers (IOFramebuffer's, the accelerator's signalVBLInterrupt) are made for
// interrupt context: they only stamp times and trigger event sources.
void AnathemaNouveauFB::vblank()
{
    Reg call[kMaxVbl];
    unsigned n = 0;
    IOSimpleLockLock(irqLock);
    for (auto &r : vbl)
        if (r.used && r.on) call[n++] = r;
    dispatching++;
    dispatcher = mk_thread_id();
    IOSimpleLockUnlock(irqLock);
    for (unsigned i = 0; i < n; i++) call[i].proc(call[i].target, call[i].ref);
    vblCount++;
    IOSimpleLockLock(irqLock);
    dispatching--;
    IOSimpleLockUnlock(irqLock);
}

// remember: a change nobody is registered for yet is delivered at registration (IOFramebuffer::open registers after
// the hot-plug may have happened)
void AnathemaNouveauFB::fireConnect(bool remember)
{
    Reg r = {};
    IOSimpleLockLock(irqLock);
    if (conn.used && conn.on) { r = conn; connPending = false; }
    else if (remember) connPending = true;
    IOSimpleLockUnlock(irqLock);
    if (r.proc) r.proc(r.target, r.ref);
}

IOReturn AnathemaNouveauFB::registerForInterruptType(IOSelect type, IOFBInterruptProc proc, OSObject *target, void *ref,
                                                     void **interruptRef)
{
    if (type != kIOFBVBLInterruptType && type != kIOFBConnectInterruptType)
        return IOFramebuffer::registerForInterruptType(type, proc, target, ref, interruptRef);
    if (!proc || !interruptRef) return kIOReturnBadArgument;
    Reg *slot = nullptr;
    Reg fire = {};
    IOSimpleLockLock(irqLock);
    if (type == kIOFBConnectInterruptType) {
        slot = &conn;
    } else {
        for (auto &r : vbl)
            if (!r.used) { slot = &r; break; }
    }
    if (slot) {
        // enabled from the start, as a driver's interrupt sources are: the accelerator's pipe disables its 'vbl ' right
        // after registering it (gpu-cleanroom spec 07) and enables it per request
        *slot = { proc, target, ref, true, true };
        if (slot == &conn && connPending) { fire = conn; connPending = false; }
    }
    IOSimpleLockUnlock(irqLock);
    if (!slot) return kIOReturnNoResources;
    *interruptRef = slot;
    if (slot != &conn && d->vblTimer) mk_timer_arm(d->vblTimer, 0);
    if (fire.proc) fire.proc(fire.target, fire.ref);
    return kIOReturnSuccess;
}

IOReturn AnathemaNouveauFB::unregisterInterrupt(void *interruptRef)
{
    Reg *r = (Reg *)interruptRef;
    bool ours = r == &conn;
    for (auto &v : vbl) ours |= r == &v;
    if (!ours) return IOFramebuffer::unregisterInterrupt(interruptRef);
    IOSimpleLockLock(irqLock);
    *r = {};
    IOSimpleLockUnlock(irqLock);
    // a vblank delivery that copied it may still be calling it: wait for that (bounded), unless it is this thread
    if (mk_can_block() && dispatcher != mk_thread_id()) {
        uint64_t t0 = mk_now_ns();
        while (dispatching && mk_now_ns() - t0 < 100000000ULL) IOSleep(1);
    }
    if (r != &conn && d->vblTimer) mk_timer_arm(d->vblTimer, 0);
    return kIOReturnSuccess;
}

// No waiting and no lock that sleeps: IOFramebuffer may call this with a spin lock held. The vblank enable reaches
// nvkm through the worker.
IOReturn AnathemaNouveauFB::setInterruptState(void *interruptRef, UInt32 state)
{
    Reg *r = (Reg *)interruptRef;
    bool isVbl = false;
    for (auto &v : vbl) isVbl |= r == &v;
    if (r != &conn && !isVbl) return IOFramebuffer::setInterruptState(interruptRef, state);
    Reg fire = {};
    IOSimpleLockLock(irqLock);
    if (r->used) {
        r->on = state != 0;
        if (r == &conn && r->on && connPending) { fire = conn; connPending = false; }
    }
    IOSimpleLockUnlock(irqLock);
    if (isVbl && d->vblTimer) mk_timer_arm(d->vblTimer, 0);
    if (fire.proc) fire.proc(fire.target, fire.ref);
    return kIOReturnSuccess;
}

// ---- display pipe (AnaScanoutOps, fb.h; DESIGN.md 2.2-2.4) ------------------------------------------------------------
//
// The accelerator's pipe hands over plane 0 of each transaction (show). The frame is queued for the card's worker, which
// waits (bounded, in slices) for the GPU writes into its IOSurface that the surface fence registry knows of
// (surffence.h, DESIGN.md 2.4), then for the previous flip of the head (bounded), copies the IOSurface into the pipe
// surface that is not on screen and flips the base channel to it. The transaction completes when the flip has latched
// (done, and the frame-done event so the accelerator does not wait for its poll). release puts the console surface
// back; a mode set or the display going away resets the frames (pipestate.h). The console surface stays the pipe's
// framebuffer resource throughout (scanoutMemory), and a frame this head cannot take (format, no VRAM, not lit) goes
// the accelerator's copy way into it. Which surface may be freed when is pipestate's rule; the worker frees.

// 'BGRA'/'BGRX' (and 0, CoreDisplay's unnamed 32-bit) as they are, 'l10r'/'w30r' (ARGB2101010) cut to 8 bits
static bool frameFormatOk(const AnaScanoutFrame &f)
{
    bool fmt = f.format == 'BGRA' || f.format == 'BGRX' || f.format == 0 || f.format == 'l10r' || f.format == 'w30r';
    return fmt && !f.addressFormat && !f.compression && f.w && f.h && f.stride >= f.w * 4 && f.md && f.surface;
}

IOReturn AnathemaNouveauFB::showFrame(AnaScanoutFrame *f)
{
    bool fmtOk = frameFormatOk(*f);
    uint64_t now = mk_now_ns();
    // the GPU writes still to come into this surface, from the registry (its own lock, never ours or the family's)
    SfrSnapshot *fence = nullptr;
    SfrSnapshot sn;
    if (fmtOk && sfr_snapshot(f->sid, 0, now, &sn)) {
        fence = (SfrSnapshot *)IOMalloc(sizeof(SfrSnapshot));
        if (fence) *fence = sn;
        else sfr_release(&sn);          // shown without waiting rather than not at all
    }
    IOLockLock(lock);
    if (fmtOk && lit && (d->told || ps.asleep()) && !d->down) {
        // the GPU sleeps or is going to: not shown, done at once (the accelerator must not copy it into VRAM now)
        PsOut o = {};
        f->seq = ps.swallow(o);
        IOLockUnlock(lock);
        if (fence) { sfr_release(fence); IOFree(fence, sizeof(*fence)); }
        finishOut(o, false);
        return kIOReturnSuccess;
    }
    bool can = fmtOk && lit && ps.current() && !ps.noBuffers() && d->dev && d->q.running() && !d->down;
    if (!can) {
        // the accelerator copies this one into the console surface: that must be what the head shows
        bool back = ps.declined();
        bool noBufs = ps.noBuffers();
        IOLockUnlock(lock);
        if (fence) { sfr_release(fence); IOFree(fence, sizeof(*fence)); }
        if (back) DispOps::post(d, &presentJob);
        static int logged;
        if (logged++ < 4)
            mk_log("head %u: frame %ux%u '%c%c%c%c' not taken (%s): the accelerator copies it", head, f->w, f->h,
                   (char)(f->format >> 24), (char)(f->format >> 16), (char)(f->format >> 8), (char)f->format,
                   !fmtOk ? "format" : !lit ? "head not lit" : noBufs ? "no VRAM for pipe surfaces" : d->down ?
                   "the GPU did not come back" : "no worker");
        return kIOReturnUnsupported;
    }
    f->surface->retain();
    PsFrame fr = {};
    fr.f = *f;
    fr.fence = fence;
    PsOut o = {};
    f->seq = ps.show(fr, now, o);
    IOLockUnlock(lock);
    finishOut(o, false);
    DispOps::post(d, &presentJob);
    return kIOReturnSuccess;
}

// Never waits: what the worker has recorded, or a frame given up after kFlipGiveUpMs (a worker busy with a long mode
// set, a display engine that does not latch).
bool AnathemaNouveauFB::frameIsDone(uint64_t seq)
{
    bool late = false;
    IOLockLock(lock);
    bool done = ps.frameDone(seq, mk_now_ns(), &late);
    IOLockUnlock(lock);
    if (late) {
        static int logged;
        if (logged++ < 4) mk_log("head %u: frame %llu not shown after %u ms: given up", head, seq, kFlipGiveUpMs);
    }
    return done;
}

void AnathemaNouveauFB::pipeRelease()
{
    PsOut o = {};
    IOLockLock(lock);
    ps.release(o);
    IOLockUnlock(lock);
    finishOut(o, false);
    if (d->q.running()) DispOps::post(d, &presentJob);
}

// IOFramebuffer's mode-change notifications, every one of them (its own mode sets, ours, the open path's): the family's
// hold on a surface ends with the DidChange that closes the WillChange after it was handed out (pipestate.h).
IOReturn AnathemaNouveauFB::modeEvent(OSObject *target, void *, IOFramebuffer *, IOIndex event, void *info)
{
    AnathemaNouveauFB *fb = OSDynamicCast(AnathemaNouveauFB, target);
    if (!fb || !fb->lock) return kIOReturnSuccess;
    if (event == kIOFBNotifyDisplayModeWillChange) {
        IOLockLock(fb->lock);
        fb->ps.willChange();
        IOLockUnlock(fb->lock);
    } else if (event == kIOFBNotifyDisplayModeDidChange) {
        PsOut o = {};
        IOLockLock(fb->lock);
        fb->ps.didChange(o);
        IOLockUnlock(fb->lock);
        fb->finishOut(o, false);
    } else if (event == kIOFBNotifyWillSleep || event == kIOFBNotifyDidWake) {
        // The accelerator family destroys its framebuffer resource at WillSleep(false) and counts it as a mode change
        // in progress until DidWake(false), where it takes the (relit) console surface again (gpu-cleanroom spec 07
        // section 1, spec 09 sections 2-3): for the surfaces' lifetimes the same bracket as WillChange/DidChange.
        // IOFramebuffer delivers both itself; the head does not send them again.
        int phase = info != nullptr;
        if (event == kIOFBNotifyWillSleep) {
            fb->willSleep[phase]++;
            if (!phase) { IOLockLock(fb->lock); fb->ps.willChange(); IOLockUnlock(fb->lock); }
        } else {
            fb->didWake[phase]++;
            if (!phase) {
                PsOut o = {};
                IOLockLock(fb->lock);
                fb->ps.didChange(o);
                IOLockUnlock(fb->lock);
                fb->finishOut(o, false);
                mk_log("head %u: DidWake (WillSleep seen %u/%u, DidWake %u/%u: false/true phase)", fb->head,
                       fb->willSleep[0], fb->willSleep[1], fb->didWake[0], fb->didWake[1]);
            }
        }
    }
    return kIOReturnSuccess;
}

// WillChange + DidChange of the current mode on the framebuffer's work loop (as IOFramebuffer's own mode set sends
// them), so the accelerator's pipe gives up its framebuffer resource and takes the current console surface (spec 07
// section 1, spec 09 section 3). Only through the announce state (pipestate.h), so two never overlap.
IOReturn AnathemaNouveauFB::deliverAnnounce()
{
    IOWorkLoop *wl = getWorkLoop();
    if (!wl) return kIOReturnNotReady;      // not opened yet
    return wl->runAction(
        [](OSObject *o, void *, void *, void *, void *) -> IOReturn {
            AnathemaNouveauFB *fb = (AnathemaNouveauFB *)o;
            // without our own handler, these two are the only ones the state hears of
            if (!fb->modeNotifier) { IOLockLock(fb->lock); fb->ps.willChange(); IOLockUnlock(fb->lock); }
            IOReturn a = fb->deliverFramebufferNotification(kIOFBNotifyDisplayModeWillChange);
            IOReturn b = fb->deliverFramebufferNotification(kIOFBNotifyDisplayModeDidChange);
            if (!fb->modeNotifier) {
                PsOut out = {};
                IOLockLock(fb->lock);
                fb->ps.didChange(out);
                IOLockUnlock(fb->lock);
                fb->finishOut(out, false);
            }
            mk_log("head %u: mode announced to the accelerator (will change 0x%x, did change 0x%x)", fb->head, a, b);
            return kIOReturnSuccess;
        },
        this);
}

// The accelerator asks (AnaScanoutOps.announceMode: a pipe made after the last mode set): delivered now unless one is
// being delivered already, which then runs once more.
IOReturn AnathemaNouveauFB::announceMode()
{
    PsOut o = {};
    IOLockLock(lock);
    ps.requestAnnounce(true, o);
    bool go = ps.announceBegin();
    IOLockUnlock(lock);
    if (!go) return kIOReturnSuccess;
    IOReturn r = deliverAnnounce();
    IOLockLock(lock);
    uint64_t again = ps.announceEnd(r == kIOReturnSuccess);
    IOLockUnlock(lock);
    if (again && announceTimer) mk_timer_arm(announceTimer, again);
    return r;
}

// The announce a mode change outside IOFramebuffer needs (hot-plug), kPsAnnounceDelayUs after it. A thread call, not the
// worker: the announcement runs on the framebuffer's work loop, which may be waiting for the worker.
void AnathemaNouveauFB::announceLater(void *arg)
{
    AnathemaNouveauFB *fb = (AnathemaNouveauFB *)arg;
    IOLockLock(fb->lock);
    bool go = fb->ps.announceBegin();
    IOLockUnlock(fb->lock);
    if (!go) return;
    IOReturn r = fb->deliverAnnounce();
    IOLockLock(fb->lock);
    uint64_t again = fb->ps.announceEnd(r == kIOReturnSuccess);
    IOLockUnlock(fb->lock);
    if (again) mk_timer_arm(fb->announceTimer, again);
    static int logged;
    if (r && logged++ < 8) mk_log("head %u: mode announce after a display change -> 0x%x, again in %llu ms", fb->head, r,
                                  again / 1000);
}

// The live timing (AGDC 0x921, spec 14): what getTimingInfoForDisplayMode says for the current mode, offline heads
// included (they show the 640x480 placeholder mode IOFramebuffer knows them by).
IOReturn AnathemaNouveauFB::headTiming(AnaScanoutTiming *t)
{
    IOLockLock(lock);
    IODisplayModeID id = cur;
    bool on = online();
    IOLockUnlock(lock);
    anv_mode m;
    uint32_t pitch;
    if (!modeFor(id, &m, &pitch)) return kIOReturnNotReady;    // the mode changed meanwhile: asked again later
    // (asleep: the mode the head comes back at; spec 19 section 9 asks for it non-zero by the time WindowServer
    // handles the wake, and the framebuffer's power-on waits for the relight)
    ds_timing(m, on, t);
    return kIOReturnSuccess;
}

// -- the worker's side --

void AnathemaNouveauFB::dropWork(const char *why)
{
    PsOut o = {};
    IOLockLock(lock);
    PsFrame *w = ps.work();
    uint64_t seq = w ? w->f.seq : 0;
    uint32_t sid = w ? w->f.sid : 0;
    ps.workDrop(o);
    IOLockUnlock(lock);
    static int logged;
    if (why && logged++ < 8) mk_log("head %u: frame %llu (surface %u) dropped: %s", head, seq, sid, why);
    finishOut(o, true);
}

void AnathemaNouveauFB::flipLanded(bool givenUp)
{
    PsOut o = {};
    IOLockLock(lock);
    ps.flipLanded(givenUp, o);
    flipOut = false;
    IOLockUnlock(lock);
    finishOut(o, true);
}

void AnathemaNouveauFB::flipCheck()
{
    IOLockLock(lock);
    bool busy = ps.flipBusy();
    uint64_t fs = ps.flipNv(), at = ps.flipAt();
    IOLockUnlock(lock);
    if (!busy || !d->dev) return;
    bool givenUp = false;
    int r = fs ? anv_disp_flip_done(d->dev, head, fs) : 1;
    if (r == 0) {
        if (mk_now_ns() - at < (uint64_t)kFlipGiveUpMs * 1000000) return;
        static int logged;
        if (logged++ < 4) mk_log("head %u: flip %llu not latched in %u ms: taken as done", head, fs, kFlipGiveUpMs);
        givenUp = true;
    } else if (r < 0) {
        mk_log("head %u: flip %llu: nvkm says %d, taken as done", head, fs, r);
        givenUp = true;
    }
    flipLanded(givenUp);
}

bool AnathemaNouveauFB::flipSettle(uint32_t ms)
{
    uint64_t t0 = mk_now_ns();
    for (;;) {
        flipCheck();
        if (!flipOut) return true;
        // a flip sent before a mode set: the mode set settled it (pipestate.h, Scanout), so the next flip need not wait
        // for it; giving it up here lets its surface go
        IOLockLock(lock);
        bool stale = ps.flipStale();
        IOLockUnlock(lock);
        if (stale) { flipLanded(true); return true; }
        if (mk_now_ns() - t0 >= (uint64_t)ms * 1000000) return false;
        mk_sleep_ms(1);
    }
}

// Two pipe surfaces the size and format of the console surface. A mode set retires them (pipestate), so ones of another
// size are never kept as the pair.
bool AnathemaNouveauFB::pipeBuffers(const anv_surface &con)
{
    for (int i = 0; i < 2; i++) {
        IOLockLock(lock);
        int k = ps.pipeSlot(i);
        anv_surface b = k >= 0 ? ps.slot(k).s : anv_surface{};
        if (k >= 0 && (b.width != con.width || b.height != con.height || b.format != con.format)) {
            ps.pipeRetire(i);
            k = -1;
        }
        IOLockUnlock(lock);
        if (k >= 0) continue;
        anv_surface nb = {};
        int r = anv_disp_surface_alloc(d->dev, con.width, con.height, con.format, &nb);
        if (r || !nb.cpu) {
            mk_log("head %u: no %ux%u pipe surface (%d)", head, con.width, con.height, r);
            if (!r) anv_disp_surface_free(d->dev, &nb);
            return false;
        }
        IOLockLock(lock);
        bool ok = ps.pipeAdd(i, nb);
        IOLockUnlock(lock);
        if (!ok) {
            mk_log("head %u: %u surfaces still in use: no pipe surface now", head, (unsigned)kPsMaxSurf);
            anv_disp_surface_free(d->dev, &nb);
            return false;
        }
    }
    return true;
}

// The CPU copy of a frame into a pipe surface (VRAM through the BAR1 mapping, write-combined): what does not fit is cut,
// what the frame does not cover is black. The fallback for the copy engine's copy (flipcopy.h), which does the same
// for 8-bit frames; 10-bit frames are cut to 8 bits here only. (Scan-out straight from the IOSurface's pages, a
// base-channel context DMA over system memory, stays open: DESIGN.md 2.3.)
static bool copyFrame(const AnaScanoutFrame &f, const anv_surface &dst)
{
    IOMemoryMap *map = f.md->map();
    if (!map) return false;
    uint64_t len = map->getLength();
    if (f.mdOffset >= len) { map->release(); return false; }
    const uint8_t *src = (const uint8_t *)map->getVirtualAddress() + f.mdOffset;
    uint64_t avail = len - f.mdOffset;
    const bool ten = f.format == 'l10r' || f.format == 'w30r';
    uint32_t rows = f.h < dst.height ? f.h : dst.height, px = f.w < dst.width ? f.w : dst.width;
    uint8_t *out = (uint8_t *)dst.cpu;
    for (uint32_t y = 0; y < rows; y++) {
        if ((uint64_t)y * f.stride + (uint64_t)px * 4 > avail) { rows = y; break; }
        const uint8_t *line = src + (size_t)y * f.stride;
        uint8_t *o = out + (size_t)y * dst.pitch;
        if (!ten) {
            memcpy(o, line, (size_t)px * 4);
        } else {
            const uint32_t *s32 = (const uint32_t *)line;
            uint32_t *d32 = (uint32_t *)o;
            for (uint32_t x = 0; x < px; x++) {
                uint32_t v = s32[x];
                d32[x] = 0xff000000u | (((v >> 22) & 0xff) << 16) | (((v >> 12) & 0xff) << 8) | ((v >> 2) & 0xff);
            }
        }
        if (px < dst.width) memset(o + (size_t)px * 4, 0, (size_t)(dst.width - px) * 4);
    }
    for (uint32_t y = rows; y < dst.height; y++) memset(out + (size_t)y * dst.pitch, 0, (size_t)dst.width * 4);
    map->release();
    return true;
}

// ---- the copy engine's side (flipcopy.h): the frame's IOSurface wired across frames ----
// GM20x addresses 40 bits of system memory (as gpuclient.cpp)
static const uint64_t kDmaMask = 0x000000FFFFFFF000ULL;
struct FcCookie { OSObject *surface; IOMemoryDescriptor *md; };

#ifdef ANV_IOSURFACE_IMPORT
extern "C" uint64_t sfc_getTraceID(const void *s) asm(ANV_IOSURFACE_TRACE_SYM);
static uint64_t frameTrace(const AnaScanoutFrame &f) { return f.surface ? sfc_getTraceID(f.surface) : 0; }
#else
// the trace getter is not known to this build (gpuclient.cpp): the IOSurface object and its descriptor, which the
// cache keeps referenced, tell surfaces with a recycled ID apart instead
static uint64_t frameTrace(const AnaScanoutFrame &) { return 0; }
#endif

// The IOSurface and its descriptor stay referenced and the pages wired while the mapping is cached.
static IOReturn fcWire(void *, const AnaScanoutFrame &f, FcWired *out)
{
    IOMemoryDescriptor *md = f.md;
    uint64_t len = md ? md->getLength() : 0;
    if (!len || !f.surface) return kIOReturnBadArgument;
    uint64_t n = (len + 4095) / 4096;
    FcCookie *c = IONew(FcCookie, 1);
    uint64_t *pages = IONew(uint64_t, n);
    if (!c || !pages) {
        if (c) IODelete(c, FcCookie, 1);
        if (pages) IODelete(pages, uint64_t, n);
        return kIOReturnNoMemory;
    }
    IOReturn rc = md->prepare();
    if (rc) { IODelete(c, FcCookie, 1); IODelete(pages, uint64_t, n); return rc; }
    for (uint64_t i = 0; i < n && !rc; i++) {
        addr64_t pa = md->getPhysicalSegment(i * 4096, nullptr, kIOMemoryMapperNone);
        if (!pa || (pa & 0xfff) || (pa & ~kDmaMask & ~0xfffULL)) rc = kIOReturnUnsupported;
        else pages[i] = pa;
    }
    if (rc) { md->complete(); IODelete(c, FcCookie, 1); IODelete(pages, uint64_t, n); return rc; }
    f.surface->retain();
    md->retain();
    c->surface = f.surface;
    c->md = md;
    out->pages = pages;
    out->npages = n;
    out->cookie = c;
    return kIOReturnSuccess;
}

static void fcUnwire(void *, FcWired *w)
{
    FcCookie *c = (FcCookie *)w->cookie;
    if (c) {
        c->md->complete();
        c->md->release();
        c->surface->release();
        IODelete(c, FcCookie, 1);
    }
    if (w->pages) IODelete(w->pages, uint64_t, w->npages);
    *w = FcWired();
}

// Waits for the frame's content (the GPU writes the registry listed at show), at most kFrameBudgetMs after show, in
// slices: when other display work or a newer frame comes meanwhile, the worker lets it run and comes back to this frame
// (false). true: go on with it (its content is finished, or the budget is over and it is shown as it is).
bool AnathemaNouveauFB::contentWait(const PsFrame &fr)
{
    SfrSnapshot *sn = (SfrSnapshot *)fr.fence;
    uint64_t deadline = fr.at + (uint64_t)kFrameBudgetMs * 1000000;
    for (;;) {
        uint64_t now = mk_now_ns();
        if (now >= deadline) {
            uint32_t late = sfr_penalize(sn, now);
            static uint32_t logged;
            if (logged++ < 8 || logged % 600 == 0)
                mk_log("head %u: frame %llu (surface %u): %u GPU write(s) not finished after %u ms: shown as it is (%u such)",
                       head, fr.f.seq, fr.f.sid, late, kFrameBudgetMs, logged);
            return true;
        }
        uint64_t slice = deadline - now < kContentSliceNs ? deadline - now : kContentSliceNs;
        if (sfr_wait(sn, slice) == kIOReturnSuccess) return true;
        IOLockLock(lock);
        bool newer = ps.pendingFrame();
        IOLockUnlock(lock);
        bool other = d->q.pending();
        if (newer || other) {
            DispOps::post(d, &presentJob);
            return false;
        }
    }
}

void AnathemaNouveauFB::presentRun()
{
    anv_device *dev = d->down ? nullptr : d->dev;
    PsOut o = {};
    IOLockLock(lock);
    PipeState::Next next = ps.next(o);
    bool canShow = lit && ps.current() && dev;
    anv_surface con = canShow ? *ps.current() : anv_surface{};
    // the frame stays the PipeState's; only the worker changes it, so this copy stays good while the worker uses it
    PsFrame fr = ps.work() ? *ps.work() : PsFrame();
    IOLockUnlock(lock);
    finishOut(o, true);
    if (next == PipeState::kIdle) return;

    if (next == PipeState::kBack) {
        if (!dev) return;
        // the pipe stopped presenting (or the accelerator copies into the console now): the IOSurfaces it showed are
        // let go, so a WindowServer that went away does not stay wired here
        if (d->fc) d->fc->flush();
        // back to the console surface (the pipe closed, or the accelerator copies into it now)
        if (!flipSettle(kFlipWaitMs)) {
            // asked again: flipCheck gives the flip up after kFlipGiveUpMs, so this ends
            IOLockLock(lock);
            bool again = !ps.pendingFrame();
            if (again) ps.backAgain();
            IOLockUnlock(lock);
            if (again) DispOps::post(d, &presentJob);
            return;
        }
        IOLockLock(lock);
        bool onPipe = ps.shown() >= 0;
        IOLockUnlock(lock);
        if (!onPipe || !canShow) return;
        uint64_t seq = 0;
        int r = anv_disp_flip(dev, head, &con, &seq);
        if (r) {
            mk_log("head %u: no flip back to the console surface (%d)", head, r);
            return;
        }
        IOLockLock(lock);
        ps.flipSent(-1, seq, mk_now_ns(), false, o);
        flipOut = true;
        IOLockUnlock(lock);
        if (!seq) flipLanded(false);
        else if (d->flipTimer) mk_timer_arm(d->flipTimer, kFlipPollUs);
        return;
    }

    if (!canShow) { dropWork("head not lit"); return; }
    // the content first: a frame whose rendering has not finished would be shown half drawn (DESIGN.md 2.4)
    if (fr.fence && !contentWait(fr)) return;
    // the previous flip: the surface it shows must not be written, and nvkm takes one flip per head at a time
    if (!flipSettle(kFlipWaitMs)) { dropWork("the previous flip did not land"); return; }
    if (!pipeBuffers(con)) {
        IOLockLock(lock);
        ps.setNoBuffers();          // until the next mode set; the accelerator copies into the console surface
        IOLockUnlock(lock);
        dropWork("no pipe surfaces");
        return;
    }
    IOLockLock(lock);
    int t = ps.flipTarget();
    anv_surface dst = t >= 0 ? ps.slot(t).s : anv_surface{};
    IOLockUnlock(lock);
    if (t < 0) { dropWork("no pipe surfaces"); return; }
    uint64_t t0 = mk_now_ns();
    // the copy engine first; the flip below goes out only once its completion value is reached (copy() waits for it,
    // bounded); anything else is copied by the CPU
    bool engine = false;
    if (!d->cpuCopiesOnly && FlipCopy::frameOk(fr.f, dst)) {
        if (!d->fc) d->fc = FlipCopy::create(dev, FcOsOps{ this, fcWire, fcUnwire });
        if (d->fc && !d->fc->givenUp()) {
            d->fc->collect(t0, false);
            IOReturn cr = d->fc->copy(fr.f, frameTrace(fr.f), dst, kCopyWaitNs, t0);
            engine = cr == kIOReturnSuccess;
            static uint32_t cpuLogged;
            if (!engine && cr != kIOReturnNotReady && (cpuLogged++ < 8 || cpuLogged % 600 == 0))
                mk_log("head %u: frame %llu (surface %u): copy engine %s (%#x): the CPU copies it (%u such)", head,
                       fr.f.seq, fr.f.sid, cr == kIOReturnTimeout ? "did not finish" : cr == kIOReturnNoDevice ?
                       "channel failed" : "could not take it", cr, cpuLogged);
        }
    }
    if (!engine && !copyFrame(fr.f, dst)) { dropWork("IOSurface not mappable"); return; }
    uint64_t t1 = mk_now_ns();
    uint64_t seq = 0;
    int r = anv_disp_flip(dev, head, &dst, &seq);
    if (r) {
        mk_log("head %u: flip to pipe surface %d -> %d", head, t, r);
        dropWork(nullptr);
        return;
    }
    IOLockLock(lock);
    ps.flipSent(t, seq, mk_now_ns(), true, o);  // the frame (and its IOSurface reference) goes with the flip
    flipOut = true;
    IOLockUnlock(lock);
    static uint32_t logged;
    if (logged++ < 4 || logged % 3600 == 0)
        mk_log("head %u: frame %llu (surface %u, %ux%u) copied by the %s in %llu us, flip %llu", head, fr.f.seq, fr.f.sid,
               fr.f.w, fr.f.h, engine ? "copy engine" : "CPU", (t1 - t0) / 1000, seq);
    if (!seq) flipLanded(false);
    else if (d->flipTimer) mk_timer_arm(d->flipTimer, kFlipPollUs);
}

// Driver stop (the worker has ended): frames given back, and the surfaces nothing on screen, the console or the family
// may still use are freed while nvkm is up; nvkm's own shutdown takes the rest.
void AnathemaNouveauFB::pipeShutdown()
{
    anv_surface f[kPsMaxSurf];
    PsOut o = {};
    IOLockLock(lock);
    uint32_t n = ps.shutdown(f, kPsMaxSurf, true, o);
    flipOut = false;
    IOLockUnlock(lock);
    ps.finish(o);
    if (o.done) frameEvent(o.done);
    for (uint32_t i = 0; d->dev && i < n; i++) {
        if (d->fc) d->fc->forget(f[i]);
        anv_disp_surface_free(d->dev, &f[i]);
    }
}

// -- the table --

static AnathemaNouveauFB *headOf(IOService *s) { return OSDynamicCast(AnathemaNouveauFB, s); }

IOReturn AnathemaNouveauFB::opScanoutMemory(IOService *s, IOMemoryDescriptor **md)
{
    AnathemaNouveauFB *fb = headOf(s);
    if (!fb || !md) return kIOReturnBadArgument;
    // the console surface (VRAM behind BAR1), the boot screen before the hand-over, or an offline head's placeholder:
    // what the aperture is, as one physical range
    IODeviceMemory *m = fb->getApertureRange(kIOFBSystemAperture);
    if (!m) return kIOReturnNotReady;
    *md = m;
    return kIOReturnSuccess;
}

IOReturn AnathemaNouveauFB::opShow(IOService *s, AnaScanoutFrame *f)
{
    AnathemaNouveauFB *fb = headOf(s);
    return fb && f && fb->d ? fb->showFrame(f) : kIOReturnUnsupported;
}

bool AnathemaNouveauFB::opDone(IOService *s, uint64_t seq)
{
    AnathemaNouveauFB *fb = headOf(s);
    return !fb || fb->frameIsDone(seq);
}

void AnathemaNouveauFB::opRelease(IOService *s)
{
    AnathemaNouveauFB *fb = headOf(s);
    if (fb && fb->d) fb->pipeRelease();
}

IOReturn AnathemaNouveauFB::opAnnounceMode(IOService *s)
{
    AnathemaNouveauFB *fb = headOf(s);
    return fb ? fb->announceMode() : kIOReturnBadArgument;
}

IOReturn AnathemaNouveauFB::opTiming(IOService *s, AnaScanoutTiming *t)
{
    AnathemaNouveauFB *fb = headOf(s);
    return fb && t ? fb->headTiming(t) : kIOReturnBadArgument;
}

IOReturn AnathemaNouveauFB::opSetEvents(IOService *s, AnaScanoutEventFn *fn, void *arg)
{
    AnathemaNouveauFB *fb = headOf(s);
    if (!fb) return kIOReturnBadArgument;
    IOLockLock(fb->lock);
    fb->evFn = fn;
    fb->evArg = fn ? arg : nullptr;
    IOLockUnlock(fb->lock);
    return kIOReturnSuccess;
}

// With nvkm's vblank events (scanoutOpsVbl) the accelerator runs no software VBL; without them (the callbacks were
// refused) it keeps its timer. No copyBegin/flush (VRAM is scanned out as it is written), no host-visible region.
const AnaScanoutOps AnathemaNouveauFB::scanoutOps = {
    kAnaScanoutMagic, kAnaScanoutVersion, sizeof(AnaScanoutOps),
    kAnaScanoutShowCopies | kAnaScanoutDoneEvents | kAnaScanoutDeviceMemory,
    opScanoutMemory, opShow, opDone, opRelease, opAnnounceMode, opTiming, nullptr, nullptr, nullptr, opSetEvents,
};
const AnaScanoutOps AnathemaNouveauFB::scanoutOpsVbl = {
    kAnaScanoutMagic, kAnaScanoutVersion, sizeof(AnaScanoutOps),
    kAnaScanoutShowCopies | kAnaScanoutDoneEvents | kAnaScanoutDeviceMemory | kAnaScanoutHardwareVBL,
    opScanoutMemory, opShow, opDone, opRelease, opAnnounceMode, opTiming, nullptr, nullptr, nullptr, opSetEvents,
};

IOReturn AnathemaNouveauFB::callPlatformFunction(const OSSymbol *name, bool wait, void *p1, void *p2, void *p3, void *p4)
{
    if (name && name->isEqualTo(kAnaScanoutGetOps)) {
        if (!p1 || !d) return kIOReturnBadArgument;
        *(const AnaScanoutOps **)p1 = d->callbacks ? &scanoutOpsVbl : &scanoutOps;
        if (p2) *(uint32_t *)p2 = kAnaScanoutVersion;
        return kIOReturnSuccess;
    }
    return IOFramebuffer::callPlatformFunction(name, wait, p1, p2, p3, p4);
}

// ---- start ------------------------------------------------------------------------------------------------------------

// Our own handler for the mode-change notifications (modeEvent), IOFramebuffer's public legacy registration. Without it
// the head still works: then only its own announces end the family's holds, and every mode change that leaves the
// family on an old surface is announced (pipestate.h).
void AnathemaNouveauFB::watchModeChanges()
{
    if (modeNotifier) return;
    modeNotifier = addFramebufferNotification(modeEvent, this, nullptr);
    if (!modeNotifier) mk_log("head %u: no mode-change notifications: every mode change is announced", head);
}

bool AnathemaNouveauFB::start(IOService *provider)
{
    IOPCIDevice *pci = OSDynamicCast(IOPCIDevice, provider);
    if (!pci) return false;
    if (!isOwner) {
        // heads 1..n: made by head 0 (DispOps::up) with setUp done
        if (!d || !lock) return false;
        if (!IOFramebuffer::start(provider)) { mk_log("head %u: IOFramebuffer::start failed", head); return false; }
        watchModeChanges();
        publishMode();
        return true;
    }

    Disp *disp = (Disp *)IOMallocZero(sizeof(Disp));
    if (!disp) return false;
    disp->pci = pci;
    disp->fb[0] = this;
    disp->nfb = 1;
    disp->cpuCopiesOnly = !mk_boot_arg(DRV_ARG("cecopy"), 1);
    disp->hwCursor = mk_boot_arg(DRV_ARG("hwcursor"), 1) != 0;
    disp->cursorPremult = mk_boot_arg(DRV_ARG("cursor_premult"), 1) != 0;
    disp->cursorJob.kind = kJobCursor;
    disp->cursorJob.isStatic = true;
    disp->hotplugJob.kind = kJobHotplug;
    disp->hotplugJob.isStatic = true;
    disp->vblJob.kind = kJobVblank;
    disp->vblJob.isStatic = true;
    disp->flipJob.kind = kJobFlipCheck;
    disp->flipJob.isStatic = true;
    disp->reapJob.kind = kJobReap;
    disp->reapJob.isStatic = true;
    disp->noSleep = mk_boot_arg(DRV_ARG("nosleep"), 0) != 0;
    bool qok = disp->q.init(DispOps::runCb, DispOps::lateCb, disp);
    disp->vblTimer = mk_timer_alloc(DispOps::vblTimer, disp);
    disp->flipTimer = mk_timer_alloc(DispOps::flipTimer, disp);
    disp->cursorTimer = mk_timer_alloc(DispOps::cursorTimer, disp);
    if (!qok || !disp->vblTimer || !disp->flipTimer || !disp->cursorTimer || !setUp(disp, 0)) {
        if (disp->vblTimer) mk_timer_free(disp->vblTimer);
        if (disp->flipTimer) mk_timer_free(disp->flipTimer);
        if (disp->cursorTimer) mk_timer_free(disp->cursorTimer);
        disp->q.free();
        IOFree(disp, sizeof(Disp));
        d = nullptr;
        return false;
    }

    static const uint8_t reg[3] = { kIOPCIConfigBaseAddress0, kIOPCIConfigBaseAddress1, kIOPCIConfigBaseAddress3 };
    static const char *const name[3] = { "BAR0 (registers)", "BAR1 (framebuffer window)", "BAR3 (instance memory)" };
    bool barsOk = true;
    for (int b = 0; b < 3; b++) barsOk = bar_read(pci, reg[b], name[b], &d->bars[b]) && barsOk;
    if (barsOk) barsOk = bars_check(pci, d->bars, 3);

    // Start path: the firmware's screen in this card's BAR1 (32 bpp) means the card shows the boot screen.
    mk_screen sc = {};
    if (d->bars[1].phys) mk_boot_screen_rebase(d->bars[1].phys, d->bars[1].size);
    d->bootScreen = mk_boot_screen(&sc) && sc.depth == 32 && d->bars[1].phys && sc.base >= d->bars[1].phys &&
                    sc.base + (uint64_t)sc.pitch * sc.height <= d->bars[1].phys + d->bars[1].size;
    if (d->bootScreen) {
        boot = sc;
        onBoot = true;
        cur = kBootModeID;
    }
    persist_init(this);
    mk_console(DRV_TAG ": framebuffer starting (%s); GPU start %s", d->bootScreen ? "on the boot screen" :
               "no boot screen on this card, heads offline until it is up",
               !barsOk ? "skipped (BARs not usable)" : anv_stop_stage() == kStageProbe ? "skipped (anv_stop=probe)" :
               "follows");
    if (!IOFramebuffer::start(provider)) { mk_log("IOFramebuffer::start failed"); return false; }
    watchModeChanges();
    if (!sfr_init()) mk_log("no surface fence registry: frames are shown without waiting for their content");
    publishMode();
    if (!barsOk || anv_stop_stage() == kStageProbe) {
        publishHeads(pci, 1, false);
        return true;
    }

    d->gpu = AnathemaNouveauGPU::withCard(pci, d->bars);
    if (!d->gpu || !d->gpu->attach(pci)) {
        OSSafeReleaseNULL(d->gpu);
    } else if (!d->gpu->start(pci)) {
        d->gpu->detach(pci);
        OSSafeReleaseNULL(d->gpu);
    }
    screen_start_pending(true);
    if (!d->gpu || !d->gpu->begin(DispOps::up, this, d->bootScreen)) {
        screen_start_pending(false);
        publishHeads(pci, 1, false);
        mk_log("the GPU start did not begin: %s", d->bootScreen ? "staying on the boot screen" : "heads stay offline");
    }
    return true;
}

// On the GPU core's start thread once nvkm is up (dev != NULL), or when the start ended without it (dev NULL).
int DispOps::up(void *ctx, anv_device *dev)
{
    AnathemaNouveauFB *fb0 = (AnathemaNouveauFB *)ctx;
    Disp *d = fb0->d;
    IOPCIDevice *pci = d->pci;
    if (!dev) { publishHeads(pci, 1, false); return AnathemaNouveauGPU::kDisplayFailed; }
    int stop = anv_stop_stage();
    bool wasOpen = screen_is_open();
    mk_breadcrumb("disp");
    uint32_t heads = 0;
    int r = anv_disp_heads(dev, &heads);
    int r2 = anv_disp_outputs(dev, d->out, kMaxOutputs, &d->nout);
    mk_log("display: %u heads (%d), %u outputs (%d)", heads, r, d->nout, r2);
    if (d->nout > kMaxOutputs) d->nout = kMaxOutputs;
    for (uint32_t o = 0; o < d->nout; o++) {
        const anv_output &x = d->out[o];
        static const char *const types[] = { "?", "analog", "DVI", "HDMI", "DP", "eDP" };
        mk_log("output %u: %s, %s, connector %u, heads 0x%x, hot-plug %s", x.index, x.name, x.type < 6 ? types[x.type] : "?",
               x.connector, x.heads, x.connected < 0 ? "unknown" : x.connected ? "connected" : "not connected");
    }
    if (r || r2 || !heads || !d->nout) {
        mk_log("display: %s: no display from this card (%s), no accelerator", r ? "the head count failed" : !heads ?
               "nvkm reports no heads" : r2 ? "the output list failed" : "nvkm reports no outputs",
               d->bootScreen ? "head 0 stays on the boot screen" : "head 0 stays offline");
        publishHeads(pci, 1, false);
        return AnathemaNouveauGPU::kDisplayFailed;
    }
    if (heads > kMaxHeads) heads = kMaxHeads;
    if (stop == kStageDisp) {
        mk_log("anv_stop=disp: stopping after listing heads and outputs");
        publishHeads(pci, 1, false);
        return AnathemaNouveauGPU::kDisplayStopped;
    }
    d->dev = dev;

    // Every connector once, connected ones first so head 0 gets the first display (the one the boot screen was on).
    mk_breadcrumb("edid");
    int conns[kMaxOutputs];
    uint32_t nconn = 0;
    for (uint32_t o = 0; o < d->nout; o++) {
        bool seen = false;
        for (uint32_t i = 0; i < nconn; i++) seen |= conns[i] == (int)d->out[o].connector;
        if (!seen) conns[nconn++] = (int)d->out[o].connector;
    }
    Probe *pr = (Probe *)IOMallocZero(sizeof(Probe) * nconn);
    if (!pr) { d->dev = nullptr; publishHeads(pci, 1, false); return AnathemaNouveauGPU::kDisplayFailed; }
    for (uint32_t i = 0; i < nconn; i++) probe(d, conns[i], &pr[i]);
    if (stop == kStageEdid) {
        mk_log("anv_stop=edid: stopping after reading the displays");
        IOFree(pr, sizeof(Probe) * nconn);
        d->dev = nullptr;
        publishHeads(pci, 1, false);
        return AnathemaNouveauGPU::kDisplayStopped;
    }
    int assign[kMaxHeads];
    for (auto &a : assign) a = -1;
    uint32_t used = 0;
    for (int pass = 0; pass < 2; pass++) {
        for (uint32_t i = 0; i < nconn; i++) {
            if (pr[i].connected != (pass == 0)) continue;
            uint32_t mask = 0;
            if (pr[i].connected) mask = d->out[pr[i].output].heads;
            else for (uint32_t o = 0; o < d->nout; o++) if ((int)d->out[o].connector == conns[i]) mask |= d->out[o].heads;
            for (uint32_t h = 0; h < heads; h++)
                if ((mask & (1u << h)) && !(used & (1u << h))) { assign[h] = (int)i; used |= 1u << h; break; }
        }
    }

    // Head 0 first: with the boot screen it is the hand-over, and nothing else is worth doing if it fails.
    int result = AnathemaNouveauGPU::kDisplayLit;
    if (assign[0] >= 0) {
        fb0->connector = conns[assign[0]];
        if (pr[assign[0]].connected) {
            fb0->takeProbe(pr[assign[0]], conns[assign[0]]);
            if (fb0->light(pr[assign[0]].preferred + 1) && d->bootScreen) result = AnathemaNouveauGPU::kDisplayFailed;
        }
    }
    if (d->bootScreen && !fb0->lit) result = AnathemaNouveauGPU::kDisplayFailed;
    if (d->gpu->timedOut()) result = AnathemaNouveauGPU::kDisplayFailed;
    if (result != AnathemaNouveauGPU::kDisplayLit) {
        mk_log("head 0 not lit%s: %s", d->gpu->timedOut() ? " in time" : "", d->bootScreen ? "back to the boot screen" : "");
        IOFree(pr, sizeof(Probe) * nconn);
        if (d->bootScreen) {
            IOLockLock(fb0->lock);
            fb0->onBoot = true;
            fb0->lit = false;
            fb0->ps.forget();          // nvkm goes down with its surfaces
            fb0->cur = kBootModeID;
            IOLockUnlock(fb0->lock);
            fb0->publishMode();
        }
        d->dev = nullptr;
        publishHeads(pci, 1, false);
        return AnathemaNouveauGPU::kDisplayFailed;
    }

    // The other heads' framebuffers, then their displays.
    for (uint32_t h = 1; h < heads; h++) {
        AnathemaNouveauFB *f = OSTypeAlloc(AnathemaNouveauFB);
        if (!f) break;
        if (!f->init() || !f->setUp(d, h)) { f->release(); break; }
        if (assign[h] >= 0) f->connector = conns[assign[h]];
        d->fb[h] = f;               // vblank and hot-plug find it from here on
        d->nfb = h + 1;
        if (!f->attach(pci) || !f->start(pci)) {
            mk_log("head %u: no framebuffer", h);
            f->detach(pci);
            d->nfb = h;
            d->fb[h] = nullptr;
            f->release();           // the reference from OSTypeAlloc is kept for the ones that started
            break;
        }
    }
    for (uint32_t h = 1; h < d->nfb; h++) {
        if (assign[h] < 0 || !pr[assign[h]].connected) continue;
        d->fb[h]->takeProbe(pr[assign[h]], conns[assign[h]]);
        d->fb[h]->light(pr[assign[h]].preferred + 1);
    }
    IOFree(pr, sizeof(Probe) * nconn);

    // The console moves to head 0's surface and drawing resumes there; then a waiting open may go on. If the
    // framebuffer was opened already (the open's wait ran out), IOFramebuffer moves the console itself when it reads
    // the new mode after the connect interrupt.
    if (d->bootScreen) {
        PE_Video v = {};
        IOLockLock(fb0->lock);
        anv_surface c0 = fb0->ps.current() ? *fb0->ps.current() : anv_surface{};
        IOLockUnlock(fb0->lock);
        if (!screen_is_open() && c0.cpu && IOService::getPlatform()->getConsoleInfo(&v) == kIOReturnSuccess) {
            v.v_baseAddr = (unsigned long)c0.cpu;
            v.v_rowBytes = c0.pitch;
            v.v_width = c0.width;
            v.v_height = c0.height;
            v.v_depth = 32;
            v.v_offset = v.v_length = 0;
            v.v_rotate = 0;
            screen_move(&v);
        }
        mk_screen_release();
    }

    // Display work from now on goes through the worker; nvkm's events reach it.
    if (!d->q.start()) {
        mk_log("no display worker: mode changes, hot-plug and sleep will not work");
    } else if (anv_disp_set_callbacks(dev, vblankCb, hotplugCb, d) == 0) {
        d->callbacks = true;
        post(d, &d->cursorJob);         // gamma or a cursor recorded before nvkm was up
    } else {
        mk_log("nvkm took no display callbacks: no vblank or hot-plug");
    }
    // system sleep: the GPU core's power steps reach the heads through the worker (nothing without one: the GPU core
    // then keeps the system from sleeping)
    if (d->q.running()) d->gpu->setDisplayPower(DispOps::power, d);
    // what the accelerator shows as its memory (VRAM,totalMB, vramFreeBytes): this card's VRAM
    if (anv_info *info = (anv_info *)IOMallocZero(sizeof(anv_info))) {
        if (anv_device_info(dev, info) == 0 && info->vram_size)
            pci->setProperty("AnathemaVRAMBytes", (unsigned long long)info->vram_size, 64);
        IOFree(info, sizeof(anv_info));
    }
    // Every head exists and nvkm's vblank events reach them (the contract tells AnathemaGA whether they do): the
    // accelerator and the AGDC may come now.
    publishHeads(pci, d->nfb, true);
    // a display plugged in while the start ran: look at every output once
    d->hotplugMask = d->nout >= 32 ? ~0u : (1u << d->nout) - 1;
    post(d, &d->hotplugJob);
    screen_start_pending(false);
    unsigned lit = 0;
    for (uint32_t h = 0; h < d->nfb; h++) {
        lit += d->fb[h]->lit;
        if (wasOpen && d->fb[h]->lit) d->fb[h]->fireConnect(false);
    }
    mk_breadcrumb("display up");
    mk_console(DRV_TAG ": %u heads, %u lit", d->nfb, lit);
    return AnathemaNouveauGPU::kDisplayLit;
}

void AnathemaNouveauFB::stop(IOService *provider)
{
    if (modeNotifier) {
        modeNotifier->remove();
        modeNotifier = nullptr;
    }
    if (isOwner && d) {
        if (d->gpu) d->gpu->waitStart();    // the start thread may still be making heads
        if (d->gpu) d->gpu->setDisplayPower(nullptr, nullptr);
        d->callbacks = false;
        if (d->dev) anv_disp_set_callbacks(d->dev, nullptr, nullptr, nullptr);
        DispOps::stopWorker(d);
        if (d->vblTimer) mk_timer_cancel_wait(d->vblTimer);
        if (d->flipTimer) mk_timer_cancel_wait(d->flipTimer);
        if (d->cursorTimer) mk_timer_cancel_wait(d->cursorTimer);
        // the pipe surfaces go before nvkm does, and the IOSurfaces kept for the screen are let go
        for (uint32_t h = 0; h < d->nfb; h++) {
            if (d->fb[h]->announceTimer) mk_timer_cancel_wait(d->fb[h]->announceTimer);
            d->fb[h]->pipeShutdown();
        }
        if (d->fc) { d->fc->destroy(); d->fc = nullptr; }  // its channel and mappings before nvkm goes
        for (uint32_t h = d->nfb; h-- > 1;) {
            AnathemaNouveauFB *f = d->fb[h];
            d->nfb = h;
            f->stop(provider);
            f->detach(provider);
            f->release();
        }
        if (d->gpu) {
            d->gpu->stop(provider);         // waits for a running start, then shuts nvkm down
            d->gpu->detach(provider);
            OSSafeReleaseNULL(d->gpu);
        }
        d->dev = nullptr;
    }
    IOFramebuffer::stop(provider);
}

void AnathemaNouveauFB::free()
{
    if (announceTimer) { mk_timer_free(announceTimer); announceTimer = nullptr; }
    if (placeholder) { mk_dma_free(placeholder); placeholder = nullptr; }
    if (lock) { IOLockFree(lock); lock = nullptr; }
    if (irqLock) { IOSimpleLockFree(irqLock); irqLock = nullptr; }
    if (curLock) { IOSimpleLockFree(curLock); curLock = nullptr; }
    if (gamma) { IODelete(gamma, uint16_t, 3 * kGammaMax); gamma = nullptr; }
    if (gammaWork) { IODelete(gammaWork, uint16_t, 3 * kGammaMax); gammaWork = nullptr; }
    for (auto &b : curBuf) if (b) { IOFree(b, ANV_CURSOR_MAX * ANV_CURSOR_MAX * 4); b = nullptr; }
    if (isOwner && d) {
        if (d->vblTimer) mk_timer_free(d->vblTimer);
        if (d->cursorTimer) mk_timer_free(d->cursorTimer);
        if (d->flipTimer) mk_timer_free(d->flipTimer);
        d->q.free();
        IOFree(d, sizeof(Disp));
    }
    d = nullptr;
    IOFramebuffer::free();
}

// ---- IOFramebuffer ------------------------------------------------------------------------------------------------

IOReturn AnathemaNouveauFB::enableController()
{
    // IOFramebuffer::open calls this before anyone gets a mapping. Nothing may draw while the GPU starts (the boot
    // screen is held, or the heads are not lit yet), so the open waits for the start, bounded.
    opened = true;
    screen_opening(mk_start_limit_s() + 15);
    // As IONDRVFramebuffer does for a boot display: off, doze, on. The GPU core (gpu.cpp) suspends and resumes the
    // card around a system sleep (docs/DESIGN.md 6.1); boot-arg anv_nosleep=1 (or a card whose display has no worker)
    // keeps the old behaviour instead: the framebuffer keeps the machine from sleeping (as NVClean).
    static IOPMPowerState sleeps[3] = {
        { kIOPMPowerStateVersion1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0 },
        { kIOPMPowerStateVersion1, 0, 0, IOPMPowerOn, 0, 0, 0, 0, 0, 0, 0, 0 },
        { kIOPMPowerStateVersion1, kIOPMDeviceUsable, IOPMPowerOn, IOPMPowerOn, 0, 0, 0, 0, 0, 0, 0, 0 },
    };
    static IOPMPowerState prevents[3] = {
        { kIOPMPowerStateVersion1, kIOPMPreventSystemSleep, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0 },
        { kIOPMPowerStateVersion1, kIOPMPreventSystemSleep, 0, IOPMPowerOn, 0, 0, 0, 0, 0, 0, 0, 0 },
        { kIOPMPowerStateVersion1, kIOPMDeviceUsable | kIOPMPreventSystemSleep, IOPMPowerOn, IOPMPowerOn, 0, 0, 0, 0, 0,
          0, 0, 0 },
    };
    bool allow = d && !d->noSleep && d->gpu && d->gpu->canSleep();
    registerPowerDriver(this, allow ? sleeps : prevents, 3);
    temporaryPowerClampOn();
    changePowerStateTo(1);
    mk_log("head %u opened: %s; system sleep %s", head, online() ? "online" : "offline",
           allow ? "allowed" : d && d->noSleep ? "prevented (anv_nosleep=1)" : "prevented (no GPU power handling)");
    return kIOReturnSuccess;
}

IODeviceMemory *AnathemaNouveauFB::getApertureRange(IOPixelAperture aperture)
{
    if (aperture != kIOFBSystemAperture) return nullptr;
    uint64_t phys = 0, len = 0;
    IOLockLock(lock);
    if (onBoot) { phys = boot.base; len = (uint64_t)boot.pitch * boot.height; }
    else if (lit) {
        // what the family and IOFramebuffer's clients map: held for them until a WillChange (pipestate.h)
        if (const anv_surface *c = ps.handOut()) { phys = c->cpu_phys; len = (uint64_t)c->pitch * c->height; }
    }
    IOLockUnlock(lock);
    if (!phys && placeholder) { phys = mk_dma_page(placeholder, 0); len = (uint64_t)kOfflineW * kOfflineH * 4; }
    return phys ? IODeviceMemory::withRange(phys, round_page(len)) : nullptr;
}

// The whole scan-out surface (the accelerator maps it; DESIGN 2.1).
IODeviceMemory *AnathemaNouveauFB::getVRAMRange()
{
    uint64_t phys = 0, len = 0;
    IOLockLock(lock);
    if (lit)
        if (const anv_surface *c = ps.handOut()) { phys = c->cpu_phys; len = c->size; }
    IOLockUnlock(lock);
    if (!phys) return getApertureRange(kIOFBSystemAperture);
    return IODeviceMemory::withRange(phys, round_page(len));
}

IOItemCount AnathemaNouveauFB::getDisplayModeCount()
{
    IOLockLock(lock);
    shownCount = online() && !onBoot ? nmodes : 1;
    IOItemCount n = shownCount;
    IOLockUnlock(lock);
    return n;
}

// Every mode from the first call (DESIGN 2.1): the list changes only with a connect interrupt. IOFramebuffer sized
// ids by the last count; a list that changed in between is cut or padded to it.
IOReturn AnathemaNouveauFB::getDisplayModes(IODisplayModeID *ids)
{
    if (!ids) return kIOReturnBadArgument;
    IOLockLock(lock);
    uint32_t want = shownCount ? shownCount : 1, n = 0;
    if (onBoot) ids[n++] = kBootModeID;
    else if (lit) for (; n < nmodes && n < want; n++) ids[n] = (IODisplayModeID)(n + 1);
    else ids[n++] = kOfflineModeID;
    for (uint32_t i = n; i < want; i++) ids[i] = ids[0];
    IOLockUnlock(lock);
    return kIOReturnSuccess;
}

IOReturn AnathemaNouveauFB::getInformationForDisplayMode(IODisplayModeID id, IODisplayModeInformation *info)
{
    anv_mode m;
    uint32_t pitch;
    if (!info || !modeFor(id, &m, &pitch)) return kIOReturnBadArgument;
    bzero(info, sizeof(*info));
    info->nominalWidth = m.h_active;
    info->nominalHeight = m.v_active;
    info->refreshRate = (IOFixed1616)(((uint64_t)m.refresh_mhz << 16) / 1000);
    info->maxDepthIndex = 0;
    IOLockLock(lock);
    info->imageWidth = widthMM;
    info->imageHeight = heightMM;
    bool def = id == kBootModeID || id == kOfflineModeID || (int)id == preferred + 1;
    IOLockUnlock(lock);
    info->flags = kDisplayModeValidFlag | kDisplayModeSafeFlag | (def ? kDisplayModeDefaultFlag : 0);
    return kIOReturnSuccess;
}

IOReturn AnathemaNouveauFB::getPixelInformation(IODisplayModeID id, IOIndex depth, IOPixelAperture aperture,
                                                IOPixelInformation *info)
{
    anv_mode m;
    uint32_t pitch;
    if (depth || aperture != kIOFBSystemAperture || !info || !modeFor(id, &m, &pitch)) return kIOReturnUnsupportedMode;
    bzero(info, sizeof(*info));
    info->bytesPerRow = pitch;
    info->bytesPerPlane = pitch * m.v_active;
    info->bitsPerPixel = 32;
    info->pixelType = kIORGBDirectPixels;
    info->componentCount = 3;
    info->bitsPerComponent = 8;
    info->componentMasks[0] = 0x00ff0000;
    info->componentMasks[1] = 0x0000ff00;
    info->componentMasks[2] = 0x000000ff;
    strlcpy(info->pixelFormat, IO32BitDirectPixels, sizeof(info->pixelFormat));
    info->activeWidth = m.h_active;
    info->activeHeight = m.v_active;
    return kIOReturnSuccess;
}

IOReturn AnathemaNouveauFB::getCurrentDisplayMode(IODisplayModeID *id, IOIndex *depth)
{
    IOLockLock(lock);
    if (id) *id = cur;
    IOLockUnlock(lock);
    if (depth) *depth = 0;
    return kIOReturnSuccess;
}

IOReturn AnathemaNouveauFB::getStartupDisplayMode(IODisplayModeID *id, IOIndex *depth)
{
    IOLockLock(lock);
    if (id) *id = lit && preferred >= 0 ? (IODisplayModeID)(preferred + 1) : cur;
    IOLockUnlock(lock);
    if (depth) *depth = 0;
    return kIOReturnSuccess;
}

// IOFramebuffer sends WillChange before and DidChange after this; the mode set itself runs on the worker, and this
// thread waits for it at most kModesetWaitMs.
IOReturn AnathemaNouveauFB::setDisplayMode(IODisplayModeID id, IOIndex depth)
{
    if (depth) return kIOReturnUnsupportedMode;
    IOLockLock(lock);
    bool same = id == cur, can = lit && id >= 1 && (uint32_t)id <= nmodes;
    IOLockUnlock(lock);
    if (same) return kIOReturnSuccess;
    if (!can) return kIOReturnUnsupportedMode;
    int r = DispOps::call(d, kJobModeset, head, (uint32_t)id, kModesetWaitMs);
    if (r == kErrTimedOut) mk_log("head %u: mode %d not set within %u ms", head, (int)id, kModesetWaitMs);
    return r == 0 ? kIOReturnSuccess : r == kErrTimedOut ? kIOReturnTimeout : kIOReturnError;
}

IOReturn AnathemaNouveauFB::getTimingInfoForDisplayMode(IODisplayModeID id, IOTimingInformation *info)
{
    anv_mode m;
    uint32_t pitch;
    if (!info || !modeFor(id, &m, &pitch)) return kIOReturnBadArgument;
    bzero(info, sizeof(*info));
    info->appleTimingID = kIOTimingIDInvalid;
    info->flags = kIODetailedTimingValid;
    IODetailedTimingInformationV2 &t = info->detailedInfo.v2;
    t.pixelClock = t.minPixelClock = t.maxPixelClock = (UInt64)m.pclk_khz * 1000;
    t.horizontalActive = m.h_active;
    t.horizontalBlanking = m.h_total - m.h_active;
    t.horizontalSyncOffset = m.h_sync_start - m.h_active;
    t.horizontalSyncPulseWidth = m.h_sync_end - m.h_sync_start;
    t.verticalActive = m.v_active;
    t.verticalBlanking = m.v_total - m.v_active;
    t.verticalSyncOffset = m.v_sync_start - m.v_active;
    t.verticalSyncPulseWidth = m.v_sync_end - m.v_sync_start;
    t.horizontalSyncConfig = m.h_sync_pos ? kIOSyncPositivePolarity : 0;
    t.verticalSyncConfig = m.v_sync_pos ? kIOSyncPositivePolarity : 0;
    return kIOReturnSuccess;
}

IOReturn AnathemaNouveauFB::getAttribute(IOSelect attribute, uintptr_t *value)
{
    if (attribute == kIOHardwareCursorAttribute) {      // the head's cursor (glue/anv_disp.h), unless switched off
        if (value) *value = d && d->hwCursor && curBuf[2] ? 1 : 0;
        return kIOReturnSuccess;
    }
    return IOFramebuffer::getAttribute(attribute, value);
}

// Power states from enableController's table, as IOFramebuffer sets them (on its work loop). The card's own sleep and
// wake are the GPU core's (gpu.cpp): the head stays lit for a display sleep. Leaving the highest state is announced
// with handleEvent(WillPowerOff) and coming back with handleEvent(DidPowerOn), as IOFramebuffer.h asks; coming back
// from a system sleep first waits (bounded) for the GPU core's wake, so that what IOFramebuffer and the accelerator
// read next (the mode, the aperture, AGDC 0x921) is the relit head.
IOReturn AnathemaNouveauFB::setAttribute(IOSelect attribute, uintptr_t value)
{
    if (attribute == kIOPowerAttribute) {
        uintptr_t was = fbPower;
        if (value < 2 && was >= 2) {
            fbPower = value;
            powerOffSent = true;
            handleEvent(kIOFBNotifyWillPowerOff);
            return kIOReturnSuccess;
        }
        if (value >= 2 && was < 2) {
            if (d && d->gpu && !d->gpu->waitWake(kFbWakeWaitMs))
                mk_log("head %u: powered on before the GPU's wake finished (%u ms)", head, kFbWakeWaitMs);
            fbPower = value;
            if (powerOffSent) handleEvent(kIOFBNotifyDidPowerOn);     // (not for the first power-on after open)
            powerOffSent = false;
            return kIOReturnSuccess;
        }
        fbPower = value;
        return kIOReturnSuccess;
    }
    return IOFramebuffer::setAttribute(attribute, value);
}

IOReturn AnathemaNouveauFB::getAttributeForConnection(IOIndex index, IOSelect attribute, uintptr_t *value)
{
    switch (attribute) {
    case kConnectionEnable:
    case kConnectionCheckEnable:
        if (value) *value = online();
        return kIOReturnSuccess;
    case kConnectionFlags:
        if (value) *value = 0;
        return kIOReturnSuccess;
    case kConnectionSupportsHLDDCSense:
        return edidLen && lit ? kIOReturnSuccess : kIOReturnUnsupported;
    default:
        return IOFramebuffer::getAttributeForConnection(index, attribute, value);
    }
}

// A probe asks for the connector to be looked at again: queued, answered at once.
IOReturn AnathemaNouveauFB::setAttributeForConnection(IOIndex index, IOSelect attribute, uintptr_t value)
{
    if (attribute == kConnectionProbe) {
        if (d && d->dev && d->q.running()) {
            uint32_t mask = 0;
            for (uint32_t o = 0; o < d->nout && o < 32; o++)
                if (connector < 0 || (int)d->out[o].connector == connector) mask |= 1u << o;
            __sync_fetch_and_or(&d->hotplugMask, mask);
            DispOps::post(d, &d->hotplugJob);
        }
        return kIOReturnSuccess;
    }
    return IOFramebuffer::setAttributeForConnection(index, attribute, value);
}

bool AnathemaNouveauFB::hasDDCConnect(IOIndex)
{
    IOLockLock(lock);
    bool r = lit && edidLen >= 128;
    IOLockUnlock(lock);
    return r;
}

IOReturn AnathemaNouveauFB::getDDCBlock(IOIndex, UInt32 block, IOSelect, IOOptionBits, UInt8 *data,
                                        IOByteCount *length)
{
    // block numbers start at 1
    if (!data || !length || block < 1) return kIOReturnBadArgument;
    IOReturn r = kIOReturnBadArgument;
    IOLockLock(lock);
    if (lit && block * 128 <= edidLen) {
        IOByteCount n = *length < 128 ? *length : 128;
        memcpy(data, edid + (block - 1) * 128, n);
        *length = n;
        r = kIOReturnSuccess;
    }
    IOLockUnlock(lock);
    return r;
}

// Kept, not applied: nvkm's display interface has no LUT yet. Re-applied after every mode set once it has.
// ---- gamma and the hardware cursor -----------------------------------------------------------------------------------
// Recorded here, applied by the worker (cursorRun, through the card's cursor timer: these may come with a spin lock
// held, where a job cannot be queued directly). The output LUT takes the table resampled to 1025 entries and keeps it
// across mode sets; identity until a table comes.

void AnathemaNouveauFB::cursorKick()
{
    if (d && d->cursorTimer) mk_timer_arm(d->cursorTimer, 0);
}

IOReturn AnathemaNouveauFB::setGammaTable(UInt32 channelCount, UInt32 dataCount, UInt32 dataWidth, void *data)
{
    if (!data || (channelCount != 1 && channelCount != 3) || dataCount < 2 || dataCount > kGammaMax || !dataWidth ||
        dataWidth > 16 || !gamma)
        return kIOReturnBadArgument;
    const uint32_t max = (1u << dataWidth) - 1;
    IOSimpleLockLock(curLock);
    for (uint32_t c = 0; c < 3; c++) {
        uint32_t src = channelCount == 1 ? 0 : c;
        for (uint32_t i = 0; i < dataCount; i++) {
            uint32_t v = dataWidth > 8 ? ((const uint16_t *)data)[src * dataCount + i]
                                       : ((const uint8_t *)data)[src * dataCount + i];
            gamma[c * kGammaMax + i] = (uint16_t)(((uint64_t)(v & max) * 0xffff + max / 2) / max);
        }
    }
    gammaCount = dataCount;
    gammaDirty = true;
    IOSimpleLockUnlock(curLock);
    cursorKick();
    return kIOReturnSuccess;
}

// The image is converted here (IOFramebuffer's helper, into a buffer the worker is not using) and uploaded by the
// worker. Assumptions only the card can check: the converted 32-bit data is rows of cursorWidth host-order 0xAARRGGBB
// words (the head's A8R8G8B8), premultiplied (boot-arg anv_cursor_premult=0 if the edges look wrong).
IOReturn AnathemaNouveauFB::setCursorImage(void *cursorImage)
{
    if (!d || !d->hwCursor || !curBuf[2] || !cursorImage) return kIOReturnUnsupported;
    IOSimpleLockLock(curLock);
    int k = 0;
    while (k < 3 && (k == curReady || k == curUsing || k == curFilling)) k++;
    if (k < 3) curFilling = k;
    IOSimpleLockUnlock(curLock);
    if (k == 3) return kIOReturnBusy;           // another call is converting one now
    IOHardwareCursorDescriptor desc = {};
    desc.majorVersion = kHardwareCursorDescriptorMajorVersion;
    desc.minorVersion = kHardwareCursorDescriptorMinorVersion;
    desc.width = desc.height = ANV_CURSOR_MAX;
    desc.bitDepth = 32;
    IOHardwareCursorInfo info = {};
    info.majorVersion = kHardwareCursorInfoMajorVersion;
    info.minorVersion = kHardwareCursorInfoMinorVersion;
    info.hardwareCursorData = (UInt8 *)curBuf[k];
    bool ok = convertCursorImage(cursorImage, &desc, &info) && info.cursorWidth && info.cursorHeight &&
              info.cursorWidth <= ANV_CURSOR_MAX && info.cursorHeight <= ANV_CURSOR_MAX;
    IOSimpleLockLock(curLock);
    curFilling = -1;
    if (ok) {
        curW[k] = info.cursorWidth;
        curH[k] = info.cursorHeight;
        curReady = k;
        curImgDirty = true;
    } else {
        cursorVisible = false;                  // the header's rule: no format fits, the hardware cursor is hidden
        curStateDirty = true;
    }
    IOSimpleLockUnlock(curLock);
    cursorKick();
    return ok ? kIOReturnSuccess : kIOReturnUnsupported;
}

// x, y: the image's top-left (IOFramebuffer has applied the hot spot), negative when partly off screen
IOReturn AnathemaNouveauFB::setCursorState(SInt32 x, SInt32 y, bool visible)
{
    if (!d || !d->hwCursor || !curLock) return kIOReturnUnsupported;
    IOSimpleLockLock(curLock);
    cursorX = x;
    cursorY = y;
    cursorVisible = visible;
    curStateDirty = true;
    IOSimpleLockUnlock(curLock);
    cursorKick();
    return kIOReturnSuccess;
}

// The worker: what was recorded since the last run, newest state only (moves coalesce), image before position.
void AnathemaNouveauFB::cursorRun()
{
    anv_device *dev = d->down ? nullptr : d->dev;
    if (!dev || !curLock) return;               // kept pending; the worker's first job after nvkm is up runs it
    IOSimpleLockLock(curLock);
    bool g = gammaDirty && gammaWork;
    uint32_t gn = gammaCount;
    if (g) memcpy(gammaWork, gamma, sizeof(uint16_t) * 3 * kGammaMax);
    gammaDirty = false;
    int k = curImgDirty ? curReady : -1;
    if (k >= 0) { curUsing = k; curReady = -1; }
    curImgDirty = false;
    bool st = curStateDirty;
    int32_t x = cursorX, y = cursorY;
    bool vis = cursorVisible;
    curStateDirty = false;
    IOSimpleLockUnlock(curLock);

    static uint32_t logged;
    if (g) {
        // gammaWork holds three channels of kGammaMax slots with gn entries each: pack them for the glue
        if (gn < kGammaMax)
            for (uint32_t c = 1; c < 3; c++) memmove(gammaWork + c * gn, gammaWork + c * kGammaMax, gn * sizeof(uint16_t));
        int r = anv_disp_gamma(dev, head, 3, gn, 16, gammaWork);
        if (r && logged++ < 8) mk_log("head %u: gamma table (%u entries) not applied (%d)", head, gn, r);
    }
    if (k >= 0) {
        int r = anv_disp_cursor_image(dev, head, curBuf[k], curW[k], curH[k], curW[k] * 4, d->cursorPremult);
        if (r && logged++ < 8) mk_log("head %u: cursor image %ux%u not loaded (%d)", head, curW[k], curH[k], r);
        IOSimpleLockLock(curLock);
        curUsing = -1;
        IOSimpleLockUnlock(curLock);
    }
    if (st) {
        int r = anv_disp_cursor_set(dev, head, x, y, vis);
        if (r && logged++ < 8) mk_log("head %u: cursor state (%d, %d, %s) not applied (%d)", head, x, y,
                                      vis ? "shown" : "hidden", r);
    }
}

bool AnathemaNouveauFB::isConsoleDevice()
{
    PE_Video v = {};
    if (getPlatform()->getConsoleInfo(&v) != kIOReturnSuccess || !v.v_baseAddr) return false;
    uint64_t va = (uint64_t)v.v_baseAddr, base = va & ~1ULL, phys = mk_mapped_phys((const void *)va);
    if (phys) base = phys;
    bool r = false;
    IOLockLock(lock);
    const anv_surface *c = ps.current();
    if (c && lit) {
        r = (va >= (uint64_t)c->cpu && va < (uint64_t)c->cpu + c->size) ||
            (base >= c->cpu_phys && base < c->cpu_phys + c->size);
    } else if (onBoot) {
        // a physical address with bit 0 set from the booter
        r = base >= d->bars[1].phys && base < d->bars[1].phys + d->bars[1].size;
    }
    IOLockUnlock(lock);
    return r;
}
