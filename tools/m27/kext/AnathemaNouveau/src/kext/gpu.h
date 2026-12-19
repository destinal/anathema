// gpu.h: AnathemaNouveauGPU, the GPU core service (gpu.cpp). Head 0's framebuffer (fb.cpp) creates it, attaches it
// to the card's IOPCIDevice next to the framebuffers and starts nvkm on its thread with begin().
// SPDX-License-Identifier: MIT
#pragma once
#include <IOKit/IOService.h>
#include <IOKit/pci/IOPCIDevice.h>
#include "barcheck.h"
#include "power.h"
#include "../../glue/anv.h"

class IOWorkLoop;
class IOInterruptEventSource;

class AnathemaNouveauGPU : public IOService {
    OSDeclareDefaultStructors(AnathemaNouveauGPU)
public:
    // What the display side does once nvkm is up: on the start thread, with the device. Returns one of kDisplay*. The
    // screen hold (holdScreen in begin) is the display side's to release when it returns kDisplayLit. Called once
    // more with dev NULL at the end of a start that left nvkm down (failed, stopped, skipped, too late).
    enum { kDisplayLit = 0, kDisplayStopped = 1, kDisplayFailed = -1 };
    typedef int DisplayFn(void *ctx, anv_device *dev);

    // System sleep (docs/DESIGN.md 6.1, power.h): the display side's part of the power steps, on the display
    // worker. what: kPower*; arg: kPowerWake: VRAM lost its contents. Returns 0 or a count (kPowerSleep: heads that
    // were lit; kPowerWake: relit | dark << 8; kPowerDark: heads taken offline), negative on failure.
    enum { kPowerTell = 1, kPowerSleep, kPowerCopyOff, kPowerWake, kPowerDark };
    typedef int DisplayPowerFn(void *ctx, int what, int arg);
    void setDisplayPower(DisplayPowerFn *fn, void *ctx);
    // whether a system sleep is handled (not anv_nosleep=1, power management joined): else the framebuffers keep the
    // system from sleeping
    bool canSleep() const { return pmJoined && up; }
    // a wake that is running finishes (or ms pass); true if none runs now
    bool waitWake(uint32_t ms);

    static AnathemaNouveauGPU *withCard(IOPCIDevice *pci, const gpu_bar bars[3]);
    // Starts nvkm on a thread. holdScreen: the boot screen is this card's (in BAR1), so nothing may draw on it while
    // nvkm takes BAR1 over; on any outcome but kDisplayLit the device is shut down (BAR1 back to its linear window)
    // and drawing resumes on the boot screen. Calls screen_start_pending(false) when the start is over, whichever way.
    bool begin(DisplayFn *fn, void *ctx, bool holdScreen);
    // Waits for a running start, at most the start limit plus 15 s; false if it is still running.
    bool waitStart();
    // Shuts nvkm down (driver stop), after waitStart.
    void end();
    anv_device *device() const { return dev; }
    // the start took longer than anv_timeout: whatever it still lights is not used
    bool timedOut() const { return late; }

    bool start(IOService *provider) override;
    // The GPU user client (gpuclient.cpp): AGPU_CLIENT_TYPE opens a connection once the device is up.
    IOReturn newUserClient(task_t owningTask, void *securityID, UInt32 type, OSDictionary *properties,
                           IOUserClient **handler) override;
    void stop(IOService *provider) override;
    void free() override;
    // a power child of the IOPCIDevice with two states (off, on): system sleep and wake
    IOReturn setPowerState(unsigned long state, IOService *device) override;

private:
    IOPCIDevice *pci;
    gpu_bar bars[3];
    IOWorkLoop *irqLoop;
    IOInterruptEventSource *irq;
    mk_irq_fn *irqFn;
    void *irqArg;
    anv_device *dev;
    DisplayFn *displayFn;
    void *displayCtx;
    mk_timer *watchdog;
    bool hold;
    volatile bool running, late, up;
    // system sleep
    bool pmJoined;
    unsigned long powerState;
    IOLock *pmLock;                     // the power steps against setDisplayPower
    IOLock *wakeLock;                   // waking, for waitWake
    DisplayPowerFn *dispPower;
    void *dispCtx;
    volatile bool waking;
    PowerSeq *seq;
    static int powerStep(void *ctx, int step, PwState *st);
    void powerReport(bool wake);
    bool setUpInterrupt();
    void shutDown();
    void publishInterface();    // AGPU_SERVICE_PROPERTY once the device can take clients (gpuclient.cpp)
    void endClients();          // ends every open user client before nvkm goes down (gpuclient.cpp)
    static void interrupt(OSObject *owner, IOInterruptEventSource *src, int count);
    static void thread(void *arg);
    static void timeLimit(void *arg);
    friend int mk_irq_attach(mk_pci *, mk_irq_fn *, void *);
    friend void mk_irq_detach(mk_pci *);
};
