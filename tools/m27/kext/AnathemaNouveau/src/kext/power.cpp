// power.cpp: see power.h. Plain C++ on mk.h (time, logging).
// SPDX-License-Identifier: MIT
#include <string.h>
#ifdef KERNEL
#include <libkern/libkern.h>
#else
#include <stdio.h>
#endif
#include "power.h"
#include "../os/mk.h"

static const char *const kNames[kPwSteps] = { "tell", "pipe", "gate", "copy", "nvkm", "pci", "pciback", "nvkmback",
                                              "gateback", "relight", "dark" };
// what each step takes at most in the normal case, ms (pipe: a flip to settle and the heads off; gate: calls finishing
// and the drain; nvkmback: a POST and secure boot; relight: a mode set per head with DP training)
static const uint32_t kBudget[kPwSteps] = { 100, 2000, 7000, 200, 3000, 100, 100, 10000, 100, 15000, 2000 };

const char *PowerSeq::name(int step) { return step >= 0 && step < kPwSteps ? kNames[step] : "?"; }
uint32_t PowerSeq::budgetMs(int step) { return step >= 0 && step < kPwSteps ? kBudget[step] : 0; }

void PowerSeq::init(PwStepFn *f, void *c)
{
    *this = PowerSeq();
    fn = f;
    ctx = c;
}

void PowerSeq::because(const char *why)
{
    if (!st.why[0]) strlcpy(st.why, why, sizeof(st.why));
}

int PowerSeq::run(int step)
{
    uint64_t t0 = mk_now_ns();
    int r = fn(ctx, step, &st);
    uint64_t ms = (mk_now_ns() - t0) / 1000000;
    st.ran[step] = true;
    st.err[step] = r;
    st.ms[step] = (uint32_t)ms;
    if (ms > kBudget[step]) mk_log("power: step %s took %llu ms (budget %u)", kNames[step], (unsigned long long)ms, kBudget[step]);
    if (r) mk_log("power: step %s failed (%d)", kNames[step], r);
    return r;
}

int PowerSeq::sleep(bool up)
{
    st = PwState();
    st.up = up;
    st.vramLost = -1;
    slept = true;
    int first = 0;
    if (up) {
        int r;
        if ((r = run(kPwTell)) && !first) first = r;
        if ((r = run(kPwPipe))) {
            // the worker may still be inside nvkm's display calls (its sleep job did not run in time)
            st.gateStuck = true;
            because("the display worker did not reach its sleep job: nvkm was not suspended");
            if (!first) first = r;
        }
        r = run(kPwGate);
        if (r) {
            st.gateStuck = true;
            because("GPU user-client calls did not finish before the sleep: nvkm was not suspended");
            if (!first) first = r;
        }
        if ((r = run(kPwCopy)) && !first) first = r;
        if (!st.gateStuck) {
            r = run(kPwNvkm);
            if (r) {
                char w[80];
                snprintf(w, sizeof(w), "nvkm refused the suspend (%d)", r);
                because(w);
                if (!first) first = r;
            } else {
                st.suspended = true;
            }
        }
    }
    int r = run(kPwPci);
    if (r && !first) first = r;
    return first;
}

int PowerSeq::wake()
{
    if (!slept) return 0;           // a wake without a sleep (the power driver's first state): nothing to do
    slept = false;
    nCycles++;
    int r = run(kPwPciBack);
    if (!st.up) return r;           // nvkm was not up: nothing else to bring back
    if (r) because("the PCI state did not come back");
    // with the device suspended, anv_device_init; without (the gate or nvkm failed at sleep), the step must find the
    // card still POSTed (nvkm's state only holds if it kept power)
    int n = r ? r : run(kPwNvkmBack);
    st.awake = n == 0;
    if (n && !st.why[0]) {
        char w[96];
        snprintf(w, sizeof(w), st.suspended ? "nvkm did not come back (%d)" : "the card lost power while nvkm was not "
                 "suspended (%d)", n);
        because(w);
    }
    run(kPwGateBack);
    if (st.awake) {
        run(kPwRelight);
        return 0;
    }
    run(kPwDark);
    return n ? n : -1;
}

void PowerSeq::report(char *out, size_t size, bool wake) const
{
    size_t n = 0;
    int from = wake ? kPwPciBack : kPwTell, to = wake ? kPwSteps : kPwPciBack;
    n += (size_t)snprintf(out + n, n < size ? size - n : 0, "%s:", wake ? "wake" : "sleep");
    for (int s = from; s < to; s++) {
        if (!st.ran[s]) continue;
        n += (size_t)snprintf(out + n, n < size ? size - n : 0, " %s %u ms%s", kNames[s], st.ms[s], st.err[s] ? " FAILED" : "");
        if (n >= size) break;
    }
    if (!wake)
        n += (size_t)snprintf(out + n, n < size ? size - n : 0, "; %u heads off, %u channels drained, %u killed%s",
                              st.headsLit, st.drainedChans, st.killedChans, st.suspended ? ", nvkm suspended" :
                              st.up ? ", nvkm NOT suspended" : ", nvkm was not up");
    else
        n += (size_t)snprintf(out + n, n < size ? size - n : 0, "; %s%s, VRAM %s, %u heads relit, %u dark, %u "
                              "connection(s) lost (%u channel(s))", st.awake ? "up" : st.up ? "DOWN" : "nvkm was not up",
                              !st.posted ? "" : st.awake ? " (had lost power: POSTed again)" : " (had lost power: the POST "
                              "failed)", st.vramLost > 0 ? "lost" : st.vramLost == 0 ? "kept" : "unknown", st.headsBack,
                              st.headsDark, st.lostConns, st.lostChans);
    if (st.why[0]) snprintf(out + n, n < size ? size - n : 0, "; why: %s", st.why);
}
