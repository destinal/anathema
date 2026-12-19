// pipe_host.cpp: what pipestate.cpp, surffence.cpp, gpusync.cpp and gpuconn.cpp call outside themselves, on libc:
// the mk.h calls they use (log, time, random, threads, one-shot timers), a stand-in for the nvkm side of the GPU user
// client (glue/anv_gpu.h: connections, a VM, channels whose completion the test sets) and the OS calls of gpuconn.h.
// IOLock, IOMalloc and the IOReturn values come from tests/host/iokit_host.c, unchanged.
// SPDX-License-Identifier: MIT
#include <stdio.h>
#include <stdlib.h>
#include <stdarg.h>
#include <string.h>
#include <pthread.h>
#include <time.h>
#include <unistd.h>
#include "gpuconn.h"
#include "pipe_test.h"

int g_checks, g_failed;

uint64_t host_now_ns(void)
{
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (uint64_t)ts.tv_sec * 1000000000ull + ts.tv_nsec;
}
void host_sleep_us(uint64_t us) { usleep((useconds_t)us); }

// ---- mk.h ---------------------------------------------------------------------------------------------------------------
extern "C" {
static bool verbose() { static int v = -1; if (v < 0) v = getenv("PIPE_VERBOSE") != nullptr; return v; }
void mk_vlog(const char *fmt, va_list ap)
{
    if (!verbose()) return;
    fputs("  log: ", stderr);
    vfprintf(stderr, fmt, ap);
    fputc('\n', stderr);
}
void mk_log(const char *fmt, ...) { va_list ap; va_start(ap, fmt); mk_vlog(fmt, ap); va_end(ap); }
uint64_t mk_now_ns(void) { return host_now_ns(); }
void mk_random(void *buf, size_t n)
{
    static uint64_t x = 0x9e3779b97f4a7c15ull ^ (uint64_t)getpid();
    for (size_t i = 0; i < n; i++) { x ^= x << 13; x ^= x >> 7; x ^= x << 17; ((uint8_t *)buf)[i] = (uint8_t)x; }
}
struct ThreadArg { mk_thread_fn *fn; void *arg; };
static void *threadMain(void *p)
{
    ThreadArg a = *(ThreadArg *)p;
    free(p);
    a.fn(a.arg);
    return nullptr;
}
int mk_thread_start(mk_thread_fn *fn, void *arg)
{
    ThreadArg *a = (ThreadArg *)malloc(sizeof(*a));
    a->fn = fn;
    a->arg = arg;
    pthread_t t;
    if (pthread_create(&t, nullptr, threadMain, a)) { free(a); return -1; }
    pthread_detach(t);
    return 0;
}

// One thread per timer: waits for its deadline, runs the callback without the lock.
struct mk_timer {
    pthread_mutex_t m;
    pthread_cond_t c;
    pthread_t thread;
    mk_thread_fn *fn;
    void *arg;
    uint64_t deadline;      // 0: not armed
    bool running, quit;
};
static void *timerMain(void *p)
{
    mk_timer *t = (mk_timer *)p;
    pthread_mutex_lock(&t->m);
    while (!t->quit) {
        if (!t->deadline) { pthread_cond_wait(&t->c, &t->m); continue; }
        uint64_t now = host_now_ns();
        if (now < t->deadline) {
            struct timespec ts = { (time_t)(t->deadline / 1000000000ull), (long)(t->deadline % 1000000000ull) };
            pthread_cond_timedwait(&t->c, &t->m, &ts);
            continue;
        }
        t->deadline = 0;
        t->running = true;
        pthread_mutex_unlock(&t->m);
        t->fn(t->arg);
        pthread_mutex_lock(&t->m);
        t->running = false;
        pthread_cond_broadcast(&t->c);
    }
    pthread_mutex_unlock(&t->m);
    return nullptr;
}
mk_timer *mk_timer_alloc(mk_thread_fn *fn, void *arg)
{
    mk_timer *t = (mk_timer *)calloc(1, sizeof(*t));
    pthread_condattr_t a;
    pthread_condattr_init(&a);
    pthread_condattr_setclock(&a, CLOCK_MONOTONIC);
    pthread_mutex_init(&t->m, nullptr);
    pthread_cond_init(&t->c, &a);
    pthread_condattr_destroy(&a);
    t->fn = fn;
    t->arg = arg;
    pthread_create(&t->thread, nullptr, timerMain, t);
    return t;
}
void mk_timer_arm(mk_timer *t, uint64_t us)
{
    pthread_mutex_lock(&t->m);
    t->deadline = host_now_ns() + us * 1000 + 1;
    pthread_cond_broadcast(&t->c);
    pthread_mutex_unlock(&t->m);
}
int mk_timer_cancel(mk_timer *t)
{
    pthread_mutex_lock(&t->m);
    int was = t->deadline != 0;
    t->deadline = 0;
    pthread_mutex_unlock(&t->m);
    return was;
}
void mk_timer_cancel_wait(mk_timer *t)
{
    pthread_mutex_lock(&t->m);
    t->deadline = 0;
    while (t->running) pthread_cond_wait(&t->c, &t->m);
    pthread_mutex_unlock(&t->m);
}
void mk_timer_free(mk_timer *t)
{
    pthread_mutex_lock(&t->m);
    t->quit = true;
    t->deadline = 0;
    pthread_cond_broadcast(&t->c);
    pthread_mutex_unlock(&t->m);
    pthread_join(t->thread, nullptr);
    pthread_cond_destroy(&t->c);
    pthread_mutex_destroy(&t->m);
    free(t);
}
}

