// test_pipestate.cpp: pipestate.cpp under every order of events a head sees, against models of what else uses its
// surfaces: the display engine (what it scans out, a flip queued in it that may latch late), the accelerator family
// (its framebuffer resource from DidChange to its WillChange handler, plus a VRAM-range mapping), the kernel console,
// and the IOSurfaces of the frames (reference counts). The glue below does what fb.cpp does with PipeState (light,
// goOffline, the announce timer, opAnnounceMode, showFrame, presentRun, flipCheck), with nvkm and IOKit replaced by
// the models. Every free is checked against every model; after every step nothing a model uses may be freed; at the
// end nothing may be left but what the screen shows, and after shutdown nothing at all.
//
// Scripted cases: two hot-plug mode changes inside the announce delay (the race this fixes), a mode change with a flip
// in flight and with a frame waiting for its content, announce coalescing and retries while the framebuffer has no
// work loop, IOFramebuffer's own mode set in both notification orders, a full surface table, the console keeping a
// surface. Then random and adversarial sequences (many seeds).
// SPDX-License-Identifier: MIT
#include <stdlib.h>
#include <string.h>
#include <map>
#include <set>
#include <vector>
#include "pipestate.h"
#include "pipe_test.h"

namespace {

struct FakeFence { uint64_t readyAt; };

struct World;
static World *gW;

struct World {
    PipeState ps;
    uint64_t now = 1000000000ull;               // ns, the models' clock
    // VRAM surfaces
    std::map<uint64_t, bool> live;              // vram -> allocated
    uint64_t nextVram = 0x100000;
    int allocs = 0, frees = 0;
    bool allocFails = false;
    // display engine
    bool lit = false;
    uint64_t scan = 0;                          // what it scans out (0: nothing)
    bool engPending = false;
    uint64_t engTarget = 0, engNv = 0, nvNext = 0;
    std::set<uint64_t> latched;
    bool modesetFails = false, restoreFails = false;
    // the family
    uint64_t famRes = 0;                        // its framebuffer resource's memory
    std::set<uint64_t> famMaps;                 // VRAM-range mappings
    bool notifier = true;                       // our handler is registered
    bool oursFirst = false;                     // our handler runs before the family's
    bool workLoop = true;                       // the framebuffer was opened
    bool delivering = false;
    int deliveries = 0, overlaps = 0;
    // the kernel console
    uint64_t console = 0;
    // frames
    std::map<uintptr_t, int> objRefs;
    uintptr_t nextObj = 1;
    int fencesLive = 0;
    uint32_t lost = 0;
    // the announce timer
    bool timerArmed = false;
    uint64_t timerAt = 0;
    // the worker's flip-wait time limit (kFlipWaitMs in fb.cpp) is modelled as "not settled now"
    unsigned rng = 1;

    unsigned rnd(unsigned n) { rng = rng * 1103515245u + 12345u; return (rng >> 8) % n; }

    static void frameRelease(void *, PsFrame *fr)
    {
        uintptr_t id = (uintptr_t)fr->f.surface;
        if (id) {
            CHECK(gW->objRefs[id] > 0, "IOSurface %lu released more often than retained", (unsigned long)id);
            gW->objRefs[id]--;
        }
        if (fr->fence) { delete (FakeFence *)fr->fence; gW->fencesLive--; }
    }
    static bool consoleOn(void *, const anv_surface *s) { return gW->console && gW->console == s->vram; }

    World(unsigned seed)
    {
        gW = this;
        rng = seed;
        PsOps o = { this, frameRelease, consoleOn };
        ps.init(o);
    }

