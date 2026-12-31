/* AnathemaHSW's user client on Linux's i915: answers the IOKit calls of hasvk's Anathema backend, so that the backend draws on a real
 * Haswell without macOS. Every bound buffer goes into each submit, pinned at its address: a missing or wrong bind shows as a GPU
 * page of zeros or an error, not as success. Checks each batch as macOS will (checkbatch.h). HSW_DUMP=DIR keeps the batches,
 * HSW_STAT=1 prints totals at exit. SPDX-License-Identifier: MIT */
#define _GNU_SOURCE
#include <IOKit/IOKitLib.h>
#include <drm/drm.h>
#include <drm/i915_drm.h>
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>
#include <xf86drm.h>
#include "NVClean/src/uapi/AnathemaGPU.h"
#ifdef GEN8
#define CHIPSET 0x80
#define DRIVER AGPU_DRIVER_BROADWELL
#else
#include "checkbatch.h"
#define CHIPSET 0x75
#define DRIVER AGPU_DRIVER_HASWELL
#endif
#ifdef NOCHIP
#include "nochip.h"
#endif

enum { MAXBO = 65536, MAXCONN = 64 };
struct Bo { uint32_t gem; uint64_t size, va, boOff, range; void *map; bool used; };
struct Conn { bool used, vm, lost; int fd; uint32_t ctx; pthread_mutex_t m; struct Bo *bo; uint32_t boTop, chan; };
static struct Conn conns[MAXCONN];
static pthread_mutex_t cm = PTHREAD_MUTEX_INITIALIZER;
static uint64_t nExec, nBytes, nCuts, nBad, nBoNow, nBoPeak;
static int dumpNo;

static void stat_(void) { const char *v = getenv("HSW_STAT"); if (v && *v) fprintf(stderr, "standin: %lu batches, %lu bytes, %lu cuts, %lu refused, %lu buffers at most, %lu left\n", nExec, nBytes, nCuts, nBad, nBoPeak, nBoNow); }
#ifdef NOCHIP
static int xioctl(int fd, unsigned long r, void *a) { return nochip(fd, r, a); }
#else
static int xioctl(int fd, unsigned long r, void *a) { int e; do e = ioctl(fd, r, a); while (e == -1 && (errno == EINTR || errno == EAGAIN)); return e; }
#endif
#ifdef NOCHIP
enum { NODE_ANY = 1 };
#else
enum { NODE_ANY = 0 };
#endif
static int openNode(void)
{
	for (int i = 128; i < 136; i++) {
		char p[64]; int id = 0;
		snprintf(p, sizeof p, "/dev/dri/renderD%d", i);
		int fd = open(p, O_RDWR | O_CLOEXEC);
		if (fd < 0) continue;
		struct drm_i915_getparam g = { .param = I915_PARAM_CHIPSET_ID, .value = &id };
		uint64_t timeline = 0;
		if (NODE_ANY && !drmGetCap(fd, DRM_CAP_SYNCOBJ_TIMELINE, &timeline) && timeline) return fd;
		if (!xioctl(fd, DRM_IOCTL_I915_GETPARAM, &g) && (id == 0x0412 || id == 0x0416 || id == 0x041a || id == 0x0402)) return fd;
		close(fd);
	}
	return -1;
}

void *IOServiceMatching(const char *n) { static int d; (void)n; return &d; }
void *IORegistryEntryIDMatching(uint64_t id) { static int d; return id == 1 ? &d : NULL; }
int IOServiceGetMatchingServices(unsigned p, void *m, unsigned *it) { (void)p; (void)m; *it = 100; return 0; }
unsigned IOServiceGetMatchingService(unsigned p, void *m) { (void)p; return m ? 1 : 0; }
static __thread int given;
unsigned IOIteratorNext(unsigned it) { (void)it; if (given++) return given = 0; int fd = openNode(); if (fd < 0) return given = 0; close(fd); return 1; }
int IOObjectRelease(unsigned o) { (void)o; return 0; }
int IORegistryEntryGetRegistryEntryID(unsigned s, uint64_t *id) { (void)s; *id = 1; return 0; }
void CFRelease(const void *p) { (void)p; }

