/* SPDX-License-Identifier: MIT */
/* Work queues: one worker thread per queue (started on first use), items run in queue order. A work function may
 * free its own work_struct, so after it runs the worker only touches the queue. */
#include <linux/kernel.h>
#include <linux/workqueue.h>
#include <linux/slab.h>

struct workqueue_struct {
	char name[24];
	struct lk_lock lock;
	struct list_head items;
	unsigned int seq;		/* moves on every change waiters may care about */
	struct work_struct *running;
	bool started, stopping, stopped;
	bool is_static;
};

static struct workqueue_struct lk_system_wq_store = {
	.name = "anv-events",
	.items = LIST_HEAD_INIT(lk_system_wq_store.items),
	.is_static = true,
};
struct workqueue_struct *lk_system_wq = &lk_system_wq_store;

struct workqueue_struct *lk_alloc_workqueue(const char *name)
{
	struct workqueue_struct *wq = kzalloc(sizeof(*wq), GFP_KERNEL);
	if (!wq)
		return NULL;
	lk_strlcpy(wq->name, name ? name : "anv-wq", sizeof(wq->name));
	INIT_LIST_HEAD(&wq->items);
	return wq;
}

static void lk_worker(void *arg)
{
	struct workqueue_struct *wq = arg;
	for (;;) {
		unsigned int seen = __atomic_load_n(&wq->seq, __ATOMIC_ACQUIRE);
		struct work_struct *w;
		lk_lock(&wq->lock);
		if (list_empty(&wq->items)) {
			if (wq->stopping) {
				wq->stopped = true;
				lk_unlock(&wq->lock);
				lk_unpark(&wq->seq);
				return;
			}
			lk_unlock(&wq->lock);
			lk_park(&wq->seq, seen, 0);
			continue;
		}
		w = list_first_entry(&wq->items, struct work_struct, entry);
		list_del_init(&w->entry);
		__atomic_and_fetch(&w->state, ~LK_WORK_PENDING, __ATOMIC_SEQ_CST);
		wq->running = w;
		lk_unlock(&wq->lock);

		w->func(w);

		lk_lock(&wq->lock);
		wq->running = NULL;
		lk_unlock(&wq->lock);
		lk_unpark(&wq->seq);
	}
}

bool queue_work(struct workqueue_struct *wq, struct work_struct *w)
{
	lk_lock(&wq->lock);
	if (w->state & LK_WORK_PENDING || wq->stopping) {
		lk_unlock(&wq->lock);
		return false;
	}
	__atomic_or_fetch(&w->state, LK_WORK_PENDING, __ATOMIC_SEQ_CST);
	w->wq = wq;
	list_add_tail(&w->entry, &wq->items);
	if (!wq->started) {
		if (mk_thread_start(lk_worker, wq)) {
			list_del_init(&w->entry);
			w->state &= ~LK_WORK_PENDING;
			lk_unlock(&wq->lock);
			mk_log("anv: %s: cannot start the worker thread", wq->name);
			return false;
		}
		wq->started = true;
	}
	lk_unlock(&wq->lock);
	lk_unpark(&wq->seq);
	return true;
}

static bool lk_work_busy(struct workqueue_struct *wq, struct work_struct *w)
{
	bool busy;
	lk_lock(&wq->lock);
	busy = (w->state & LK_WORK_PENDING) || wq->running == w;
	lk_unlock(&wq->lock);
	return busy;
}

bool flush_work(struct work_struct *w)
{
	struct workqueue_struct *wq = READ_ONCE(w->wq);
	bool waited = false;
	if (!wq)
		return false;
	for (;;) {
		unsigned int seen = __atomic_load_n(&wq->seq, __ATOMIC_ACQUIRE);
		if (!lk_work_busy(wq, w))
			return waited;
		waited = true;
		lk_park(&wq->seq, seen, 0);
	}
}

bool cancel_work(struct work_struct *w)
{
	struct workqueue_struct *wq = READ_ONCE(w->wq);
	bool was = false;
	if (!wq)
		return false;
	lk_lock(&wq->lock);
	if (w->state & LK_WORK_PENDING) {
		list_del_init(&w->entry);
		__atomic_and_fetch(&w->state, ~LK_WORK_PENDING, __ATOMIC_SEQ_CST);
		was = true;
	}
	lk_unlock(&wq->lock);
	return was;
}

bool cancel_work_sync(struct work_struct *w)
{
	bool was = cancel_work(w);
	flush_work(w);
	return was;
}

void flush_workqueue(struct workqueue_struct *wq)
{
	for (;;) {
		unsigned int seen = __atomic_load_n(&wq->seq, __ATOMIC_ACQUIRE);
		bool busy;
		lk_lock(&wq->lock);
		busy = !list_empty(&wq->items) || wq->running;
		lk_unlock(&wq->lock);
		if (!busy)
			return;
		lk_park(&wq->seq, seen, 0);
	}
}

void destroy_workqueue(struct workqueue_struct *wq)
{
	if (!wq)
		return;
	flush_workqueue(wq);
	lk_lock(&wq->lock);
	wq->stopping = true;
	lk_unlock(&wq->lock);
	lk_unpark(&wq->seq);
	if (wq->started) {
		for (;;) {
			unsigned int seen = __atomic_load_n(&wq->seq, __ATOMIC_ACQUIRE);
			if (__atomic_load_n(&wq->stopped, __ATOMIC_ACQUIRE))
				break;
			lk_park(&wq->seq, seen, 0);
		}
	}
	if (!wq->is_static)
		kfree(wq);
}
