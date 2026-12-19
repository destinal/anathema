// dispsleep.h: what one head does across a system sleep (docs/DESIGN.md 6.1), without IOKit: fb.cpp runs it in the
// display worker's sleep and wake jobs, the host tests run it against the fake GM204 with their own heads.
//
// Sleep (the worker, in the sleep job, after every job queued before it, a mode set included):
//   1. a flip in flight gets flipMs to latch (the IOSurface it shows must not be written while it may still be read);
//   2. PipeState::sleep: every frame handed over counts as done and is released (the accelerator's transactions
//      complete), the pipe surfaces retire, nothing is scanned out; the console surface (Current), the one before it
//      and whatever the family holds stay (nothing the family may map is freed: pipestate.h);
//   3. the head is turned off (anv_disp_off), and what it showed (mode, output, console surface) is recorded.
// Wake (the worker, in the wake job, after anv_device_init worked):
//   1. if VRAM lost its contents (or nobody knows), the console surface is cleared through BAR1 (black rather than
//      the noise of a powered-down DRAM until the next frame);
//   2. the head is lit at the recorded mode on the console surface (anv_disp_modeset, which also sends the head's
//      gamma table and cursor again: the glue keeps both across the display client's rebuild);
//   3. PipeState::wake (the console surface is scanned out again; also after a failed relight, so the head is not
//      asleep any more). A failed relight is returned: the caller takes the head offline and fires its connect
//      interrupt.
// SPDX-License-Identifier: MIT
#ifndef ANV_DISPSLEEP_H
#define ANV_DISPSLEEP_H
#include <stdint.h>
#include "pipestate.h"

// What one head gives the steps. lock/unlock: the lock the head's PipeState is under; finish: what a PipeState call
// said to do, without that lock (frames released, the frame-done event, surfaces reaped on the worker).
struct DsHeadOps {
    void *h;
    void (*lock)(void *h);
    void (*unlock)(void *h);
    PipeState *(*state)(void *h);
    void (*finish)(void *h, PsOut &o);
    // under the lock: whether the head is lit and at what; false: not lit (nothing to do at sleep or wake)
    bool (*lit)(void *h, uint32_t *output, anv_mode *mode);
};

// What a head showed when the sleep began.
struct DsRecord {
    bool lit;
    uint32_t output;
    anv_mode mode;
    anv_surface console;
    bool flipSettled;           // a flip was in flight and latched within flipMs (false: given up)
    bool hadFlip;
    int offResult;              // anv_disp_off
    int wakeResult;             // anv_disp_modeset at the wake (0 lit)
    bool cleared;
};

// The live timing of a head at mode m (AGDC 0x921, gpu-cleanroom spec 14; fb.cpp's AnaScanoutOps.timing): what the
// head shows after a wake must answer with the restored mode's non-zero active size (spec 19 section 9).
static inline void ds_timing(const anv_mode &m, bool online, AnaScanoutTiming *t)
{
    *t = AnaScanoutTiming();
    t->width = m.h_active;
    t->height = m.v_active;
    t->pixelClock = (uint64_t)m.pclk_khz * 1000;
    t->hBlank = m.h_total - m.h_active;
    t->hSyncOffset = m.h_sync_start - m.h_active;
    t->hSyncWidth = m.h_sync_end - m.h_sync_start;
    t->vBlank = m.v_total - m.v_active;
    t->vSyncOffset = m.v_sync_start - m.v_active;
    t->vSyncWidth = m.v_sync_end - m.v_sync_start;
    t->refreshMilliHz = m.refresh_mhz;
    t->flags = online ? kAnaTimingOnline : 0;
}

// returns whether the head was lit
bool ds_sleep_head(anv_device *dev, uint32_t head, const DsHeadOps &ops, uint32_t flipMs, DsRecord *rec);
// 0: lit again (or nothing to light); else anv_disp_modeset's error
int ds_wake_head(anv_device *dev, uint32_t head, const DsHeadOps &ops, bool clear, DsRecord *rec);
#endif
