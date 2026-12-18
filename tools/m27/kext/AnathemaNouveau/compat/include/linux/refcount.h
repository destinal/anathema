/* SPDX-License-Identifier: MIT */
/* Anathema Linux API shim: refcount_t (no saturation checking; a warning on underflow). */
#ifndef ANV_LINUX_REFCOUNT_H
#define ANV_LINUX_REFCOUNT_H
#include <linux/atomic.h>
#include <linux/bug.h>
struct mutex;
struct lk_lock;
typedef struct { atomic_t refs; } refcount_t;
#define REFCOUNT_INIT(n) { .refs = ATOMIC_INIT(n) }
static inline void refcount_set(refcount_t *r, int n) { atomic_set(&r->refs, n); }
static inline unsigned int refcount_read(const refcount_t *r) { return atomic_read(&r->refs); }
static inline void refcount_inc(refcount_t *r) { WARN_ON(atomic_fetch_add(1, &r->refs) == 0); }
static inline void refcount_add(int i, refcount_t *r) { atomic_add(i, &r->refs); }
static inline bool refcount_inc_not_zero(refcount_t *r) { return atomic_inc_not_zero(&r->refs); }
static inline bool refcount_dec_and_test(refcount_t *r)
{
	int n = atomic_dec_return(&r->refs);
	WARN_ON(n < 0);
	return n == 0;
}
static inline bool refcount_sub_and_test(int i, refcount_t *r) { return atomic_sub_return(i, &r->refs) == 0; }
static inline void refcount_dec(refcount_t *r) { WARN_ON(atomic_dec_return(&r->refs) <= 0); }
/* decrement unless that would drop the count to zero; true if it decremented */
static inline bool refcount_dec_not_one(refcount_t *r) { return atomic_add_unless(&r->refs, -1, 1); }
bool refcount_dec_and_mutex_lock(refcount_t *r, struct mutex *lock);
bool refcount_dec_and_lock(refcount_t *r, struct lk_lock *lock);
#endif
