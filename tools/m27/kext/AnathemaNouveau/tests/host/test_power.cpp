// SPDX-License-Identifier: MIT
//
// System sleep and wake (docs/DESIGN.md 6.1) on a fresh fake GM204 with gr up (stand-in firmware): the power sequence
// (src/kext/power.cpp) with the steps gpu.cpp and fb.cpp take, built here from the same parts the kext uses: the
// display worker (dispqueue.cpp), each head's sleep and wake (dispsleep.cpp over pipestate.cpp and the glue), the user
// client's gate (gpuconn.cpp), the display-pipe copy channel (flipcopy.cpp) and nvkm's suspend and resume (glue/anv.c).
// What fb.cpp adds around them on IOKit (the IOFramebuffer power states, WillSleep/DidWake, the connect interrupts) is
// modelled by the pipe tests (tests/host/pipe) and left to the card.
//
// Cycles, each on the same device:
//   1. the card keeps power: two heads lit (DP and HDMI) with a gamma table and a cursor, two user-client connections
//      (one with VRAM, one with system memory only), each with a VM, BOs and a copy channel, the copy channel of the
//      display pipe up; everything restored: heads at their modes with LUT and cursor, PTEs, channels running, nothing
//      lost, no firmware read, secure boot again;
//   2. the card loses power: POSTed again (the VBIOS's DEVINIT on the PMU), VRAM lost: the connection with VRAM is
//      reported lost, the other keeps running, the consoles cleared and relit;
//   3. work still out at the sleep: the channel is killed, its point signalled, its EXEC kIOReturnNoDevice;
//   4. calls during the sleep wait for the wake (and give up after the gate's bound);
//   5. a flip in flight, 6. a frame waiting for its content, 7. a mode set queued just before the sleep;
//   8. a wake that fails (the POST does not finish): the heads go offline, every connection is lost, the system stays
//      up and the report says why; the device then shuts down cleanly.
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <pthread.h>
#include <unistd.h>
extern "C" {
#include "host.h"
#include "tests.h"
#include "fw_standin.h"
#include "edid_synth.h"
}
#include "gpu_test.h"
#include "gpusync.h"
#include "dispqueue.h"
#include "dispsleep.h"
#include "power.h"
#include <nvhw/class/cl907d.h>
#include <nvhw/class/cl917d.h>

static char what[700];
#define CHECK(ok, ...) do { snprintf(what, sizeof(what), __VA_ARGS__); t_result((ok), what, nullptr); } while (0)

static const anv_mode kMode1080 = { 148500, 1920, 2008, 2052, 2200, 1080, 1084, 1089, 1125, 1, 1, 0, 60000 };
static const anv_mode kMode720 = { 74250, 1280, 1390, 1430, 1650, 720, 725, 730, 750, 1, 1, 0, 60000 };
static const anv_mode kMode768 = { 65000, 1024, 1048, 1184, 1344, 768, 771, 777, 806, 0, 0, 0, 60004 };
static const uint8_t kDpcd[15] = { 0x12, 0x14, 0x84, 0x01, 0x01, 0x00, 0x01 };

enum { kJSleep = 1, kJCopyOff, kJWake, kJDark, kJPresent, kJModeset };

struct Rig;

// ---- a head, as fb.cpp keeps one --------------------------------------------------------------------------------------
struct TFence { volatile bool ready; };
struct THead {
    Rig *r;
    pthread_mutex_t m;
    PipeState ps;
    uint32_t head, output;
    bool lit, told;
    anv_mode mode, next;        // lit at; the queued mode set's
    int connects, released, yields, frames;
    uint64_t doneSeq, swallowed;
    DsRecord rec;
    DqJob present;
};

struct Rig {
    fake_gpu *g;
    anv_device *dev;
    uint32_t dpOut, hdmiOut;
    THead h[2];
    DispQueue q;
    FlipCopy *fc;
    pthread_mutex_t pm;         // the GPU player against the copy channel's lifetime and nvkm's suspend/resume
    anv_gpu_chan *chans[8];
    int nchans;
    pthread_t player;
    volatile bool playOn, playStop, playDuringDrain;
    PowerSeq seq;
    AGPUSleepReport sleepRep, wakeRep;
    uint64_t callsNs, drainNs;
    bool lose;                  // the card loses power between sleep and wake
    int fcCreates;
    mk_dma *frameMem;
};

static void thLock(void *h) { pthread_mutex_lock(&((THead *)h)->m); }
static void thUnlock(void *h) { pthread_mutex_unlock(&((THead *)h)->m); }
static PipeState *thState(void *h) { return &((THead *)h)->ps; }
static void thReap(THead *t)
{
    anv_surface f[kPsMaxSurf];
    thLock(t);
    uint32_t n = t->ps.reap(f, kPsMaxSurf);
    thUnlock(t);
    for (uint32_t i = 0; i < n; i++) {
        pthread_mutex_lock(&t->r->pm);
        if (t->r->fc) t->r->fc->forget(f[i]);
        pthread_mutex_unlock(&t->r->pm);
        anv_disp_surface_free(t->r->dev, &f[i]);
    }
}
static void thFinish(void *h, PsOut &o)
{
    THead *t = (THead *)h;
    t->ps.finish(o);
    if (o.done) t->doneSeq = o.done;
    if (o.reap) thReap(t);
    o = PsOut();
}
static bool thLit(void *h, uint32_t *out, anv_mode *m)
{
    THead *t = (THead *)h;
    if (!t->lit) return false;
    *out = t->output;
    *m = t->mode;
    return true;
}
static DsHeadOps opsOf(THead *t) { return DsHeadOps{ t, thLock, thUnlock, thState, thFinish, thLit }; }
static void frameRelease(void *ctx, PsFrame *fr)
{
    THead *t = (THead *)ctx;
    t->released++;
    if (fr->fence) delete (TFence *)fr->fence;
    fr->fence = nullptr;
    fr->f.surface = nullptr;
}
static bool consoleOn(void *, const anv_surface *) { return false; }

