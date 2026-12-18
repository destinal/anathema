/* SPDX-License-Identifier: MIT */
#ifndef ANV_LINUX_COMPLETION_H
#define ANV_LINUX_COMPLETION_H
#include <linux/wait.h>
struct completion { unsigned int done; wait_queue_head_t wait; };
#define COMPLETION_INITIALIZER(w) { 0, { 0 } }
#define DECLARE_COMPLETION(w) struct completion w = COMPLETION_INITIALIZER(w)
static inline void init_completion(struct completion *c) { c->done = 0; init_waitqueue_head(&c->wait); }
static inline void reinit_completion(struct completion *c) { __atomic_store_n(&c->done, 0, __ATOMIC_SEQ_CST); }
static inline void complete(struct completion *c) { __atomic_add_fetch(&c->done, 1, __ATOMIC_SEQ_CST); wake_up(&c->wait); }
static inline void complete_all(struct completion *c) { __atomic_store_n(&c->done, 0x7fffffff, __ATOMIC_SEQ_CST); wake_up_all(&c->wait); }
/* take one completion if there is one */
static inline bool lk_completion_take(struct completion *c)
{
	unsigned int d = __atomic_load_n(&c->done, __ATOMIC_SEQ_CST);
	while (d) {
		unsigned int n = d == 0x7fffffff ? d : d - 1;
		if (__atomic_compare_exchange_n(&c->done, &d, n, false, __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST))
			return true;
	}
	return false;
}
static inline void wait_for_completion(struct completion *c) { wait_event(c->wait, lk_completion_take(c)); }
static inline unsigned long wait_for_completion_timeout(struct completion *c, unsigned long t)
{
	return wait_event_timeout(c->wait, lk_completion_take(c), t);
}
static inline int wait_for_completion_interruptible(struct completion *c) { wait_for_completion(c); return 0; }
static inline long wait_for_completion_interruptible_timeout(struct completion *c, unsigned long t)
{
	return wait_for_completion_timeout(c, t);
}
static inline bool completion_done(struct completion *c) { return __atomic_load_n(&c->done, __ATOMIC_SEQ_CST) != 0; }
static inline bool try_wait_for_completion(struct completion *c) { return lk_completion_take(c); }
#endif
