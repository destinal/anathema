// gpu.cpp: AnathemaNouveauGPU, the GPU core of a pre-Turing NVIDIA card: it starts nvkm (glue/anv.h) on its own
// thread, with interrupts delivered on a work-loop thread, and hands the device to the display side (fb.cpp) once it
// is up.
//
// It has no personality of its own: head 0's framebuffer (AnathemaNouveauFB, the IOFramebuffer personality) creates it
// and attaches it to the same IOPCIDevice (docs/DESIGN.md 1.1), after the framebuffer's probe has checked the chip
// and the kernel and its start the BARs. anv_stop=<stage> ends the start after a stage (probe, create, init, disp,
// edid) for the step-by-step runs of docs/TESTPLAN.md; probe, disp and edid are the display side's.
// SPDX-License-Identifier: MIT
#include <IOKit/IOLib.h>
#include <IOKit/IOWorkLoop.h>
#include <IOKit/IOInterruptEventSource.h>
#include <IOKit/IODeviceMemory.h>
#include <kern/clock.h>
#include "kext.h"
#include "gpu.h"
#include "driver_id.h"
#include "../uapi/AnathemaGPU.h"
#include "firmware.h"
#include "gpuconn.h"

static_assert(sizeof(IOService) == 0x88, "IOService size differs from the 27.3 KDK");
static_assert(sizeof(IOPCIDevice) == 0xb8, "IOPCIDevice size differs from the 27.3 KDK");

OSDefineMetaClassAndStructors(AnathemaNouveauGPU, IOService)

static AnathemaNouveauGPU *gGPU;        // one card for now: mk_irq_attach finds it here
static anv_fw_store gFw;                // the firmware nvkm gets (mk_firmware_get, below)
static bool gFwReady;

int anv_stop_stage(void)
{
    char s[16] = {};
    if (!mk_boot_arg_str(DRV_ARG("stop"), s, sizeof(s))) return 0;
    static const char *const names[] = { "", "probe", "create", "init", "disp", "edid" };
    for (int i = kStageProbe; i <= kStageEdid; i++)
        if (!strcmp(s, names[i])) return i;
    return 0;
}

AnathemaNouveauGPU *AnathemaNouveauGPU::withCard(IOPCIDevice *pci, const gpu_bar b[3])
{
    AnathemaNouveauGPU *g = OSTypeAlloc(AnathemaNouveauGPU);
    if (!g) return nullptr;
    if (!g->init()) { g->release(); return nullptr; }
    g->pci = pci;
    memcpy(g->bars, b, sizeof(g->bars));
    return g;
}

// ---- system sleep (docs/DESIGN.md 6.1, power.h) ------------------------------------------------------------------------
// The GPU core is a power child of the card's IOPCIDevice with two states. Going to 0 (a system sleep: nothing else
// lowers it, it has no idle timer) runs the sleep steps, coming back to 1 the wake steps, synchronously on the power
// management thread, each step bounded. The framebuffers are the IOPCIDevice's children too, in no order against this
// service: the display steps run on the display worker through setDisplayPower's function, whatever IOFramebuffer
// does meanwhile, and a framebuffer powered on early waits for the wake (waitWake).
static IOPMPowerState gpuStates[2] = {
    { kIOPMPowerStateVersion1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0 },
    { kIOPMPowerStateVersion1, kIOPMPowerOn | kIOPMDeviceUsable, IOPMPowerOn, IOPMPowerOn, 0, 0, 0, 0, 0, 0, 0, 0 },
};

bool AnathemaNouveauGPU::start(IOService *provider)
{
    if (provider != pci || !IOService::start(provider)) return false;
    setProperty(DRV_PROP("Build"), DRV_BUILD_ID);
    pmLock = IOLockAlloc();
    wakeLock = IOLockAlloc();
    seq = (PowerSeq *)IOMallocZero(sizeof(PowerSeq));
    if (seq) seq->init(powerStep, this);
    if (mk_boot_arg(DRV_ARG("nosleep"), 0)) {
        mk_log("anv_nosleep=1: no sleep and wake of the card; the framebuffers keep the system from sleeping");
        return true;
    }
    if (!pmLock || !wakeLock || !seq) return true;
    PMinit();
    pci->joinPMtree(this);
    if (registerPowerDriver(this, gpuStates, 2) != kIOReturnSuccess) {
        mk_log("no power management for the GPU core: the framebuffers keep the system from sleeping");
        PMstop();
        return true;
    }
    powerState = 1;
    pmJoined = true;
    changePowerStateTo(1);
    return true;
}