int IOServiceOpen(unsigned s, unsigned t, uint32_t type, unsigned *out)
{
	(void)s; (void)t;
	if (type != AGPU_CLIENT_TYPE) return kIOReturnUnsupported;
	pthread_mutex_lock(&cm);
	static bool once;
	if (!once) once = true, atexit(stat_);
	int i = 1;
	while (i < MAXCONN && conns[i].used) i++;
	const char *lim = getenv("HSW_CONNS"); int open = 0;       /* HSW_CONNS=N: so many connections for the program, as the kext's AGPU_CONNECTIONS */
	for (int k = 1; k < MAXCONN; k++) open += conns[k].used;
	int rc = kIOReturnNoResources;
	if (i < MAXCONN && (!lim || open < atoi(lim))) {
		struct Conn *c = &conns[i];
		*c = (struct Conn){ .used = true, .fd = openNode() };
		struct drm_i915_gem_context_create cc = {0};
		if (c->fd < 0 || xioctl(c->fd, DRM_IOCTL_I915_GEM_CONTEXT_CREATE, &cc)) { c->used = false; rc = kIOReturnNoDevice; }
		else {
			struct drm_i915_gem_context_param p = { .ctx_id = cc.ctx_id, .param = I915_CONTEXT_PARAM_RECOVERABLE, .value = 0 };
			xioctl(c->fd, DRM_IOCTL_I915_GEM_CONTEXT_SETPARAM, &p);
			c->ctx = cc.ctx_id; c->bo = calloc(MAXBO, sizeof *c->bo); c->boTop = 1; pthread_mutex_init(&c->m, NULL);
			*out = i; rc = 0;
		}
	}
	pthread_mutex_unlock(&cm);
	return rc;
}
static struct Conn *conn(unsigned i) { return i && i < MAXCONN && conns[i].used ? &conns[i] : NULL; }
int IOServiceClose(unsigned i)
{
	struct Conn *c = conn(i);
	if (!c) return kIOReturnBadArgument;
	for (uint32_t k = 1; k < c->boTop; k++) if (c->bo[k].used) { if (c->bo[k].map) munmap(c->bo[k].map, c->bo[k].size); }
	close(c->fd); free(c->bo); c->used = false;
	return 0;
}
int IOConnectMapMemory64(unsigned i, uint32_t type, unsigned t, uint64_t *addr, uint64_t *size, uint32_t opt)
{
	(void)t; (void)opt;
	struct Conn *c = conn(i);
	uint32_t h = type - 1000;
	if (!c || !h || h >= MAXBO || !c->bo[h].used) return kIOReturnBadArgument;
	if (c->bo[h].map) { fprintf(stderr, "standin: buffer %u mapped twice\n", h); abort(); }
	struct drm_i915_gem_mmap m = { .handle = c->bo[h].gem, .size = c->bo[h].size };
	if (xioctl(c->fd, DRM_IOCTL_I915_GEM_MMAP, &m)) return kIOReturnNoMemory;
	c->bo[h].map = (void *)(uintptr_t)m.addr_ptr; *addr = m.addr_ptr; *size = c->bo[h].size;
	return 0;
}
int IOConnectUnmapMemory64(unsigned i, uint32_t type, unsigned t, uint64_t a)
{
	(void)t;
	struct Conn *c = conn(i);
	uint32_t h = type - 1000;
	if (!c || h >= MAXBO || !c->bo[h].map || (uint64_t)(uintptr_t)c->bo[h].map != a) { fprintf(stderr, "standin: bad unmap\n"); abort(); }
	munmap(c->bo[h].map, c->bo[h].size); c->bo[h].map = NULL;
	return 0;
}