    // ---- what nvkm would do ----
    bool allocSurf(anv_surface *s)
    {
        if (allocFails) return false;
        *s = anv_surface();
        s->width = 1920; s->height = 1080; s->pitch = 7680; s->size = 7680ull * 1080;
        s->vram = nextVram;
        nextVram += 0x1000000;
        live[s->vram] = true;
        allocs++;
        return true;
    }
    void freeSurf(const anv_surface &s)
    {
        CHECK(live.count(s.vram) && live[s.vram], "free of a surface not allocated (0x%llx)", (unsigned long long)s.vram);
        CHECK(s.vram != scan, "freed 0x%llx while the display engine scans it out", (unsigned long long)s.vram);
        CHECK(!(engPending && engTarget == s.vram), "freed 0x%llx with a flip to it queued", (unsigned long long)s.vram);
        CHECK(s.vram != famRes, "freed 0x%llx while the family's framebuffer resource is on it", (unsigned long long)s.vram);
        CHECK(!famMaps.count(s.vram), "freed 0x%llx while the family maps it", (unsigned long long)s.vram);
        CHECK(s.vram != console, "freed 0x%llx while the console draws on it", (unsigned long long)s.vram);
        live[s.vram] = false;
        frees++;
    }
    void checkLive(const char *where)
    {
        auto ok = [&](uint64_t v) { return !v || (live.count(v) && live[v]); };
        CHECK(ok(scan), "%s: the engine scans freed 0x%llx", where, (unsigned long long)scan);
        CHECK(!engPending || ok(engTarget), "%s: a queued flip to freed 0x%llx", where, (unsigned long long)engTarget);
        CHECK(ok(famRes), "%s: the family's resource on freed 0x%llx", where, (unsigned long long)famRes);
        for (uint64_t v : famMaps) CHECK(ok(v), "%s: the family maps freed 0x%llx", where, (unsigned long long)v);
        CHECK(ok(console), "%s: the console draws on freed 0x%llx", where, (unsigned long long)console);
        CHECK(!lost, "%s: %u frame references lost", where, lost);
        CHECK(overlaps == 0, "%s: announces overlapped", where);
    }
    uint64_t engFlip(uint64_t vram) { engPending = true; engTarget = vram; engNv = ++nvNext; return engNv; }
    void engLatch()
    {
        if (!engPending) return;
        scan = engTarget;
        latched.insert(engNv);
        engPending = false;
    }

    // ---- fb.cpp's glue ----
    void finish(PsOut &o, bool onWorker = true)
    {
        lost += o.lost;
        ps.finish(o);
        if (o.announce) armTimer(kPsAnnounceDelayUs);
        if (o.reap && onWorker) reap();
        o = PsOut();
    }
    void reap()
    {
        anv_surface f[kPsMaxSurf];
        uint32_t n = ps.reap(f, kPsMaxSurf);
        for (uint32_t i = 0; i < n; i++) freeSurf(f[i]);
    }
    void armTimer(uint64_t us) { timerArmed = true; timerAt = now + us * 1000; }

    // light(): a new surface, the mode set, the old one back on failure if restore
    int light(bool restore)
    {
        anv_surface ns;
        int oldSlot = ps.currentSlot();
        anv_surface old = ps.current() ? *ps.current() : anv_surface();
        bool wasLit = lit && restore && oldSlot >= 0;
        if (!allocSurf(&ns)) return -12;
        int slot = ps.consoleAdd(ns);
        if (slot < 0) { live[ns.vram] = false; frees++; return -16; }
        bool ok = !modesetFails;
        if (ok) scan = ns.vram; else scan = 0;
        engPending = false;             // the mode set waits for the update, which settles a queued flip
        PsOut o;
        ps.reset(o);
        if (!ok) ps.consoleFailed(slot);
        if (!ok) {
            bool back = wasLit && !restoreFails;
            if (back) { scan = old.vram; ps.scanoutIs(oldSlot, o); } else ps.headOff(o);
            lit = back;
            finish(o);
            return -5;
        }
        ps.consoleLit(slot, o);
        lit = true;
        finish(o);
        return 0;
    }
    void goOffline()
    {
        scan = 0;
        engPending = false;
        PsOut o;
        ps.reset(o);
        ps.headOff(o);
        lit = false;
        finish(o);
    }
    // the hot-plug worker job: a display change lit without IOFramebuffer (announce armed by pipestate if needed)
    void hotplugChange()
    {
        int r = light(false);
        if (r && r != -16) goOffline();
    }