void AnathemaNouveauGPU::setDisplayPower(DisplayPowerFn *fn, void *ctx)
{
    if (!pmLock) return;
    IOLockLock(pmLock);
    dispPower = fn;
    dispCtx = ctx;
    IOLockUnlock(pmLock);
}

bool AnathemaNouveauGPU::waitWake(uint32_t ms)
{
    if (!wakeLock) return true;
    uint64_t deadline;
    clock_interval_to_deadline(ms, kMillisecondScale, &deadline);
    IOLockLock(wakeLock);
    while (waking && IOLockSleepDeadline(wakeLock, (void *)&waking, deadline, THREAD_UNINT) != THREAD_TIMED_OUT) {}
    bool done = !waking;
    IOLockUnlock(wakeLock);
    return done;
}

int AnathemaNouveauGPU::powerStep(void *ctx, int step, PwState *st)
{
    AnathemaNouveauGPU *g = (AnathemaNouveauGPU *)ctx;
    DisplayPowerFn *disp = g->dispPower;
    void *dc = g->dispCtx;
    int r;
    switch (step) {
    case kPwTell:
        return disp ? disp(dc, kPowerTell, 0) : 0;
    case kPwPipe:
        if (!disp) return 0;
        r = disp(dc, kPowerSleep, 0);
        if (r >= 0) st->headsLit = (uint32_t)r;
        return r < 0 ? r : 0;
    case kPwGate: {
        // calls inside get 5 s to finish, work out 2 s to complete; the rest is killed (gpuconn.h)
        AGPUSleepReport rep = {};
        bool ok = agpu_sleep(g->dev, 5000000000ULL, 2000000000ULL, &rep);
        st->drainedChans = rep.drained;
        st->killedChans = rep.killed;
        mk_log("sleep: %u GPU connections; %u channels had work out: %u finished, %u killed (%llu ms)", rep.conns,
               rep.chans, rep.drained, rep.killed, (unsigned long long)(rep.drainNs / 1000000));
        return ok ? 0 : -16;
    }
    case kPwCopy:
        if (!disp) return 0;
        r = disp(dc, kPowerCopyOff, 0);
        return r < 0 ? r : 0;
    case kPwNvkm:
        return anv_device_fini(g->dev, 1);
    case kPwPci:
        if (g->irq) g->irq->disable();
        g->pci->saveDeviceState();
        return 0;
    case kPwPciBack: {
        IOReturn rr = g->pci->restoreDeviceState();
        g->pci->setMemoryEnable(true);
        g->pci->setBusMasterEnable(true);
        if (g->irq) g->irq->enable();
        if (rr != kIOReturnSuccess) mk_log("wake: PCI state restore -> %#x (IOPCIFamily restores it too)", rr);
        return 0;
    }
    case kPwNvkmBack: {
        // not suspended at sleep (calls stuck, or nvkm refused): nvkm's state holds only if the card kept power
        if (!st->suspended) return (anv_rd32(g->dev, 0x02240c) & 2) ? 0 : -5;
        r = anv_device_init(g->dev);
        if (anv_info *in = (anv_info *)IOMallocZero(sizeof(anv_info))) {
            anv_device_info(g->dev, in);
            st->vramLost = in->resume_vram_lost;
            st->posted = in->resume_posted != 0;
            IOFree(in, sizeof(anv_info));
        }
        return r;
    }
    case kPwGateBack: {
        AGPUSleepReport rep = {};
        // VRAM state unknown counts as lost: a connection's contents are not vouched for
        agpu_wake(g->dev, st->awake, st->vramLost != 0, &rep);
        st->lostConns = rep.lostConns;
        st->lostChans = rep.lostChans;
        return 0;
    }
    case kPwRelight:
        if (!disp) return 0;
        r = disp(dc, kPowerWake, st->vramLost != 0);
        if (r < 0) return r;
        st->headsBack = (uint32_t)r & 0xff;
        st->headsDark = (uint32_t)r >> 8;
        return 0;
    case kPwDark:
        if (!disp) return 0;
        r = disp(dc, kPowerDark, 0);
        if (r >= 0) st->headsDark = (uint32_t)r;
        return r < 0 ? r : 0;
    }
    return 0;
}

