/*
 * synccheck.cpp: host test of the GPU user client's sync module (src/kext/gpusync.cpp), built by build.sh with the
 * stand-ins in tools/synccheck/ for the few IOKit calls it makes (one thread: a wakeup is counted, a sleep times out).
 *
 * The rule tested throughout: whenever a point becomes reached, sleeping waiters are woken. The first case is the bug
 * AnathemaNouveau found: binding a point to a sequence number that had already completed signalled it without a wakeup.
 *
 * SPDX-License-Identifier: MIT
 */
#include <stdio.h>
#include <time.h>
#include <initializer_list>
#include "../src/kext/gpusync.h"
#include <IOKit/IOLocks.h>

int synccheck_wakeups, synccheck_sleeps;
extern "C" void mk_random(void *buf, size_t n)       /* never the same twice: gsync_export tries again until a token is new */
{
    static uint64_t x = 1;
    uint64_t v[2] = { x++, 0 };
    for (size_t i = 0; i < n; i++) ((uint8_t *)buf)[i] = ((uint8_t *)v)[i % 16];
}
static int freedCount;
static void countFreed(void *) { freedCount++; }

static int fails;
#define CHECK(c) do { if (!(c)) { fprintf(stderr, "synccheck: FAILED %s (line %d)\n", #c, __LINE__); fails++; } } while (0)