    // getApertureRange / getVRAMRange / scanoutMemory
    uint64_t handOut()
    {
        if (!lit) return 0;
        const anv_surface *c = ps.handOut();
        return c ? c->vram : 0;
    }
    // the family's notification handler (spec 09 section 3)
    void familyWill()
    {
        if (famRes) {
            famRes = 0;
            // AnathemaGA's destroyFramebufferResource calls release
            PsOut o;
            ps.release(o);
            finish(o, false);
        }
        famMaps.clear();
    }
    void familyDid()
    {
        famRes = handOut();
        if (rnd(2)) if (uint64_t v = handOut()) famMaps.insert(v);
    }
    void oursWill() { ps.willChange(); }
    void oursDid() { PsOut o; ps.didChange(o); finish(o, false); }
    // deliverFramebufferNotification(WillChange) and (DidChange): every handler, in IOFramebuffer's order
    void deliverWill()
    {
        if (!notifier) { familyWill(); return; }
        if (oursFirst) { oursWill(); familyWill(); } else { familyWill(); oursWill(); }
    }
    void deliverDid()
    {
        if (!notifier) { familyDid(); return; }
        if (oursFirst) { oursDid(); familyDid(); } else { familyDid(); oursDid(); }
    }
    // deliverAnnounce(): Will + Did on the work loop
    bool deliverAnnounce()
    {
        if (!workLoop) return false;
        if (delivering) overlaps++;
        delivering = true;
        deliveries++;
        if (!notifier) ps.willChange();
        deliverWill();
        deliverDid();
        if (!notifier) { PsOut o; ps.didChange(o); finish(o, false); }
        delivering = false;
        return true;
    }
    void announceLater()
    {
        if (!ps.announceBegin()) return;
        bool ok = deliverAnnounce();
        uint64_t again = ps.announceEnd(ok);
        if (again) armTimer(again);
    }
    void timerTick()
    {
        if (timerArmed && now >= timerAt) { timerArmed = false; announceLater(); }
    }
    // opAnnounceMode (AnathemaGA, a pipe made after the last mode set)
    void gaAnnounce()
    {
        PsOut o;
        ps.requestAnnounce(true, o);
        bool go = ps.announceBegin();
        finish(o, false);
        if (!go) return;
        bool ok = deliverAnnounce();
        uint64_t again = ps.announceEnd(ok);
        if (again) armTimer(again);
    }
    // IOFramebuffer's own mode set: WillChange, setDisplayMode (the worker lights), DidChange
    void fbSetMode()
    {
        if (!lit) return;
        deliverWill();
        light(true);
        deliverDid();
    }

    // ---- system sleep (dispsleep.cpp's per-head steps; IOFramebuffer's WillSleep(false)/DidWake(false)) ----
    bool asleep = false;
    void gpuSleep()
    {
        if (asleep) return;
        PsOut o;
        ps.sleep(o);
        scan = 0;                       // the head is turned off: nothing scanned out, no flip can latch any more
        engPending = false;
        asleep = true;
        finish(o);
    }
    void gpuWake(bool ok)
    {
        if (!asleep) return;
        asleep = false;
        if (!lit) return;
        if (ok && ps.current()) {
            scan = ps.current()->vram;
            PsOut o;
            ps.wake(o);
            finish(o);
        } else {
            goOffline();
        }
    }
    // IOFramebuffer pairs them (the family counts WillSleep(false) as a mode change in progress until DidWake(false))
    bool willSleepOpen = false;
    void fbWillSleep() { if (!willSleepOpen) { willSleepOpen = true; deliverWill(); } }
    void fbDidWake() { if (willSleepOpen) { willSleepOpen = false; deliverDid(); } }

    // showFrame
    void show(bool withFence, uint64_t readyIn)
    {
        if (lit && asleep) {            // fb.cpp: swallowed, done at once, nothing kept
            PsOut o;
            uint64_t seq = ps.swallow(o);
            finish(o, false);
            CHECK(ps.frameDone(seq, now, nullptr), "a swallowed frame is done at once");
            return;
        }
        bool can = lit && !asleep && ps.current() && !ps.noBuffers();
        if (!can) { ps.declined(); return; }
        PsFrame fr = PsFrame();
        uintptr_t id = nextObj++;
        objRefs[id] = 1;                    // the retain show takes
        fr.f.surface = (OSObject *)id;
        fr.f.sid = (uint32_t)id;
        if (withFence) { fr.fence = new FakeFence{ now + readyIn }; fencesLive++; }
        PsOut o;
        ps.show(fr, now, o);
        finish(o, false);
    }
    bool frameDoneAsk(uint64_t seq) { return ps.frameDone(seq, now, nullptr); }

