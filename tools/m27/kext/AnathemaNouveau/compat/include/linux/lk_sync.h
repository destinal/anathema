/* SPDX-License-Identifier: MIT */
/* Anathema Linux API shim: the lock and wait primitives under mutex.h, spinlock.h, rwlock.h, rwsem.h, wait.h and
 * completion.h.
 *
 * Every Linux lock here is a sleeping lock (mk.h has no spinning, interrupt-disabling lock and nvkm's interrupt
 * handler runs on a thread). Linux locks need no destructor and are often embedded in structures that are freed
 * without one, and DEFINE_MUTEX/DEFINE_SPINLOCK make them statically, so they cannot each own an mk_mutex. Instead a
 * lock is one word in the structure, taken with an atomic compare-and-swap when free; a thread that has to wait
 * parks on a small fixed table of mk_mutexes hashed by the word's address (mk_mutex_sleep/mk_wakeup on that
 * address), the way futexes work. Zero-filled memory is an unlocked lock. */
#ifndef ANV_LINUX_LK_SYNC_H
#define ANV_LINUX_LK_SYNC_H
#include <linux/types.h>
#include <linux/compiler.h>

/* 0: free, 1: held, 2: held and someone may be parked on it */
struct lk_lock { int state; };
void lk_lock_slow(struct lk_lock *l);
void lk_unlock_slow(struct lk_lock *l);
static inline void lk_lock(struct lk_lock *l)
{
	int z = 0;
	if (!__atomic_compare_exchange_n(&l->state, &z, 1, false, __ATOMIC_ACQUIRE, __ATOMIC_RELAXED))
		lk_lock_slow(l);
}
static inline bool lk_trylock(struct lk_lock *l)
{
	int z = 0;
	return __atomic_compare_exchange_n(&l->state, &z, 1, false, __ATOMIC_ACQUIRE, __ATOMIC_RELAXED);
}
static inline void lk_unlock(struct lk_lock *l)
{
	if (__atomic_exchange_n(&l->state, 0, __ATOMIC_RELEASE) == 2)
		lk_unlock_slow(l);
}
static inline bool lk_is_locked(const struct lk_lock *l) { return __atomic_load_n(&l->state, __ATOMIC_RELAXED) != 0; }

/* readers/writer lock: count of readers, or -1 while a writer holds it; seq moves whenever it may have become
 * free (waiters park on it) */
struct lk_rwlock { int state; unsigned int seq; };
void lk_read_lock(struct lk_rwlock *l);
void lk_read_unlock(struct lk_rwlock *l);
void lk_write_lock(struct lk_rwlock *l);
void lk_write_unlock(struct lk_rwlock *l);
bool lk_read_trylock(struct lk_rwlock *l);
bool lk_write_trylock(struct lk_rwlock *l);

/* Park until *seq differs from seen (or timeout_us passes; 0: no limit). 1 if woken or already changed, 0 on
 * timeout. lk_unpark bumps *seq and wakes every thread parked on it. */
int lk_park(unsigned int *seq, unsigned int seen, u64 timeout_us);
void lk_unpark(unsigned int *seq);

/* Called by anv_* entry points once, before any lock is contended (also done lazily). */
int lk_sync_init(void);
#endif
