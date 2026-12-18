/* SPDX-License-Identifier: MIT */
/* Wait queues: a generation counter that wake_up bumps. A waiter reads the counter, tests its condition without any
 * shim lock held (it may take locks itself), and parks only if the counter has not moved since; so a wake-up between
 * the test and the park is never lost. Timeouts are in jiffies (HZ = 1000: milliseconds). */
#ifndef ANV_LINUX_WAIT_H
#define ANV_LINUX_WAIT_H
#include <linux/lk_sync.h>
#include <linux/jiffies.h>
#include <linux/math.h>
#include <linux/spinlock.h>
typedef struct wait_queue_head { unsigned int seq; } wait_queue_head_t;
#define __WAIT_QUEUE_HEAD_INITIALIZER(name) { 0 }
#define DECLARE_WAIT_QUEUE_HEAD(name) wait_queue_head_t name = { 0 }
#define init_waitqueue_head(wq) ((wq)->seq = 0)
#define wake_up(wq) lk_unpark(&(wq)->seq)
#define wake_up_all(wq) lk_unpark(&(wq)->seq)
#define wake_up_interruptible(wq) lk_unpark(&(wq)->seq)
#define wake_up_interruptible_all(wq) lk_unpark(&(wq)->seq)
#define wake_up_process(t) do { } while (0)
static inline bool waitqueue_active(wait_queue_head_t *wq) { (void)wq; return true; }

#define wait_event(wq, cond) do {                                                        \
	for (;;) {                                                                       \
		unsigned int __seen = __atomic_load_n(&(wq).seq, __ATOMIC_ACQUIRE);       \
		if (cond) break;                                                         \
		lk_park(&(wq).seq, __seen, 0);                                           \
	}                                                                                \
} while (0)
#define wait_event_interruptible(wq, cond) ({ wait_event(wq, cond); 0; })
#define wait_event_killable(wq, cond) ({ wait_event(wq, cond); 0; })
/* remaining jiffies (at least 1) when cond became true, 0 on timeout */
#define wait_event_timeout(wq, cond, timeout) ({                                         \
	long __left = (long)(timeout);                                                   \
	u64 __end = lk_jiffies() + (u64)__left;                                          \
	for (;;) {                                                                       \
		unsigned int __seen = __atomic_load_n(&(wq).seq, __ATOMIC_ACQUIRE);       \
		if (cond) { __left = max_t(long, 1, (long)(__end - lk_jiffies())); break; } \
		u64 __now = lk_jiffies();                                                \
		if (__now >= __end) { __left = (cond) ? 1 : 0; break; }                  \
		lk_park(&(wq).seq, __seen, (__end - __now) * 1000);                     \
	}                                                                                \
	__left; })
#define wait_event_interruptible_timeout(wq, cond, timeout) wait_event_timeout(wq, cond, timeout)
#define wait_event_lock_irq(wq, cond, lock) do {                                         \
	for (;;) {                                                                       \
		unsigned int __seen = __atomic_load_n(&(wq).seq, __ATOMIC_ACQUIRE);       \
		if (cond) break;                                                         \
		spin_unlock_irq(&(lock));                                                \
		lk_park(&(wq).seq, __seen, 0);                                           \
		spin_lock_irq(&(lock));                                                  \
	}                                                                                \
} while (0)
#endif
