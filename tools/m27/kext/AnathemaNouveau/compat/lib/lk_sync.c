/* SPDX-License-Identifier: MIT */
/* The shim's locks and waits (see include/linux/lk_sync.h): a fixed table of mk_mutexes that threads park on,
 * hashed by the address they wait for. mk_mutex_sleep releases the bucket mutex while asleep and takes it back
 * before returning, so a condition checked under the bucket mutex cannot change unseen before the sleep starts. */
#include <linux/kernel.h>
#include <linux/lk_sync.h>
#include <linux/mutex.h>
#include <linux/refcount.h>

#define LK_BUCKETS 64
static mk_mutex *lk_buckets[LK_BUCKETS];
static int lk_buckets_ready;

int lk_sync_init(void)
{
	static int busy;
	if (__atomic_load_n(&lk_buckets_ready, __ATOMIC_ACQUIRE))
		return 0;
	/* first caller allocates; others wait (anv_device_create calls this before anything runs concurrently) */
	while (__atomic_exchange_n(&busy, 1, __ATOMIC_ACQUIRE))
		mk_yield();
	if (!lk_buckets_ready) {
		for (int i = 0; i < LK_BUCKETS; i++) {
			if (!(lk_buckets[i] = mk_mutex_alloc())) {
				mk_log("anv: lk_sync_init: out of memory");
				__atomic_store_n(&busy, 0, __ATOMIC_RELEASE);
				return -ENOMEM;
			}
		}
		__atomic_store_n(&lk_buckets_ready, 1, __ATOMIC_RELEASE);
	}
	__atomic_store_n(&busy, 0, __ATOMIC_RELEASE);
	return 0;
}

static mk_mutex *lk_bucket(const void *addr)
{
	uintptr_t a = (uintptr_t)addr;
	if (!__atomic_load_n(&lk_buckets_ready, __ATOMIC_ACQUIRE))
		lk_sync_init();
	a ^= a >> 7;
	a ^= a >> 13;
	return lk_buckets[(a >> 2) % LK_BUCKETS];
}

void lk_lock_slow(struct lk_lock *l)
{
	/* 2 marks "someone may be parked" so the unlocker knows to wake */
	int c = __atomic_exchange_n(&l->state, 2, __ATOMIC_ACQUIRE);
	while (c != 0) {
		mk_mutex *b = lk_bucket(l);
		mk_mutex_lock(b);
		if (__atomic_load_n(&l->state, __ATOMIC_RELAXED) == 2)
			mk_mutex_sleep(b, l, 0);
		mk_mutex_unlock(b);
		c = __atomic_exchange_n(&l->state, 2, __ATOMIC_ACQUIRE);
	}
}

void lk_unlock_slow(struct lk_lock *l)
{
	mk_mutex *b = lk_bucket(l);
	mk_mutex_lock(b);
	mk_wakeup(l, 0);
	mk_mutex_unlock(b);
}

int lk_park(unsigned int *seq, unsigned int seen, u64 timeout_us)
{
	mk_mutex *b = lk_bucket(seq);
	int r = 1;
	mk_mutex_lock(b);
	if (__atomic_load_n(seq, __ATOMIC_ACQUIRE) == seen)
		r = mk_mutex_sleep(b, seq, timeout_us);
	mk_mutex_unlock(b);
	return r;
}

void lk_unpark(unsigned int *seq)
{
	mk_mutex *b = lk_bucket(seq);
	__atomic_add_fetch(seq, 1, __ATOMIC_RELEASE);
	mk_mutex_lock(b);
	mk_wakeup(seq, 1);
	mk_mutex_unlock(b);
}

bool lk_read_trylock(struct lk_rwlock *l)
{
	int v = __atomic_load_n(&l->state, __ATOMIC_RELAXED);
	while (v >= 0) {
		if (__atomic_compare_exchange_n(&l->state, &v, v + 1, false, __ATOMIC_ACQUIRE, __ATOMIC_RELAXED))
			return true;
	}
	return false;
}

bool lk_write_trylock(struct lk_rwlock *l)
{
	int z = 0;
	return __atomic_compare_exchange_n(&l->state, &z, -1, false, __ATOMIC_ACQUIRE, __ATOMIC_RELAXED);
}

void lk_read_lock(struct lk_rwlock *l)
{
	for (;;) {
		unsigned int seen = __atomic_load_n(&l->seq, __ATOMIC_ACQUIRE);
		if (lk_read_trylock(l))
			return;
		lk_park(&l->seq, seen, 0);
	}
}

void lk_write_lock(struct lk_rwlock *l)
{
	for (;;) {
		unsigned int seen = __atomic_load_n(&l->seq, __ATOMIC_ACQUIRE);
		if (lk_write_trylock(l))
			return;
		lk_park(&l->seq, seen, 0);
	}
}

void lk_read_unlock(struct lk_rwlock *l)
{
	if (__atomic_sub_fetch(&l->state, 1, __ATOMIC_RELEASE) == 0)
		lk_unpark(&l->seq);
}

void lk_write_unlock(struct lk_rwlock *l)
{
	__atomic_store_n(&l->state, 0, __ATOMIC_RELEASE);
	lk_unpark(&l->seq);
}

bool refcount_dec_and_mutex_lock(refcount_t *r, struct mutex *lock)
{
	if (refcount_dec_not_one(r))
		return false;
	mutex_lock(lock);
	if (!refcount_dec_and_test(r)) {
		mutex_unlock(lock);
		return false;
	}
	return true;
}

bool refcount_dec_and_lock(refcount_t *r, struct lk_lock *lock)
{
	if (refcount_dec_not_one(r))
		return false;
	lk_lock(lock);
	if (!refcount_dec_and_test(r)) {
		lk_unlock(lock);
		return false;
	}
	return true;
}
