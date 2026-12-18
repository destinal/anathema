/* SPDX-License-Identifier: MIT */
/* iokit/iokit_host.h on libc and pthreads: what src/kext/gpusync.cpp and gpuconn.cpp need from IOKit and Mach. */
#define _GNU_SOURCE
#include <pthread.h>
#include <stdlib.h>
#include <time.h>
#include <errno.h>
#include <unistd.h>
#include "iokit/iokit_host.h"

struct IOLock {
	pthread_mutex_t m;
	pthread_cond_t c;
};

static uint64_t now_ns(void)
{
	struct timespec ts;
	clock_gettime(CLOCK_MONOTONIC, &ts);
	return (uint64_t)ts.tv_sec * 1000000000ull + ts.tv_nsec;
}

IOLock *IOLockAlloc(void)
{
	IOLock *l = calloc(1, sizeof(*l));
	pthread_condattr_t a;
	pthread_mutex_init(&l->m, NULL);
	pthread_condattr_init(&a);
	pthread_condattr_setclock(&a, CLOCK_MONOTONIC);
	pthread_cond_init(&l->c, &a);
	pthread_condattr_destroy(&a);
	return l;
}

void IOLockFree(IOLock *l)
{
	pthread_cond_destroy(&l->c);
	pthread_mutex_destroy(&l->m);
	free(l);
}

void IOLockLock(IOLock *l) { pthread_mutex_lock(&l->m); }
void IOLockUnlock(IOLock *l) { pthread_mutex_unlock(&l->m); }

int IOLockSleep(IOLock *l, void *event, int inter)
{
	(void)event; (void)inter;
	pthread_cond_wait(&l->c, &l->m);
	return THREAD_AWAKENED;
}

int IOLockSleepDeadline(IOLock *l, void *event, uint64_t deadline, int inter)
{
	struct timespec ts = { .tv_sec = deadline / 1000000000ull, .tv_nsec = deadline % 1000000000ull };
	(void)event; (void)inter;
	if (deadline <= now_ns())
		return THREAD_TIMED_OUT;
	return pthread_cond_timedwait(&l->c, &l->m, &ts) == ETIMEDOUT ? THREAD_TIMED_OUT : THREAD_AWAKENED;
}

void IOLockWakeup(IOLock *l, void *event, bool one)
{
	(void)event; (void)one;
	pthread_cond_broadcast(&l->c);
}

void *IOMalloc(size_t n) { return malloc(n ? n : 1); }
void *IOMallocZero(size_t n) { return calloc(1, n ? n : 1); }
void IOFree(void *p, size_t n) { (void)n; free(p); }
void IOSleep(unsigned ms) { usleep(ms * 1000); }

void clock_interval_to_deadline(uint32_t interval, uint32_t scale, uint64_t *deadline)
{
	*deadline = now_ns() + (uint64_t)interval * scale;
}
