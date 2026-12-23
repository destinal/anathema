// What accel_hsw.cpp needs from the kext (gpu.cpp) or a host test. SPDX-License-Identifier: MIT
#pragma once
#include "hgt.h"
void hswAccelUse(Hgt *h, uint16_t device);              // the running engine, nullptr: it is going away. With the lock held
bool hswRefused();                                      // is the calling program, or its user, out because of stopped jobs?
HgtOwner hswSelf();                                     // the calling program
enum { HSW_STAYS, HSW_CALLED, HSW_GOES };                // CALLED: a signal that ends most programs waits for this call to return; it may also have a handler
// Who may open the user client: root; at anhswclient=2, for our test VM only, also WindowServer's user (88): with real and saved user 88 as well, or with both
// of them root, as WindowServer itself runs. Such a program can become root at any time, and root may open it anyway. Every other mixture is refused, at any level
enum { HSW_CLIENT_ROOT = 1, HSW_CLIENT_DESKTOP = 2 };
static inline bool hswMayOpen(uint64_t level, uint32_t uid, uint32_t realUid, uint32_t savedUid)
{
	return level && (!uid || (level == HSW_CLIENT_DESKTOP && uid == HGT_DESKTOP && realUid == savedUid && (realUid == HGT_DESKTOP || !realUid)));
}
int hswLeaving();                                       // does the calling program end?
void hswAccelDone();                                    // after hgtPump, with the lock held: tells the user client
void hswLock();                                         // around every call into hgt
void hswUnlock();
void hswWork();                                         // there is a job: the worker shall look at once
void hswSleepMs(uint32_t ms);
void *hswAlloc(size_t n);                               // zeroed
void hswFree(void *p, size_t n);
