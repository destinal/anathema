/* SPDX-License-Identifier: MIT */
/* Work queues: each workqueue_struct has one worker thread (mk_thread_start, started on first use) that runs its
 * items in order. system_wq and friends are one shared queue. */
#ifndef ANV_LINUX_WORKQUEUE_H
#define ANV_LINUX_WORKQUEUE_H
#include <linux/types.h>
#include <linux/list.h>
#include <linux/lk_sync.h>
#include <linux/jiffies.h>
struct work_struct;
typedef void (*work_func_t)(struct work_struct *);
struct workqueue_struct;
struct work_struct {
	struct list_head entry;
	work_func_t func;
	struct workqueue_struct *wq;	/* where it is queued or running */
	int state;			/* LK_WORK_* bits */
};
struct delayed_work {
	struct work_struct work;
	struct workqueue_struct *wq;
	void *timer;			/* mk_timer */
};
#define LK_WORK_PENDING 1
#define LK_WORK_RUNNING 2
#define INIT_WORK(w, f) do { INIT_LIST_HEAD(&(w)->entry); (w)->func = (f); (w)->wq = NULL; (w)->state = 0; } while (0)
#define __WORK_INITIALIZER(n, f) { .entry = LIST_HEAD_INIT((n).entry), .func = (f) }
#define DECLARE_WORK(n, f) struct work_struct n = __WORK_INITIALIZER(n, f)
#define INIT_DELAYED_WORK(dw, f) do { INIT_WORK(&(dw)->work, f); (dw)->wq = NULL; (dw)->timer = NULL; } while (0)
#define to_delayed_work(w) container_of((w), struct delayed_work, work)

extern struct workqueue_struct *lk_system_wq;
#define system_wq lk_system_wq
#define system_highpri_wq lk_system_wq
#define system_long_wq lk_system_wq
#define system_unbound_wq lk_system_wq
#define system_power_efficient_wq lk_system_wq
struct workqueue_struct *lk_alloc_workqueue(const char *name);
#define alloc_workqueue(fmt, flags, max, ...) lk_alloc_workqueue(fmt)
#define alloc_ordered_workqueue(fmt, flags, ...) lk_alloc_workqueue(fmt)
#define create_singlethread_workqueue(n) lk_alloc_workqueue(n)
#define create_workqueue(n) lk_alloc_workqueue(n)
void destroy_workqueue(struct workqueue_struct *wq);
void flush_workqueue(struct workqueue_struct *wq);
#define drain_workqueue flush_workqueue
#define WQ_UNBOUND 0x2
#define WQ_HIGHPRI 0x10
#define WQ_MEM_RECLAIM 0x8
#define WQ_FREEZABLE 0x4

/* true if it was queued (false: already pending) */
bool queue_work(struct workqueue_struct *wq, struct work_struct *w);
#define schedule_work(w) queue_work(system_wq, (w))
bool flush_work(struct work_struct *w);
bool cancel_work_sync(struct work_struct *w);
bool cancel_work(struct work_struct *w);
static inline bool work_pending(struct work_struct *w) { return __atomic_load_n(&w->state, __ATOMIC_SEQ_CST) & LK_WORK_PENDING; }
/* delayed work is declared for the types only: nvkm's milestone-1 code never queues any (add on mk_timer when
 * something does) */
#endif
