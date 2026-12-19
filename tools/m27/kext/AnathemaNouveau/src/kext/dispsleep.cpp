// dispsleep.cpp: see dispsleep.h. Plain C++ on the glue (anv_disp.h) and mk.h.
// SPDX-License-Identifier: MIT
#include <string.h>
#include "dispsleep.h"
#include "../os/mk.h"

bool ds_sleep_head(anv_device *dev, uint32_t head, const DsHeadOps &ops, uint32_t flipMs, DsRecord *rec)
{
    *rec = DsRecord();
    ops.lock(ops.h);
    PipeState *ps = ops.state(ops.h);
    bool busy = ps->flipBusy();
    uint64_t nv = ps->flipNv();
    ops.unlock(ops.h);
    // the flip in flight, if any: it shows an IOSurface the accelerator gets back once it latched (or is given up)
    if (busy) {
        rec->hadFlip = true;
        uint64_t t0 = mk_now_ns();
        for (;;) {
            int r = nv ? anv_disp_flip_done(dev, head, nv) : 1;
            if (r != 0) { rec->flipSettled = r > 0; break; }
            if (mk_now_ns() - t0 >= (uint64_t)flipMs * 1000000) break;
            mk_sleep_ms(1);
        }
    }
    PsOut o;
    ops.lock(ops.h);
    ps = ops.state(ops.h);
    ps->sleep(o);
    rec->lit = ops.lit(ops.h, &rec->output, &rec->mode);
    if (rec->lit && ps->current()) rec->console = *ps->current();
    else rec->lit = false;
    ops.unlock(ops.h);
    ops.finish(ops.h, o);
    if (rec->lit) rec->offResult = anv_disp_off(dev, head);
    return rec->lit;
}

int ds_wake_head(anv_device *dev, uint32_t head, const DsHeadOps &ops, bool clear, DsRecord *rec)
{
    rec->wakeResult = 0;
    rec->cleared = false;
    PsOut o;
    if (!rec->lit) {
        // nothing was lit: the head only stops being asleep
        ops.lock(ops.h);
        ops.state(ops.h)->wake(o);
        ops.unlock(ops.h);
        ops.finish(ops.h, o);
        return 0;
    }
    if (clear && rec->console.cpu) {
        memset(rec->console.cpu, 0, (size_t)rec->console.size);
        rec->cleared = true;
    }
    int r = anv_disp_modeset(dev, head, rec->output, &rec->mode, &rec->console);
    rec->wakeResult = r;
    // not asleep any more either way; a head that did not light is the caller's to take offline (which drops the
    // scan-out hold this sets)
    ops.lock(ops.h);
    ops.state(ops.h)->wake(o);
    ops.unlock(ops.h);
    ops.finish(ops.h, o);
    return r;
}
