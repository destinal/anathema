/* SPDX-License-Identifier: MIT */
/*
 * mk.h on libc and pthreads, for the host unit tests.
 *
 * Time is virtual: mk_now_ns is the real monotonic clock plus every delay the code asked for, and mk_delay_us /
 * mk_sleep_ms add to that offset instead of sleeping. nvkm's multi-second register polls against a fake GPU then
 * end at once, and the fake GPU's PTIMER (which nvkm also reads for time) follows the same clock.
 *
 * "Physical" memory for DMA is an arena in a memfd: mk_dma_alloc hands out page-aligned arena offsets as physical
 * addresses (starting at 1 GiB, so they never equal a virtual address by accident), and mk_map_phys/mk_map_pages
 * map them again from the file, so several separately allocated pages can be mapped contiguously as vmap needs.
 * Physical ranges inside a fake PCI BAR go to fakegpu.c.
 */
#define _GNU_SOURCE
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdarg.h>
#include <stdint.h>
#include <errno.h>
#include <time.h>
#include <unistd.h>
#include <pthread.h>
#include <sched.h>
#include <execinfo.h>
#include <sys/mman.h>
#include "mk.h"
#include "host.h"

/* ---- logging ---- */
static uint64_t t0;
static host_log_fn *log_hook;
static int log_quiet;

void host_log_set_hook(host_log_fn *fn) { log_hook = fn; }
void host_log_quiet(int q) { log_quiet = q; }

int mk_vsnprintf(char *buf, size_t size, const char *fmt, va_list ap) { return vsnprintf(buf, size, fmt, ap); }

void mk_vlog(const char *fmt, va_list ap)
{
	char buf[1024];
	uint64_t ms = (mk_now_ns() - t0) / 1000000;
	size_t n;
	vsnprintf(buf, sizeof(buf), fmt, ap);
	n = strlen(buf);
	while (n && buf[n - 1] == '\n')
		buf[--n] = 0;
	if (log_hook)
		log_hook(buf);
	if (!log_quiet)
		printf("  [%5llu.%03llu] %s\n", (unsigned long long)(ms / 1000), (unsigned long long)(ms % 1000), buf);
}

void mk_log(const char *fmt, ...)
{
	va_list ap;
	va_start(ap, fmt);
	mk_vlog(fmt, ap);
	va_end(ap);
}

void mk_console(const char *fmt, ...)
{
	va_list ap;
	va_start(ap, fmt);
	mk_vlog(fmt, ap);
	va_end(ap);
}

void mk_backtrace(void)
{
	void *f[32];
	int n = backtrace(f, 32);
	if (!log_quiet)
		backtrace_symbols_fd(f, n, 1);
}

uint64_t mk_boot_arg(const char *name, uint64_t def) { (void)name; return def; }
int mk_boot_arg_str(const char *name, char *buf, size_t size) { (void)name; (void)buf; (void)size; return 0; }

/* ---- memory ---- */
void *mk_alloc(size_t size) { return calloc(1, size ? size : 1); }
void mk_free(void *p, size_t size) { (void)size; free(p); }
/* like the kernel, a zero-length copy may pass NULL */
void *mk_memcpy(void *d, const void *s, size_t n) { return n ? memcpy(d, s, n) : d; }
void *mk_memmove(void *d, const void *s, size_t n) { return n ? memmove(d, s, n) : d; }
void *mk_memset(void *d, int c, size_t n) { return memset(d, c, n); }
int mk_memcmp(const void *a, const void *b, size_t n) { return n ? memcmp(a, b, n) : 0; }

#define ARENA_SIZE (1ULL << 30)
#define ARENA_PHYS (1ULL << 30)
static int arena_fd = -1;
static uint64_t arena_next;
static pthread_mutex_t arena_lock = PTHREAD_MUTEX_INITIALIZER;
uint64_t host_dma_bytes;

struct mk_dma {
	uint64_t off, size;
	void *va;
	unsigned addr_bits;
};

static void arena_init(void)
{
	if (arena_fd >= 0)
		return;
	arena_fd = memfd_create("anv-arena", 0);
	if (arena_fd < 0 || ftruncate(arena_fd, ARENA_SIZE)) {
		perror("anv arena");
		abort();
	}
}