// fb.cpp's light(): a fresh console surface at mode m
static int thLight(THead *t, const anv_mode &m)
{
    anv_device *dev = t->r->dev;
    anv_surface ns = {};
    int r = anv_disp_surface_alloc(dev, m.h_active, m.v_active, 0, &ns);
    if (r) return r;
    thLock(t);
    int slot = t->ps.consoleAdd(ns);
    thUnlock(t);
    r = anv_disp_modeset(dev, t->head, t->output, &m, &ns);
    PsOut o;
    thLock(t);
    t->ps.reset(o);
    if (r) { t->ps.consoleFailed(slot); t->ps.headOff(o); t->lit = false; }
    else { t->ps.consoleLit(slot, o); t->lit = true; t->mode = m; }
    thUnlock(t);
    thFinish(t, o);
    return r;
}
// fb.cpp's goOffline() and the connect interrupt it fires
static void thOffline(THead *t)
{
    anv_disp_off(t->r->dev, t->head);
    PsOut o;
    thLock(t);
    t->ps.reset(o);
    t->ps.headOff(o);
    t->lit = false;
    thUnlock(t);
    thFinish(t, o);
    t->connects++;
}

// fb.cpp's showFrame(): declined unless lit and awake (the accelerator then copies the frame itself)
static uint64_t thShow(THead *t, uint32_t sid, TFence *fence)
{
    PsFrame fr = PsFrame();
    fr.f.sid = sid;
    fr.f.w = 128;               // a small frame in 9 pages of the DMA arena (the pipe surface around it is cleared)
    fr.f.h = 64;
    fr.f.stride = 512;
    fr.f.mdOffset = 0x100;
    fr.f.format = 'BGRA';
    fr.f.surface = (OSObject *)(uintptr_t)(0x1000 + sid);
    fr.f.md = (IOMemoryDescriptor *)t->r->frameMem;
    fr.fence = fence;
    PsOut o;
    thLock(t);
    if (t->lit && (t->told || t->ps.asleep())) {
        // fb.cpp: swallowed while the GPU sleeps, done at once
        uint64_t seq = t->ps.swallow(o);
        thUnlock(t);
        if (fence) delete fence;
        thFinish(t, o);
        t->swallowed = seq;
        return 0;
    }
    bool can = t->lit && t->ps.current();
    uint64_t seq = can ? t->ps.show(fr, mk_now_ns(), o) : 0;
    if (!can) t->ps.declined();
    thUnlock(t);
    if (!can) { if (fence) delete fence; return 0; }
    thFinish(t, o);
    t->r->q.post(&t->present);
    return seq;
}

static bool flipSettle(THead *t, uint32_t ms)
{
    uint64_t t0 = mk_now_ns();
    for (;;) {
        thLock(t);
        bool busy = t->ps.flipBusy();
        uint64_t nv = t->ps.flipNv();
        thUnlock(t);
        if (!busy) return true;
        int r = anv_disp_flip_done(t->r->dev, t->head, nv);
        if (r != 0) {
            PsOut o;
            thLock(t);
            t->ps.flipLanded(r < 0, o);
            thUnlock(t);
            thFinish(t, o);
            return true;
        }
        if (mk_now_ns() - t0 >= (uint64_t)ms * 1000000) return false;
        mk_sleep_ms(1);
    }
}

static void dropWork(THead *t)
{
    PsOut o;
    thLock(t);
    t->ps.workDrop(o);
    thUnlock(t);
    thFinish(t, o);
}

// fb.cpp's presentRun(), the parts sleep meets: the content wait in slices (yields to other jobs), the previous flip,
// the pipe surfaces, the copy engine's copy, the flip
static void thPresent(THead *t)
{
    Rig *r = t->r;
    PsOut o;
    thLock(t);
    PipeState::Next next = t->ps.next(o);
    bool can = t->lit && t->ps.current() && !t->ps.asleep();
    anv_surface con = can ? *t->ps.current() : anv_surface();
    PsFrame fr = t->ps.work() ? *t->ps.work() : PsFrame();
    thUnlock(t);
    thFinish(t, o);
    if (next != PipeState::kFrame) return;
    if (!can) { dropWork(t); return; }
    if (fr.fence) {
        // (real time here: the host's mk_sleep_ms only moves its virtual clock on)
        TFence *f = (TFence *)fr.fence;
        uint64_t until = nowMs() + 300;
        while (!f->ready && nowMs() < until) {
            if (r->q.pending()) { t->yields++; r->q.post(&t->present); return; }
            usleep(1000);
        }
    }
    if (!flipSettle(t, 50)) { dropWork(t); return; }
    for (int i = 0; i < 2; i++) {
        thLock(t);
        bool have = t->ps.pipeSlot(i) >= 0;
        thUnlock(t);
        if (have) continue;
        anv_surface nb = {};
        if (anv_disp_surface_alloc(r->dev, con.width, con.height, 0, &nb)) { dropWork(t); return; }
        thLock(t);
        bool ok = t->ps.pipeAdd(i, nb);
        thUnlock(t);
        if (!ok) { anv_disp_surface_free(r->dev, &nb); dropWork(t); return; }
    }
    thLock(t);
    int slot = t->ps.flipTarget();
    anv_surface dst = slot >= 0 ? t->ps.slot(slot).s : anv_surface();
    thUnlock(t);
    if (slot < 0) { dropWork(t); return; }
    FlipCopy *fc;
    pthread_mutex_lock(&r->pm);
    if (!r->fc) { r->fc = FlipCopy::create(r->dev, FcOsOps{ (void *)(uintptr_t)9, fcWire, fcUnwire }); r->fcCreates++; }
    fc = r->fc;
    pthread_mutex_unlock(&r->pm);
    if (fc) fc->copy(fr.f, 0, dst, 300000000ull, mk_now_ns());    // the CPU copy otherwise (not modelled)
    uint64_t seq = 0;
    if (anv_disp_flip(r->dev, t->head, &dst, &seq)) { dropWork(t); return; }
    thLock(t);
    t->ps.flipSent(slot, seq, mk_now_ns(), true, o);
    thUnlock(t);
    thFinish(t, o);
    t->frames++;
    flipSettle(t, 5);           // the fake latches at once unless the test stalled the base channel
}