static int bind(struct Conn *c, const struct agpu_vm_bind *b)
{
	const struct agpu_vm_bind_op *op = (void *)(uintptr_t)b->op_ptr;
	if (b->flags || b->wait_count || b->sig_count) return kIOReturnUnsupported;
	for (uint32_t k = 0; k < b->op_count; k++) {
		const struct agpu_vm_bind_op *o = &op[k];
		if ((o->addr | o->range | o->bo_offset) & 4095 || !o->range || o->flags || o->addr + o->range > 1ull << 31) return kIOReturnBadArgument;
		for (uint32_t h = 1; h < c->boTop; h++) {
			struct Bo *x = &c->bo[h];
			if (!x->used || !x->range || x->va + x->range <= o->addr || x->va >= o->addr + o->range) continue;
			if (o->op == AGPU_VM_BIND_OP_MAP) { fprintf(stderr, "standin: bind %lx+%lx over buffer %u at %lx+%lx\n", o->addr, o->range, h, x->va, x->range); return kIOReturnExclusiveAccess; }
			if (x->va != o->addr || x->range != o->range) { fprintf(stderr, "standin: part of a buffer unbound\n"); return kIOReturnBadArgument; }
			x->range = 0;
		}
		if (o->op == AGPU_VM_BIND_OP_MAP) {
			if (!o->handle || o->handle >= c->boTop || !c->bo[o->handle].used || c->bo[o->handle].range || o->bo_offset || o->range != c->bo[o->handle].size) return kIOReturnBadArgument;
			c->bo[o->handle].va = o->addr; c->bo[o->handle].range = o->range;
		}
	}
	return 0;
}

