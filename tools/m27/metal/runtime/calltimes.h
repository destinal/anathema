// SPDX-License-Identifier: MIT
// calltimes.h: debug (plist CallTimes = 1, with FrameTimes): how much of a command buffer's life between its creation
// and its commit is spent inside this layer's methods, and how much in the caller's own code.
#pragma once
#include <cstdint>

struct AnaCallThread;
extern bool gCallTimes;

// a thread's state when a command buffer is made on it
struct AnaCallMark {
	AnaCallThread *t = nullptr;
	uint64_t in = 0;
	uint32_t calls = 0;
};
// what happened on that thread until the commit: time inside our methods (outermost calls only), how many outermost
// calls, the largest stretch outside them and how long before its end a command buffer had last completed
struct AnaCallSpan {
	double in = 0, gap = 0, gapAfterDone = -1;
	uint32_t calls = 0;
	bool otherThread = false;
};

AnaCallMark anaCallMark();
AnaCallSpan anaCallSpan(const AnaCallMark &m);
void anaCallDone(); // a command buffer is complete, its handlers are told now
void anaCallReport(double seconds); // logs the entry points that took the most time since the last report