void AnathemaNouveauGPU::powerReport(bool wake)
{
    char *buf = (char *)IOMallocZero(512);
    if (!buf) return;
    seq->report(buf, 512, wake);
    mk_log("%s", buf);
    mk_trace("%s", buf);
    setProperty(wake ? DRV_PROP("LastWake") : DRV_PROP("LastSleep"), buf);
    persist_power(buf);
    IOFree(buf, 512);
}

IOReturn AnathemaNouveauGPU::setPowerState(unsigned long state, IOService *)
{
    if (!pmJoined || !seq || state == powerState) return kIOReturnSuccess;
    if (!state) {
        // nvkm is the start thread's until the start is over
        bool started = !running || waitStart();
        IOLockLock(pmLock);
        seq->sleep(started && up && dev);
        IOLockUnlock(pmLock);
        if (!started) mk_log("sleep: the card's start is still running: nothing was suspended");
        powerReport(false);
    } else {
        IOLockLock(wakeLock);
        waking = true;
        IOLockUnlock(wakeLock);
        IOLockLock(pmLock);
        int r = seq->wake();
        IOLockUnlock(pmLock);
        IOLockLock(wakeLock);
        waking = false;
        IOLockWakeup(wakeLock, (void *)&waking, false);
        IOLockUnlock(wakeLock);
        powerReport(true);
        if (r && seq->state().up) {
            // the device stays down until the driver is loaded again; the system goes on without it
            up = false;
            removeProperty(AGPU_SERVICE_PROPERTY);
            setProperty(DRV_PROP("Up"), false);
            mk_console(DRV_TAG ": the card did not come back from sleep; its displays stay dark");
        }
    }
    powerState = state;
    return kIOReturnSuccess;
}

bool AnathemaNouveauGPU::begin(DisplayFn *fn, void *ctx, bool holdScreen)
{
    if (gGPU) { mk_log("a second card: this build drives one"); return false; }
    displayFn = fn;
    displayCtx = ctx;
    hold = holdScreen;
    gGPU = this;
    pci->setBusMasterEnable(true);
    running = true;
    retain();
    if (mk_thread_start(thread, this)) {
        running = false;
        gGPU = nullptr;
        release();
        mk_log("no start-up thread");
        return false;
    }
    return true;
}

// The start's time limit (anv_timeout, default 100 s): past it the boot screen is given back and opens stop waiting,
// whatever nvkm is doing. The start thread sees `late` when it comes back and lights nothing.
void AnathemaNouveauGPU::timeLimit(void *arg)
{
    AnathemaNouveauGPU *g = (AnathemaNouveauGPU *)arg;
    if (!g->running) return;
    g->late = true;
    mk_screen_force_release();
    screen_start_pending(false);
    mk_console(DRV_TAG ": the card did not start within %u s; going on without it (anv_timeout)", mk_start_limit_s());
}

void AnathemaNouveauGPU::shutDown()
{
    if (!dev) return;
    mk_breadcrumb("shut down");
    removeProperty(AGPU_SERVICE_PROPERTY);
    endClients();               // their channels and memory go before nvkm's
    int r = anv_device_fini(dev, 0);
    anv_device_destroy(&dev);
    mk_log("nvkm shut down (fini %d)", r);
}