static int waitSubmitted(struct Conn *c, uint32_t h, uint64_t v)
{
	return drmSyncobjTimelineWait(c->fd, &h, &v, 1, INT64_MAX, DRM_SYNCOBJ_WAIT_FLAGS_WAIT_FOR_SUBMIT | DRM_SYNCOBJ_WAIT_FLAGS_WAIT_AVAILABLE, NULL);
}
static int submit(struct Conn *c, const struct agpu_exec_push *p, const struct agpu_exec *e, bool first, bool last)
{
	static struct drm_i915_gem_exec_object2 *obj;           /* one at a time: under the caller's lock */
	if (!obj) obj = calloc(MAXBO, sizeof *obj);
	uint32_t n = 0, batch = 0;
	for (uint32_t h = 1; h < c->boTop; h++) {
		struct Bo *x = &c->bo[h];
		if (!x->used || !x->range) continue;
		if (p && p->va >= x->va && p->va + p->va_len <= x->va + x->range) { batch = h; continue; }
		obj[n++] = (struct drm_i915_gem_exec_object2){ .handle = x->gem, .offset = x->va, .flags = EXEC_OBJECT_PINNED | EXEC_OBJECT_WRITE };
	}
	if (!batch) { fprintf(stderr, "standin: batch at %lx+%x isn't bound\n", p->va, p->va_len); return kIOReturnBadArgument; }
	struct Bo *x = &c->bo[batch];
	obj[n++] = (struct drm_i915_gem_exec_object2){ .handle = x->gem, .offset = x->va, .flags = EXEC_OBJECT_PINNED };
	uint32_t *d = x->map ? (uint32_t *)((char *)x->map + (p->va - x->va)) : NULL, cuts = 0, at = 0;
	char why[96];
#ifndef GEN8
	if (d) {
		const char *no = checkBatch(d, p->va_len / 4, &cuts, &at, why, sizeof why);
		if (no) { fprintf(stderr, "standin: REFUSED batch %lu at dword %u: %s\n", nExec, at, no); nBad++; return kIOReturnNotPrivileged; }
	}
#else
	(void)at; (void)why;
#endif
	if (d) {
		const char *dir = getenv("HSW_DUMP");
		if (dir && *dir && dumpNo < 4096) {
			char f[512]; snprintf(f, sizeof f, "%s/%d-%04d-%08lx.bin", dir, getpid(), dumpNo++, p->va);
			FILE *o = fopen(f, "wb"); if (o) { fwrite(d, 1, p->va_len, o); fclose(o); }
		}
	}
	nExec++; nBytes += p->va_len; nCuts += cuts;
	const struct agpu_sync *w = (void *)(uintptr_t)e->wait_ptr, *s = (void *)(uintptr_t)e->sig_ptr;
	uint32_t nw = first ? e->wait_count : 0, ns = last ? e->sig_count : 0, k = 0;
	struct drm_i915_gem_exec_fence f[nw + ns + 1];
	uint64_t v[nw + ns + 1];
	for (uint32_t i = 0; i < nw; i++, k++) {
		f[k] = (struct drm_i915_gem_exec_fence){ .handle = w[i].handle, .flags = I915_EXEC_FENCE_WAIT };
		v[k] = w[i].flags & AGPU_SYNC_TIMELINE ? w[i].timeline_value : 1;
		waitSubmitted(c, f[k].handle, v[k]);
	}
	for (uint32_t i = 0; i < ns; i++, k++) {
		f[k] = (struct drm_i915_gem_exec_fence){ .handle = s[i].handle, .flags = I915_EXEC_FENCE_SIGNAL };
		v[k] = s[i].flags & AGPU_SYNC_TIMELINE ? s[i].timeline_value : 1;
	}
	struct drm_i915_gem_execbuffer_ext_timeline_fences ext = { .base.name = DRM_I915_GEM_EXECBUFFER_EXT_TIMELINE_FENCES, .fence_count = k, .handles_ptr = (uintptr_t)f, .values_ptr = (uintptr_t)v };
	struct drm_i915_gem_execbuffer2 eb = { .buffers_ptr = (uintptr_t)obj, .buffer_count = n, .batch_start_offset = p->va - x->va, .batch_len = p->va_len,
		.cliprects_ptr = (uintptr_t)&ext, .flags = I915_EXEC_RENDER | I915_EXEC_NO_RELOC | I915_EXEC_USE_EXTENSIONS, .rsvd1 = c->ctx };
	if (xioctl(c->fd, DRM_IOCTL_I915_GEM_EXECBUFFER2, &eb)) {
		if (errno == EACCES) { nBad++; return NODE_ANY ? kIOReturnBadArgument : kIOReturnNotPrivileged; }   /* as the kext answers a refused batch */
		if (errno == EIO) { c->lost = true; return kIOReturnNoDevice; }
		fprintf(stderr, "standin: execbuffer: %m (%u buffers)\n", n);
		return (int)0xe00002ca;
	}
	return 0;
}
/* the L3 split and atomics as AnathemaHSW sets them for everybody (hgt_regs.h) */
static int l3(struct Conn *c)
{
	uint32_t b[] = { 0x7a000003, 1 << 20 | 1 << 5, 0, 0, 0, 0x7a000003, 1 << 10 | 1 << 11 | 1 << 3 | 1 << 2, 0, 0, 0, 0x7a000003, 1 << 20 | 1 << 5, 0, 0, 0,
		0x11000005, 0xb010, 0xc << 19 | 4 << 14, 0xb020, 1 | 16 << 1 | 1 << 7 | 16 << 14 | 16 << 21, 0xb024, 0, 0x11000003, 0xb038, 1 << 27, 0xe49c, 1 << 22 | 1 << 6, 0x05000000 };
	const char *how = getenv("HSW_L3");                     /* to compare: "none" as i915 leaves it, "atomics" with atomics in L3 as Mesa has them */
	if (how && !strcmp(how, "none")) return 0;
	if (how && !strcmp(how, "atomics")) { b[24] = 0; b[26] = 1 << 22; }
	struct drm_i915_gem_create g = { .size = 4096 };
	if (xioctl(c->fd, DRM_IOCTL_I915_GEM_CREATE, &g)) return -1;
	struct drm_i915_gem_pwrite w = { .handle = g.handle, .size = sizeof b, .data_ptr = (uintptr_t)b };
	struct drm_i915_gem_exec_object2 o = { .handle = g.handle };
	struct drm_i915_gem_execbuffer2 eb = { .buffers_ptr = (uintptr_t)&o, .buffer_count = 1, .batch_len = sizeof b, .flags = I915_EXEC_RENDER, .rsvd1 = c->ctx };
	int e = xioctl(c->fd, DRM_IOCTL_I915_GEM_PWRITE, &w) || xioctl(c->fd, DRM_IOCTL_I915_GEM_EXECBUFFER2, &eb) ? -1 : 0;
	struct drm_gem_close cl = { .handle = g.handle };
	xioctl(c->fd, DRM_IOCTL_GEM_CLOSE, &cl);
	return e;
}

