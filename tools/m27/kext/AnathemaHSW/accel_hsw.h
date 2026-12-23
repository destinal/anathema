// What accel_hsw.cpp needs from the kext (gpu.cpp) or a host test. SPDX-License-Identifier: MIT
#pragma once
#include "hgt.h"
void hswAccelUse(Hgt *h, uint16_t device);              // the running engine, nullptr: it is going away. With the lock held
HgtOwner hswSelf();                                     // the calling program
bool hswKilled();                                       // the calling program is being killed
void hswAccelDone();                                    // after hgtPump, with the lock held: tells the user client
void hswLock();                                         // around every call into hgt
void hswUnlock();
void hswWork();                                         // there is a job: the worker shall look at once
void hswSleepMs(uint32_t ms);
void *hswAlloc(size_t n);                               // zeroed
void hswFree(void *p, size_t n);