void AnathemaNouveauGPU::thread(void *arg)
{
    AnathemaNouveauGPU *g = (AnathemaNouveauGPU *)arg;
    uint64_t t0 = mk_now_ns();
    int stop = anv_stop_stage();
    anv_pci_desc d = {};
    d.pci = (mk_pci *)g->pci;
    // setUpInterrupt takes MSI when the device offers it; nvkm needs to know to rearm it after each interrupt
    for (int i = 0, type = 0; g->pci->getInterruptType(i, &type) == kIOReturnSuccess; i++)
        if (type & kIOInterruptTypePCIMessaged) { d.msi = 1; break; }
    char cfg[128] = {}, dbg[64] = {};
    if (mk_boot_arg_str(DRV_ARG("cfg"), cfg, sizeof(cfg))) d.cfg = cfg;      // nvkm config, e.g. NvForcePost=1
    if (mk_boot_arg_str(DRV_ARG("dbg"), dbg, sizeof(dbg))) d.dbg = dbg;      // nvkm debug levels
    d.domain = 0;
    d.bus = g->pci->getBusNumber(); d.dev = g->pci->getDeviceNumber(); d.fn = g->pci->getFunctionNumber();
    // by PCI BAR index: BAR1 and BAR3 are 64-bit, so indices 2 and 4 stay empty
    static const int index[3] = { 0, 1, 3 };
    for (int b = 0; b < 3; b++) {
        d.bar[index[b]].phys = g->bars[b].phys;
        d.bar[index[b]].size = g->bars[b].size;
        d.bar[index[b]].is64 = b != 0;
        d.bar[index[b]].prefetch = b != 0;
    }
    const char *result = "failed";
    bool held = false, lit = false;
    if (persist_open(30000) != 0) {
        mk_console(DRV_TAG ": the card did not finish starting in the last boots; not starting it (anv_force=1)");
        result = "skipped";
    } else {
        // the limit counts from here: the wait for the Data volume above is not the card's
        g->watchdog = mk_timer_alloc(timeLimit, g);
        // the runtime path is on the Data volume, which persist_open has waited for (bounded); read once, on demand
        if (!gFwReady) {
            uint64_t bytes;
            anv_fw_store_init(&gFw, anv_fw_pins, anv_fw_files, &anv_fw_kernel_ops, ANV_FW_BASE, 0);
            gFwReady = true;
            mk_log("firmware: %u files embedded in this kext, runtime path %s", anv_fw_count(anv_fw_files, &bytes),
                   ANV_FW_ROOT);
        }
        if (g->watchdog) mk_timer_arm(g->watchdog, (uint64_t)mk_start_limit_s() * 1000000);
        // nvkm moves BAR1 to its page tables (bar subdev init); the boot screen, drawn through BAR1, stops being the
        // screen from then on, so nothing may draw on it from before the device is created
        if (g->hold) { mk_screen_hold(); held = true; }
        mk_breadcrumb("create");
        int r = anv_device_create(&d, &g->dev);
        mk_log("anv_device_create -> %d (%llu ms)", r, (mk_now_ns() - t0) / 1000000);
        g->setProperty(DRV_PROP("Firmware"), gFw.status);
        if (!r && stop == kStageCreate) {
            mk_log("anv_stop=create: stopping after the device constructors");
            result = "stopped";
        } else if (!r) {
            mk_breadcrumb("init");
            r = anv_device_init(g->dev);
            mk_log("anv_device_init -> %d (%llu ms)", r, (mk_now_ns() - t0) / 1000000);
            anv_info in = {};
            if (!anv_device_info(g->dev, &in))
                mk_log("%s (BOOT_0 0x%08x), %llu MiB of video memory, init %s (%d)", in.chip_name ? in.chip_name : "?",
                       in.boot0, (unsigned long long)(in.vram_size >> 20), in.inited ? "done" : "not done",
                       in.init_error);
            if (r) {
                result = "failed";
            } else if (stop == kStageInit) {
                mk_log("anv_stop=init: stopping after nvkm's init");
                result = "stopped";
            } else if (g->late) {
                mk_log("nvkm came up after the time limit: not lighting anything");
                result = "late";
            } else {
                g->up = true;
                g->setProperty(DRV_PROP("Up"), true);
                int dr = g->displayFn(g->displayCtx, g->dev);
                lit = dr == kDisplayLit;
                result = dr == kDisplayLit ? "ok" : dr == kDisplayStopped ? "stopped" : "display failed";
                if (lit) held = false;          // the display side moved the console and released the hold
            }
        }
        if (g->watchdog) mk_timer_cancel_wait(g->watchdog);
        // The boot screen was the card's: unless the display side lit a head and moved the console there, BAR1 goes
        // back to the linear window (nvkm's bar fini) before anything draws on the boot screen again.
        if (g->hold && !lit) {
            g->up = false;
            g->removeProperty(DRV_PROP("Up"));
            g->shutDown();
            mk_console(DRV_TAG ": %s; back on the boot screen", result);
        }
        if (held) mk_screen_release();
    }
    // the display side publishes the framebuffers that exist when nvkm never came up for it
    if (!g->up) g->displayFn(g->displayCtx, nullptr);
    g->running = false;
    screen_start_pending(false);
    if (g->up) { g->publishInterface(); g->registerService(); }
    mk_log("start over after %llu ms: %s", (mk_now_ns() - t0) / 1000000, result);
    persist_result(result);
    persist_close();
    if (g->watchdog) { mk_timer_free(g->watchdog); g->watchdog = nullptr; }
    g->release();
}