// ---- the display worker's jobs, as fb.cpp's DispOps::run --------------------------------------------------------------
static void runJob(void *ctx, DqJob *j)
{
    Rig *r = (Rig *)ctx;
    j->result = 0;
    switch (j->kind) {
    case kJSleep:
        r->seq.state();         // (read only)
        for (int i = 0; i < 2; i++) ds_sleep_head(r->dev, i, opsOf(&r->h[i]), 50, &r->h[i].rec);
        r->q.park();
        break;
    case kJCopyOff:
        pthread_mutex_lock(&r->pm);
        if (r->fc) { r->fc->destroy(); r->fc = nullptr; }
        pthread_mutex_unlock(&r->pm);
        break;
    case kJWake: {
        bool clear = j->arg != 0;
        int back = 0, dark = 0;
        for (int i = 0; i < 2; i++) {
            THead *t = &r->h[i];
            bool was = t->rec.lit;
            if (ds_wake_head(r->dev, i, opsOf(t), clear, &t->rec)) { thOffline(t); dark++; }
            else if (was) back++;
            t->told = false;
        }
        j->result = back | dark << 8;
        r->q.unpark();
        break;
    }
    case kJDark:
        for (int i = 0; i < 2; i++) {
            THead *t = &r->h[i];
            PsOut o;
            thLock(t);
            t->ps.wake(o);
            thUnlock(t);
            thFinish(t, o);
            if (t->lit) {
                // the device is down: no nvkm display call; the head only goes offline for macOS
                thLock(t);
                t->ps.reset(o);
                t->ps.headOff(o);
                t->lit = false;
                thUnlock(t);
                thFinish(t, o);
                t->connects++;
                j->result++;
            }
            t->told = false;
        }
        r->q.unpark();
        break;
    case kJPresent:
        thPresent(&r->h[j->head]);
        break;
    case kJModeset:
        mk_sleep_ms(30);        // a mode set that takes a while (DP training), with the sleep queued behind it
        j->result = thLight(&r->h[j->head], r->h[j->head].next);
        break;
    }
}

// ---- the power steps, as gpu.cpp takes them -----------------------------------------------------------------------------
static int step(void *ctx, int s, PwState *st)
{
    Rig *r = (Rig *)ctx;
    switch (s) {
    case kPwTell:
        for (auto &t : r->h) { thLock(&t); t.told = true; thUnlock(&t); }
        return 0;
    case kPwPipe: {
        int res = r->q.call(kJSleep, 0, 0, 5000);
        st->headsLit = (uint32_t)r->h[0].rec.lit + r->h[1].rec.lit;
        return res;
    }
    case kPwGate: {
        r->playOn = r->playDuringDrain;
        bool ok = agpu_sleep(r->dev, r->callsNs, r->drainNs, &r->sleepRep);
        r->playOn = false;
        st->drainedChans = r->sleepRep.drained;
        st->killedChans = r->sleepRep.killed;
        return ok ? 0 : -16;
    }
    case kPwCopy:
        return r->q.call(kJCopyOff, 0, 0, 2000, true);
    case kPwNvkm: {
        pthread_mutex_lock(&r->pm);
        int res = anv_device_fini(r->dev, 1);
        pthread_mutex_unlock(&r->pm);
        return res;
    }
    case kPwPci:
    case kPwPciBack:
        return 0;
    case kPwNvkmBack: {
        if (!st->suspended) return anv_rd32(r->dev, 0x02240c) & 2 ? 0 : -5;
        pthread_mutex_lock(&r->pm);
        int res = anv_device_init(r->dev);
        pthread_mutex_unlock(&r->pm);
        anv_info in;
        anv_device_info(r->dev, &in);
        st->vramLost = in.resume_vram_lost;
        st->posted = in.resume_posted;
        return res;
    }
    case kPwGateBack:
        r->wakeRep = AGPUSleepReport();
        agpu_wake(r->dev, st->awake, st->vramLost != 0, &r->wakeRep);
        st->lostConns = r->wakeRep.lostConns;
        st->lostChans = r->wakeRep.lostChans;
        return 0;
    case kPwRelight: {
        int res = r->q.call(kJWake, 0, st->vramLost != 0, 15000, true);
        if (res < 0) return res;
        st->headsBack = res & 0xff;
        st->headsDark = res >> 8;
        return 0;
    }
    case kPwDark: {
        int res = r->q.call(kJDark, 0, 0, 2000, true);
        st->headsDark = res > 0 ? res : 0;
        return res < 0 ? res : 0;
    }
    }
    return 0;
}

// ---- the fake plays the GPU for the user channels and the display's copy channel ----------------------------------------
static void *player(void *x)
{
    Rig *r = (Rig *)x;
    while (!r->playStop) {
        if (r->playOn) {
            pthread_mutex_lock(&r->pm);
            anv_gpu_chan *list[9];
            int n = 0;
            for (int i = 0; i < r->nchans; i++) if (r->chans[i]) list[n++] = r->chans[i];
            if (r->fc && r->fc->nvChan()) list[n++] = r->fc->nvChan();
            for (int i = 0; i < n; i++) {
                anv_gpu_chan_debug d;
                if (!anv_gpu_debug_chan(list[i], &d) && d.gp_put != d.gp_get && !anv_gpu_chan_error(list[i])) runGpu(list[i]);
            }
            pthread_mutex_unlock(&r->pm);
        }
        usleep(300);
    }
    return nullptr;
}

static void cycle(Rig *r, bool lose)
{
    r->lose = lose;
    r->seq.sleep(true);
    fake_gpu_power_cycle(r->g, lose);
    r->seq.wake();
}

// ---- user-client pieces ----------------------------------------------------------------------------------------------------
struct Client { AGPUConn *c; uint32_t chan; anv_gpu_chan *nv; uint32_t vram, gart, sync; uint64_t point; };