// ---- the nvkm side of the user client (glue/anv_gpu.h) ---------------------------------------------------------------------
struct anv_gpu_conn { int vm; };
struct anv_gpu_chan { uint64_t submitted, completed; uint32_t index; };
static pthread_mutex_t gChanLock = PTHREAD_MUTEX_INITIALIZER;
static anv_gpu_chan *gChans[64];
static uint32_t gNChans;
static void (*gNotify)(void);

extern "C" {
int anv_gpu_ready(anv_device *) { return 1; }
uint64_t anv_gpu_features(anv_device *) { return AGPU_FEATURE_EXEC; }
int anv_gpu_device_info(anv_gpu_conn *, agpu_device_info *) { return AGPU_ENOSYS; }
int anv_gpu_getparam(anv_gpu_conn *, uint64_t, uint64_t *) { return AGPU_EINVAL; }
int anv_gpu_class_list(anv_gpu_conn *, uint32_t, uint32_t *, uint32_t, uint32_t *n) { *n = 0; return 0; }
int anv_gpu_zcull_info(anv_gpu_conn *, agpu_zcull_info *) { return AGPU_ENOSYS; }
int anv_gpu_open(anv_device *, anv_gpu_conn **out) { *out = (anv_gpu_conn *)calloc(1, sizeof(anv_gpu_conn)); return 0; }
void anv_gpu_close(anv_gpu_conn *c) { free(c); }
int anv_gpu_vm_init(anv_gpu_conn *c, uint64_t, uint64_t) { c->vm = 1; return 0; }
int anv_gpu_bo_vram(anv_gpu_conn *, uint64_t, uint64_t, uint32_t, int, anv_gpu_bo **) { return AGPU_ENOSYS; }
int anv_gpu_bo_pages(anv_gpu_conn *, const uint64_t *, uint64_t, int, anv_gpu_bo **) { return AGPU_ENOSYS; }
int anv_gpu_bo_bar1(anv_gpu_conn *, anv_gpu_bo *, uint64_t *, uint64_t *) { return AGPU_ENOSYS; }
void anv_gpu_bo_free(anv_gpu_conn *, anv_gpu_bo *) {}
int anv_gpu_map(anv_gpu_conn *, anv_gpu_bo *, uint64_t, uint64_t, uint64_t, uint32_t) { return AGPU_ENOSYS; }
int anv_gpu_unmap(anv_gpu_conn *, uint64_t, uint64_t) { return 0; }
int anv_gpu_sparse(anv_gpu_conn *, uint64_t, uint64_t, int) { return AGPU_ENOSYS; }
int anv_gpu_chan_alloc(anv_gpu_conn *, uint32_t, const uint32_t *, const uint32_t *, uint32_t, anv_gpu_chan **out)
{
    anv_gpu_chan *ch = (anv_gpu_chan *)calloc(1, sizeof(*ch));
    pthread_mutex_lock(&gChanLock);
    ch->index = gNChans;
    if (gNChans < 64) gChans[gNChans++] = ch;
    pthread_mutex_unlock(&gChanLock);
    *out = ch;
    return 0;
}
void anv_gpu_chan_free(anv_gpu_conn *, anv_gpu_chan *ch)
{
    pthread_mutex_lock(&gChanLock);
    if (ch->index < 64) gChans[ch->index] = nullptr;
    pthread_mutex_unlock(&gChanLock);
    free(ch);
}
uint32_t anv_gpu_chan_room(anv_gpu_chan *) { return 1000; }
int anv_gpu_chan_push(anv_gpu_chan *ch, const agpu_exec_push *, uint32_t, uint64_t *seq)
{
    pthread_mutex_lock(&gChanLock);
    *seq = ++ch->submitted;
    pthread_mutex_unlock(&gChanLock);
    return 0;
}
uint64_t anv_gpu_chan_completed(anv_gpu_chan *ch)
{
    pthread_mutex_lock(&gChanLock);
    uint64_t v = ch->completed;
    pthread_mutex_unlock(&gChanLock);
    return v;
}
int anv_gpu_chan_error(anv_gpu_chan *) { return 0; }
void anv_gpu_chan_kill(anv_gpu_chan *) {}
void anv_gpu_set_notify(anv_device *, void (*fn)(void)) { gNotify = fn; }
}