static int call(unsigned i, uint32_t sel, const uint64_t *in, uint32_t nin, const void *is, size_t isz, uint64_t *out, uint32_t *nout, void *os, size_t *osz)
{
	struct Conn *c = conn(i);
	(void)nout;
	if (!c) return kIOReturnNotAttached;
	switch (sel) {
	case AGPU_GETPARAM:
		switch (in[0]) {
		case AGPU_PARAM_ABI_VERSION: *out = AGPU_ABI_VERSION; return 0;
		case AGPU_PARAM_DRIVER: *out = DRIVER; return 0;
		case AGPU_PARAM_FEATURES: *out = AGPU_FEATURE_SYNC_TIMELINE | AGPU_FEATURE_SYNC_EXPORT | AGPU_FEATURE_SYNC_TRANSFER | AGPU_FEATURE_WAIT_SUBMITTED | AGPU_FEATURE_ASYNC_BIND | AGPU_FEATURE_EXEC | AGPU_FEATURE_USER_MEMORY; return 0;
		case AGPU_PARAM_VA_BITS: *out = 31; return 0;
		case AGPU_PARAM_SYNC_MAX: *out = 256; return 0;
		case 0x10b: {                                   /* bit 6 swizzling: i915 turns it on when both memory channels are alike */
			struct drm_i915_gem_create g = { .size = 4096 };
			xioctl(c->fd, DRM_IOCTL_I915_GEM_CREATE, &g);
			struct drm_i915_gem_set_tiling s = { .handle = g.handle, .tiling_mode = I915_TILING_X, .stride = 512 };
			xioctl(c->fd, DRM_IOCTL_I915_GEM_SET_TILING, &s);
			struct drm_gem_close cl = { .handle = g.handle };
			xioctl(c->fd, DRM_IOCTL_GEM_CLOSE, &cl);
			*out = s.swizzle_mode != I915_BIT_6_SWIZZLE_NONE; return 0;
		}
		default: return kIOReturnBadArgument;
		}
	case AGPU_DEVICE_INFO: {
		struct agpu_device_info *o = os; int id = 0, rev = 0;
		struct drm_i915_getparam g = { .param = I915_PARAM_CHIPSET_ID, .value = &id }, r = { .param = I915_PARAM_REVISION, .value = &rev };
		xioctl(c->fd, DRM_IOCTL_I915_GETPARAM, &g); xioctl(c->fd, DRM_IOCTL_I915_GETPARAM, &r);
		*o = (struct agpu_device_info){ .chipset = CHIPSET, .platform = AGPU_PLATFORM_IGP, .vendor_id = 0x8086, .device_id = id, .pci_dev = 2, .revision = rev };
		return 0;
	}
	case AGPU_VM_INIT: if (c->vm) return kIOReturnExclusiveAccess; c->vm = true; return 0;
	case AGPU_CHANNEL_ALLOC:
		if (!c->vm) return kIOReturnNotReady;
		if (!NODE_ANY && DRIVER == AGPU_DRIVER_HASWELL && l3(c)) return (int)0xe00002ca;
		memcpy(os, is, isz); ((struct agpu_channel_alloc *)os)->channel = c->chan = 1; return 0;
	case AGPU_SYNC_CREATE: {
		uint32_t h;
		if (drmSyncobjCreate(c->fd, 0, &h)) return kIOReturnNoResources;
		if (in[0]) { uint64_t v = in[0]; drmSyncobjTimelineSignal(c->fd, &h, &v, 1); }
		*out = h; return 0;
	}
	case AGPU_SYNC_DESTROY: return drmSyncobjDestroy(c->fd, in[0]) ? kIOReturnBadArgument : 0;
	case AGPU_SYNC_RESET: return drmSyncobjReset(c->fd, is, isz / 4) ? kIOReturnBadArgument : 0;
	case AGPU_SYNC_QUERY: return drmSyncobjQuery(c->fd, (uint32_t *)is, os, isz / 4) ? kIOReturnBadArgument : 0;
	case AGPU_SYNC_SIGNAL: {
		const struct agpu_sync_point *p = is;
		for (uint32_t k = 0; k < isz / sizeof *p; k++) {
			uint32_t h = p[k].handle; uint64_t now = 0, v = p[k].value;
			drmSyncobjQuery(c->fd, &h, &now, 1);
			if (now < v && drmSyncobjTimelineSignal(c->fd, &h, &v, 1)) return kIOReturnBadArgument;
		}
		return 0;
	}
	case AGPU_SYNC_TRANSFER: {
		const struct agpu_sync_transfer *t = is;
		return drmSyncobjTransfer(c->fd, t->dst_handle, t->dst_point ? t->dst_point : 1, t->src_handle, t->src_point ? t->src_point : 1, 0) ? kIOReturnBadArgument : 0;
	}
	case AGPU_SYNC_WAIT: {
		const struct agpu_sync_wait *w = is; const struct agpu_sync_point *p = (void *)(w + 1);
		uint32_t h[w->count + 1], first = 0; uint64_t v[w->count + 1];
		for (uint32_t k = 0; k < w->count; k++) h[k] = p[k].handle, v[k] = p[k].value;
		struct timespec ts; clock_gettime(CLOCK_MONOTONIC, &ts);
		int64_t now = ts.tv_sec * 1000000000ll + ts.tv_nsec, t = w->timeout_ns > (uint64_t)(INT64_MAX - now) ? INT64_MAX : now + (int64_t)w->timeout_ns;
		int e = drmSyncobjTimelineWait(c->fd, h, v, w->count, t, DRM_SYNCOBJ_WAIT_FLAGS_WAIT_FOR_SUBMIT | (w->flags & AGPU_SYNC_WAIT_ALL ? DRM_SYNCOBJ_WAIT_FLAGS_WAIT_ALL : 0) |
			(w->flags & AGPU_SYNC_WAIT_SUBMITTED ? DRM_SYNCOBJ_WAIT_FLAGS_WAIT_AVAILABLE : 0), &first);
		if (e == -ETIME) return kIOReturnTimeout;
		if (e) return e == -EINTR ? kIOReturnAborted : kIOReturnBadArgument;
		if (out) *out = first;
		return 0;
	}
	}
	int rc = kIOReturnUnsupported;
	pthread_mutex_lock(&c->m);
	switch (sel) {
	case AGPU_BO_NEW: {
		const struct agpu_bo_new *q = is; struct agpu_bo_new *o = os;
		struct drm_i915_gem_create g = { .size = (q->info.size + 4095) & ~4095ull };
		uint32_t h = 1;
		if (!c->vm) { rc = kIOReturnNotReady; break; }
		while (h < c->boTop && c->bo[h].used) h++;
		if (h == MAXBO || xioctl(c->fd, DRM_IOCTL_I915_GEM_CREATE, &g)) { rc = kIOReturnNoMemory; break; }
		if (h == c->boTop) c->boTop++;
		c->bo[h] = (struct Bo){ .gem = g.handle, .size = g.size, .used = true };
		*o = *q; o->info.handle = h; o->info.size = g.size; o->info.map_handle = 1000 + h; o->info.offset = 0;
		if (++nBoNow > nBoPeak) nBoPeak = nBoNow;
		rc = 0; break;
	}
	case AGPU_BO_FROM_USER: {
		const struct agpu_bo_from_user *q = is; struct agpu_bo_info *o = os;
		struct drm_i915_gem_userptr g = { .user_ptr = q->address, .user_size = q->size, .flags = I915_USERPTR_PROBE };
		uint32_t h = 1;
		if (!c->vm) { rc = kIOReturnNotReady; break; }
		while (h < c->boTop && c->bo[h].used) h++;
		if (h == MAXBO || (q->address | q->size) & 4095 || xioctl(c->fd, DRM_IOCTL_I915_GEM_USERPTR, &g)) { rc = kIOReturnBadArgument; break; }
		if (h == c->boTop) c->boTop++;
		c->bo[h] = (struct Bo){ .gem = g.handle, .size = q->size, .used = true };
		*o = (struct agpu_bo_info){ .handle = h, .size = q->size, .domain = AGPU_BO_DOMAIN_GART | AGPU_BO_DOMAIN_USER };
		if (++nBoNow > nBoPeak) nBoPeak = nBoNow;
		rc = 0; break;
	}
	case AGPU_BO_CLOSE: {
		uint32_t h = (uint32_t)in[0];
		if (!nin || !h || h >= c->boTop || !c->bo[h].used) { rc = kIOReturnBadArgument; break; }
		if (c->bo[h].map || c->bo[h].range) fprintf(stderr, "standin: buffer %u closed while %s\n", h, c->bo[h].map ? "mapped" : "bound");
		struct drm_gem_close g = { .handle = c->bo[h].gem };
		xioctl(c->fd, DRM_IOCTL_GEM_CLOSE, &g);
		c->bo[h] = (struct Bo){0}; nBoNow--;
		rc = 0; break;
	}
	case AGPU_VM_BIND: rc = bind(c, is); break;
	case AGPU_EXEC: {
		const struct agpu_exec *e = is; const struct agpu_exec_push *p = (void *)(uintptr_t)e->push_ptr;
		struct drm_i915_reset_stats rs = { .ctx_id = c->ctx };
		if (e->channel != c->chan) { rc = kIOReturnBadArgument; break; }
		if (!xioctl(c->fd, DRM_IOCTL_I915_GET_RESET_STATS, &rs) && (rs.batch_active || rs.batch_pending)) c->lost = true;
		if (c->lost) { rc = kIOReturnNoDevice; break; }
		if (!e->push_count) { rc = e->wait_count || e->sig_count ? kIOReturnUnsupported : 0; break; }
		bool bad = false;
		for (uint32_t i = 0; !bad && i < e->push_count; i++)    /* the kernel's own rule, before any checker: a chained batch comes with length 0 */
			if ((p[i].va | p[i].va_len) & 3 || !p[i].va_len || p[i].va_len >= 1u << 23) { fprintf(stderr, "standin: REFUSED at %lx: length %u\n", (unsigned long)p[i].va, p[i].va_len); bad = true; nBad++; }
		if (bad) { rc = kIOReturnBadArgument; break; }
		static pthread_mutex_t sm = PTHREAD_MUTEX_INITIALIZER;
		pthread_mutex_lock(&sm);
		rc = 0;
		{       /* HSW_BUSY=N: every Nth job is turned away as busy, up to 8 times, as the kernel does while a signal is pending */
			static int busyEvery = -1; static uint32_t left; static uint64_t calls, busy;
			if (busyEvery < 0) { const char *v = getenv("HSW_BUSY"); busyEvery = v ? atoi(v) : 0; }
			if (busyEvery) {
				if (left) { if (--left) rc = kIOReturnBusy; }
				else if (!(++calls % busyEvery)) { left = 1 + ++busy % 8; rc = kIOReturnBusy; if (!(busy & (busy - 1))) fprintf(stderr, "standin: busy %lu\n", busy); }
			}
		}
		{       /* HSW_REFUSE=N: the Nth job is refused as the kernel refuses a batch: an error, nothing run, no sync signalled, the channel still good */
			static int refuse = -1; static int jobs;
			if (refuse < 0) { const char *v = getenv("HSW_REFUSE"); refuse = v ? atoi(v) : 0; }
			if (!rc && refuse && ++jobs == refuse) { fprintf(stderr, "standin: job %d refused as asked\n", jobs); rc = kIOReturnBadArgument; nBad++; }
		}
		for (uint32_t k = 0; !rc && k < e->push_count; k++) rc = submit(c, &p[k], e, !k, k + 1 == e->push_count);
		pthread_mutex_unlock(&sm);
		break;
	}
	}
	(void)osz;
	pthread_mutex_unlock(&c->m);
	return rc;
}

int IOConnectCallMethod(unsigned i, uint32_t sel, const uint64_t *in, uint32_t nin, const void *is, size_t isz, uint64_t *out, uint32_t *nout, void *os, size_t *osz)
{
	int rc = call(i, sel, in, nin, is, isz, out, nout, os, osz), e = errno;
	static int trace = -1;
	if (trace < 0) trace = getenv("HSW_TRACE") ? atoi(getenv("HSW_TRACE")) : 0;
	if (trace > 1 || (trace && rc)) fprintf(stderr, "standin: call %02x: %x (%s)\n", sel, (unsigned)rc, rc ? strerror(e) : "ok");
	return rc;
}
