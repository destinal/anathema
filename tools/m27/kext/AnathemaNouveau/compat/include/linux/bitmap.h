/* SPDX-License-Identifier: MIT */
#ifndef ANV_LINUX_BITMAP_H
#define ANV_LINUX_BITMAP_H
#include <linux/bitops.h>
#include <linux/string.h>
#include <linux/slab.h>
#define DECLARE_BITMAP(name, bits) unsigned long name[BITS_TO_LONGS(bits)]
static inline void bitmap_zero(unsigned long *d, unsigned int n) { memset(d, 0, BITS_TO_LONGS(n) * sizeof(long)); }
static inline void bitmap_fill(unsigned long *d, unsigned int n)
{
	for (unsigned int i = 0; i < n; i++) __set_bit(i, d);
}
static inline void bitmap_copy(unsigned long *d, const unsigned long *s, unsigned int n)
{ memcpy(d, s, BITS_TO_LONGS(n) * sizeof(long)); }
void lk_bitmap_set(unsigned long *map, unsigned int start, unsigned int n);
void lk_bitmap_clear(unsigned long *map, unsigned int start, unsigned int n);
#define bitmap_set lk_bitmap_set
#define bitmap_clear lk_bitmap_clear
static inline bool bitmap_empty(const unsigned long *m, unsigned int n) { return find_first_bit(m, n) >= n; }
static inline bool bitmap_full(const unsigned long *m, unsigned int n) { return find_first_zero_bit(m, n) >= n; }
static inline unsigned int bitmap_weight(const unsigned long *m, unsigned int n)
{
	unsigned int w = 0;
	for (unsigned int i = 0; i < n; i++) w += test_bit(i, m);
	return w;
}
static inline void bitmap_or(unsigned long *d, const unsigned long *a, const unsigned long *b, unsigned int n)
{ for (unsigned int i = 0; i < BITS_TO_LONGS(n); i++) d[i] = a[i] | b[i]; }
static inline bool bitmap_and(unsigned long *d, const unsigned long *a, const unsigned long *b, unsigned int n)
{ unsigned long r = 0; for (unsigned int i = 0; i < BITS_TO_LONGS(n); i++) r |= (d[i] = a[i] & b[i]); return r != 0; }
static inline unsigned long *bitmap_zalloc(unsigned int n, gfp_t gfp) { return kcalloc(BITS_TO_LONGS(n), sizeof(long), gfp); }
static inline void bitmap_free(const unsigned long *m) { kfree(m); }
/* the first run of n clear bits at or after start, aligned to align_mask+1; >= size when none */
unsigned long lk_bitmap_find_next_zero_area(unsigned long *map, unsigned long size, unsigned long start,
					    unsigned int n, unsigned long align_mask);
#define bitmap_find_next_zero_area lk_bitmap_find_next_zero_area
#endif
