// The ACPI trace: what the firmware's methods do, on the screen before they do it. Copyright Anathema.
//
// Boot-arg anacpi_trace, 0 (the default) is off: 1 the methods that drivers call, with every register those touch, and
// the drivers' requests to this kext; 2 the drivers' own configuration space accesses; 3 both. For a machine that
// freezes hard while drivers start, where only the last line on the screen is left. See docs/acpi-trace.md.
//
// Never printed: strings and buffers that methods return. Serial numbers are in those.
#include "anacpi.h"
#include "tracerun.h"
#include <IOKit/IOLib.h>
#include <IOKit/IOLocks.h>
#include <pexpert/pexpert.h>
extern "C" {
#include "acpi.h"
#include "accommon.h"
#include "acinterp.h"
#include "acevents.h"
#include "acnamesp.h"
int cpu_number(void);
boolean_t ml_get_interrupts_enabled(void);
}

uint32_t gAnTrace;
static IOSimpleLock *gRunLock;
static AnAccessRun gRun;
static volatile SInt32 gCalls;

static unsigned long long now(void) {
    uint64_t abs, ns;
    clock_get_uptime(&abs);
    absolutetime_to_nanoseconds(abs, &ns);
    return ns / 1000000;
}

// IOLog draws on the screen before it returns, unless another CPU is drawing just then: that one takes this line along.
// The wait is for it to have done so.
static void drawn(void) { IODelay(1000); }

static const char *pathOf(ACPI_HANDLE handle, char *buf, UINT32 size) {
    ACPI_BUFFER out = { size, buf };
    return handle && ACPI_SUCCESS(AcpiGetName(handle, ACPI_FULL_PATHNAME, &out)) ? buf : "?";
}

// ---- methods ----

unsigned anacpiTraceCall(void *device, const char *name, unsigned nargs, const union acpi_object *args) {
    char path[96], text[80];
    size_t at = 0;
    ACPI_HANDLE h;
    text[0] = 0;
    for (unsigned i = 0; i < nargs && at < sizeof(text); i++) {
        const char *sep = i ? ", " : "";
        if (args[i].Type == ACPI_TYPE_INTEGER)
            at += snprintf(text + at, sizeof(text) - at, "%s0x%llx", sep, (unsigned long long)args[i].Integer.Value);
        else if (args[i].Type == ACPI_TYPE_BUFFER)
            at += snprintf(text + at, sizeof(text) - at, "%sbuffer[%u]", sep, (unsigned)args[i].Buffer.Length);
        else
            at += snprintf(text + at, sizeof(text) - at, "%s%s", sep, args[i].Type == ACPI_TYPE_PACKAGE ? "package" : "string");
    }
    const char *dev = pathOf(device, path, sizeof(path));
    if (ACPI_FAILURE(AcpiGetHandle(device, (char *)name, &h))) {
        IOLog("anacpi: cpu%d %llums %s.%s is not there\n", cpu_number(), now(), dev, name);
        return 0;
    }
    unsigned id = OSIncrementAtomic(&gCalls) + 1;
    IOLog("anacpi: cpu%d %llums #%u %s.%s(%s)\n", cpu_number(), now(), id, dev, name, text);
    drawn();
    return id;
}

void anacpiTraceDone(unsigned id, uint32_t status, const union acpi_object *result) {
    if (!id) return;
    char text[40] = "";
    if (result && result->Type == ACPI_TYPE_INTEGER)
        snprintf(text, sizeof(text), ", 0x%llx", (unsigned long long)result->Integer.Value);
    else if (result)
        snprintf(text, sizeof(text), ", %s", AcpiUtGetTypeName(result->Type));
    IOLog("anacpi: cpu%d %llums #%u done, %s%s\n", cpu_number(), now(), id, AcpiFormatException(status), text);
}

// ---- registers ----

static void where(const AnAccess &a, char *buf, size_t size) {
    unsigned at = a.address & 0xffffffff;
    if (a.space == 'p' || a.space == 'c')
        snprintf(buf, size, "%s %02x:%02x.%x+0x%x", a.space == 'p' ? "pci" : "config", at >> 24, at >> 19 & 0x1f, at >> 16 & 7, at & 0xffff);
    else
        snprintf(buf, size, "%s 0x%llx", a.space == 'm' ? "memory" : "port", (unsigned long long)a.address);
}