int main()
{
    CHECK(gsync_init());
    GSync *s = gsync_create(0), *t = gsync_create(0);
    GFenceCtx *c = gsync_fence_ctx_create();

    /* a bind to completed work: signalled at once, and waiters woken */
    gsync_fence_complete(c, 5);
    int w = synccheck_wakeups;
    CHECK(gsync_bind(s, 3, c, 4));
    CHECK(gsync_value(s) == 3);
    CHECK(synccheck_wakeups > w);

    /* a bind to future work: submitted now (WAIT_SUBMITTED waiters woken), reached when it completes */
    w = synccheck_wakeups;
    CHECK(gsync_bind(s, 7, c, 9));
    CHECK(gsync_value(s) == 3 && gsync_submitted(s) == 7 && synccheck_wakeups > w);
    w = synccheck_wakeups;
    gsync_fence_complete(c, 9);
    CHECK(gsync_value(s) == 7 && synccheck_wakeups > w);

    /* waits: reached points return at once, others time out (one thread here) */
    GSyncWaitPoint p[2] = { { s, 7 }, { t, 1 } };
    uint32_t first = 99;
    CHECK(gsync_wait(p, 2, 0, 0, &first, nullptr) == kIOReturnSuccess && first == 0);
    CHECK(gsync_wait(p, 2, GSYNC_WAIT_ALL, 0, &first, nullptr) == kIOReturnTimeout);

    /* transfer: later, and at once */
    gsync_transfer(t, 2, s, 8);
    CHECK(gsync_value(t) == 0 && gsync_submitted(t) == 0);
    w = synccheck_wakeups;
    gsync_signal(s, 8);
    CHECK(gsync_value(t) == 2 && synccheck_wakeups > w);
    gsync_transfer(t, 4, s, 8);
    CHECK(gsync_value(t) == 4);

    /* a lost channel signals what was bound to it, and later binds at once */
    CHECK(gsync_bind(t, 6, c, 20));
    w = synccheck_wakeups;
    gsync_fence_lost(c);
    CHECK(gsync_value(t) == 6 && gsync_fence_is_lost(c) && synccheck_wakeups > w);
    w = synccheck_wakeups;
    CHECK(gsync_bind(t, 9, c, 30) && gsync_value(t) == 9 && synccheck_wakeups > w);

    /* tokens */
    uint8_t tok[16];
    gsync_export(s, tok);
    GSync *i = gsync_import(tok);
    CHECK(i == s);
    gsync_unref(i);

    /* transfers: none that leads back, 64 pending from one object, and a chain signalled or dropped as a whole */
    {
        GSync *a = gsync_create(0, countFreed), *b = gsync_create(0, countFreed), *d = gsync_create(0, countFreed);
        CHECK(gsync_transfer(a, 1, a, 1) == kIOReturnNoResources);
        CHECK(!gsync_transfer(b, 1, a, 1) && !gsync_transfer(d, 1, b, 1) && gsync_transfer(a, 2, d, 1) == kIOReturnNoResources);
        for (int k = 1; k < kGSyncTransfersMax; k++) CHECK(!gsync_transfer(d, (uint64_t)k + 1, a, (uint64_t)k + 1));
        CHECK(gsync_transfer(d, 99, a, 99) == kIOReturnNoResources);
        gsync_signal(a, 1);
        CHECK(gsync_value(b) == 1 && gsync_value(d) == 1);
        CHECK(!gsync_transfer(d, 99, a, 99));           /* one has gone */
        gsync_reset(a);
        gsync_unref(d); gsync_unref(b); gsync_unref(a);
        CHECK(freedCount == 3);
        for (int pass = 0; pass < 2; pass++) {
            static GSync *l[100000];
            freedCount = 0;
            for (GSync *&x : l) x = gsync_create(0, countFreed);
            for (int k = 0; k + 1 < 100000; k++) CHECK(!gsync_transfer(l[k + 1], 1, l[k], 1));
            if (!pass) { gsync_signal(l[0], 1); CHECK(gsync_value(l[99999]) == 1); }
            for (int k = 100000; k-- > 0;) gsync_unref(l[k]);
            CHECK(freedCount == 100000);
        }
    }

    /* waits before work: for a program's own objects as long as it takes; for another's a second if nobody has promised the point, ten else (here each time limit is one sleep) */
    {
        int me = 0, other = 0;
        GFenceCtx *f = gsync_fence_ctx_create();
        GSync *own = gsync_create(0, countFreed, &me), *theirs = gsync_create(0, countFreed, &other), *hears = gsync_create(0, countFreed, &me), *far = gsync_create(0, countFreed, &me);
        auto wait = [&](GSync *x, uint64_t v, int *limited, int *forever) {
            GSyncWaitPoint q[2] = { { x, v }, { own, 0 } };
            const int n = synccheck_sleeps, e = synccheck_forever;
            IOReturn rc = gsync_wait_work(q, 2, &me, nullptr);
            *forever = synccheck_forever - e; *limited = synccheck_sleeps - n - *forever;
            return rc;
        };
        int l, e;
        CHECK(wait(theirs, 5, &l, &e) == kIOReturnSuccess && l == 1 && !e);
        CHECK(gsync_bind(theirs, 5, f, 1) && wait(theirs, 5, &l, &e) == kIOReturnSuccess && l == 2 && !e);
        CHECK(wait(theirs, 6, &l, &e) == kIOReturnSuccess && l == 1 && !e);
        CHECK(wait(own, 1, &l, &e) == kIOReturnAborted && !l && e);
        CHECK(!gsync_transfer(hears, 1, own, 1) && wait(hears, 1, &l, &e) == kIOReturnAborted && !l && e);
        CHECK(!gsync_transfer(hears, 2, theirs, 9) && !gsync_transfer(far, 1, hears, 2) && wait(hears, 2, &l, &e) == kIOReturnSuccess && l == 1 && !e && wait(far, 1, &l, &e) == kIOReturnSuccess && l == 1 && !e);
        gsync_fence_complete(f, 1);
        CHECK(wait(theirs, 5, &l, &e) == kIOReturnSuccess && !l && !e);
        gsync_fence_ctx_destroy(f);
        freedCount = 0;
        for (GSync *x : { far, hears, theirs, own }) gsync_unref(x);
        CHECK(freedCount == 4);
    }

    /* tokens that nobody has: many exported objects don't make everybody wait for the lock */
    {
        enum { N = 100000 };
        static GSync *all[N];
        static uint8_t tok[N][16];
        for (int k = 0; k < N; k++) { all[k] = gsync_create(0); gsync_export(all[k], tok[k]); }
        timespec a, b;
        clock_gettime(CLOCK_MONOTONIC, &a);
        for (int k = 0; k < 1000; k++) { uint8_t none[16] = { (uint8_t)k, (uint8_t)(k >> 8), 0, 0, 0, 0, 0, 0, 1 }; CHECK(!gsync_import(none)); }
        clock_gettime(CLOCK_MONOTONIC, &b);
        const double us = ((double)(b.tv_sec - a.tv_sec) * 1e9 + (double)(b.tv_nsec - a.tv_nsec)) / 1e6;
        printf("synccheck: a token nobody has, among %d: %.2f us\n", N, us);
        CHECK(us < 100);
        for (int k = 0; k < N; k += 7) { GSync *x = gsync_import(tok[k]); CHECK(x == all[k]); gsync_unref(x); }
        for (GSync *x : all) gsync_unref(x);
        CHECK(!gsync_import(tok[5]));
    }

    gsync_fence_ctx_destroy(c);
    gsync_unref(s);
    gsync_unref(t);
    if (fails) { fprintf(stderr, "synccheck: %d failed\n", fails); return 1; }
    printf("synccheck: sync objects ok\n");
    return 0;
}