mk_dma *mk_dma_alloc(uint64_t size, int contiguous, int cache, unsigned addr_bits)
{
	mk_dma *d = calloc(1, sizeof(*d));
	(void)contiguous; (void)cache;
	size = (size + 4095) & ~4095ULL;
	pthread_mutex_lock(&arena_lock);
	arena_init();
	if (arena_next + size > ARENA_SIZE) {
		pthread_mutex_unlock(&arena_lock);
		free(d);
		return NULL;
	}
	d->off = arena_next;
	arena_next += size;
	host_dma_bytes += size;
	pthread_mutex_unlock(&arena_lock);
	/* the arena's physical addresses all fit in 32 bits, so addr_bits always holds */
	d->size = size;
	d->addr_bits = addr_bits;
	d->va = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_SHARED, arena_fd, d->off);
	if (d->va == MAP_FAILED) {
		free(d);
		return NULL;
	}
	memset(d->va, 0, size);
	return d;
}

void mk_dma_free(mk_dma *d)
{
	if (!d)
		return;
	munmap(d->va, d->size);
	pthread_mutex_lock(&arena_lock);
	host_dma_bytes -= d->size;
	pthread_mutex_unlock(&arena_lock);
	free(d);
}

void *mk_dma_va(mk_dma *d) { return d->va; }

/* the newest copy of pattern anywhere in the DMA memory handed out so far (freed memory included), or NULL: lets the
 * fake find an image nvkm put in system memory for a falcon to fetch, without walking the falcon's page tables */
void *host_dma_find_last(const void *pattern, size_t len)
{
	static char *all;
	uint64_t top;
	pthread_mutex_lock(&arena_lock);
	arena_init();
	top = arena_next;
	pthread_mutex_unlock(&arena_lock);
	if (!all && (all = mmap(NULL, ARENA_SIZE, PROT_READ | PROT_WRITE, MAP_SHARED, arena_fd, 0)) == MAP_FAILED)
		all = NULL;
	if (!all || top < len)
		return NULL;
	for (uint64_t i = top - len + 1; i-- > 0;)
		if (all[i] == *(const char *)pattern && !memcmp(all + i, pattern, len))
			return all + i;
	return NULL;
}
uint64_t mk_dma_page(mk_dma *d, uint64_t index) { return ARENA_PHYS + d->off + index * 4096; }

/* every mapping made here, so that mk_unmap knows the size and mk_mapped_phys the address */
struct mapping {
	struct mapping *next;
	void *va;
	uint64_t phys, size;
	int fake;		/* a fake BAR: fakegpu.c owns the address range */
};
static struct mapping *mappings;
static pthread_mutex_t map_lock = PTHREAD_MUTEX_INITIALIZER;

static void map_add(void *va, uint64_t phys, uint64_t size, int fake)
{
	struct mapping *m = calloc(1, sizeof(*m));
	m->va = va;
	m->phys = phys;
	m->size = size;
	m->fake = fake;
	pthread_mutex_lock(&map_lock);
	m->next = mappings;
	mappings = m;
	pthread_mutex_unlock(&map_lock);
}

void *mk_map_phys(uint64_t phys, uint64_t size, int cache)
{
	void *va;
	(void)cache;
	if ((va = fake_bar_map(phys, size))) {
		map_add(va, phys, size, 1);
		return va;
	}
	if (phys >= ARENA_PHYS && phys + size <= ARENA_PHYS + ARENA_SIZE) {
		uint64_t off = (phys - ARENA_PHYS) & ~4095ULL, in = (phys - ARENA_PHYS) & 4095;
		uint64_t len = (in + size + 4095) & ~4095ULL;
		char *p = mmap(NULL, len, PROT_READ | PROT_WRITE, MAP_SHARED, arena_fd, off);
		if (p == MAP_FAILED)
			return NULL;
		map_add(p + in, phys, size, 0);
		return p + in;
	}
	mk_log("host: mk_map_phys of unknown physical range %#llx+%#llx", (unsigned long long)phys,
	       (unsigned long long)size);
	return NULL;
}

