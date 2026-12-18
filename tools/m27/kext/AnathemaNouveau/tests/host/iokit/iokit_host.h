/* SPDX-License-Identifier: MIT */
/*
 * The few IOKit/Mach kernel calls the GPU user client's portable part (src/kext/gpusync.cpp, gpuconn.cpp) uses, on
 * libc, so the host tests build those files unchanged: IOReturn codes (the values of IOKit/IOReturn.h: iokit common
 * errors 0xe00002xx), IOLock with sleep/wakeup and deadlines, IOMalloc/IONew, IOSleep, clock_interval_to_deadline.
 * Deadlines are CLOCK_MONOTONIC nanoseconds. A wakeup wakes every sleeper of the lock (the callers re-check their
 * condition, as they must with xnu's events too).
 */
#ifndef ANV_IOKIT_HOST_H
#define ANV_IOKIT_HOST_H
#include <stdint.h>
#include <stddef.h>
#include <string.h>
#include <strings.h>
#include <stdbool.h>

typedef int IOReturn;
typedef int kern_return_t;
#define iokit_common_err(x) ((IOReturn)(0xe0000000u | (x)))
#define kIOReturnSuccess         0
#define kIOReturnError           iokit_common_err(0x2bc)
#define kIOReturnNoMemory        iokit_common_err(0x2bd)
#define kIOReturnNoResources     iokit_common_err(0x2be)
#define kIOReturnNoDevice        iokit_common_err(0x2c0)
#define kIOReturnNotPrivileged   iokit_common_err(0x2c1)
#define kIOReturnBadArgument     iokit_common_err(0x2c2)
#define kIOReturnExclusiveAccess iokit_common_err(0x2c5)
#define kIOReturnUnsupported     iokit_common_err(0x2c7)
#define kIOReturnIOError         iokit_common_err(0x2ca)
#define kIOReturnBusy            iokit_common_err(0x2d5)
#define kIOReturnTimeout         iokit_common_err(0x2d6)
#define kIOReturnNotReady        iokit_common_err(0x2d8)
#define kIOReturnNotAttached     iokit_common_err(0x2d9)
#define kIOReturnNotPermitted    iokit_common_err(0x2e2)
#define kIOReturnAborted         iokit_common_err(0x2eb)
#define kIOReturnNotFound        iokit_common_err(0x2f0)

#define THREAD_AWAKENED 0
#define THREAD_TIMED_OUT 1
#define THREAD_INTERRUPTED 2
#define THREAD_UNINT 0
#define THREAD_INTERRUPTIBLE 1
#define THREAD_ABORTSAFE 2
typedef int wait_result_t;
typedef int wait_interrupt_t;
enum { kNanosecondScale = 1, kMicrosecondScale = 1000, kMillisecondScale = 1000 * 1000, kSecondScale = 1000 * 1000 * 1000 };

#ifdef __cplusplus
extern "C" {
#endif
typedef struct IOLock IOLock;
IOLock *IOLockAlloc(void);
void IOLockFree(IOLock *l);
void IOLockLock(IOLock *l);
void IOLockUnlock(IOLock *l);
int IOLockSleep(IOLock *l, void *event, int interType);
int IOLockSleepDeadline(IOLock *l, void *event, uint64_t deadline, int interType);
void IOLockWakeup(IOLock *l, void *event, bool oneThread);
void *IOMalloc(size_t n);
void *IOMallocZero(size_t n);
void IOFree(void *p, size_t n);
void IOSleep(unsigned ms);
void clock_interval_to_deadline(uint32_t interval, uint32_t scale, uint64_t *deadline);
#ifdef __cplusplus
}
#endif
#define IONew(type, n) ((type *)IOMalloc(sizeof(type) * (n)))
#define IODelete(p, type, n) IOFree((p), sizeof(type) * (n))
#endif
