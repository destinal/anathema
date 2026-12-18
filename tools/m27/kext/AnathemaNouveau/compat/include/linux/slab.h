/* SPDX-License-Identifier: MIT */
/* kmalloc and friends on mk_alloc. mk_free needs the size, so each block carries a 16-byte header with it. All
 * memory comes back zero-filled. */
#ifndef ANV_LINUX_SLAB_H
#define ANV_LINUX_SLAB_H
#include <linux/types.h>
#include <linux/gfp.h>
#include <linux/overflow.h>
#include <linux/err.h>
void *lk_kmalloc(size_t size, gfp_t gfp);
void lk_kfree(const void *p);
void *lk_krealloc(const void *p, size_t size, gfp_t gfp);
size_t lk_ksize(const void *p);
#define kmalloc(s, g) lk_kmalloc((s), (g))
#define kzalloc(s, g) lk_kmalloc((s), (g))
#define kmalloc_node(s, g, n) lk_kmalloc((s), (g))
#define kzalloc_node(s, g, n) lk_kmalloc((s), (g))
#define kfree(p) lk_kfree(p)
#define kfree_sensitive(p) lk_kfree(p)
#define krealloc(p, s, g) lk_krealloc((p), (s), (g))
#define ksize(p) lk_ksize(p)
static inline void *kmalloc_array(size_t n, size_t size, gfp_t gfp)
{
	size_t b;
	if (check_mul_overflow(n, size, &b)) return NULL;
	return lk_kmalloc(b, gfp);
}
#define kcalloc(n, s, g) kmalloc_array((n), (s), (g))
static inline void *krealloc_array(void *p, size_t n, size_t size, gfp_t gfp)
{
	size_t b;
	if (check_mul_overflow(n, size, &b)) return NULL;
	return lk_krealloc(p, b, gfp);
}
#define kvmalloc(s, g) lk_kmalloc((s), (g))
#define kvzalloc(s, g) lk_kmalloc((s), (g))
#define kvmalloc_array(n, s, g) kmalloc_array((n), (s), (g))
#define kvcalloc(n, s, g) kmalloc_array((n), (s), (g))
#define kvfree(p) lk_kfree(p)
#define kvrealloc(p, s, g) lk_krealloc((p), (s), (g))
/* newer type-directed allocators: kzalloc_obj(*p[, gfp]) */
#define kzalloc_obj(obj, ...) lk_kmalloc(sizeof(obj), __anv_gfp_default(__VA_ARGS__))
#define kmalloc_obj(obj, ...) lk_kmalloc(sizeof(obj), __anv_gfp_default(__VA_ARGS__))
#define kzalloc_objs(obj, n, ...) kmalloc_array((n), sizeof(obj), __anv_gfp_default(__VA_ARGS__))
#define __anv_gfp_default(...) __anv_gfp_pick(dummy, ##__VA_ARGS__, GFP_KERNEL)
#define __anv_gfp_pick(d, g, ...) (g)

struct kmem_cache { size_t size; const char *name; };
struct kmem_cache *lk_kmem_cache_create(const char *name, size_t size);
void lk_kmem_cache_destroy(struct kmem_cache *c);
#define kmem_cache_create(name, size, align, flags, ctor) lk_kmem_cache_create((name), (size))
#define KMEM_CACHE(s, flags) lk_kmem_cache_create(#s, sizeof(struct s))
#define kmem_cache_destroy(c) lk_kmem_cache_destroy(c)
#define kmem_cache_alloc(c, g) lk_kmalloc((c)->size, (g))
#define kmem_cache_zalloc(c, g) lk_kmalloc((c)->size, (g))
#define kmem_cache_free(c, p) lk_kfree(p)
#define SLAB_HWCACHE_ALIGN 0
#endif