static bool clientUp(Rig *r, Client *k, bool withVram)
{
    IOReturn rc;
    *k = Client();
    k->c = AGPUConn::create(r->dev, nullptr, &rc);
    if (!k->c) return false;
    agpu_vm_init vi = { 1ull << 39, 1ull << 39 };
    if (call(k->c, AGPU_VM_INIT, {}, &vi, sizeof(vi), nullptr, 0, nullptr, nullptr)) return false;
    agpu_bo_new o = {};
    if (withVram) {
        if (boNew(k->c, AGPU_BO_DOMAIN_VRAM, 0x20000, 0, &o)) return false;
        k->vram = o.info.handle;
    }
    if (boNew(k->c, AGPU_BO_DOMAIN_GART, 0x10000, 0, &o)) return false;
    k->gart = o.info.handle;
    agpu_vm_bind_op ops[2];
    uint32_t n = 0;
    if (k->vram) ops[n++] = mapOp(k->vram, 0x10000000, 0, 0x20000);
    ops[n++] = mapOp(k->gart, 0x20000000, 0, 0x10000);
    if (bind(k->c, ops, n)) return false;
    agpu_channel_alloc ca = {};
    uint32_t len = sizeof(ca);
    ca.fb_ctxdma_handle = ~0u;
    ca.tt_ctxdma_handle = AGPU_ENGINE_RUNLIST_CE;
    ca.nr_subchan = 1;
    ca.subchan[0].handle = 4;
    ca.subchan[0].grclass = 0xb0b5;
    if (call(k->c, AGPU_CHANNEL_ALLOC, {}, &ca, sizeof(ca), nullptr, 0, &ca, &len)) return false;
    k->chan = (uint32_t)ca.channel;
    k->nv = k->c->nvChan(k->chan);
    k->sync = syncNew(k->c, 0);
    pthread_mutex_lock(&r->pm);
    r->chans[r->nchans++] = k->nv;
    pthread_mutex_unlock(&r->pm);
    return k->nv && k->sync;
}

// one EXEC with a signal at the next point; run: let the fake GPU run it and wait for the point
static IOReturn clientExec(Rig *r, Client *k, bool run, uint64_t *point)
{
    agpu_exec_push p = { 0x20000000ull, 0x40, 0 };
    agpu_sync s = { AGPU_SYNC_TIMELINE, k->sync, ++k->point };
    IOReturn rc = exec(k->c, k->chan, &p, 1, &s, 1);
    if (point) *point = k->point;
    if (rc || !run) return rc;
    r->playOn = true;
    agpu_sync_point sp = { k->sync, 0, k->point };
    rc = syncWait(k->c, &sp, 1, 0, 2000000000ull, nullptr);
    r->playOn = false;
    return rc;
}

static uint64_t pteOf(AGPUConn *c, uint64_t va)
{
    uint64_t v = 0;
    int shift = 0;
    return anv_gpu_debug_pte(c->nvConn(), va, &v, &shift) ? ~0ull : v;
}

// the core channel's last value of a head method since mark (the fake decodes the push buffer)
static long long coreVal(size_t from, uint32_t mthd)
{
    size_t n;
    const fake_disp_mthd *l = fake_disp_methods(0, &n);
    long long v = -1;
    for (size_t i = from; i < n; i++) if (l[i].mthd == mthd) v = l[i].data;
    return v;
}
#define HEAD_RASTER_SIZE(h) NV907D_HEAD_SET_RASTER_SIZE(h)
#define HEAD_OUTPUT_LUT_LO(h) NV907D_HEAD_SET_OUTPUT_LUT_LO(h)
#define HEAD_CONTROL_CURSOR(h) NV917D_HEAD_SET_CONTROL_CURSOR(h)

static bool sameTiming(const AnaScanoutTiming &a, const AnaScanoutTiming &b) { return !memcmp(&a, &b, sizeof(a)); }

// ---- the sequence's rules alone, with steps that only record ------------------------------------------------------------
struct Script { int fail[kPwSteps]; int order[32]; int n; bool posted; };
static int scriptStep(void *ctx, int s, PwState *st)
{
    Script *k = (Script *)ctx;
    if (k->n < 32) k->order[k->n++] = s;
    if (s == kPwNvkmBack && !st->suspended) return k->posted ? 0 : -5;
    return k->fail[s];
}

static void rules(void)
{
    static const struct { const char *what; bool up; int failStep; bool posted; bool nvkm; bool awake; bool dark; } cs[] = {
        { "all steps work", true, -1, true, true, true, false },
        { "nvkm not up: only the PCI steps", false, -1, true, false, false, false },
        { "the display worker misses its sleep job: nvkm left as it was; the card kept power: wake relights", true, kPwPipe, true, false, true, false },
        { "calls stuck at the gate: nvkm left as it was; the card lost power: wake fails, dark", true, kPwGate, false, false, false, true },
        { "nvkm refuses the suspend; the card kept power: wake relights", true, kPwNvkm, true, true, true, false },
        { "nvkm does not come back: dark", true, kPwNvkmBack, true, true, false, true },
    };
    for (auto &c : cs) {
        Script k = {};
        k.posted = c.posted;
        if (c.failStep >= 0) k.fail[c.failStep] = -16;
        PowerSeq seq;
        seq.init(scriptStep, &k);
        int w0 = seq.wake();                // the power driver's first state: nothing
        int sl = seq.sleep(c.up);
        int wk = seq.wake();
        const PwState &st = seq.state();
        bool ok = !w0 && k.order[0] == (c.up ? kPwTell : kPwPci) && st.ran[kPwNvkm] == c.nvkm &&
                  st.awake == c.awake && st.ran[kPwDark] == c.dark && st.ran[kPwRelight] == (c.up && c.awake) &&
                  st.ran[kPwPci] && st.ran[kPwPciBack] && (sl != 0) == (c.failStep >= 0 && c.failStep <= kPwPci) &&
                  (wk != 0) == (c.up && !c.awake) && seq.cycles() == 1;
        // the order: every step that ran came after the ones before it in the list
        for (int i = 1; i < k.n; i++) ok &= k.order[i] > k.order[i - 1];
        char rep[400];
        seq.report(rep, sizeof(rep), true);
        CHECK(ok && (!c.dark || strstr(rep, "why: ")), "power sequence rules: %s [%s]", c.what, rep);
    }
}

