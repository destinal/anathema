// power.h: the GPU core's system sleep and wake (docs/DESIGN.md 6.1) as an ordered list of steps with their rules, without
// IOKit: gpu.cpp supplies the steps on IOKit and the framebuffers, the host tests supply them on the fake GM204.
//
// Sleep, in this order (each step bounded by its own waits; the budgets below only flag a slow step in the report):
//   tell    the framebuffers: new frames are declined (the accelerator copies them), mode sets wait for the wake
//   pipe    the display worker's sleep job, after whatever it has queued (a mode set finishes first): flips settled,
//           frames done and released, heads off; the worker is parked (later jobs wait for the wake)
//   gate    the user-client gate closed: calls inside finish, work out gets drained or its channels are killed (lost)
//   copy    the kernel copy channel (display-pipe frames) idle, then freed; made again on the first frame after the wake
//   nvkm    anv_device_fini(dev, 1): GPU connections suspended, instance memory saved to system memory
//   pci     the interrupt source off, PCI config state saved
// Rules: with nvkm not up, only pci runs. If pipe fails (the worker did not reach its sleep job in time) or gate fails
// (calls still inside), nvkm is not suspended (an nvkm call may be running) and the wake decides from the card whether
// nvkm's state still holds. If nvkm fails, the device was not suspended either.
//
// Wake:
//   pciback the PCI state restored, memory and bus mastering on, interrupts on
//   nvkmback anv_device_init on the suspended device (gm200 devinit POSTs a card that lost power, secure boot runs
//           again from the firmware nvkm holds: no disk read). Not suspended at sleep: the card must still be POSTed
//           (nvkm's state is only good if it kept power), else the wake fails.
//   gateback the gate opened: what is lost is reported per AnathemaGPU 1.1 (gpuconn.h); after a failed nvkm step
//           every connection is lost
//   relight the display worker's wake job: heads lit at their modes (gamma, cursor), frames resumed, the worker
//           unparked, every output looked at again (a display unplugged while asleep)
//   dark    instead of relight when the wake failed: every head offline (its connect interrupt fires, so WindowServer
//           drops the display), the system stays up, the report says why
// SPDX-License-Identifier: MIT
#ifndef ANV_POWER_H
#define ANV_POWER_H
#include <stdint.h>
#include <stddef.h>

enum PwStep {
    kPwTell, kPwPipe, kPwGate, kPwCopy, kPwNvkm, kPwPci,
    kPwPciBack, kPwNvkmBack, kPwGateBack, kPwRelight, kPwDark,
    kPwSteps
};

// What the steps know and say. The step functions read and fill it.
struct PwState {
    bool up;                    // in (sleep): nvkm was up and the display lit by it
    bool suspended;             // nvkm step worked
    bool gateStuck;             // pipe or gate step failed: nvkm was left as it was
    bool awake;                 // nvkmback worked: nvkm is up again
    int vramLost;               // nvkmback: 1 lost, 0 kept, -1 unknown
    bool posted;                // nvkmback: the card had lost power and was POSTed again
    uint32_t headsLit, headsBack, headsDark;
    uint32_t lostConns, lostChans, killedChans, drainedChans;
    int err[kPwSteps];          // each step's result (0 ok)
    uint32_t ms[kPwSteps];
    bool ran[kPwSteps];
    char why[160];              // the first reason the wake failed, or the sleep left the device as it was
};

// One step. 0: done; negative: failed (the sequencer applies the rules above). May set st->why.
typedef int PwStepFn(void *ctx, int step, PwState *st);

class PowerSeq {
public:
    void init(PwStepFn *fn, void *ctx);
    // the sleep steps; up: nvkm is up. Returns 0, or the first failed step's result.
    int sleep(bool up);
    // the wake steps. 0: the device is back (heads relit as far as they light); negative: it stays down, dark.
    int wake();
    const PwState &state() const { return st; }
    // the report of the last sleep and wake: one line each (the record, the registry, the log)
    void report(char *out, size_t size, bool wake) const;
    static const char *name(int step);
    static uint32_t budgetMs(int step);
    uint32_t cycles() const { return nCycles; }

private:
    PwStepFn *fn;
    void *ctx;
    PwState st;
    uint32_t nCycles;
    bool slept;
    int run(int step);
    void because(const char *why);
};
#endif
