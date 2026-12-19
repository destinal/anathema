/* presentertest: Mesa's wsi_iosurface_presenter.c against the pretend compositor in wsi_iosurface_layer_fake.c. Prints one line per case. */
#include "wsi_iosurface_layer.h"
#include "wsi_iosurface_layer_fake.h"
#include "wsi_iosurface_presenter.h"
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
enum { W = 61, H = 40, IMAGES = 3 };
static pthread_mutex_t m = PTHREAD_MUTEX_INITIALIZER; static pthread_cond_t c = PTHREAD_COND_INITIALIZER;
static int busy[IMAGES], bad_order, failed, skips; static uint64_t ids;
static uint64_t ms(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return t.tv_sec * 1000ull + t.tv_nsec / 1000000; }
static void nap(unsigned t) { nanosleep(&(struct timespec) { t / 1000, t % 1000 * 1000000l }, 0); }
static void copied(void *d, uint32_t i) { (void)d; pthread_mutex_lock(&m); if (!busy[i]) bad_order++; busy[i] = 0; pthread_cond_broadcast(&c); pthread_mutex_unlock(&m); }
static void presented(void *d, uint64_t id) { (void)d; pthread_mutex_lock(&m); if (id <= ids || (!skips && id != ids + 1)) bad_order++; ids = id; pthread_cond_broadcast(&c); pthread_mutex_unlock(&m); }
struct want { unsigned shown_min, shown_max, replaced_max, dropped_max, ms_min, ms_max; };
/* frames pictures, one every `every` ms (0: as fast as they are taken); wakes: the window comes back after half of them */
static void run(const char *name, enum wsi_iosurface_pace pace, struct wsi_iosurface_fake_layer f, unsigned frames, unsigned every, int wakes, struct want w)
{
    static uint32_t px[IMAGES][(W + 3) * H]; f.width = W; f.height = H; memset(busy, 0, sizeof busy); bad_order = 0; ids = 0; skips = pace == WSI_IOSURFACE_MAILBOX; uint64_t t0 = ms(), longest = 0; unsigned k, i = 0;
    struct wsi_iosurface_presenter_info in = { &f, W, H, true, pace, IMAGES, copied, presented, 0 }; struct wsi_iosurface_presenter *p = wsi_iosurface_presenter_create(&in); struct wsi_iosurface_presenter_stats s;
    if (!p) { printf("FAIL %s: not created\n", name); failed++; return; }
    for (k = 0; k < frames; k++) {
        if (wakes && k == frames / 2) f.hidden = f.blind = 0;
        uint64_t t = ms(); pthread_mutex_lock(&m); while (busy[i]) pthread_cond_wait(&c, &m); busy[i] = 1; pthread_mutex_unlock(&m); t = ms() - t; if (t > longest) longest = t;
        for (unsigned n = 0; n < (W + 3) * H; n++) px[i][n] = k * 2654435761u + n;
        wsi_iosurface_presenter_submit(p, px[i], (W + 3) * 4, i, k + 1); i = (i + 1) % IMAGES; if (every) nap(every);
    }
    pthread_mutex_lock(&m); while (ids < frames) pthread_cond_wait(&c, &m); pthread_mutex_unlock(&m);
    uint64_t took = ms() - t0; wsi_iosurface_presenter_get_stats(p, &s); wsi_iosurface_presenter_destroy(p);
    int ok = !f.busy_writes && !f.torn && !f.same && !f.layers && !bad_order && s.shown + s.replaced + s.dropped == frames && f.commits == s.shown && s.shown >= w.shown_min && s.shown <= w.shown_max
        && s.replaced <= w.replaced_max && s.dropped <= w.dropped_max && took >= w.ms_min && took <= w.ms_max && (!skips || longest < 10);	/* MAILBOX never makes the app wait for the display */
    printf("%s %-22s %4llu shown (%u drawn, %u overtaken), %llu replaced, %llu dropped, %u surfaces, %llu ms, longest wait %llu ms; written while in use %u, torn %u, same %u, order %d\n", ok ? "ok  " : "FAIL", name, (unsigned long long)s.shown, f.drawn, f.too_fast,
        (unsigned long long)s.replaced, (unsigned long long)s.dropped, s.surfaces, (unsigned long long)took, (unsigned long long)longest, f.busy_writes, f.torn, f.same, bad_order); failed += !ok;
}
int main(void)
{
    const struct wsi_iosurface_fake_layer plain = { .refresh_us = 16667, .message_us = 1500 }, slow = { .refresh_us = 16667, .message_us = 12000 }, quick = { .refresh_us = 4167, .message_us = 200 };
    struct wsi_iosurface_fake_layer hidden = plain, blind = plain, off = plain; hidden.hidden = 1; blind.blind = 1; off.refresh_us = 0;
    const unsigned all = 1u << 30;
    /* 120 pictures at 60 a second: two seconds */
    run("fifo", WSI_IOSURFACE_FIFO, plain, 120, 0, 0, (struct want) { 120, 120, 0, 0, 1800, 2600 });
    run("fifo, slow messages", WSI_IOSURFACE_FIFO, slow, 120, 0, 0, (struct want) { 120, 120, 0, 0, 1800, 2800 });
    run("fifo, 240 Hz", WSI_IOSURFACE_FIFO, quick, 240, 0, 0, (struct want) { 240, 240, 0, 0, 900, 1600 });
    run("fifo, slow app", WSI_IOSURFACE_FIFO, plain, 30, 40, 0, (struct want) { 30, 30, 0, 0, 1100, 1700 });
    run("fifo, idle between", WSI_IOSURFACE_FIFO, plain, 4, 700, 0, (struct want) { 4, 4, 0, 0, 2700, 3200 });
    run("mailbox", WSI_IOSURFACE_MAILBOX, plain, 2000, 1, 0, (struct want) { 60, 2000, all, 0, 0, 20000 });
    run("mailbox, slow messages", WSI_IOSURFACE_MAILBOX, slow, 1000, 1, 0, (struct want) { 30, 1000, all, 0, 0, 20000 });
    run("immediate", WSI_IOSURFACE_IMMEDIATE, plain, 200, 0, 0, (struct want) { 200, 200, 0, 0, 0, 6000 });
    run("immediate, slow", WSI_IOSURFACE_IMMEDIATE, slow, 200, 0, 0, (struct want) { 200, 200, 0, 0, 0, 9000 });
    /* nothing is ever let go: no hang */
    run("hidden, fifo", WSI_IOSURFACE_FIFO, hidden, 20, 0, 0, (struct want) { 6, 6, 0, 14, 0, 3500 });
    run("not read, mailbox", WSI_IOSURFACE_MAILBOX, blind, 20, 0, 0, (struct want) { 1, 6, all, 14, 0, 3500 });
    run("display off", WSI_IOSURFACE_FIFO, off, 12, 0, 0, (struct want) { 6, 6, 0, 6, 0, 3500 });
    run("hidden, then back", WSI_IOSURFACE_FIFO, hidden, 40, 0, 1, (struct want) { 20, 40, 0, 20, 0, 4500 });
    run("not read, then back", WSI_IOSURFACE_FIFO, blind, 40, 0, 1, (struct want) { 20, 40, 0, 20, 0, 4500 });
    printf("presentertest: %d failed\n", failed); return failed != 0;
}