    // flipCheck
    void flipCheck()
    {
        if (!ps.flipBusy()) return;
        uint64_t nv = ps.flipNv();
        bool givenUp = false;
        if (!latched.count(nv)) {
            if (now - ps.flipAt() < kPsFrameGiveUpNs) return;
            givenUp = true;
        }
        PsOut o;
        ps.flipLanded(givenUp, o);
        finish(o);
    }
    void dropWork() { PsOut o; ps.workDrop(o); finish(o); }
    bool pipeBuffers()
    {
        for (int i = 0; i < 2; i++) {
            if (ps.pipeSlot(i) >= 0) continue;
            anv_surface b;
            if (!allocSurf(&b)) return false;
            if (!ps.pipeAdd(i, b)) { live[b.vram] = false; frees++; return false; }
        }
        return true;
    }
    // presentRun, one call
    void presentRun()
    {
        PsOut o;
        if (asleep) return;             // the worker is parked
        PipeState::Next next = ps.next(o);
        bool canShow = lit && ps.current();
        PsFrame fr = ps.work() ? *ps.work() : PsFrame();
        finish(o);
        if (next == PipeState::kIdle) return;
        if (next == PipeState::kBack) {
            flipCheck();
            if (ps.flipBusy() && ps.flipStale()) { PsOut q; ps.flipLanded(true, q); finish(q); }
            if (ps.flipBusy()) { if (!ps.pendingFrame()) ps.backAgain(); return; }
            if (ps.shown() < 0 || !canShow) return;
            uint64_t nv = engFlip(ps.current()->vram);
            ps.flipSent(-1, nv, now, false, o);
            finish(o);
            return;
        }
        if (!canShow) { dropWork(); return; }
        if (fr.fence) {
            FakeFence *f = (FakeFence *)fr.fence;
            if (now < f->readyAt && now < fr.at + 50000000ull) return;      // waits (comes back later)
        }
        flipCheck();
        if (ps.flipBusy() && ps.flipStale()) { PsOut q; ps.flipLanded(true, q); finish(q); }
        if (ps.flipBusy()) { dropWork(); return; }
        if (!pipeBuffers()) { ps.setNoBuffers(); dropWork(); return; }
        int t = ps.flipTarget();
        CHECK(t >= 0, "no flip target with both pipe surfaces");
        if (t < 0) { dropWork(); return; }
        const anv_surface &dst = ps.slot(t).s;
        // the copy writes dst
        CHECK(live.count(dst.vram) && live[dst.vram], "copy into freed 0x%llx", (unsigned long long)dst.vram);
        uint64_t nv = engFlip(dst.vram);
        ps.flipSent(t, nv, now, true, o);
        finish(o);
    }

