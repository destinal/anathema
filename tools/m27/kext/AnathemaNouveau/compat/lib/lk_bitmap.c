/* SPDX-License-Identifier: MIT */
/* Bit searching and bitmaps for the shim; idr/ida (growable pointer arrays). Own implementations. */
#include <linux/kernel.h>
#include <linux/bitmap.h>
#include <linux/idr.h>
#include <linux/slab.h>

unsigned long lk_find_next_bit(const unsigned long *a, unsigned long size, unsigned long off)
{
	while (off < size) {
		unsigned long w = a[BIT_WORD(off)] >> (off % BITS_PER_LONG);
		if (w) {
			off += __builtin_ctzl(w);
			return off < size ? off : size;
		}
		off = (BIT_WORD(off) + 1) * BITS_PER_LONG;
	}
	return size;
}

unsigned long lk_find_next_zero_bit(const unsigned long *a, unsigned long size, unsigned long off)
{
	while (off < size) {
		unsigned long w = ~a[BIT_WORD(off)] >> (off % BITS_PER_LONG);
		if (w) {
			off += __builtin_ctzl(w);
			return off < size ? off : size;
		}
		off = (BIT_WORD(off) + 1) * BITS_PER_LONG;
	}
	return size;
}

unsigned long lk_find_last_bit(const unsigned long *a, unsigned long size)
{
	unsigned long i = size;
	while (i--)
		if (test_bit(i, a))
			return i;
	return size;
}

void lk_bitmap_set(unsigned long *map, unsigned int start, unsigned int n)
{
	for (unsigned int i = 0; i < n; i++)
		__set_bit(start + i, map);
}

void lk_bitmap_clear(unsigned long *map, unsigned int start, unsigned int n)
{
	for (unsigned int i = 0; i < n; i++)
		__clear_bit(start + i, map);
}

unsigned long lk_bitmap_find_next_zero_area(unsigned long *map, unsigned long size, unsigned long start,
					    unsigned int n, unsigned long align_mask)
{
	for (;;) {
		unsigned long idx = lk_find_next_zero_bit(map, size, start), end, i;
		idx = (idx + align_mask) & ~align_mask;
		end = idx + n;
		if (end > size)
			return end;
		i = lk_find_next_bit(map, end, idx);
		if (i >= end)
			return idx;
		start = i + 1;
	}
}

/* ---- idr: slot i holds id base + i ---- */
static int lk_idr_grow(struct idr *idr, unsigned int need)
{
	unsigned int n = idr->size ? idr->size : 16;
	void **p;
	while (n < need)
		n *= 2;
	if (n == idr->size)
		return 0;
	if (!(p = kcalloc(n, sizeof(*p), GFP_KERNEL)))
		return -ENOMEM;
	if (idr->ptrs) {
		memcpy(p, idr->ptrs, idr->size * sizeof(*p));
		kfree(idr->ptrs);
	}
	idr->ptrs = p;
	idr->size = n;
	return 0;
}

static int lk_idr_alloc_from(struct idr *idr, void *ptr, unsigned int from, unsigned int end)
{
	unsigned int id;
	for (id = from; id < end; id++) {
		unsigned int i = id - idr->base;
		if (i >= idr->size && lk_idr_grow(idr, i + 1))
			return -ENOMEM;
		if (!idr->ptrs[i]) {
			idr->ptrs[i] = ptr;
			return id;
		}
	}
	return -ENOSPC;
}

int idr_alloc(struct idr *idr, void *ptr, int start, int end, gfp_t gfp)
{
	(void)gfp;
	if (start < (int)idr->base)
		start = idr->base;
	return lk_idr_alloc_from(idr, ptr, start, end > 0 ? (unsigned int)end : 0x80000000u);
}

int idr_alloc_cyclic(struct idr *idr, void *ptr, int start, int end, gfp_t gfp)
{
	unsigned int lim = end > 0 ? (unsigned int)end : 0x80000000u;
	int id;
	(void)gfp;
	if (start < (int)idr->base)
		start = idr->base;
	id = lk_idr_alloc_from(idr, ptr, max_t(unsigned int, idr->next, start), lim);
	if (id == -ENOSPC)
		id = lk_idr_alloc_from(idr, ptr, start, lim);
	if (id >= 0)
		idr->next = id + 1;
	return id;
}

void *idr_find(const struct idr *idr, unsigned long id)
{
	if (id < idr->base || id - idr->base >= idr->size)
		return NULL;
	return idr->ptrs[id - idr->base];
}

void *idr_remove(struct idr *idr, unsigned long id)
{
	void *p = idr_find(idr, id);
	if (p)
		idr->ptrs[id - idr->base] = NULL;
	return p;
}

void *idr_replace(struct idr *idr, void *ptr, unsigned long id)
{
	void *p = idr_find(idr, id);
	if (!p)
		return ERR_PTR(-ENOENT);
	idr->ptrs[id - idr->base] = ptr;
	return p;
}

void *idr_get_next(const struct idr *idr, int *nextid)
{
	for (unsigned int id = max_t(unsigned int, *nextid, idr->base); id - idr->base < idr->size; id++) {
		void *p = idr->ptrs[id - idr->base];
		if (p) {
			*nextid = id;
			return p;
		}
	}
	return NULL;
}

void idr_destroy(struct idr *idr)
{
	kfree(idr->ptrs);
	idr->ptrs = NULL;
	idr->size = 0;
}

/* ida stores a non-NULL marker in an idr */
int ida_alloc_range(struct ida *ida, unsigned int min, unsigned int max, gfp_t gfp)
{
	if (max >= 0x7fffffffu)
		max = 0x7ffffffeu;
	return idr_alloc(&ida->idr, (void *)1, min, max + 1, gfp);
}

void ida_free(struct ida *ida, unsigned int id)
{
	idr_remove(&ida->idr, id);
}