bool AnathemaNouveauGPU::waitStart()
{
    uint64_t t0 = mk_now_ns();
    while (running && mk_now_ns() - t0 < (uint64_t)(mk_start_limit_s() + 15) * 1000000000ULL) IOSleep(50);
    return !running;
}

void AnathemaNouveauGPU::end()
{
    if (!waitStart()) { mk_log("stop: the start thread is still running; leaving nvkm up"); return; }
    shutDown();
}

// ---- interrupts -----------------------------------------------------------------------------------------------------
// nvkm registers its handler through the Linux shim's request_irq, which calls mk_irq_attach. The handler runs on the
// event source's work-loop thread, never in the primary interrupt: nvkm takes sleeping locks.
bool AnathemaNouveauGPU::setUpInterrupt()
{
    int index = 0, msi = -1, type = 0;
    for (int i = 0; pci->getInterruptType(i, &type) == kIOReturnSuccess; i++)
        if (type & kIOInterruptTypePCIMessaged) { msi = i; break; }
    if (msi >= 0) index = msi;
    irqLoop = IOWorkLoop::workLoop();
    if (!irqLoop) return false;
    irq = IOInterruptEventSource::interruptEventSource(this, interrupt, pci, index);
    if (!irq || irqLoop->addEventSource(irq) != kIOReturnSuccess) { OSSafeReleaseNULL(irq); return false; }
    irq->enable();
    mk_log("interrupts: %s (index %d)", msi >= 0 ? "MSI" : "INTx", index);
    return true;
}

void AnathemaNouveauGPU::interrupt(OSObject *owner, IOInterruptEventSource *, int)
{
    AnathemaNouveauGPU *g = (AnathemaNouveauGPU *)owner;
    if (g->irqFn) g->irqFn(g->irqArg);
}

int mk_irq_attach(mk_pci *p, mk_irq_fn *fn, void *arg)
{
    AnathemaNouveauGPU *g = gGPU;
    if (!g || (IOPCIDevice *)p != g->pci) return -1;
    g->irqArg = arg;
    g->irqFn = fn;
    if (!g->irq && !g->setUpInterrupt()) { g->irqFn = nullptr; return -1; }
    if (g->irq) g->irq->enable();
    return 0;
}

void mk_irq_detach(mk_pci *p)
{
    AnathemaNouveauGPU *g = gGPU;
    if (!g || (IOPCIDevice *)p != g->pci) return;
    if (g->irq) g->irq->disable();
    g->irqFn = nullptr;
}

// Firmware: NVIDIA's signed GM20x images (acr, gr), by nvkm's path, from the store (firmware.c): the files a local build
// embedded, else the runtime path the installer fills (ANV_FW_ROOT), each checked against its pinned size and SHA-256.
// The store is set up on the start thread once persist_open has waited for the Data volume, and nvkm's constructors
// (anv_device_create, same thread) are its only callers. A chip whose set is not complete gets nothing, and nvkm then
// leaves gr (3D/compute) off and acr idle: the display comes up, the user client offers copy only. What was read stays
// until the driver stops (stop(), after nvkm is gone), so put has nothing to free.
const void *mk_firmware_get(const char *name, uint64_t *size)
{
    uint64_t n = 0;
    const void *data = nullptr;
    if (gFwReady) data = anv_fw_get(&gFw, name, &n);
    else mk_log("firmware %s requested before the start thread set up the store; refused", name);
    if (size) *size = n;
    return data;
}
void mk_firmware_put(const void *) {}

void AnathemaNouveauGPU::stop(IOService *provider)
{
    if (pmJoined) {
        PMstop();
        pmJoined = false;
    }
    end();
    // nvkm keeps pointers into the firmware (its signature files) while the device lives: freed only once it is gone
    if (gFwReady && !running && !dev) { anv_fw_store_free(&gFw); gFwReady = false; }
    if (irq) { irq->disable(); if (irqLoop) irqLoop->removeEventSource(irq); }
    if (gGPU == this) gGPU = nullptr;
    IOService::stop(provider);
}

void AnathemaNouveauGPU::free()
{
    if (seq) IOFree(seq, sizeof(PowerSeq));
    if (pmLock) IOLockFree(pmLock);
    if (wakeLock) IOLockFree(wakeLock);
    OSSafeReleaseNULL(irq);
    OSSafeReleaseNULL(irqLoop);
    IOService::free();
}