void fake_chan_complete(uint32_t index, uint64_t seq)
{
    pthread_mutex_lock(&gChanLock);
    if (index < 64 && gChans[index] && seq > gChans[index]->completed) gChans[index]->completed = seq;
    pthread_mutex_unlock(&gChanLock);
    fake_gpu_notify();
}
uint64_t fake_chan_submitted(uint32_t index)
{
    pthread_mutex_lock(&gChanLock);
    uint64_t v = index < 64 && gChans[index] ? gChans[index]->submitted : 0;
    pthread_mutex_unlock(&gChanLock);
    return v;
}
void fake_gpu_notify(void) { if (gNotify) gNotify(); }

// ---- the OS calls of gpuconn.h -----------------------------------------------------------------------------------------------
// IOSurface lookup: off unless a test turns it on (the kext's default build has none); then surfaces 1..99 exist for
// task (void *)1, with trace = id * 1000.
bool g_host_iosurface_lookup;
struct agpu_os_mem { int unused; };
extern "C" {
int agpu_os_copyin(void *, uint64_t uaddr, void *dst, uint64_t len)
{
    if (!uaddr) return -1;
    memcpy(dst, (const void *)(uintptr_t)uaddr, len);
    return 0;
}
agpu_os_mem *agpu_os_sysmem_alloc(uint64_t, uint64_t *) { return nullptr; }
IOReturn agpu_os_user_wire(void *, uint64_t, uint64_t, agpu_os_mem **, uint64_t *) { return kIOReturnBadArgument; }
IOReturn agpu_os_surface_lookup(void *task, uint32_t id, uint32_t plane, uint64_t *trace, uint64_t *size)
{
    if (!g_host_iosurface_lookup) return kIOReturnUnsupported;
    if (task != (void *)1 || id == 0 || id >= 100) return kIOReturnNotFound;
    if (plane) return kIOReturnBadArgument;
    *trace = id * 1000ull;
    *size = 4096;
    return kIOReturnSuccess;
}
IOReturn agpu_os_surface_wire(void *, uint32_t, uint32_t, agpu_os_mem **, uint64_t **, uint64_t *) { return kIOReturnUnsupported; }
bool agpu_os_has_iosurface(void) { return g_host_iosurface_lookup; }
void agpu_os_mem_release(agpu_os_mem *m) { free(m); }
}

int main(int argc, char **argv)
{
    (void)argc; (void)argv;
    int fails = run_pipestate_tests();
    fails += run_surffence_tests();
    printf("pipe tests: %d checks, %d failed\n", g_checks, g_failed);
    return g_failed || fails ? 1 : 0;
}
