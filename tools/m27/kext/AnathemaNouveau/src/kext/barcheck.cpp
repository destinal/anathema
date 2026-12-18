// barcheck.cpp: where a GPU's BARs may be. A BAR must lie inside one of the host bridge's memory windows (_CRS) and
// clear of every ACPI MCFG range (memory-mapped PCI configuration space): a BAR placed on MCFG passes a _CRS test
// while every CPU access to it goes to other devices' configuration registers.
// Taken from NVClean (summythq/anathema agent/nvclean 4033433, tools/m27/kext/NVClean/src/kext/gpu.cpp, MIT): the
// window parsing and checks unchanged, the NVIDIA descriptor replaced by a list of BARs. Shared-layer material (S1).
// SPDX-License-Identifier: MIT
#include <IOKit/IOLib.h>
#include <IOKit/IODeviceMemory.h>
#include <IOKit/acpi/IOACPIPlatformDevice.h>
#include <IOKit/IOPlatformExpert.h>
#include "kext.h"
#include "barcheck.h"

struct Win { uint64_t lo, hi; };

// The memory windows in an ACPI resource template (DWord, QWord and Extended address space descriptors of memory
// type, and 32-bit fixed memory ranges).
static unsigned crsWindows(const uint8_t *p, size_t n, Win *w, unsigned max)
{
    unsigned k = 0;
    size_t i = 0;
    auto u32 = [&](size_t o) { uint32_t v; memcpy(&v, p + o, 4); return (uint64_t)v; };
    auto u64 = [&](size_t o) { uint64_t v; memcpy(&v, p + o, 8); return v; };
    while (i < n && k < max) {
        uint8_t tag = p[i];
        if (!(tag & 0x80)) {                        // small item
            if ((tag >> 3) == 0x0f) break;          // end tag
            i += 1 + (tag & 7);
            continue;
        }
        if (i + 3 > n) break;
        size_t len = p[i + 1] | (size_t)p[i + 2] << 8, d = i + 3;
        if (d + len > n) break;
        switch (tag) {
        case 0x86: if (len >= 9) w[k++] = { u32(d + 1), u32(d + 1) + u32(d + 5) - 1 }; break;
        case 0x87: if (len >= 23 && p[d] == 0) w[k++] = { u32(i + 10), u32(i + 14) }; break;
        case 0x8a: if (len >= 43 && p[d] == 0) w[k++] = { u64(i + 14), u64(i + 22) }; break;
        case 0x8b: if (len >= 53 && p[d] == 0) w[k++] = { u64(i + 16), u64(i + 24) }; break;
        }
        i = d + len;
    }
    return k;
}

// The first ACPI device above the card in the service plane is the host bridge (PNP0A08/PNP0A03).
static IOACPIPlatformDevice *hostBridge(IOService *s)
{
    for (IOService *p = s->getProvider(); p; p = p->getProvider())
        if (IOACPIPlatformDevice *a = OSDynamicCast(IOACPIPlatformDevice, p)) return a;
    return nullptr;
}

// The host bridge's memory windows (_CRS) and the ranges the board uses for memory-mapped PCI configuration (ACPI
// MCFG). A BAR must lie inside a window and clear of every MCFG range: on this AMD board MCFG is 0xf0000000-0xf7ffffff
// and lies inside the 32-bit _CRS window, so a BAR placed there passes the _CRS test while every CPU access to it
// goes to PCI configuration space instead of the card.
static Win gWin[32], gEcam[8];
static unsigned gNWin, gNEcam;
static bool gHaveCrs;