bool anacpiTraceAccess(char space, bool write, uint64_t address, uint32_t width, uint64_t value) {
    // methods never run with interrupts off; what does is ACPICA's own work, in the middle of sleep for one
    if (!gRunLock || (space != 'c' && !ml_get_interrupts_enabled())) return false;
    AnAccess a = { address, write ? value : 0, width, space, write };
    AnAccessRun ended;
    IOInterruptState s = IOSimpleLockLockDisableInterrupt(gRunLock);
    bool show = anNextAccess(&gRun, a, &ended);
    uint32_t count = gRun.count;
    IOSimpleLockUnlockEnableInterrupt(gRunLock, s);

    char text[48], times[24] = "";
    if (ended.count) {
        where(ended.a, text, sizeof(text));
        if (ended.a.write) IOLog("anacpi:   %s: %u times in all\n", text, (unsigned)ended.count);
        else IOLog("anacpi:   %s: %u times in all, 0x%llx at the end\n", text, (unsigned)ended.count, (unsigned long long)ended.last);
    }
    if (!show) return false;
    where(a, text, sizeof(text));
    if (count > 1) snprintf(times, sizeof(times), " (time %u)", (unsigned)count);
    if (write) IOLog("anacpi:   cpu%d %s %s%u = 0x%llx%s\n", cpu_number(), text, "write", (unsigned)width, (unsigned long long)value, times);
    else IOLog("anacpi:   cpu%d %s read%u%s\n", cpu_number(), text, (unsigned)width, times);
    drawn();
    return true;
}

void anacpiTraceResult(bool shown, char space, bool write, uint64_t address, uint32_t width, uint64_t value) {
    if (!gRunLock) return;
    AnAccess a = { address, write ? value : 0, width, space, write };
    if (!write) {
        IOInterruptState s = IOSimpleLockLockDisableInterrupt(gRunLock);
        if (gRun.count && anSameAccess(gRun.a, a)) gRun.last = value;
        IOSimpleLockUnlockEnableInterrupt(gRunLock, s);
    }
    if (!shown) return;
    char text[48];
    where(a, text, sizeof(text));
    if (write) IOLog("anacpi:   cpu%d %s written\n", cpu_number(), text);
    else IOLog("anacpi:   cpu%d %s is 0x%llx\n", cpu_number(), text, (unsigned long long)value);
}

// ACPICA reads and writes the memory regions of methods itself, not through AcpiOsReadMemory. This goes in front of it.
static ACPI_STATUS memoryRegion(UINT32 function, ACPI_PHYSICAL_ADDRESS address, UINT32 width, UINT64 *value, void *handler, void *region) {
    bool write = (function & ACPI_IO_MASK) == ACPI_WRITE;
    bool shown = anacpiTraceAccess('m', write, address, width, write ? *value : 0);
    ACPI_STATUS s = AcpiExSystemMemorySpaceHandler(function, address, width, value, handler, region);
    anacpiTraceResult(shown, 'm', write, address, width, *value);
    return s;
}

// ---- what drivers ask this kext for ----

void anacpiTraceRequest(const char *what, IOService *a, IOService *b, const char *unit, uint32_t number) {
    const char *an = a ? a->getName() : "", *bn = b ? b->getName() : NULL;
    const char *al = a ? a->getLocation() : NULL, *bl = b ? b->getLocation() : NULL;
    char text[40] = "";
    if (unit) snprintf(text, sizeof(text), "%s%s 0x%x", a ? ", " : "", unit, (unsigned)number);
    // one line, one call: in pieces, other CPUs' lines get in between
    IOLog("anacpi: cpu%d %llums %s: %s%s%s%s%s%s%s%s\n", cpu_number(), now(), what, an, al ? "@" : "", al ? al : "",
          bn ? " under " : "", bn ? bn : "", bl ? "@" : "", bl ? bl : "", text);
    drawn();
}

// ---- start ----

void anacpiTraceStart(void) {
    uint32_t on = 0;
    if (!PE_parse_boot_argn("anacpi_trace", &on, sizeof(on)) || !(on & 3)) return;
    if (!(gRunLock = IOSimpleLockAlloc())) return;
    if (!(on & kAnTraceMethods)) return;
    ACPI_STATUS s = AcpiInstallAddressSpaceHandler(ACPI_ROOT_OBJECT, ACPI_ADR_SPACE_SYSTEM_MEMORY, memoryRegion,
                                                  AcpiEvSystemMemoryRegionSetup, NULL);
    // as ACPICA marks its own: called with the interpreter's lock held, so that methods do not mix in a way they
    // would not without the trace
    ACPI_OPERAND_OBJECT *root = AcpiNsGetAttachedObject(AcpiGbl_RootNode), *h = NULL;
    if (ACPI_SUCCESS(s) && root) h = AcpiEvFindRegionHandler(ACPI_ADR_SPACE_SYSTEM_MEMORY, root->CommonNotify.Handler);
    if (h) h->AddressSpace.HandlerFlags |= ACPI_ADDR_HANDLER_DEFAULT_INSTALLED;
    else IOLog("anacpi: no trace of memory registers: %s\n", AcpiFormatException(s));
}

// Methods once ACPICA has set itself up: that clears every event register, a page of lines that says nothing. The drivers'
// configuration space once the PCI devices are found and have their addresses: before that the screen is off, and it is
// thousands of accesses.
void anacpiTraceFrom(uint32_t what) {
    uint32_t on = 0;
    if (gAnTrace & what || !gRunLock || !PE_parse_boot_argn("anacpi_trace", &on, sizeof(on)) || !(on & what)) return;
    gAnTrace |= what;
    IOLog("anacpi: trace of %s from here\n", what == kAnTraceMethods ? "methods" : "configuration space");
}