void power_tests(void)
{
    printf("# --- system sleep and wake (power.cpp; dispqueue/dispsleep/pipestate; gpuconn.cpp's gate; glue suspend) ---\n");
    host_log_quiet(1);
    rules();
    host_log_quiet(0);
    fw_standin_register("gm204");
    Rig *r = new Rig();
    pthread_mutex_init(&r->pm, nullptr);
    r->callsNs = 2000000000ull;
    r->drainNs = 300000000ull;
    uint64_t dma0 = host_dma_bytes;
    r->g = fake_gpu_new(FAKE_BOOT0_GM204);
    anv_pci_desc d = {};
    d.pci = fake_gpu_pci(r->g);
    d.bus = 1;
    d.bar[0].phys = FAKE_BAR0_PHYS; d.bar[0].size = FAKE_BAR0_SIZE;
    d.bar[1].phys = FAKE_BAR1_PHYS; d.bar[1].size = FAKE_BAR1_SIZE; d.bar[1].is64 = d.bar[1].prefetch = 1;
    d.bar[3].phys = FAKE_BAR3_PHYS; d.bar[3].size = FAKE_BAR3_SIZE; d.bar[3].is64 = d.bar[3].prefetch = 1;
    d.msi = 1;
    d.cfg = "NvBios=anv-synthetic-vbios.rom";
    d.dbg = getenv("ANV_PWR_DBG") ? getenv("ANV_PWR_DBG") : "info";
    host_log_quiet(!getenv("ANV_PWR_LOG"));
    int cr = anv_device_create(&d, &r->dev), ir = cr ? -1 : anv_device_init(r->dev);
    // displays: DP on port 0 (1920x1080 EDID), a DVI-only EDID on the HDMI connector
    static uint8_t e0[256], e1[256];
    unsigned l0 = edid_synth(e0, 1, 1, "ANV DP"), l1 = edid_synth(e1, 1, 0, "ANV TMDS");
    fake_disp_sink(0, 1, e0, l0, kDpcd, sizeof(kDpcd));
    fake_disp_sink(1, 1, e1, l1, nullptr, 0);
    anv_output outs[8];
    uint32_t nout = 0;
    int orr = ir ? -1 : anv_disp_outputs(r->dev, outs, 8, &nout);
    for (uint32_t i = 0; i < nout; i++) {
        if (outs[i].type == ANV_OUT_DP) r->dpOut = outs[i].index;
        if (outs[i].type == ANV_OUT_HDMI) r->hdmiOut = outs[i].index;
    }
    r->frameMem = mk_dma_alloc(9 * 4096ull, 0, MK_CACHE_DEFAULT, 40);
    for (int i = 0; i < 2; i++) {
        THead *t = &r->h[i];
        t->r = r;
        t->head = i;
        t->output = i ? r->hdmiOut : r->dpOut;
        pthread_mutex_init(&t->m, nullptr);
        t->ps.init(PsOps{ t, frameRelease, consoleOn });
        t->present.kind = kJPresent;
        t->present.head = i;
        t->present.isStatic = true;
    }
    bool qok = r->q.init(runJob, nullptr, r) && r->q.start();
    int l0r = ir ? -1 : thLight(&r->h[0], kMode1080), l1r = ir ? -1 : thLight(&r->h[1], kMode720);
    // gamma on head 0 (a darkening ramp), a 32x32 cursor shown on head 1
    static uint16_t ramp[3 * 256];
    for (int c = 0; c < 3; c++) for (int i = 0; i < 256; i++) ramp[c * 256 + i] = (uint16_t)(i * 200);
    static uint32_t cur[32 * 32];
    for (int i = 0; i < 32 * 32; i++) cur[i] = 0x80000000u | (uint32_t)i;
    int gr = anv_disp_gamma(r->dev, 0, 3, 256, 16, ramp);
    int ci = anv_disp_cursor_image(r->dev, 1, cur, 32, 32, 128, 1), cs = anv_disp_cursor_set(r->dev, 1, 100, 200, 1);
    anv_disp_head_debug hd0 = {}, hd1 = {};
    anv_disp_debug_head(r->dev, 0, &hd0);
    anv_disp_debug_head(r->dev, 1, &hd1);
    static uint8_t lutBefore[1025 * 8];
    if (hd0.lut) memcpy(lutBefore, hd0.lut, sizeof(lutBefore));
    pthread_create(&r->player, nullptr, player, r);
    Client a, b;
    bool ua = !ir && clientUp(r, &a, true), ub = !ir && clientUp(r, &b, false);
    IOReturn ea = ua ? clientExec(r, &a, true, nullptr) : -1, eb = ub ? clientExec(r, &b, true, nullptr) : -1;
    // one display-pipe frame, so the copy channel is up
    r->playOn = true;
    uint64_t s0 = thShow(&r->h[0], 1, nullptr);
    for (int i = 0; i < 200 && r->h[0].doneSeq < s0; i++) usleep(2000);
    r->playOn = false;
    CHECK(!cr && !ir && !orr && qok && !l0r && !l1r && !gr && !ci && !cs && ua && ub && !ea && !eb && s0 &&
          r->h[0].doneSeq >= s0 && r->fc && r->fc->channelUp() && hd0.lut && hd1.cursor_shown,
          "set-up: device up with gr, DP head 0 at 1920x1080 with a gamma table, TMDS head 1 at 1280x720 with a cursor "
          "shown, two connections (one with a VRAM BO) each with a VM, BOs and a copy channel that ran an EXEC, one "
          "display-pipe frame copied by the copy engine (create %d, init %d, lights %d/%d, EXEC %#x/%#x)", cr, ir, l0r,
          l1r, ea, eb);
    printf("#   set-up: outputs %u (DP %u, TMDS %u), frame %llu done %llu, copy channel %s, LUT %s, cursor %s\n", nout,
           r->dpOut, r->hdmiOut, (unsigned long long)s0, (unsigned long long)r->h[0].doneSeq,
           r->fc ? r->fc->channelUp() ? "up" : "down" : "none", hd0.lut ? "live" : "none", hd1.cursor_shown ? "shown" : "hidden");
    if (cr || ir || !ua || !ub) { host_log_quiet(0); return; }
    r->seq.init(step, r);

    // ---- 1. the card keeps power ----
    int nreq;
    host_firmware_requests(&nreq, 1);
    const struct fake_falcon_stats *fs = fake_falcon_stats();
    int acr0 = fs->acr_loads, unl0 = fs->acr_unloads;
    uint64_t pteV = pteOf(a.c, 0x10000000), pteG = pteOf(b.c, 0x20000000);
    AnaScanoutTiming tm0, tm1;
    ds_timing(r->h[0].mode, true, &tm0);
    ds_timing(r->h[1].mode, true, &tm1);
    size_t mark = 0;
    fake_disp_methods(0, &mark);
    int sl = r->seq.sleep(true);
    anv_info in = {};
    anv_device_info(r->dev, &in);
    char rep[400];
    r->seq.report(rep, sizeof(rep), false);
    bool order = true;
    for (int s = kPwTell; s <= kPwPci; s++) order &= r->seq.state().ran[s] && !r->seq.state().err[s];
    uint64_t s1 = thShow(&r->h[0], 2, nullptr);
    bool swallowed = r->h[0].swallowed && r->h[0].doneSeq >= r->h[0].swallowed;
    CHECK(!sl && order && swallowed && in.suspended && !in.inited && r->h[0].rec.lit && r->h[1].rec.lit && !r->fc && r->q.parked() &&
          agpu_gate_closed() && r->sleepRep.conns >= 2 && !r->sleepRep.killed && !s1 && fs->acr_unloads == unl0 + 1,
          "sleep, card powered: tell, pipe, gate, copy, nvkm, pci in order, none failed; both heads were lit and are off, "
          "the display copy channel is freed, the worker parked, the gate closed, nvkm suspended (ACR unload ran), a "
          "frame shown now is swallowed (done at once, nothing kept or copied) [%s]", rep);
    fake_gpu_power_cycle(r->g, 0);
    int wk = r->seq.wake();
    anv_device_info(r->dev, &in);
    r->seq.report(rep, sizeof(rep), true);
    anv_disp_debug_head(r->dev, 0, &hd0);
    anv_disp_debug_head(r->dev, 1, &hd1);
    host_firmware_requests(&nreq, 0);
    AnaScanoutTiming w0, w1;
    ds_timing(r->h[0].mode, r->h[0].lit, &w0);
    ds_timing(r->h[1].mode, r->h[1].lit, &w1);
    CHECK(!wk && in.inited && !in.suspended && in.resumes == 1 && !in.resume_posted && in.resume_vram_lost == 0 &&
          r->seq.state().awake && r->seq.state().headsBack == 2 && !r->seq.state().lostConns && !agpu_gate_closed() &&
          !r->q.parked() && nreq == 0 && fs->acr_loads == acr0 + 1 && fs->fecs_running,
          "wake, card powered: nvkm resumed without a POST, VRAM kept (canary), both heads relit, nothing lost, the gate "
          "open, the worker unparked; secure boot ran again (ACR loads %d -> %d) from the firmware nvkm holds: %d files "
          "read during the wake [%s]", acr0, fs->acr_loads, nreq, rep);
    printf("#   wake: raster %llx/%llx, LUT %s (%s), LUT_LO %llx, cursor %s (%s), CONTROL_CURSOR %llx\n",
           coreVal(mark, HEAD_RASTER_SIZE(0)), coreVal(mark, HEAD_RASTER_SIZE(1)), hd0.lut ? "live" : "none",
           hd0.lut && !memcmp(hd0.lut, lutBefore, sizeof(lutBefore)) ? "same" : "differs", coreVal(mark, HEAD_OUTPUT_LUT_LO(0)),
           hd1.cursor_shown ? "shown" : "hidden", hd1.cursor && !memcmp(hd1.cursor, cur, 32 * 4) ? "same" : "differs",
           coreVal(mark, HEAD_CONTROL_CURSOR(1)));
    CHECK(coreVal(mark, HEAD_RASTER_SIZE(0)) == (2200 | 1125 << 16) && coreVal(mark, HEAD_RASTER_SIZE(1)) == (1650 | 750 << 16) &&
          hd0.lut && !memcmp(hd0.lut, lutBefore, sizeof(lutBefore)) && (coreVal(mark, HEAD_OUTPUT_LUT_LO(0)) & 0x80000000) &&
          hd1.cursor_shown && hd1.cursor && !memcmp(hd1.cursor, cur, 32 * 4) && (coreVal(mark, HEAD_CONTROL_CURSOR(1)) >> 31) == 1 &&
          sameTiming(w0, tm0) && sameTiming(w1, tm1) && w0.width == 1920 && w1.height == 720,
          "wake: the core channel lit head 0 at 1920x1080 (raster 2200x1125) and head 1 at 1280x720 (1650x750) again, "
          "head 0's output LUT the same 1025 entries as before the sleep, head 1's cursor image and enable back; the "
          "timing AGDC 0x921 answers is the restored mode's (%ux%u, %ux%u, online)", w0.width, w0.height, w1.width, w1.height);
    uint64_t pteV1 = pteOf(a.c, 0x10000000), pteG1 = pteOf(b.c, 0x20000000);
    IOReturn ea1 = clientExec(r, &a, true, nullptr), eb1 = clientExec(r, &b, true, nullptr);
    r->playOn = true;
    uint64_t s2 = thShow(&r->h[0], 3, nullptr);
    for (int i = 0; i < 300 && r->h[0].doneSeq < s2; i++) usleep(2000);
    r->playOn = false;
    CHECK(pteV1 == pteV && pteG1 == pteG && (pteV & 1) && (pteG & 1) && !ea1 && !eb1 && !a.c->isLost() && !b.c->isLost() &&
          s2 && r->h[0].doneSeq >= s2 && r->fcCreates == 2 && r->fc && r->fc->channelUp(),
          "wake: the VMs' PTEs as before (VRAM %#llx, system %#llx: page tables restored from the saved instance "
          "memory), both channels take an EXEC that completes, a display-pipe frame is copied by a new copy channel",
          (unsigned long long)pteV, (unsigned long long)pteG);

    // ---- 2. the card loses power ----
    fake_disp_methods(0, &mark);
    int dv0 = fs->devinit_runs;
    host_firmware_requests(&nreq, 1);
    cycle(r, true);
    anv_device_info(r->dev, &in);
    r->seq.report(rep, sizeof(rep), true);
    anv_disp_debug_head(r->dev, 0, &hd0);
    anv_disp_debug_head(r->dev, 1, &hd1);
    host_firmware_requests(&nreq, 0);
    CHECK(r->seq.state().awake && in.resumes == 2 && in.resume_posted && in.resume_vram_lost == 1 &&
          fs->devinit_runs == dv0 + 1 && fs->fecs_running && nreq == 0 && r->seq.state().headsBack == 2 &&
          r->h[0].rec.cleared && r->h[1].rec.cleared && hd0.lut && !memcmp(hd0.lut, lutBefore, sizeof(lutBefore)) &&
          hd1.cursor && !memcmp(hd1.cursor, cur, 32 * 4) && coreVal(mark, HEAD_RASTER_SIZE(0)) == (2200 | 1125 << 16),
          "wake after a power loss: the card found not POSTed and POSTed again by gm200 devinit (the VBIOS's DEVINIT on "
          "the PMU: %d run), secure boot again, VRAM lost (canary); the consoles cleared and relit at their modes, LUT and "
          "cursor uploaded again into fresh VRAM; %d firmware files read [%s]", fs->devinit_runs - dv0, nreq, rep);
    uint64_t pteV2 = pteOf(a.c, 0x10000000), pteG2 = pteOf(b.c, 0x20000000);
    IOReturn ea2 = clientExec(r, &a, false, nullptr), eb2 = clientExec(r, &b, true, nullptr);
    agpu_channel_alloc ca = {};
    uint32_t len = sizeof(ca);
    ca.tt_ctxdma_handle = AGPU_ENGINE_RUNLIST_CE;
    IOReturn ca2 = call(a.c, AGPU_CHANNEL_ALLOC, {}, &ca, sizeof(ca), nullptr, 0, &ca, &len);
    CHECK(a.c->isLost() && !b.c->isLost() && r->seq.state().lostConns == 1 && r->seq.state().lostChans == 1 &&
          ea2 == kIOReturnNoDevice && ca2 == kIOReturnNoDevice && !eb2 && pteV2 == pteV && pteG2 == pteG,
          "AnathemaGPU 1.1 after a power loss: the connection holding a VRAM BO is lost (its channel killed, EXEC and "
          "CHANNEL_ALLOC kIOReturnNoDevice: VK_ERROR_DEVICE_LOST for it alone), the system-memory-only connection runs on "
          "(EXEC completes); page tables survived in both (instance memory restored)");

    // ---- 3. work still out when the sleep starts ----
    uint64_t pt = 0;
    IOReturn eo = clientExec(r, &b, false, &pt);    // the GPU never runs it
    r->drainNs = 50000000ull;
    cycle(r, false);
    uint64_t sv = syncValue(b.c, b.sync);
    agpu_sync_point sp = { b.sync, 0, pt };
    IOReturn sw = syncWait(b.c, &sp, 1, 0, 0, nullptr);
    IOReturn e3 = clientExec(r, &b, false, nullptr);
    r->seq.report(rep, sizeof(rep), false);
    CHECK(!eo && r->sleepRep.chans == 1 && r->sleepRep.killed == 1 && r->sleepRep.drainNs >= 50000000ull &&
          r->sleepRep.drainNs < 1000000000ull && e3 == kIOReturnNoDevice && !b.c->isLost() && r->seq.state().awake,
          "work out at the sleep: the channel got the 50 ms drain (%llu ms), was killed and is lost: EXEC on it "
          "kIOReturnNoDevice, its sync point resolved for waiters (value %llu, wait %#x); the connection itself is not "
          "lost [%s]", (unsigned long long)(r->sleepRep.drainNs / 1000000), (unsigned long long)sv, sw, rep);
    r->drainNs = 300000000ull;
    // the connection can make a new channel and run on it
    Client b2 = b;
    memset(&ca, 0, sizeof(ca));
    ca.fb_ctxdma_handle = ~0u;
    ca.tt_ctxdma_handle = AGPU_ENGINE_RUNLIST_CE;
    ca.nr_subchan = 1;
    ca.subchan[0].handle = 4;
    ca.subchan[0].grclass = 0xb0b5;
    len = sizeof(ca);
    IOReturn nc = call(b.c, AGPU_CHANNEL_ALLOC, {}, &ca, sizeof(ca), nullptr, 0, &ca, &len);
    b2.chan = (uint32_t)ca.channel;
    b2.nv = b.c->nvChan(b2.chan);
    pthread_mutex_lock(&r->pm);
    r->chans[r->nchans++] = b2.nv;
    pthread_mutex_unlock(&r->pm);
    b2.point = syncValue(b.c, b.sync);
    IOReturn e4 = nc ? nc : clientExec(r, &b2, true, nullptr);
    CHECK(!nc && !e4, "and a new channel of the same connection takes EXECs that complete (%#x, %#x)", nc, e4);

    // ---- 4. calls during the sleep wait for the wake; a bounded wait gives up ----
    r->seq.sleep(true);
    struct Caller { AGPUConn *c; IOReturn rc; uint64_t ms; volatile bool done; } cl = { b.c, -1, 0, false };
    pthread_t th;
    uint64_t t0 = nowMs();
    pthread_create(&th, nullptr, [](void *x) -> void * {
        Caller *c = (Caller *)x;
        agpu_bo_new o = {};
        uint64_t t = nowMs();
        c->rc = boNew(c->c, AGPU_BO_DOMAIN_GART, 0x1000, 0, &o);
        c->ms = nowMs() - t;
        c->done = true;
        return nullptr; }, &cl);
    usleep(80000);
    bool waited = !cl.done;
    agpu_set_gate_wait(30000000ull);
    agpu_bo_new o2 = {};
    uint64_t t1 = nowMs();
    IOReturn bounded = boNew(b.c, AGPU_BO_DOMAIN_GART, 0x1000, 0, &o2);
    uint64_t dt = nowMs() - t1;
    agpu_set_gate_wait(0);
    uint64_t v0 = ~0ull;
    IOReturn sq = getparam(b.c, AGPU_PARAM_ABI_VERSION, &v0);
    fake_gpu_power_cycle(r->g, 0);
    r->seq.wake();
    pthread_join(th, nullptr);
    CHECK(waited && cl.done && !cl.rc && cl.ms >= 70 && bounded == kIOReturnNotReady && dt >= 25 && dt < 1000 && !sq &&
          v0 == AGPU_ABI_VERSION,
          "a BO_NEW during the sleep waits at the gate and completes after the wake (%llu ms of %llu); with the wait "
          "bounded to 30 ms it gives up with kIOReturnNotReady after %llu ms, nothing done; GETPARAM(ABI_VERSION) never "
          "waits", (unsigned long long)cl.ms, (unsigned long long)(nowMs() - t0), (unsigned long long)dt);

    // ---- 5. a flip in flight ----
    int rel0 = r->h[0].released;
    fake_disp_stall(1, 1);                          // head 0's base channel: the flip never latches
    r->playOn = true;
    uint64_t s5 = thShow(&r->h[0], 4, nullptr);
    for (int i = 0; i < 200 && !r->h[0].frames; i++) usleep(1000);
    usleep(20000);
    r->playOn = false;
    thLock(&r->h[0]);
    bool inFlight = r->h[0].ps.flipBusy();
    thUnlock(&r->h[0]);
    t0 = nowMs();
    r->seq.sleep(true);
    uint64_t sleepMs = nowMs() - t0;
    fake_disp_stall(1, 0);
    thLock(&r->h[0]);
    uint32_t used = r->h[0].ps.used();
    bool flipHeld = r->h[0].ps.flipBusy();
    thUnlock(&r->h[0]);
    CHECK(inFlight && r->h[0].rec.hadFlip && !r->h[0].rec.flipSettled && r->h[0].doneSeq >= s5 &&
          r->h[0].released > rel0 && !flipHeld && used == 1 && sleepMs < 5000,
          "a flip in flight at the sleep: given up after 50 ms, the frame counted done and its IOSurface released, the "
          "pipe surfaces freed, only the console surface kept (%u in use); the head turned off even with its base "
          "channel stuck (anv_disp_off %d), the sleep took %llu ms", used, r->h[0].rec.offResult,
          (unsigned long long)sleepMs);
    fake_gpu_power_cycle(r->g, 0);
    r->seq.wake();
    CHECK(r->seq.state().headsBack == 2 && r->h[0].lit, "and both heads come back after it");

    // ---- 6. a frame waiting for its content ----
    TFence *fe = new TFence{ false };
    int y0 = r->h[1].yields, rel1 = r->h[1].released;
    uint64_t s6 = thShow(&r->h[1], 5, fe);
    usleep(30000);                                  // the worker waits in the content wait
    r->seq.sleep(true);
    printf("#   content wait: frame %llu, yields %d, done %llu, released %d -> %d, work %s\n", (unsigned long long)s6,
           r->h[1].yields - y0, (unsigned long long)r->h[1].doneSeq, rel1, r->h[1].released, r->h[1].ps.work() ? "yes" : "no");
    CHECK(r->h[1].yields > y0 && r->h[1].doneSeq >= s6 && r->h[1].released > rel1 && !r->h[1].ps.work(),
          "a frame waiting for its GPU writes when the sleep starts: the content wait yields to the sleep job (%d), the "
          "frame is dropped as done and its fence snapshot and IOSurface released", r->h[1].yields - y0);
    fake_gpu_power_cycle(r->g, 0);
    r->seq.wake();

    // ---- 7. a mode set queued just before the sleep ----
    r->h[1].next = kMode768;
    struct MS { Rig *r; int rc; } ms = { r, -99 };
    pthread_create(&th, nullptr, [](void *x) -> void * {
        MS *m = (MS *)x;
        m->rc = m->r->q.call(kJModeset, 1, 0, 10000);
        return nullptr; }, &ms);
    usleep(5000);                                   // the mode set runs (30 ms) when the sleep job is queued
    fake_disp_methods(0, &mark);
    r->seq.sleep(true);
    pthread_join(th, nullptr);
    bool recNew = r->h[1].rec.lit && r->h[1].rec.mode.h_active == 1024;
    fake_gpu_power_cycle(r->g, 1);
    r->seq.wake();
    CHECK(!ms.rc && recNew && r->h[1].lit && r->h[1].mode.h_active == 1024 && coreVal(mark, HEAD_RASTER_SIZE(1)) == (1344 | 806 << 16),
          "a mode set to 1024x768 running when the sleep starts: the sleep job waits behind it on the worker, records "
          "the new mode, and the wake (after a power loss) relights head 1 at 1024x768 (raster 1344x806)");

    // ---- 8. a wake that fails ----
    r->seq.sleep(true);
    fake_gpu_power_cycle(r->g, 1);
    fake_falcon_fail_devinit(1);
    int wf = r->seq.wake();
    fake_falcon_fail_devinit(0);
    anv_device_info(r->dev, &in);
    r->seq.report(rep, sizeof(rep), true);
    agpu_bo_new o3 = {};
    IOReturn nb = boNew(b.c, AGPU_BO_DOMAIN_GART, 0x1000, 0, &o3);
    IOReturn ex = clientExec(r, &b2, false, nullptr);
    uint64_t abi = 0;
    IOReturn gp = getparam(b.c, AGPU_PARAM_ABI_VERSION, &abi);
    IOReturn nc2 = AGPUConn::create(r->dev, nullptr, &nc) ? kIOReturnSuccess : nc;
    CHECK(wf < 0 && !in.inited && in.suspended && !r->seq.state().awake && r->seq.state().ran[kPwDark] &&
          !r->seq.state().ran[kPwRelight] && !r->h[0].lit && !r->h[1].lit && r->h[0].connects && r->h[1].connects &&
          a.c->isLost() && b.c->isLost() && nb == kIOReturnNoDevice && ex == kIOReturnNoDevice && !gp &&
          nc2 == kIOReturnNotReady && strstr(rep, "why: nvkm did not come back"),
          "a wake whose POST does not finish: the device stays down (init %d), the heads go offline with their connect "
          "interrupts (the display stays dark), every connection is lost (BO_NEW and EXEC kIOReturnNoDevice; GETPARAM "
          "still answers), a new connection is not ready; the report says why [%s]", in.init_error, rep);
    // shutting down after it: connections closed, the display's surfaces and nvkm freed, every DMA byte back
    a.c->destroy();
    b.c->destroy();
    r->playStop = true;
    pthread_join(r->player, nullptr);
    r->q.stop(5000000000ull);
    for (auto &t : r->h) {
        anv_surface f[kPsMaxSurf];
        PsOut o;
        uint32_t n = t.ps.shutdown(f, kPsMaxSurf, false, o);
        t.ps.finish(o);
        for (uint32_t i = 0; i < n; i++) anv_disp_surface_free(r->dev, &f[i]);
    }
    if (r->fc) r->fc->destroy();
    r->q.free();
    anv_device_fini(r->dev, 0);
    anv_device_destroy(&r->dev);
    mk_dma_free(r->frameMem);
    fake_gpu_free(r->g);
    host_log_quiet(0);
    CHECK(!r->dev && host_dma_bytes == dma0, "after a failed wake the driver still stops cleanly: connections closed, "
          "nvkm destroyed, every DMA byte given back (%lld held)", (long long)(host_dma_bytes - dma0));
    delete r;
}
