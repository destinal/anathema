// test_surffence.cpp: the surface fence registry (surffence.cpp) on real sync objects (gpusync.cpp), and the proposed
// SURFACE_WRITE_FENCE call through the user client's dispatch (gpuconn.cpp) with two connections, EXEC signals that
// the stand-in GPU completes, export/import of a sync between them, and connection close. The display side's wait is
// the loop fb.cpp's contentWait runs (slices of the frame budget), on its own thread as the card's worker would.
// SPDX-License-Identifier: MIT
#include <pthread.h>
#include <string.h>
#include "gpuconn.h"
#include "gpusync.h"
#include "surffence.h"
#include "pipe_test.h"

extern bool g_host_iosurface_lookup;

namespace {

const uint64_t kBudgetNs = 50000000ull, kSliceNs = 2000000ull;

// fb.cpp's contentWait without the yield: true when the content is ready, false when the budget ran out
static bool displayWait(uint32_t sid, uint64_t shownAt, uint64_t *readyAt)
{
    SfrSnapshot sn;
    if (!sfr_snapshot(sid, 0, host_now_ns(), &sn)) { *readyAt = host_now_ns(); return true; }
    uint64_t deadline = shownAt + kBudgetNs;
    bool ok = false;
    for (;;) {
        uint64_t now = host_now_ns();
        if (now >= deadline) { sfr_penalize(&sn, now); break; }
        uint64_t slice = deadline - now < kSliceNs ? deadline - now : kSliceNs;
        if (sfr_wait(&sn, slice) == kIOReturnSuccess) { ok = true; break; }
    }
    *readyAt = host_now_ns();
    sfr_release(&sn);
    return ok;
}

struct Signaller { GSync *s; uint64_t value, afterUs, at; };
static void *signalLater(void *p)
{
    Signaller *g = (Signaller *)p;
    host_sleep_us(g->afterUs);
    g->at = host_now_ns();
    gsync_signal(g->s, g->value);
    return nullptr;
}

// gsync_bind on a sequence the fence context has completed already signals at once: a waiter must wake then, not at
// its time limit (the fix in gpusync.cpp)
struct BindWaiter { GSync *s; uint64_t woke; IOReturn rc; };
static void *bindWait(void *p)
{
    BindWaiter *b = (BindWaiter *)p;
    GSyncWaitPoint pt = { b->s, 1 };
    b->rc = gsync_wait(&pt, 1, GSYNC_WAIT_ALL, 2000000000ull, nullptr, nullptr);
    b->woke = host_now_ns();
    return nullptr;
}
static void testBindWakes()
{
    CHECK(gsync_init(), "init");
    GSync *s = gsync_create(0);
    GFenceCtx *c = gsync_fence_ctx_create();
    gsync_fence_complete(c, 5);
    BindWaiter b = { s, 0, kIOReturnError };
    pthread_t th;
    pthread_create(&th, nullptr, bindWait, &b);
    host_sleep_us(20000);               // the waiter sleeps
    uint64_t t0 = host_now_ns();
    gsync_bind(s, 1, c, 3);
    pthread_join(th, nullptr);
    CHECK(b.rc == kIOReturnSuccess && b.woke - t0 < 200000000ull, "woken by a bind on a completed sequence (%llu ms)",
          (unsigned long long)((b.woke - t0) / 1000000));
    gsync_fence_ctx_destroy(c);
    gsync_unref(s);
}

static void testRegistry()
{
    CHECK(gsync_init() && sfr_init(), "init");
    uint64_t a = sfr_owner_new(), b = sfr_owner_new();
    CHECK(a && b && a != b, "owner numbers");
    uint64_t now = host_now_ns();

    // a point already reached: nothing to wait for
    GSync *s = gsync_create(5);
    CHECK(sfr_set(a, 10, 0, s, 3, now) == kIOReturnSuccess && sfr_entries() == 0, "a reached point makes no entry");
    // not yet reached: waits
    CHECK(sfr_set(a, 10, 0, s, 8, now) == kIOReturnSuccess && sfr_entries() == 1, "an entry");
    SfrSnapshot sn;
    CHECK(sfr_snapshot(10, 0, now, &sn) && sn.n == 1 && sn.point[0] == 8, "snapshot");
    CHECK(sfr_wait(&sn, 1000000) == kIOReturnTimeout, "not signalled: the wait times out");
    // the creator lets the sync go while the snapshot holds it (no use after free under ASan)
    gsync_unref(s);
    gsync_signal(sn.s[0], 8);
    CHECK(sfr_wait(&sn, 0) == kIOReturnSuccess, "signalled: ready");
    sfr_release(&sn);
    CHECK(!sfr_snapshot(10, 0, now, &sn) && sfr_entries() == 0, "a reached entry is pruned");

    // a later point on the same sync replaces the earlier one; a second sync is a second writer
    GSync *t = gsync_create(0), *u = gsync_create(0);
    sfr_set(a, 11, 0, t, 3, now);
    sfr_set(a, 11, 0, t, 7, now);
    sfr_set(b, 11, 0, u, 1, now);
    CHECK(sfr_snapshot(11, 0, now, &sn) && sn.n == 2, "two writers (%u)", sn.n);
    bool p7 = (sn.s[0] == t && sn.point[0] == 7) || (sn.s[1] == t && sn.point[1] == 7);
    CHECK(p7, "the later point of the same sync");
    sfr_release(&sn);
    gsync_signal(t, 5);
    CHECK(sfr_snapshot(11, 0, now, &sn) && sn.n == 2, "5 of 7 is not enough");
    sfr_release(&sn);
    gsync_signal(t, 7);
    CHECK(sfr_snapshot(11, 0, now, &sn) && sn.n == 1 && sn.s[0] == u, "only u left");
    sfr_release(&sn);
    // clear: only that owner's
    sfr_clear(a, 11);
    CHECK(sfr_snapshot(11, 0, now, &sn) && sn.n == 1, "a's clear leaves b's");
    sfr_release(&sn);
    sfr_clear(b, 11);
    CHECK(sfr_entries() == 0, "b's clear empties it");

    // more than kSfrMaxWriters syncs: the oldest goes
    GSync *m[kSfrMaxWriters + 1];
    for (int i = 0; i <= kSfrMaxWriters; i++) { m[i] = gsync_create(0); sfr_set(a, 12, 0, m[i], 1, now + i); }
    CHECK(sfr_snapshot(12, 0, now, &sn) && sn.n == kSfrMaxWriters, "at most %d writers", kSfrMaxWriters);
    bool oldestGone = true;
    for (uint32_t i = 0; i < sn.n; i++) oldestGone &= sn.s[i] != m[0];
    CHECK(oldestGone, "the oldest writer was replaced");
    sfr_release(&sn);
    // the surface is gone: its entry goes
    sfr_drop_surface(12);
    CHECK(!sfr_snapshot(12, 0, now, &sn) && sfr_entries() == 0, "dropped with the surface");
    CHECK(sfr_owner_writers(a) == 0, "a holds no writer slots (%u)", sfr_owner_writers(a));

    // a recycled surface ID (another trace) does not wait for the old surface's writes
    sfr_set(a, 13, 1111, m[1], 1, now);
    sfr_set(b, 13, 2222, m[2], 1, now);
    CHECK(sfr_snapshot(13, 0, now, &sn) && sn.n == 1 && sn.s[0] == m[2], "the old trace's writer dropped");
    sfr_release(&sn);
    CHECK(!sfr_snapshot(13, 1111, now, &sn), "a display asking for the old trace waits for nothing");
    sfr_drop_surface(13);

    // a writer that never signals: given up at the budget, then not waited for during the penalty
    sfr_set(a, 14, 0, m[3], 1, now);
    uint64_t t0 = host_now_ns(), at = 0;
    CHECK(!displayWait(14, t0, &at), "never signalled: gives up");
    CHECK(at - t0 >= kBudgetNs && at - t0 < kBudgetNs + 10000000ull, "at the budget (%llu ms)",
          (unsigned long long)((at - t0) / 1000000));
    CHECK(!sfr_snapshot(14, 0, host_now_ns(), &sn), "penalized: not waited for");
    CHECK(sfr_snapshot(14, 0, host_now_ns() + kSfrPenaltyNs + 1, &sn) && sn.n == 1, "again after the penalty");
    sfr_release(&sn);
    // and forgotten after kSfrMaxAgeNs
    CHECK(!sfr_snapshot(14, 0, now + kSfrMaxAgeNs + 1, &sn) && sfr_entries() == 0, "an old fence is forgotten");

    // signalled late: the frame goes after the signal, before the budget
    GSync *late = gsync_create(0);
    sfr_set(b, 15, 0, late, 4, host_now_ns());
    Signaller g = { late, 4, 15000, 0 };
    pthread_t th;
    t0 = host_now_ns();
    pthread_create(&th, nullptr, signalLater, &g);
    bool ok = displayWait(15, t0, &at);
    pthread_join(th, nullptr);
    CHECK(ok && at >= g.at && at - t0 < kBudgetNs, "shown after the signal (%llu us after it, %llu ms in)",
          (unsigned long long)((at - g.at) / 1000), (unsigned long long)((at - t0) / 1000000));

    // the owner's share is bounded
    GSync *many = gsync_create(0);
    IOReturn rc = kIOReturnSuccess;
    uint32_t i;
    for (i = 0; i < kSfrMaxPerOwner + 10 && rc == kIOReturnSuccess; i++) rc = sfr_set(a, 1000 + i, 0, many, 1, now);
    CHECK(rc == kIOReturnNoResources && i == kSfrMaxPerOwner + 1, "owner limit (%u, 0x%x)", i, rc);
    sfr_drop_owner(a);
    sfr_drop_owner(b);
    CHECK(sfr_entries() == 0, "nothing left after both owners went (%u)", sfr_entries());
    for (GSync *x : m) gsync_unref(x);
    gsync_unref(t); gsync_unref(u); gsync_unref(late); gsync_unref(many);
}

// ---- through the user client ---------------------------------------------------------------------------------------------
static IOReturn call(AGPUConn *c, uint32_t sel, const uint64_t *in, uint32_t nin, const void *sin, uint32_t sinLen,
                     uint64_t *out = nullptr, uint32_t nout = 0, void *sout = nullptr, uint32_t soutLen = 0)
{
    AGPUArgs a = {};
    a.scalarInput = in; a.scalarInputCount = nin;
    a.structureInput = sin; a.structureInputSize = sinLen;
    a.scalarOutput = out; a.scalarOutputCount = nout;
    a.structureOutput = sout; a.structureOutputSize = soutLen;
    return c->dispatch(sel, &a);
}
static uint32_t syncCreate(AGPUConn *c)
{
    uint64_t in = 0, h = 0;
    CHECK(call(c, AGPU_SYNC_CREATE, &in, 1, nullptr, 0, &h, 1) == kIOReturnSuccess, "SYNC_CREATE");
    return (uint32_t)h;
}
static IOReturn writeFence(AGPUConn *c, uint32_t sid, uint32_t sync, uint64_t point, uint32_t plane = 0,
                           uint32_t flags = AGPU_SYNC_TIMELINE)
{
    agpu_surface_write_fence f = {};
    f.surface_id = sid;
    f.plane = plane;
    f.sync.flags = flags;
    f.sync.handle = sync;
    f.sync.timeline_value = point;
    return call(c, AGPU_SURFACE_WRITE_FENCE, nullptr, 0, &f, sizeof f);
}

static void testUserClient()
{
    static_assert(sizeof(agpu_surface_write_fence) == 24, "the proposed structure is 24 bytes");
    IOReturn rc;
    anv_device *dev = (anv_device *)0x1000;     // the stand-in anv_gpu_* never looks at it
    AGPUConn *A = AGPUConn::create(dev, (void *)1, &rc);
    AGPUConn *B = AGPUConn::create(dev, (void *)2, &rc);
    CHECK(A && B, "two connections");
    if (!A || !B) return;
    uint64_t p = AGPU_PARAM_FEATURES, feat = 0;
    call(A, AGPU_GETPARAM, &p, 1, nullptr, 0, &feat, 1);
    CHECK(feat & AGPU_FEATURE_SURFACE_WRITE_FENCE, "the proposed feature bit is set (0x%llx)", (unsigned long long)feat);

    // A renders into surface 42 on a channel: EXEC signals sync point 1 when the GPU is done; then says so
    agpu_vm_init vi = { 1ull << 39, 1ull << 39 };
    CHECK(call(A, AGPU_VM_INIT, nullptr, 0, &vi, sizeof vi) == kIOReturnSuccess, "VM_INIT");
    agpu_channel_alloc ca = {};
    ca.tt_ctxdma_handle = AGPU_ENGINE_RUNLIST_GR;
    CHECK(call(A, AGPU_CHANNEL_ALLOC, nullptr, 0, &ca, sizeof ca, nullptr, 0, &ca, sizeof ca) == kIOReturnSuccess,
          "CHANNEL_ALLOC");
    uint32_t sa = syncCreate(A);
    agpu_sync sig = { AGPU_SYNC_TIMELINE, sa, 1 };
    agpu_exec_push push = { 0x100000, 64, 0 };
    agpu_exec ex = {};
    ex.channel = (uint32_t)ca.channel;
    ex.push_count = 1; ex.push_ptr = (uint64_t)(uintptr_t)&push;
    ex.sig_count = 1; ex.sig_ptr = (uint64_t)(uintptr_t)&sig;
    CHECK(call(A, AGPU_EXEC, nullptr, 0, &ex, sizeof ex) == kIOReturnSuccess, "EXEC");
    CHECK(writeFence(A, 42, sa, 1) == kIOReturnSuccess, "SURFACE_WRITE_FENCE");
    SfrSnapshot sn;
    CHECK(sfr_snapshot(42, 0, host_now_ns(), &sn) && !sfr_ready(&sn), "the display has a write to wait for");
    sfr_release(&sn);
    // the GPU finishes: the completion thread signals the point, the display goes on
    uint64_t t0 = host_now_ns(), at = 0;
    fake_chan_complete(0, fake_chan_submitted(0));
    CHECK(displayWait(42, t0, &at) && at - t0 < kBudgetNs, "ready once the GPU completed");

    // bad arguments change nothing: a good entry followed by a bad one sets neither
    agpu_surface_write_fence two[2] = {};
    two[0].surface_id = 43; two[0].sync = { AGPU_SYNC_TIMELINE, sa, 50 };
    two[1].surface_id = 44; two[1].plane = 1; two[1].sync = { AGPU_SYNC_TIMELINE, sa, 50 };
    CHECK(call(A, AGPU_SURFACE_WRITE_FENCE, nullptr, 0, two, sizeof two) == kIOReturnBadArgument, "plane 1 refused");
    CHECK(!sfr_snapshot(43, 0, host_now_ns(), &sn), "and the good entry before it was not applied");
    CHECK(writeFence(A, 45, sa, 0) == kIOReturnBadArgument, "timeline point 0");
    CHECK(writeFence(A, 45, sa, 5, 0, 0x10 | AGPU_SYNC_TIMELINE) == kIOReturnBadArgument, "unknown flags");
    CHECK(writeFence(A, 0, sa, 5) == kIOReturnBadArgument, "surface 0");
    CHECK(call(A, AGPU_SURFACE_WRITE_FENCE, nullptr, 0, two, 23) == kIOReturnBadArgument, "a partial structure");
    // handles are per connection: B cannot name A's sync by its number
    uint32_t sb = syncCreate(B);
    CHECK(writeFence(B, 46, sb + 100, 1) == kIOReturnNotFound, "an unknown handle");

    // B imports A's sync (as WindowServer would an app's shared event) and writes the same surface with it: one writer;
    // with its own sync: a second writer, both waited for
    agpu_token tok;
    uint64_t h = sa;
    CHECK(call(A, AGPU_SYNC_EXPORT, &h, 1, nullptr, 0, nullptr, 0, &tok, sizeof tok) == kIOReturnSuccess, "export");
    uint64_t imported = 0;
    CHECK(call(B, AGPU_SYNC_IMPORT, nullptr, 0, &tok, sizeof tok, &imported, 1) == kIOReturnSuccess, "import");
    CHECK(writeFence(A, 47, sa, 9) == kIOReturnSuccess && writeFence(B, 47, (uint32_t)imported, 9) == kIOReturnSuccess,
          "the same sync from both connections");
    CHECK(sfr_snapshot(47, 0, host_now_ns(), &sn) && sn.n == 1, "one writer for one sync (%u)", sn.n);
    sfr_release(&sn);
    CHECK(writeFence(B, 47, sb, 3) == kIOReturnSuccess, "B's own sync");
    CHECK(sfr_snapshot(47, 0, host_now_ns(), &sn) && sn.n == 2, "two writers (%u)", sn.n);
    sfr_release(&sn);
    // a binary sync: point 1
    CHECK(writeFence(B, 48, sb, 0, 0, AGPU_SYNC_BINARY) == kIOReturnSuccess, "binary");
    CHECK(sfr_snapshot(48, 0, host_now_ns(), &sn) && sn.point[0] == 1, "binary means point 1");
    sfr_release(&sn);
    // handle 0 forgets B's fences on 48
    CHECK(writeFence(B, 48, 0, 0) == kIOReturnSuccess && !sfr_snapshot(48, 0, host_now_ns(), &sn), "cleared");

    // with IOSurface lookup in the build: only surfaces the caller can look up, and their trace IDs are used
    g_host_iosurface_lookup = true;
    CHECK(writeFence(A, 200, sa, 20) == kIOReturnNotFound, "a surface the caller cannot look up");
    CHECK(writeFence(B, 49, sb, 20) == kIOReturnNotFound, "B's task cannot look surfaces up here");
    CHECK(writeFence(A, 49, sa, 20) == kIOReturnSuccess, "A can");
    CHECK(!sfr_snapshot(49, 1234, host_now_ns(), &sn), "a display frame of another trace waits for nothing");
    CHECK(sfr_snapshot(49, 49000, host_now_ns(), &sn) && sn.n == 1, "the same trace waits");
    sfr_release(&sn);
    g_host_iosurface_lookup = false;

    // A closes: its writes are no longer waited for; B's stay
    A->destroy();
    CHECK(sfr_snapshot(47, 0, host_now_ns(), &sn) && sn.n == 2, "B's two writers are left on 47 (%u)", sn.n);
    sfr_release(&sn);
    CHECK(!sfr_snapshot(49, 0, host_now_ns(), &sn), "A's fence on 49 went with A");
    B->destroy();
    CHECK(sfr_entries() == 0, "nothing left after both closed (%u)", sfr_entries());
}

} // namespace

int run_surffence_tests(void)
{
    int before = g_failed;
    testBindWakes();
    testRegistry();
    testUserClient();
    printf("surffence: registry and SURFACE_WRITE_FENCE %s\n", g_failed - before ? "FAILED" : "ok");
    return g_failed - before;
}
