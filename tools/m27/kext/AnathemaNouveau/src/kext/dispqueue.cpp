// dispqueue.cpp: see dispqueue.h. The queue and its waits are fb.cpp's former DispOps::post/call/worker, unchanged in
// behaviour, plus parking for system sleep. mk.h only.
// SPDX-License-Identifier: MIT
#include "dispqueue.h"

bool DispQueue::init(RunFn *run, LateFn *late, void *c)
{
    *this = DispQueue();
    runFn = run;
    lateFn = late;
    ctx = c;
    q = mk_mutex_alloc();
    return q != nullptr;
}

bool DispQueue::start()
{
    if (!q) return false;
    workerRunning = true;
    if (mk_thread_start(worker, this)) {
        workerRunning = false;
        return false;
    }
    return true;
}

void DispQueue::post(DqJob *j, bool front)
{
    mk_mutex_lock(q);
    if (j->isStatic) {
        if (j->queued || quit) { mk_mutex_unlock(q); return; }
        j->queued = true;
    } else {
        j->refs++;
    }
    j->done = false;
    j->front = front;
    if (front) {
        j->next = qh;
        qh = j;
        if (!qt) qt = j;
    } else {
        j->next = nullptr;
        if (qt) qt->next = j; else qh = j;
        qt = j;
    }
    mk_wakeup(&qh, 1);
    mk_mutex_unlock(q);
}

int DispQueue::call(int kind, uint32_t head, uint32_t arg, uint32_t ms, bool front)
{
    if (!q || !workerRunning) return kDqNoDev;
    DqJob *j = (DqJob *)mk_alloc(sizeof(DqJob));
    if (!j) return kDqNoDev;
    j->kind = kind;
    j->head = head;
    j->arg = arg;
    j->refs = 1;
    post(j, front);
    uint64_t deadline = mk_now_ns() + (uint64_t)ms * 1000000;
    mk_mutex_lock(q);
    while (!j->done) {
        uint64_t now = mk_now_ns();
        if (now >= deadline) break;
        mk_mutex_sleep(q, j, (deadline - now) / 1000 + 1);
    }
    int r = j->done ? j->result : kDqTimedOut;
    if (!j->done) j->abandoned = true;
    bool last = --j->refs == 0;
    mk_mutex_unlock(q);
    if (last) mk_free(j, sizeof(DqJob));
    return r;
}

// With q held: the job to run now. Parked: only a front job (the wake), wherever it is.
DqJob *DispQueue::take()
{
    DqJob *prev = nullptr, *j = qh;
    if (isParked)
        for (; j && !j->front; prev = j, j = j->next) {}
    if (!j) return nullptr;
    if (prev) prev->next = j->next; else qh = j->next;
    if (qt == j) qt = prev;
    j->next = nullptr;
    if (j->isStatic) j->queued = false;
    return j;
}

bool DispQueue::pending()
{
    mk_mutex_lock(q);
    bool p = false;
    for (DqJob *j = qh; j && !p; j = j->next) p = !isParked || j->front;
    mk_mutex_unlock(q);
    return p;
}

void DispQueue::park()
{
    mk_mutex_lock(q);
    isParked = true;
    mk_mutex_unlock(q);
}

void DispQueue::unpark()
{
    mk_mutex_lock(q);
    isParked = false;
    mk_wakeup(&qh, 1);
    mk_mutex_unlock(q);
}

void DispQueue::worker(void *arg)
{
    DispQueue *d = (DispQueue *)arg;
    mk_mutex_lock(d->q);
    while (!d->quit) {
        DqJob *j = d->take();
        if (!j) { mk_mutex_sleep(d->q, &d->qh, 0); continue; }
        mk_mutex_unlock(d->q);
        d->runFn(d->ctx, j);
        mk_mutex_lock(d->q);
        d->nRun++;
        j->done = true;
        bool late = j->abandoned;
        DqJob copy = *j;
        mk_wakeup(j, 1);
        if (!j->isStatic && --j->refs == 0) mk_free(j, sizeof(DqJob));
        if (late && d->lateFn) {
            mk_mutex_unlock(d->q);
            d->lateFn(d->ctx, &copy);
            mk_mutex_lock(d->q);
        }
    }
    // what is still queued is not run
    while (DqJob *j = d->qh) {
        d->qh = j->next;
        j->result = kDqCanceled;
        j->done = true;
        mk_wakeup(j, 1);
        if (j->isStatic) j->queued = false;
        else if (--j->refs == 0) mk_free(j, sizeof(DqJob));
    }
    d->qt = nullptr;
    d->workerRunning = false;
    mk_wakeup(&d->workerRunning, 1);
    mk_mutex_unlock(d->q);
}

bool DispQueue::stop(uint64_t waitNs)
{
    if (!q) return true;
    mk_mutex_lock(q);
    quit = true;
    mk_wakeup(&qh, 1);
    uint64_t t0 = mk_now_ns();
    while (workerRunning && mk_now_ns() - t0 < waitNs) mk_mutex_sleep(q, &workerRunning, 100000);
    bool stuck = workerRunning;
    mk_mutex_unlock(q);
    return !stuck;
}

void DispQueue::free()
{
    if (q) mk_mutex_free(q);
    q = nullptr;
}