    // ---- the end ----
    void quiesce()
    {
        gpuWake(true);
        fbDidWake();
        workLoop = true;
        allocFails = modesetFails = false;
        for (int i = 0; i < 100; i++) {
            now += 100000000ull;
            timerTick();
            engLatch();
            flipCheck();
            presentRun();
            reap();
            if (!ps.announcePending() && !ps.flipBusy() && !ps.work() && !ps.pendingFrame()) break;
        }
        CHECK(!ps.announcePending(), "an announce still pending after quiescing");
        CHECK(!ps.flipBusy(), "a flip still in flight after quiescing");
    }
    void shutdownAll()
    {
        anv_surface f[kPsMaxSurf];
        PsOut o;
        // the engine stops and the family goes with the driver
        scan = 0; engPending = false; famRes = 0; famMaps.clear(); console = 0;
        uint32_t n = ps.shutdown(f, kPsMaxSurf, false, o);
        finish(o, false);
        for (uint32_t i = 0; i < n; i++) freeSurf(f[i]);
        CHECK(ps.used() == 0, "%u surfaces left after shutdown", ps.used());
        CHECK(allocs == frees, "%d allocated, %d freed", allocs, frees);
        for (auto &r : objRefs) CHECK(r.second == 0, "IOSurface %lu: %d references left", (unsigned long)r.first, r.second);
        CHECK(fencesLive == 0, "%d fence snapshots left", fencesLive);
    }
    // after quiescing, what may be left: Current, Prev, the two pipe surfaces, one the console keeps, and pipe surfaces
    // a given-up or stale flip left as possibly shown
    void checkSettled()
    {
        int extra = 0;
        for (int i = 0; i < kPsMaxSurf; i++) {
            const PsSurf &s = ps.slot(i);
            if (!s.used) continue;
            CHECK(s.holds || consoleOn(nullptr, &s.s), "slot %d held by nothing after reap", i);
            if (s.holds & (kPsCurrent | kPsPrev | kPsPipeSet)) continue;
            extra++;
            CHECK(!(s.holds & kPsFamily) || s.s.vram == famRes || famMaps.count(s.s.vram),
                  "slot %d: the family let go but it is still held for it (0x%x)", i, s.holds);
        }
        CHECK(extra <= 3, "%d surfaces held beyond Current/Prev/pipe after quiescing", extra);
        if (extra > 3)
            for (int i = 0; i < kPsMaxSurf; i++)
                if (ps.slot(i).used)
                    fprintf(stderr, "    slot %d kind %u holds 0x%x vram 0x%llx%s\n", i, ps.slot(i).kind, ps.slot(i).holds,
                            (unsigned long long)ps.slot(i).s.vram, ps.slot(i).s.vram == famRes ? " (family resource)" : "");
    }
};

// ---- scripted cases ----------------------------------------------------------------------------------------------------

// The race: hot-plug lights B, then C, both within the 100 ms before the announce. The family's resource is still on A.
static void testTwoHotplugsInsideAnnounceDelay(bool notifier, bool oursFirst)
{
    World w(7);
    w.notifier = notifier;
    w.oursFirst = oursFirst;
    CHECK(w.light(true) == 0, "first light");
    // WindowServer opens: IOFramebuffer's mode set delivers the pair; the family builds its resource on A
    w.deliverWill();
    w.deliverDid();
    uint64_t a = w.famRes;
    CHECK(a && a == w.scan, "the family is on the current surface");
    w.hotplugChange();                  // A -> B
    w.now += 30000000ull;
    w.hotplugChange();                  // B -> C, 30 ms later: the announce has not run
    w.checkLive("two hot-plugs");
    CHECK(w.live[a], "A is still allocated while the family holds it");
    CHECK(w.ps.announcePending(), "an announce is pending");
    w.now += 80000000ull;
    w.timerTick();                      // the announce: WillChange (family lets A go), DidChange (family takes C)
    w.reap();
    CHECK(w.deliveries == 1, "one announce for two changes (%d)", w.deliveries);
    CHECK(w.famRes == w.scan, "the family is on the surface shown now");
    CHECK(!w.live[a], "A was freed once the family let it go");
    w.checkLive("after the announce");
    w.quiesce();
    w.checkSettled();
    w.shutdownAll();
}

// A mode change while a flip to a pipe surface is in flight and the engine latches it only afterwards.
static void testModeChangeDuringFlip()
{
    World w(11);
    w.light(true);
    w.deliverWill();
    w.deliverDid();
    w.show(false, 0);
    w.presentRun();                     // copied into pipe surface 0, flip queued in the engine
    CHECK(w.ps.flipBusy(), "a flip in flight");
    uint64_t target = w.engTarget;
    w.fbSetMode();                      // mode change; the flip is still queued
    w.reap();
    CHECK(w.live[target], "the flip's surface is kept while the flip is in flight");
    w.now += 100000000ull;
    w.flipCheck();
    w.reap();
    CHECK(w.live[target], "still kept 100 ms later: the flip is neither done nor given up");
    w.now += 450000000ull;
    w.flipCheck();                      // given up
    w.reap();
    w.checkLive("after the stale flip was given up");
    CHECK(!w.live[target], "freed once the stale flip was given up");
    // a flip given up without a mode set: its surface stays until a later flip latched
    w.show(false, 0);
    w.presentRun();
    uint64_t t1 = w.engTarget;
    w.now += 600000000ull;
    w.flipCheck();
    w.show(false, 0);
    w.presentRun();                     // into the other pipe surface
    w.reap();
    CHECK(w.live[t1], "a given-up flip's surface is kept (it may still latch)");
    w.engLatch();
    w.flipCheck();
    w.reap();
    w.checkLive("after a later flip latched");
    w.quiesce();
    w.checkSettled();
    w.shutdownAll();
}

// A frame waits for its content; a mode change comes meanwhile; then a newer frame replaces another waiting one.
static void testModeChangeDuringContentWait()
{
    World w(13);
    w.light(true);
    w.deliverWill();
    w.deliverDid();
    w.show(true, 20000000ull);          // ready in 20 ms
    w.presentRun();
    CHECK(w.ps.work() && !w.ps.flipBusy(), "waiting for the content, no flip yet");
    w.hotplugChange();                  // the frame is dropped by the reset (done, released)
    CHECK(!w.ps.work(), "the reset took the waiting frame");
    CHECK(w.frameDoneAsk(1), "frame 1 counts as done");
    w.show(true, 40000000ull);
    w.presentRun();
    w.show(false, 0);                   // a newer frame while the first waits
    w.presentRun();                     // the newer one goes out
    CHECK(w.ps.flipBusy(), "the newer frame was flipped");
    w.now += 10000000ull;
    w.timerTick();
    w.quiesce();
    w.checkSettled();
    w.shutdownAll();
}

// Content readiness through the model: not ready -> no flip; ready later -> flip after; never -> flip at the budget.
static void testContentGate()
{
    World w(17);
    w.light(true);
    w.show(true, 30000000ull);
    for (int i = 0; i < 5; i++) { w.now += 5000000ull; w.presentRun(); }
    CHECK(!w.ps.flipBusy(), "not flipped before the content is ready (25 ms of 30)");
    w.now += 6000000ull;
    w.presentRun();
    CHECK(w.ps.flipBusy(), "flipped once ready");
    w.engLatch(); w.flipCheck();
    w.show(true, 10000000000ull);       // never in time
    uint64_t t0 = w.now;
    while (!w.ps.flipBusy() && w.now - t0 < 200000000ull) { w.now += 1000000ull; w.presentRun(); }
    CHECK(w.ps.flipBusy() && w.now - t0 >= 50000000ull && w.now - t0 <= 52000000ull,
          "given up at the 50 ms budget (%llu ms)", (unsigned long long)((w.now - t0) / 1000000));
    w.quiesce();
    w.shutdownAll();
}

// Announces: coalesced while one is armed, run again when asked while one is delivered, retried while the framebuffer
// has no work loop, never two at once.
static void testAnnounceStateMachine()
{
    World w(19);
    w.light(true);
    w.deliverWill(); w.deliverDid();
    uint64_t a = w.famRes;
    w.workLoop = false;
    w.hotplugChange();
    w.hotplugChange();
    w.hotplugChange();
    for (int i = 0; i < 20; i++) { w.now += 300000000ull; w.timerTick(); }
    CHECK(w.deliveries == 0, "nothing delivered without a work loop");
    CHECK(w.ps.announcePending(), "still pending (never dropped)");
    CHECK(w.live[a], "the surface the family holds is kept (never handed out ones go: %u in use)", w.ps.used());
    w.checkLive("no work loop");
    w.workLoop = true;
    for (int i = 0; i < 10 && w.ps.announcePending(); i++) { w.now += 2100000000ull; w.timerTick(); }
    CHECK(w.deliveries == 1, "one announce once possible (%d)", w.deliveries);
    w.reap();
    w.checkLive("after");
    // a request while one is being delivered: delivered once more after it
    PsOut o;
    w.ps.requestAnnounce(true, o);
    w.finish(o, false);
    CHECK(w.ps.announceBegin(), "begin");
    w.ps.requestAnnounce(false, o);
    w.ps.requestAnnounce(true, o);
    CHECK(!o.announce, "no second timer while one runs");
    CHECK(!w.ps.announceBegin(), "no second delivery while one runs");
    uint64_t again = w.ps.announceEnd(true);
    CHECK(again == kPsAnnounceDelayUs, "runs again after (%llu)", (unsigned long long)again);
    CHECK(w.ps.announceBegin(), "the second one");
    CHECK(w.ps.announceEnd(true) == 0, "and then nothing more");
    w.quiesce();
    w.checkSettled();
    w.shutdownAll();
}

// IOFramebuffer's own WillChange makes a pending hot-plug announce unnecessary; a pair delivered while the worker
// lights inside it does not lose the surface handed out during the DidChange.
static void testForeignWillChange()
{
    for (int order = 0; order < 2; order++) {
        World w(23 + order);
        w.oursFirst = order;
        w.light(true);
        w.deliverWill(); w.deliverDid();
        w.hotplugChange();
        CHECK(w.ps.announcePending(), "armed");
        w.fbSetMode();                  // IOFramebuffer's pair covers it
        w.now += 200000000ull;
        w.timerTick();
        CHECK(w.deliveries == 0, "the armed announce found nothing left to do (%d)", w.deliveries);
        // the interleaving: a DidChange hands B out, then the worker lights C before our handler saw the DidChange
        w.deliverWill();
        w.oursWill();                   // (nested, as a second level)
        w.light(true);
        w.familyDid();                  // the family takes what is current
        w.light(true);                  // lit again inside the window
        w.oursDid();
        w.deliverDid();
        w.reap();
        w.checkLive("interleaved");
        w.quiesce();
        w.checkLive("quiesced");
        CHECK(w.famRes == w.scan || !w.famRes, "the family ends on the surface shown");
        w.shutdownAll();
    }
}

// The table full of surfaces the family holds: a mode set is refused, nothing is freed under a holder.
static void testTableFull()
{
    World w(29);
    w.light(true);
    w.deliverWill(); w.deliverDid();
    w.workLoop = false;
    int refused = 0;
    for (int i = 0; i < 40; i++) {
        w.handOut();
        w.famMaps.insert(w.ps.current() ? w.ps.current()->vram : 0);
        if (w.light(false) == -16) refused++;
        w.checkLive("filling");
    }
    CHECK(refused > 0, "mode sets refused when every slot is held (%d)", refused);
    w.workLoop = true;
    w.quiesce();
    w.checkLive("drained");
    CHECK(w.ps.used() <= 4, "drained after the announce (%u)", w.ps.used());
    w.shutdownAll();
}

// The kernel console draws on a surface: kept after every other holder let go, freed when the console moved.
static void testConsoleKeeps()
{
    World w(31);
    w.light(true);
    w.console = w.scan;
    uint64_t c = w.console;
    w.light(true);
    w.light(true);
    w.reap();
    CHECK(w.live[c], "the console's surface is kept");
    w.console = w.scan;
    w.reap();
    CHECK(!w.live[c], "freed once the console moved");
    w.quiesce();
    w.shutdownAll();
}

// System sleep with frames in every state: one on screen, a flip in flight, one waiting for its content; IOFramebuffer's
// WillSleep(false) before or after the GPU's suspend, DidWake(false) before or after its resume, and a failed wake.
static void testSleepWake()
{
    for (int order = 0; order < 8; order++) {
        World w(41 + order);
        w.oursFirst = order & 1;
        bool fbFirst = order & 2, wakeFails = order & 4;
        w.light(true);
        w.deliverWill(); w.deliverDid();            // WindowServer's open: the family takes A
        uint64_t A = w.scan;
        w.show(false, 0); w.presentRun(); w.engLatch(); w.flipCheck();
        w.show(false, 0); w.presentRun();           // a flip in flight, not latched
        w.show(true, 400000000ull);                 // waiting for its content
        uint64_t last = w.ps.lastSeq();
        if (fbFirst) w.fbWillSleep();
        w.gpuSleep();
        if (!fbFirst) w.fbWillSleep();
        w.reap();
        w.checkLive("asleep");
        int refs = 0;
        for (auto &r : w.objRefs) refs += r.second;
        CHECK(w.ps.doneSeq() == last && refs == 0 && w.fencesLive == 0,
              "sleep (order %d): every frame done (%llu of %llu) and released (%d references, %d fences left)", order,
              (unsigned long long)w.ps.doneSeq(), (unsigned long long)last, refs, w.fencesLive);
        CHECK(w.live[A] && w.ps.used() == 1 && !w.ps.flipBusy(),
              "sleep (order %d): only Current (A) kept, the pipe surfaces freed, no flip held (%u in use)", order,
              w.ps.used());
        int refs1 = 0;
        w.show(false, 0);
        for (auto &r : w.objRefs) refs1 += r.second;
        CHECK(w.ps.lastSeq() == last + 1 && w.ps.frameDone(last + 1, w.now, nullptr) && refs1 == 0 && w.ps.used() == 1,
              "a frame shown while asleep is swallowed: done at once, nothing retained, no surface made");
        if (fbFirst) { w.fbDidWake(); w.gpuWake(!wakeFails); }
        else { w.gpuWake(!wakeFails); w.fbDidWake(); }
        w.reap();
        w.checkLive("awake");
        if (!wakeFails) {
            CHECK(w.scan == A && w.famRes == A, "wake (order %d): A shown again and the family's resource on it", order);
            w.show(false, 0); w.presentRun(); w.engLatch(); w.flipCheck();
            CHECK(w.ps.doneSeq() == w.ps.lastSeq(), "wake (order %d): frames flow again", order);
        } else {
            CHECK(!w.lit && !w.scan, "failed wake (order %d): the head offline", order);
        }
        w.quiesce();
        if (wakeFails)
            CHECK(!w.famRes, "failed wake (order %d): after the announce the family is on nothing of ours", order);
        w.checkSettled();
        w.shutdownAll();
    }
}

// ---- random and adversarial sequences ------------------------------------------------------------------------------------
static void randomRun(unsigned seed, int steps)
{
    int start = g_failed;
    World w(seed);
    w.notifier = w.rnd(4) != 0;
    w.oursFirst = w.rnd(2);
    w.light(true);
    for (int i = 0; i < steps; i++) {
        unsigned op = w.rnd(104);
        if (w.asleep) {
            // the worker is parked: only what other threads do, and the wake
            if (op < 30) w.show(w.rnd(2), w.rnd(80) * 1000000ull);
            else if (op < 40) { if (uint64_t v = w.handOut()) w.famMaps.insert(v); }
            else if (op < 50) w.frameDoneAsk(w.ps.lastSeq());
            else if (op < 60) { w.now += (uint64_t)w.rnd(150) * 1000000ull; w.timerTick(); }
            else if (op < 70) w.fbDidWake();
            else if (op < 75) w.gaAnnounce();
            else { w.gpuWake(w.rnd(8) != 0); if (w.rnd(2)) w.fbDidWake(); }
            w.checkLive("asleep step");
            if (g_failed != start) { fprintf(stderr, "  (seed %u, step %d, asleep op %u)\n", seed, i, op); return; }
            continue;
        }
        if (op >= 100) {
            if (op < 102) w.fbWillSleep();
            w.gpuSleep();
            w.reap();
            w.checkLive("sleep step");
            if (g_failed != start) { fprintf(stderr, "  (seed %u, step %d, sleep op %u)\n", seed, i, op); return; }
            continue;
        }
        if (op < 8) w.hotplugChange();
        else if (op < 12) { w.hotplugChange(); w.now += w.rnd(100) * 1000000ull; w.hotplugChange(); }  // two inside 100 ms
        else if (op < 16) w.fbSetMode();
        else if (op < 18) w.goOffline();
        else if (op < 20) { if (!w.lit) w.light(false); }
        else if (op < 23) w.gaAnnounce();
        else if (op < 27) { if (uint64_t v = w.handOut()) w.famMaps.insert(v); }
        else if (op < 40) w.show(w.rnd(2), w.rnd(80) * 1000000ull);
        else if (op < 58) w.presentRun();
        else if (op < 66) w.engLatch();
        else if (op < 72) w.flipCheck();
        else if (op < 74) { PsOut o; w.ps.release(o); w.finish(o, false); }
        else if (op < 76) w.console = w.rnd(2) && w.ps.current() ? w.ps.current()->vram : 0;
        else if (op < 78) w.workLoop = !w.workLoop;
        else if (op < 80) w.allocFails = !w.allocFails;
        else if (op < 82) w.modesetFails = !w.modesetFails;
        else if (op < 83) w.restoreFails = !w.restoreFails;
        else if (op < 85) w.frameDoneAsk(w.ps.lastSeq());
        else if (op < 87) { w.fbDidWake(); w.deliverWill(); w.deliverDid(); }   // a pair from IOFramebuffer (open, wake)
        else { w.now += (uint64_t)w.rnd(150) * 1000000ull; w.timerTick(); }
        w.reap();
        w.checkLive("random step");
        if (g_failed != start) { fprintf(stderr, "  (seed %u, step %d, op %u)\n", seed, i, op); return; }
    }
    w.quiesce();
    w.checkLive("random end");
    w.checkSettled();
    w.shutdownAll();
    if (g_failed != start) fprintf(stderr, "  (seed %u, at the end)\n", seed);
}

} // namespace

int run_pipestate_tests(void)
{
    int before = g_failed;
    testTwoHotplugsInsideAnnounceDelay(true, false);
    testTwoHotplugsInsideAnnounceDelay(true, true);
    testTwoHotplugsInsideAnnounceDelay(false, false);
    testModeChangeDuringFlip();
    testModeChangeDuringContentWait();
    testContentGate();
    testAnnounceStateMachine();
    testForeignWillChange();
    testTableFull();
    testConsoleKeeps();
    testSleepWake();
    int scripted = g_failed - before;
    int seeds = getenv("PIPE_SEEDS") ? atoi(getenv("PIPE_SEEDS")) : 400;
    for (int s = 1; s <= seeds && g_failed == before + scripted; s++) randomRun((unsigned)s * 2654435761u, 3000);
    printf("pipestate: scripted cases %s, %d random sequences of 3000 steps %s\n", scripted ? "FAILED" : "ok", seeds,
           g_failed - before - scripted ? "FAILED" : "ok");
    return g_failed - before;
}