void *mk_map_pages(const uint64_t *phys, uint64_t n, int cache)
{
	char *base;
	(void)cache;
	base = mmap(NULL, n * 4096, PROT_NONE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
	if (base == MAP_FAILED)
		return NULL;
	for (uint64_t i = 0; i < n; i++) {
		if (phys[i] < ARENA_PHYS || phys[i] >= ARENA_PHYS + ARENA_SIZE ||
		    mmap(base + i * 4096, 4096, PROT_READ | PROT_WRITE, MAP_SHARED | MAP_FIXED, arena_fd,
			 phys[i] - ARENA_PHYS) == MAP_FAILED) {
			munmap(base, n * 4096);
			return NULL;
		}
	}
	map_add(base, phys[0], n * 4096, 0);
	return base;
}

void mk_unmap(void *va)
{
	struct mapping **pm, *m = NULL;
	pthread_mutex_lock(&map_lock);
	for (pm = &mappings; *pm; pm = &(*pm)->next) {
		if ((*pm)->va == va) {
			m = *pm;
			*pm = m->next;
			break;
		}
	}
	pthread_mutex_unlock(&map_lock);
	if (!m) {
		mk_log("host: mk_unmap of an address never mapped: %p", va);
		return;
	}
	if (!m->fake) {
		uintptr_t a = (uintptr_t)va & ~4095UL;
		munmap((void *)a, ((uintptr_t)va - a + m->size + 4095) & ~4095UL);
	}
	free(m);
}

uint64_t mk_mapped_phys(const void *va)
{
	uint64_t r = 0;
	pthread_mutex_lock(&map_lock);
	for (struct mapping *m = mappings; m; m = m->next) {
		if ((const char *)va >= (char *)m->va && (const char *)va < (char *)m->va + m->size) {
			r = m->phys + ((const char *)va - (char *)m->va);
			break;
		}
	}
	pthread_mutex_unlock(&map_lock);
	return r;
}

/* ---- time ---- */
static uint64_t skipped_ns;

static uint64_t real_ns(void)
{
	struct timespec ts;
	clock_gettime(CLOCK_MONOTONIC, &ts);
	return (uint64_t)ts.tv_sec * 1000000000ULL + ts.tv_nsec;
}

uint64_t mk_now_ns(void) { return real_ns() + __atomic_load_n(&skipped_ns, __ATOMIC_RELAXED); }
void host_time_advance(uint64_t ns) { __atomic_add_fetch(&skipped_ns, ns, __ATOMIC_RELAXED); }

void mk_wall_time(uint32_t *sec, uint32_t *usec)
{
	struct timespec ts;
	clock_gettime(CLOCK_REALTIME, &ts);
	*sec = ts.tv_sec;
	*usec = ts.tv_nsec / 1000;
}

void mk_delay_us(uint64_t us) { host_time_advance(us * 1000); sched_yield(); }
void mk_sleep_ms(uint32_t ms) { host_time_advance((uint64_t)ms * 1000000); sched_yield(); }
void mk_yield(void) { sched_yield(); }
int mk_can_block(void) { return 1; }

/* ---- threads ---- */
struct tstart { mk_thread_fn *fn; void *arg; };
static void *thread_main(void *p)
{
	struct tstart t = *(struct tstart *)p;
	free(p);
	t.fn(t.arg);
	return NULL;
}

int mk_thread_start(mk_thread_fn *fn, void *arg)
{
	pthread_t th;
	pthread_attr_t a;
	struct tstart *t = malloc(sizeof(*t));
	int r;
	t->fn = fn;
	t->arg = arg;
	pthread_attr_init(&a);
	pthread_attr_setdetachstate(&a, PTHREAD_CREATE_DETACHED);
	r = pthread_create(&th, &a, thread_main, t);
	pthread_attr_destroy(&a);
	if (r)
		free(t);
	return r ? -1 : 0;
}

uint64_t mk_thread_id(void) { return (uint64_t)pthread_self(); }
uint32_t mk_cpu_number(void) { return sched_getcpu() < 0 ? 0 : (uint32_t)sched_getcpu(); }
uint32_t mk_cpu_count(void) { return (uint32_t)sysconf(_SC_NPROCESSORS_ONLN); }
void mk_stack_mark(void) { }
uint32_t mk_stack_low(void) { return 0; }

/* mutexes: plain pthread mutexes. Sleeping on an event: each sleeper registers itself (with the caller's mutex
 * held, before releasing it, as XNU's assert_wait does), then waits on its own condition variable; mk_wakeup marks
 * and signals the sleepers registered for that event. */
struct mk_mutex { pthread_mutex_t m; };

mk_mutex *mk_mutex_alloc(void)
{
	mk_mutex *m = calloc(1, sizeof(*m));
	pthread_mutex_init(&m->m, NULL);
	return m;
}

void mk_mutex_free(mk_mutex *m)
{
	if (m) {
		pthread_mutex_destroy(&m->m);
		free(m);
	}
}

void mk_mutex_lock(mk_mutex *m) { pthread_mutex_lock(&m->m); }
int mk_mutex_trylock(mk_mutex *m) { return pthread_mutex_trylock(&m->m) == 0; }
void mk_mutex_unlock(mk_mutex *m) { pthread_mutex_unlock(&m->m); }

struct sleeper {
	struct sleeper *next;
	void *ev;
	int woken;
	pthread_mutex_t mx;
	pthread_cond_t cv;
};
static struct sleeper *sleepers;
static pthread_mutex_t sleepers_lock = PTHREAD_MUTEX_INITIALIZER;

int mk_mutex_sleep(mk_mutex *m, void *ev, uint64_t timeout_us)
{
	struct sleeper s = { .ev = ev };
	int woken;
	pthread_mutex_init(&s.mx, NULL);
	pthread_cond_init(&s.cv, NULL);
	pthread_mutex_lock(&sleepers_lock);
	s.next = sleepers;
	sleepers = &s;
	pthread_mutex_unlock(&sleepers_lock);
	pthread_mutex_unlock(&m->m);

	pthread_mutex_lock(&s.mx);
	if (timeout_us) {
		/* timeouts run in real time, shortened: a virtual-time test must not wait for them */
		struct timespec ts;
		uint64_t real = timeout_us > 20000 ? 20000 : timeout_us;
		clock_gettime(CLOCK_REALTIME, &ts);
		ts.tv_nsec += (long)(real * 1000);
		ts.tv_sec += ts.tv_nsec / 1000000000L;
		ts.tv_nsec %= 1000000000L;
		while (!s.woken && pthread_cond_timedwait(&s.cv, &s.mx, &ts) != ETIMEDOUT)
			;
		if (!s.woken)
			host_time_advance(timeout_us * 1000);
	} else {
		while (!s.woken)
			pthread_cond_wait(&s.cv, &s.mx);
	}
	woken = s.woken;
	pthread_mutex_unlock(&s.mx);

	pthread_mutex_lock(&sleepers_lock);
	for (struct sleeper **p = &sleepers; *p; p = &(*p)->next) {
		if (*p == &s) {
			*p = s.next;
			break;
		}
	}
	pthread_mutex_unlock(&sleepers_lock);
	pthread_cond_destroy(&s.cv);
	pthread_mutex_destroy(&s.mx);
	pthread_mutex_lock(&m->m);
	return woken;
}

void mk_wakeup(void *ev, int all)
{
	pthread_mutex_lock(&sleepers_lock);
	for (struct sleeper *s = sleepers; s; s = s->next) {
		if (s->ev != ev || s->woken)
			continue;
		pthread_mutex_lock(&s->mx);
		s->woken = 1;
		pthread_cond_signal(&s->cv);
		pthread_mutex_unlock(&s->mx);
		if (!all)
			break;
	}
	pthread_mutex_unlock(&sleepers_lock);
}

struct mk_rwlock { pthread_rwlock_t l; };
mk_rwlock *mk_rw_alloc(void)
{
	mk_rwlock *l = calloc(1, sizeof(*l));
	pthread_rwlock_init(&l->l, NULL);
	return l;
}
void mk_rw_free(mk_rwlock *l) { if (l) { pthread_rwlock_destroy(&l->l); free(l); } }
void mk_rw_read(mk_rwlock *l) { pthread_rwlock_rdlock(&l->l); }
void mk_rw_write(mk_rwlock *l) { pthread_rwlock_wrlock(&l->l); }
int mk_rw_try_read(mk_rwlock *l) { return pthread_rwlock_tryrdlock(&l->l) == 0; }
int mk_rw_try_write(mk_rwlock *l) { return pthread_rwlock_trywrlock(&l->l) == 0; }
void mk_rw_unlock_read(mk_rwlock *l) { pthread_rwlock_unlock(&l->l); }
void mk_rw_unlock_write(mk_rwlock *l) { pthread_rwlock_unlock(&l->l); }

/* one-shot timers: a thread per arming that waits out the delay (virtual time: at once) unless cancelled */
struct mk_timer {
	mk_thread_fn *fn;
	void *arg;
	pthread_mutex_t mx;
	unsigned gen;
	int pending, running;
	int threads;		/* armings whose thread has not finished: the last one frees a timer freed meanwhile */
	int freed;
};

mk_timer *mk_timer_alloc(mk_thread_fn *fn, void *arg)
{
	mk_timer *t = calloc(1, sizeof(*t));
	t->fn = fn;
	t->arg = arg;
	pthread_mutex_init(&t->mx, NULL);
	return t;
}

struct tarm { mk_timer *t; unsigned gen; uint64_t us; };
static void timer_done(mk_timer *t)
{
	int last;
	pthread_mutex_lock(&t->mx);
	last = !--t->threads && t->freed;
	pthread_mutex_unlock(&t->mx);
	if (last) {
		pthread_mutex_destroy(&t->mx);
		free(t);
	}
}

static void timer_thread(void *p)
{
	struct tarm a = *(struct tarm *)p;
	free(p);
	host_time_advance(a.us * 1000);
	pthread_mutex_lock(&a.t->mx);
	if (!a.t->pending || a.t->gen != a.gen) {
		pthread_mutex_unlock(&a.t->mx);
		timer_done(a.t);
		return;
	}
	a.t->pending = 0;
	a.t->running = 1;
	pthread_mutex_unlock(&a.t->mx);
	a.t->fn(a.t->arg);
	pthread_mutex_lock(&a.t->mx);
	a.t->running = 0;
	pthread_mutex_unlock(&a.t->mx);
	timer_done(a.t);
}

void mk_timer_arm(mk_timer *t, uint64_t us)
{
	struct tarm *a = malloc(sizeof(*a));
	pthread_mutex_lock(&t->mx);
	t->gen++;
	t->pending = 1;
	a->t = t;
	a->gen = t->gen;
	a->us = us;
	t->threads++;
	pthread_mutex_unlock(&t->mx);
	mk_thread_start(timer_thread, a);
}

int mk_timer_cancel(mk_timer *t)
{
	int was;
	pthread_mutex_lock(&t->mx);
	was = t->pending;
	t->pending = 0;
	t->gen++;
	pthread_mutex_unlock(&t->mx);
	return was;
}

void mk_timer_cancel_wait(mk_timer *t)
{
	mk_timer_cancel(t);
	for (;;) {
		int r;
		pthread_mutex_lock(&t->mx);
		r = t->running;
		pthread_mutex_unlock(&t->mx);
		if (!r)
			break;
		sched_yield();
	}
}

void mk_timer_free(mk_timer *t)
{
	/* an arming's thread may not have run yet (cancelled timers too): the last one frees it then */
	int now;
	if (!t)
		return;
	pthread_mutex_lock(&t->mx);
	t->pending = 0;
	t->gen++;
	t->freed = 1;
	now = !t->threads;
	pthread_mutex_unlock(&t->mx);
	if (now) {
		pthread_mutex_destroy(&t->mx);
		free(t);
	}
}

/* ---- PCI: fakegpu.c ---- */
mk_pci *mk_pci_find(uint32_t domain, uint8_t bus, uint8_t dev, uint8_t fn)
{
	(void)domain; (void)bus; (void)dev; (void)fn;
	return NULL;
}
void mk_pci_put(mk_pci *p) { (void)p; }
uint32_t mk_pci_read(mk_pci *p, uint32_t off, int width) { return fake_pci_read(p, off, width); }
void mk_pci_write(mk_pci *p, uint32_t off, uint32_t val, int width) { fake_pci_write(p, off, val, width); }

uint8_t mk_inb(uint16_t port) { (void)port; return 0xff; }
uint16_t mk_inw(uint16_t port) { (void)port; return 0xffff; }
uint32_t mk_inl(uint16_t port) { (void)port; return 0xffffffff; }
void mk_outb(uint16_t port, uint8_t v) { (void)port; (void)v; }
void mk_outw(uint16_t port, uint16_t v) { (void)port; (void)v; }
void mk_outl(uint16_t port, uint32_t v) { (void)port; (void)v; }

/* ---- platform ---- */
int mk_boot_screen(mk_screen *s) { (void)s; return 0; }
void mk_screen_hold(void) { }
void mk_screen_release(void) { }
void mk_screen_force_release(void) { }
void mk_random(void *buf, size_t n) { for (size_t i = 0; i < n; i++) ((uint8_t *)buf)[i] = (uint8_t)rand(); }
void mk_os_version(uint32_t *major, uint32_t *minor, uint32_t *build) { *major = 27; *minor = 3; *build = 0; }
void mk_breadcrumb(const char *stage) { mk_log("breadcrumb: %s", stage); }

#define TRACE_FN(name)                                  \
	void name(const char *fmt, ...)                 \
	{                                               \
		char b[512];                            \
		va_list ap;                             \
		va_start(ap, fmt);                      \
		vsnprintf(b, sizeof(b), fmt, ap);       \
		va_end(ap);                             \
		mk_log("%s: %s", #name, b);             \
	}
TRACE_FN(mk_trace)
TRACE_FN(mk_trace_error)
TRACE_FN(mk_trace_all)
TRACE_FN(mk_trace_pin)
TRACE_FN(mk_trace_pin_error)
void mk_trace_watch(int on) { (void)on; }
void mk_trace_sync(int on) { (void)on; }

/* ---- nouveau additions ---- */
/* the tests carry no NVIDIA firmware; host_firmware_add serves files a test made itself (the synthetic VBIOS, the
 * stand-in images of tests/host/fw_standin.c). Every request is recorded, served or not. */
#define FW_MAX 64
static struct { const char *name; const void *data; uint64_t size; } fw_files[FW_MAX];
static struct host_fw_request fw_reqs[256];
static int fw_nreqs;

void host_firmware_add(const char *name, const void *data, uint64_t size)
{
	for (int i = 0; i < FW_MAX; i++) {
		if (!fw_files[i].name || !strcmp(fw_files[i].name, name)) {
			fw_files[i].name = name;
			fw_files[i].data = data;
			fw_files[i].size = size;
			return;
		}
	}
	fprintf(stderr, "host: more than %d firmware files\n", FW_MAX);
	abort();
}

void host_firmware_remove(const char *name)
{
	for (int i = 0; i < FW_MAX; i++)
		if (fw_files[i].name && !strcmp(fw_files[i].name, name))
			fw_files[i].name = NULL;
}

const struct host_fw_request *host_firmware_requests(int *n, int clear)
{
	*n = fw_nreqs;
	if (clear)
		fw_nreqs = 0;
	return fw_reqs;
}

const void *host_firmware_lookup(const char *name, uint64_t *size)
{
	*size = 0;
	for (int i = 0; i < FW_MAX; i++) {
		if (fw_files[i].name && !strcmp(fw_files[i].name, name)) {
			*size = fw_files[i].size;
			return fw_files[i].data;
		}
	}
	return NULL;
}

static host_fw_provider *fw_provider;
void host_firmware_set_provider(host_fw_provider *fn) { fw_provider = fn; }

const void *mk_firmware_get(const char *name, uint64_t *size)
{
	if (fw_provider) {
		const void *data = fw_provider(name, size);
		if (fw_nreqs < 256) {
			snprintf(fw_reqs[fw_nreqs].name, sizeof(fw_reqs[0].name), "%s", name);
			fw_reqs[fw_nreqs++].size = data ? (int64_t)*size : -1;
		}
		return data;
	}
	for (int i = 0; i < FW_MAX; i++) {
		if (fw_files[i].name && !strcmp(fw_files[i].name, name)) {
			*size = fw_files[i].size;
			if (fw_nreqs < 256) {
				snprintf(fw_reqs[fw_nreqs].name, sizeof(fw_reqs[0].name), "%s", name);
				fw_reqs[fw_nreqs++].size = (int64_t)fw_files[i].size;
			}
			return fw_files[i].data;
		}
	}
	if (fw_nreqs < 256) {
		snprintf(fw_reqs[fw_nreqs].name, sizeof(fw_reqs[0].name), "%s", name);
		fw_reqs[fw_nreqs++].size = -1;
	}
	*size = 0;
	return NULL;
}
void mk_firmware_put(const void *data) { (void)data; }

int mk_irq_attach(mk_pci *p, mk_irq_fn *fn, void *arg) { return fake_irq_attach(p, fn, arg); }
void mk_irq_detach(mk_pci *p) { fake_irq_detach(p); }

void host_init(void)
{
	t0 = mk_now_ns();
	setvbuf(stdout, NULL, _IOLBF, 0);
}
