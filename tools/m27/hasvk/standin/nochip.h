/* gen8 build of the stand-in: a HD 6000 that isn't there. Buffers are ordinary memory, and a batch is checked by AnathemaBDW's own
 * checker (check8.cpp) and then counts as done. Nothing is drawn: it shows what the kernel would take and refuse, not that it is
 * right. Syncs are real ones, of whatever render node this PC has. SPDX-License-Identifier: MIT */
#include <stdio.h>
#include <string.h>
#define CHIPSET 0x80
#define DRIVER AGPU_DRIVER_BROADWELL
struct Seg { uint64_t va, size; const void *p; };
extern const char *check8(const struct Seg *s, int n, uint64_t start, uint32_t bytes, uint32_t *at);

enum { NOGEM = 65536 };
static struct { char *p; uint64_t size; int fd; bool used, user; } gem[NOGEM];
static pthread_mutex_t gemLock = PTHREAD_MUTEX_INITIALIZER;
static uint32_t gemNew(uint64_t size, void *user)
{
	pthread_mutex_lock(&gemLock);
	uint32_t h = 1;
	while (h < NOGEM && gem[h].used) h++;
	int fd = h == NOGEM || user ? -1 : memfd_create("gem", MFD_CLOEXEC);
	if (h == NOGEM || (!user && (fd < 0 || ftruncate(fd, size)))) h = 0;
	else {
		gem[h].used = true; gem[h].user = user; gem[h].size = size; gem[h].fd = fd;
		gem[h].p = user ? user : mmap(NULL, size, PROT_READ, MAP_SHARED, fd, 0);
	}
	pthread_mutex_unlock(&gemLock);
	return h;
}
static int noExec(int fd, struct drm_i915_gem_execbuffer2 *e)
{
	const struct drm_i915_gem_exec_object2 *o = (void *)(uintptr_t)e->buffers_ptr;
	static struct Seg s[NOGEM];                             /* under the caller's lock */
	int n = e->buffer_count; uint32_t at = 0;
	for (int i = 0; i < n; i++) s[i] = (struct Seg){ o[i].offset, gem[o[i].handle].size, gem[o[i].handle].p };
	const char *no = check8(s, n, o[n - 1].offset + e->batch_start_offset, e->batch_len, &at);
	if (no) { fprintf(stderr, "standin: REFUSED at %x: %s\n", at, no); errno = EACCES; return -1; }
	const struct drm_i915_gem_execbuffer_ext_timeline_fences *x = (void *)(uintptr_t)e->cliprects_ptr;
	const struct drm_i915_gem_exec_fence *f = (void *)(uintptr_t)x->handles_ptr; uint64_t *v = (void *)(uintptr_t)x->values_ptr;
	for (uint64_t i = 0; i < x->fence_count; i++) {
		uint32_t h = f[i].handle;
		if (f[i].flags & I915_EXEC_FENCE_SIGNAL && drmSyncobjTimelineSignal(fd, &h, &v[i], 1)) { errno = EINVAL; return -1; }
	}
	return 0;
}
static int nochip(int fd, unsigned long r, void *a)
{
	switch (r) {
	case DRM_IOCTL_I915_GEM_CREATE: { struct drm_i915_gem_create *g = a; if ((g->handle = gemNew(g->size, NULL))) return 0; errno = ENOMEM; return -1; }
	case DRM_IOCTL_I915_GEM_USERPTR: { struct drm_i915_gem_userptr *g = a; if ((g->handle = gemNew(g->user_size, (void *)(uintptr_t)g->user_ptr))) return 0; errno = ENOMEM; return -1; }
	case DRM_IOCTL_I915_GEM_MMAP: {
		struct drm_i915_gem_mmap *m = a; void *p = mmap(NULL, m->size, PROT_READ | PROT_WRITE, MAP_SHARED, gem[m->handle].fd, 0);
		m->addr_ptr = (uintptr_t)p; return p == MAP_FAILED ? -1 : 0;
	}
	case DRM_IOCTL_GEM_CLOSE: {
		uint32_t h = ((struct drm_gem_close *)a)->handle;
		pthread_mutex_lock(&gemLock);
		if (!gem[h].user) munmap(gem[h].p, gem[h].size), close(gem[h].fd);
		gem[h].used = false;
		pthread_mutex_unlock(&gemLock); return 0;
	}
	case DRM_IOCTL_I915_GETPARAM: { struct drm_i915_getparam *g = a; *g->value = g->param == I915_PARAM_CHIPSET_ID ? 0x1626 : 9; return 0; }
	case DRM_IOCTL_I915_GEM_SET_TILING: ((struct drm_i915_gem_set_tiling *)a)->swizzle_mode = I915_BIT_6_SWIZZLE_NONE; return 0;
	case DRM_IOCTL_I915_GEM_CONTEXT_CREATE: ((struct drm_i915_gem_context_create *)a)->ctx_id = 1; return 0;
	case DRM_IOCTL_I915_GEM_CONTEXT_SETPARAM: case DRM_IOCTL_I915_GET_RESET_STATS: return 0;
	case DRM_IOCTL_I915_GEM_EXECBUFFER2: return noExec(fd, a);
	}
	errno = ENOTTY; return -1;
}
