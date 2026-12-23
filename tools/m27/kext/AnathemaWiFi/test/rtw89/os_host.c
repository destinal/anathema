/*
 * os_host.c: the rtw_os_* functions of rtw89_os.h on a normal system with threads, for the host tests. Time is virtual:
 * a sleep moves the clock at once and waits only a moment, so that the driver's long waits don't hold up a test.
 *
 * Copyright (c) 2026 the Anathema project. SPDX-License-Identifier: BSD-3-Clause
 */
#include <pthread.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include "os_host.h"

static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t cv = PTHREAD_COND_INITIALIZER;	/* one for all: whoever wakes looks again */
static uint64_t skipped, generation;
static __thread int have_lock;
size_t host_mem; int host_quiet; uint8_t host_cfg[4096];
void rtw_lnx_worker(int wiphy);

void rtw_os_lock(void) { pthread_mutex_lock(&lock); have_lock = 1; }
void rtw_os_unlock(void) { have_lock = 0; pthread_mutex_unlock(&lock); }
void rtw_os_log(const char *f, ...)
{
	va_list ap;
	if (host_quiet)
		return;
	va_start(ap, f);
	vfprintf(stderr, f, ap);
	va_end(ap);
}
void *rtw_os_alloc(size_t n) { __atomic_add_fetch(&host_mem, n, __ATOMIC_RELAXED); return malloc(n); }
void rtw_os_free(void *p, size_t n) { __atomic_sub_fetch(&host_mem, n, __ATOMIC_RELAXED); free(p); }
uint64_t rtw_os_now_ns(void)
{
	struct timespec t;
	clock_gettime(CLOCK_MONOTONIC, &t);
	return (uint64_t)t.tv_sec * 1000000000 + (uint64_t)t.tv_nsec + __atomic_load_n(&skipped, __ATOMIC_RELAXED);
}
uint32_t rtw_os_random(void) { return (uint32_t)random(); }
void rtw_os_delay_us(uint32_t us) { __atomic_add_fetch(&skipped, us * 1000ull, __ATOMIC_RELAXED); }
void rtw_os_sleep_us(uint64_t us)
{
	if (!have_lock)
		abort();
	rtw_os_unlock();
	__atomic_add_fetch(&skipped, us * 1000, __ATOMIC_RELAXED);
	usleep(5);
	rtw_os_lock();
}
int rtw_os_wait(void *chan, uint64_t ns)
{
	struct timespec t;
	uint64_t g = generation;
	int r = 0;
	(void)chan;
	if (!have_lock)
		abort();
	clock_gettime(CLOCK_REALTIME, &t);
	ns += (uint64_t)t.tv_nsec;
	t.tv_sec += (time_t)(ns / 1000000000);
	t.tv_nsec = (long)(ns % 1000000000);
	while (g == generation && !r)
		r = pthread_cond_timedwait(&cv, &lock, &t);
	return r;
}
void rtw_os_wake(void *chan) { (void)chan; generation++; pthread_cond_broadcast(&cv); }
void *rtw_os_self(void) { static __thread char me; return &me; }
void *rtw_os_dma_alloc(size_t n, uint64_t *bus, void **handle)
{
	static uint64_t next = 0x10000000;
	void *p = aligned_alloc(4096, (n + 4095) & ~4095ull);
	memset(p, 0, (n + 4095) & ~4095ull);
	*bus = next;
	next += (n + 8191) & ~4095ull;
	*handle = p;
	return p;
}
void rtw_os_dma_free(void *handle) { free(handle); }
void *rtw_os_bar(void *os) { (void)os; return NULL; }
size_t rtw_os_bar_len(void *os) { (void)os; return 0; }
uint32_t rtw_os_cfg_read(void *os, int off, int size) { uint32_t v = 0; (void)os; memcpy(&v, host_cfg + off, (size_t)size); return v; }
void rtw_os_cfg_write(void *os, int off, int size, uint32_t v) { (void)os; memcpy(host_cfg + off, &v, (size_t)size); }
const char *host_fw_dir;
int rtw_os_firmware(const char *name, const uint8_t **p, size_t *n)
{
	char path[1024];
	const char *b = strrchr(name, '/');
	FILE *f;
	long len;
	uint8_t *d;
	if (!host_fw_dir)
		return -1;
	snprintf(path, sizeof path, "%s/%s", host_fw_dir, b ? b + 1 : name);
	if (!(f = fopen(path, "rb")))
		return -1;
	fseek(f, 0, SEEK_END);
	len = ftell(f);
	rewind(f);
	d = malloc((size_t)len);
	if (fread(d, 1, (size_t)len, f) != (size_t)len)
		abort();
	fclose(f);
	*p = d;
	*n = (size_t)len;
	return 0;
}
void rtw_os_kick(void) {}

static void *worker(void *a)
{
	rtw_os_lock();
	rtw_lnx_worker(a != NULL);
	rtw_os_unlock();
	return NULL;
}
void host_threads(void)
{
	pthread_t t;
	pthread_create(&t, NULL, worker, NULL);
	pthread_detach(t);
	pthread_create(&t, NULL, worker, (void *)1);
	pthread_detach(t);
}
