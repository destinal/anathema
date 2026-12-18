// gpu.cpp: AnathemaNouveauGPU, the GPU core of a pre-Turing NVIDIA card: it identifies the chip, checks the BARs and
// starts nvkm (glue/anv.h) on its own thread, with interrupts delivered on a work-loop thread.
//
// Milestone 1, first step: no framebuffer yet. This service has its own match category, so it never takes the boot
// screen from IONDRVFramebuffer, and it is off unless boot-arg anv=1. anv_stop=<stage> ends the start after a stage
// (probe, create, init) for the step-by-step runs of docs/TESTPLAN.md. The framebuffers (one per head) come with the
// mode-set client and then take the IOFramebuffer match category, as NVClean's framebuffer does.
// SPDX-License-Identifier: MIT
#include <IOKit/IOLib.h>
#include <IOKit/IOWorkLoop.h>
#include <IOKit/IOInterruptEventSource.h>
#include <IOKit/IODeviceMemory.h>
#include <libkern/version.h>
#include "kext.h"
#include "barcheck.h"
#include "driver_id.h"
#include "../../glue/anv.h"

static_assert(sizeof(IOService) == 0x88, "IOService size differs from the 27.3 KDK");
static_assert(sizeof(IOPCIDevice) == 0xb8, "IOPCIDevice size differs from the 27.3 KDK");

class AnathemaNouveauGPU : public IOService {
    OSDeclareDefaultStructors(AnathemaNouveauGPU)
public:
    IOService *probe(IOService *provider, SInt32 *score) override;
    bool start(IOService *provider) override;
    void stop(IOService *provider) override;
    void free() override;

private:
    IOPCIDevice *pci;
    gpu_bar bars[3];
    uint32_t boot0;
    IOWorkLoop *irqLoop;
    IOInterruptEventSource *irq;
    mk_irq_fn *irqFn;
    void *irqArg;
    anv_device *dev;
    volatile bool up;
    bool setUpInterrupt();
    static void interrupt(OSObject *owner, IOInterruptEventSource *src, int count);
    static void thread(void *arg);
    friend int mk_irq_attach(mk_pci *, mk_irq_fn *, void *);
    friend void mk_irq_detach(mk_pci *);
};

OSDefineMetaClassAndStructors(AnathemaNouveauGPU, IOService)

static AnathemaNouveauGPU *gGPU;        // one card for now: mk_irq_attach finds it here

enum { kStageProbe = 1, kStageCreate, kStageInit };

static int stopStage()
{
    char s[16] = {};
    if (!mk_boot_arg_str(DRV_ARG("stop"), s, sizeof(s))) return 0;
    if (!strcmp(s, "probe")) return kStageProbe;
    if (!strcmp(s, "create")) return kStageCreate;
    if (!strcmp(s, "init")) return kStageInit;
    return 0;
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

IOService *AnathemaNouveauGPU::probe(IOService *provider, SInt32 *score)
{
    mk_init();
    IOPCIDevice *p = OSDynamicCast(IOPCIDevice, provider);
    if (!p || !mk_boot_arg("anv", 0)) return nullptr;      // off unless anv=1
    if ((version_major != 27 || version_minor != 3) && !mk_boot_arg(DRV_ARG("anykernel"), 0)) {
        mk_log("built for Darwin 27.3, running on %d.%d: not taking the card", version_major, version_minor);
        return nullptr;
    }
    p->setMemoryEnable(true);
    uint32_t b0 = readBoot0(p);
    uint32_t chipset = (b0 & 0x1ff00000) >> 20;
    // GM200, GM204, GM206: the chipsets glue/ has a table for. Turing and later belong to NVClean.
    if (chipset != 0x120 && chipset != 0x124 && chipset != 0x126) {
        mk_log("10de:%04x, BOOT_0 0x%08x (chipset 0x%x): not a chip this build supports",
               p->configRead16(kIOPCIConfigDeviceID), b0, chipset);
        return nullptr;
    }
    mk_log("10de:%04x at %02x:%02x.%x, BOOT_0 0x%08x, chipset 0x%x", p->configRead16(kIOPCIConfigDeviceID),
           p->getBusNumber(), p->getDeviceNumber(), p->getFunctionNumber(), b0, chipset);
    boot0 = b0;
    return IOService::probe(provider, score);
}

bool AnathemaNouveauGPU::start(IOService *provider)
{
    pci = OSDynamicCast(IOPCIDevice, provider);
    if (!pci || !IOService::start(provider)) return false;
    static const uint8_t reg[3] = { kIOPCIConfigBaseAddress0, kIOPCIConfigBaseAddress1, kIOPCIConfigBaseAddress3 };
    static const char *const name[3] = { "BAR0 (registers)", "BAR1 (framebuffer window)", "BAR3 (instance memory)" };
    bool ok = true;
    for (int b = 0; b < 3; b++) ok = bar_read(pci, reg[b], name[b], &bars[b]) && ok;
    if (!ok || !bars_check(pci, bars, 3)) {
        mk_log("the BARs are not usable where they are: not starting the GPU");
        return true;    // stays attached, does nothing: the record says why
    }
    persist_init(this);
    if (stopStage() == kStageProbe) { mk_log("anv_stop=probe: stopping after the probe"); return true; }
    gGPU = this;
    pci->setBusMasterEnable(true);
    retain();
    if (mk_thread_start(thread, this)) { release(); mk_log("no start-up thread"); }
    return true;
}

void AnathemaNouveauGPU::thread(void *arg)
{
    AnathemaNouveauGPU *g = (AnathemaNouveauGPU *)arg;
    uint64_t t0 = mk_now_ns();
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
    if (persist_open(30000) != 0) {
        mk_console(DRV_TAG ": the card did not finish starting in the last boots; not starting it (anv_force=1)");
    } else {
        mk_breadcrumb("create");
        int r = anv_device_create(&d, &g->dev);
        mk_log("anv_device_create -> %d (%llu ms)", r, (mk_now_ns() - t0) / 1000000);
        if (!r && stopStage() != kStageCreate) {
            mk_breadcrumb("init");
            r = anv_device_init(g->dev);
            mk_log("anv_device_init -> %d (%llu ms)", r, (mk_now_ns() - t0) / 1000000);
        }
        g->up = r == 0;
        persist_result(r ? "failed" : "ok");
        if (g->up) { g->setProperty(DRV_PROP("Up"), true); g->registerService(); }
    }
    persist_close();
    g->release();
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
    return 0;
}

void mk_irq_detach(mk_pci *p)
{
    AnathemaNouveauGPU *g = gGPU;
    if (!g || (IOPCIDevice *)p != g->pci) return;
    if (g->irq) g->irq->disable();
    g->irqFn = nullptr;
}

// Firmware is served from the kext once milestone 3 embeds the signed images; until then there is none.
const void *mk_firmware_get(const char *name, uint64_t *size)
{
    mk_log("firmware %s requested: none in this build", name);
    if (size) *size = 0;
    return nullptr;
}
void mk_firmware_put(const void *) {}

void AnathemaNouveauGPU::stop(IOService *provider)
{
    if (dev) { anv_device_fini(dev, 0); anv_device_destroy(&dev); }
    if (irq) { irq->disable(); if (irqLoop) irqLoop->removeEventSource(irq); }
    if (gGPU == this) gGPU = nullptr;
    IOService::stop(provider);
}

void AnathemaNouveauGPU::free()
{
    OSSafeReleaseNULL(irq);
    OSSafeReleaseNULL(irqLoop);
    IOService::free();
}