static void loadWindows(IOPCIDevice *pci)
{
    gNWin = gNEcam = 0;
    gHaveCrs = false;
    IOACPIPlatformDevice *hb = hostBridge(pci);
    OSObject *crs = nullptr;
    if (hb && hb->evaluateObject("_CRS", &crs) == kIOReturnSuccess && OSDynamicCast(OSData, crs)) {
        OSData *data = (OSData *)crs;
        gNWin = crsWindows((const uint8_t *)data->getBytesNoCopy(), data->getLength(), gWin, 32);
        gHaveCrs = true;
    } else {
        mk_trace_pin_error("host bridge %s: no _CRS", hb ? hb->getName() : "(none above the card)");
    }
    OSSafeReleaseNULL(crs);
    for (unsigned k = 0; k < gNWin; k++) mk_trace_pin("_CRS window %u: 0x%llx-0x%llx", k, gWin[k].lo, gWin[k].hi);

    OSDictionary *tables = OSDynamicCast(OSDictionary, IOService::getPlatform()->getProperty("ACPI Tables"));
    OSData *mcfg = tables ? OSDynamicCast(OSData, tables->getObject("MCFG")) : nullptr;
    if (mcfg) {
        const uint8_t *p = (const uint8_t *)mcfg->getBytesNoCopy();
        size_t n = mcfg->getLength();
        for (size_t o = 44; o + 16 <= n && gNEcam < 8; o += 16) {
            uint64_t base;
            memcpy(&base, p + o, 8);
            uint8_t b0 = p[o + 10], b1 = p[o + 11];
            gEcam[gNEcam] = { base + ((uint64_t)b0 << 20), base + (((uint64_t)b1 + 1) << 20) - 1 };
            mk_trace_pin("MCFG (PCI config space) 0x%llx-0x%llx, buses %u-%u", gEcam[gNEcam].lo, gEcam[gNEcam].hi, b0, b1);
            gNEcam++;
        }
    } else {
        mk_trace_pin_error("no ACPI MCFG table found: cannot check the BARs against PCI configuration space");
    }
}

static bool insideWindow(uint64_t lo, uint64_t hi)
{
    if (!gHaveCrs) return true;
    for (unsigned k = 0; k < gNWin; k++) if (lo >= gWin[k].lo && hi <= gWin[k].hi) return true;
    return false;
}

static bool overlapsEcam(uint64_t lo, uint64_t hi)
{
    for (unsigned k = 0; k < gNEcam; k++) if (lo <= gEcam[k].hi && hi >= gEcam[k].lo) return true;
    return false;
}


bool bar_usable(const gpu_bar *b)
{
    uint64_t lo = b->phys, hi = lo + b->size - 1;
    bool in = insideWindow(lo, hi), ecam = overlapsEcam(lo, hi);
    if (!in) mk_trace_pin_error("%s 0x%llx-0x%llx is outside every host bridge window", b->name, lo, hi);
    if (ecam) mk_trace_pin_error("%s 0x%llx-0x%llx overlaps PCI configuration space (MCFG)", b->name, lo, hi);
    return in && !ecam;
}

// The address the card decodes, from its own registers (a 64-bit BAR's upper half is in the next register);
// getPhysicalAddress() is the old 32-bit interface and cuts an address above 4 GB to its low half.
bool bar_read(IOPCIDevice *pci, uint8_t reg, const char *name, gpu_bar *b)
{
    bzero(b, sizeof(*b));
    b->name = name;
    b->reg = reg;
    IODeviceMemory *m = pci->getDeviceMemoryWithRegister(reg);
    if (!m || !m->getLength()) { mk_log("%s has no address assigned", name); return false; }
    uint32_t lo = pci->configRead32(reg);
    bool is64 = (lo & 1) == 0 && ((lo >> 1) & 3) == 2;
    uint32_t hi = is64 ? pci->configRead32(reg + 4) : 0;
    b->phys = ((uint64_t)hi << 32) | (lo & ~0xfULL);
    b->size = m->getLength();
    uint64_t iokit = m->getPhysicalSegment(0, nullptr, kIOMemoryMapperNone);
    mk_trace_pin("%s: 0x%llx +%lluM %s%s, IOKit 0x%llx", name, b->phys, b->size >> 20, is64 ? "64-bit" : "32-bit",
                 (lo & 8) ? " pref" : "", iokit);
    if (iokit != b->phys)
        mk_trace_pin_error("%s: config registers say 0x%llx, IOKit 0x%llx: using the registers", name, b->phys, iokit);
    return b->phys != 0;
}

bool bars_check(IOPCIDevice *pci, gpu_bar *bars, unsigned n)
{
    loadWindows(pci);
    bool ok = true;
    for (unsigned i = 0; i < n; i++) ok = bar_usable(&bars[i]) && ok;
    return ok;
}
