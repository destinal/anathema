// dispqueue.h: the card's display worker (fb.cpp): one thread that runs display jobs in order, so that nvkm's display
// calls never overlap, without IOKit (mk.h only), so that the host tests run the same queue with real jobs on the fake.
//
// Jobs are static (embedded in their owner, queued at most once: hot-plug, vblank enables, frames) or made by a waiter
// (call: freed by whoever drops the last reference; a caller that gives up leaves the job to run to its end, and the
// late callback runs after it). Callers on WindowServer's paths wait a bounded time; the worker never waits for them.
//
// System sleep (docs/DESIGN.md 6.1): park() makes the worker finish the job it runs and then take only front jobs (a
// call with front = true) until unpark(); everything else stays queued in order and runs after the wake. The sleep job
// itself is an ordinary job (so it runs after a mode set already queued or running) that parks the queue at its end;
// the wake job is a front job that unparks it.
// SPDX-License-Identifier: MIT
#ifndef ANV_DISPQUEUE_H
#define ANV_DISPQUEUE_H
#include <stdint.h>
#include "../os/mk.h"

struct DqJob {
    DqJob *next;
    int kind;
    uint32_t head, arg;
    int result;
    bool done, queued, isStatic, abandoned, front;
    int refs;
};

enum { kDqTimedOut = -60, kDqNoDev = -19, kDqCanceled = -89 };

class DispQueue {
public:
    typedef void RunFn(void *ctx, DqJob *j);
    // a job whose caller stopped waiting has now run (on the worker, without the queue's lock)
    typedef void LateFn(void *ctx, DqJob *j);

    bool init(RunFn *run, LateFn *late, void *ctx);     // false: no memory
    bool start();                                       // the worker thread; false: none
    // The worker ends after the job it runs; what is still queued is canceled (kDqCanceled). Waits at most waitNs.
    // false: the worker was still busy then.
    bool stop(uint64_t waitNs);
    void free();                                        // after stop

    // static jobs: queued at most once (a second post while queued does nothing); front: ahead of the others
    void post(DqJob *j, bool front = false);
    // A new job, run on the worker; waits for it at most ms. kDqTimedOut: the job still runs to its end (late then),
    // kDqNoDev: no worker.
    int call(int kind, uint32_t head, uint32_t arg, uint32_t ms, bool front = false);
    bool pending();                                     // a job is queued that the worker would take now
    bool running() const { return workerRunning; }

    // system sleep (see above); park from a job on the worker or from any thread
    void park();
    void unpark();
    bool parked() const { return isParked; }
    uint64_t jobsRun() const { return nRun; }

private:
    mk_mutex *q;
    DqJob *qh, *qt;
    bool quit, workerRunning, isParked;
    RunFn *runFn;
    LateFn *lateFn;
    void *ctx;
    uint64_t nRun;
    static void worker(void *arg);
    DqJob *take();                                      // with q held
};
#endif
