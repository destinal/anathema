/* SPDX-License-Identifier: MIT */
/* kmalloc on mk_alloc: a 16-byte header in front of each block holds its size (mk_free needs it) and a tag that
 * catches frees of pointers that did not come from here. */
#include <linux/kernel.h>
#include <linux/slab.h>

#define LK_KMALLOC_TAG 0x616e766b6d656d31ULL	/* "anvkmem1" */
struct lk_khdr { size_t size; u64 tag; };

void *lk_kmalloc(size_t size, gfp_t gfp)
{
	struct lk_khdr *h;
	(void)gfp;
	if (size > ((size_t)1 << 40))
		return NULL;
	h = mk_alloc(size + sizeof(*h));
	if (!h)
		return NULL;
	h->size = size;
	h->tag = LK_KMALLOC_TAG;
	return h + 1;
}

static struct lk_khdr *lk_khdr(const void *p)
{
	struct lk_khdr *h = (struct lk_khdr *)p - 1;
	if (h->tag != LK_KMALLOC_TAG) {
		mk_log("anv: kfree/ksize of a pointer kmalloc did not return: %p", p);
		mk_backtrace();
		return NULL;
	}
	return h;
}

void lk_kfree(const void *p)
{
	struct lk_khdr *h;
	if (!p || IS_ERR(p))
		return;
	if (!(h = lk_khdr(p)))
		return;
	h->tag = 0;
	mk_free(h, h->size + sizeof(*h));
}

size_t lk_ksize(const void *p)
{
	struct lk_khdr *h = p ? lk_khdr(p) : NULL;
	return h ? h->size : 0;
}

void *lk_krealloc(const void *p, size_t size, gfp_t gfp)
{
	size_t old = p ? lk_ksize(p) : 0;
	void *n;
	if (p && size <= old)
		return (void *)p;
	if (!(n = lk_kmalloc(size, gfp)))
		return NULL;
	if (p) {
		mk_memcpy(n, p, old);
		lk_kfree(p);
	}
	return n;
}

struct kmem_cache *lk_kmem_cache_create(const char *name, size_t size)
{
	struct kmem_cache *c = lk_kmalloc(sizeof(*c), GFP_KERNEL);
	if (c) {
		c->size = size;
		c->name = name;
	}
	return c;
}

void lk_kmem_cache_destroy(struct kmem_cache *c)
{
	lk_kfree(c);
}
