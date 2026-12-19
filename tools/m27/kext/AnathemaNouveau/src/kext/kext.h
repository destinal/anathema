// kext.h: declarations shared by the IOKit side. From NVClean's src/kext/kext.h (agent/nvclean 4033433, MIT), the
// driver-neutral part.
// SPDX-License-Identifier: MIT
#ifndef ANV_KEXT_H
#define ANV_KEXT_H
#include <IOKit/IOService.h>
#include <IOKit/pci/IOPCIDevice.h>
#include <pexpert/pexpert.h>
#include "../os/mk.h"

void mk_init(void);
void mk_maps_init(void);
uint64_t mk_load_ns(void);              // nanoseconds since the driver loaded
void trace_init(void);
// When the platform gave the boot screen as the low 32 bits of an address inside a BAR above 4 GB, use the full
// address from then on.
void mk_boot_screen_rebase(uint64_t bar, uint64_t size);
// The GPU start is coming or running (on) or over (off). Until it is over, screen_opening (called when the framebuffer
// is opened, before WindowServer gets its mapping) waits, at most max_s seconds.
void screen_start_pending(bool on);
void screen_opening(uint32_t max_s);
bool screen_is_open(void);
// At the next release the kernel console moves to the surface in v (v_baseAddr a kernel virtual address).
void screen_move(const PE_Video *v);
uint32_t mk_start_limit_s(void);

// anv_stop=<stage>: the start ends after that stage (docs/TESTPLAN.md 1.4). 0: run it all.
enum { kStageProbe = 1, kStageCreate, kStageInit, kStageDisp, kStageEdid };
int anv_stop_stage(void);

void persist_init(IOService *owner);
int persist_open(uint32_t timeout_ms);
void persist_result(const char *result);
void persist_close(void);
// System sleep and wake (gpu.cpp): their reports, the last few, in the record's "power:" section. Nothing is written
// during a sleep or a wake (the disk may be asleep): a thread writes the record a few seconds later, after a bounded
// wait for the Data volume.
void persist_power(const char *line);
#endif
