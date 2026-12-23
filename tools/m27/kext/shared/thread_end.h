// SPDX-License-Identifier: MIT
// The end of a driver's own thread. The driver asks it to quit, wakes it, and calls this before it frees anything the
// thread uses. There is no time limit on purpose: a thread that is still in a long firmware command after a limit would
// go on in freed memory, and after an unload in code that is gone. A wait that never ends shows up in the log and hangs
// this one unload, not the machine; docs/kext-citizenship.md.
#pragma once
#include <IOKit/IOLib.h>
#include <kern/thread.h>

// `done` is the last thing of the driver's the thread touches: it sets it, then calls thread_terminate(current_thread()).
static inline void anaThreadEnd(thread_t *thread, volatile bool *done, const char *who)
{
	if (!*thread) return;
	for (unsigned ms = 0; !*done; ms += 10) {
		if (ms && ms % 10000 == 0) IOLog("%s: still waiting for its thread after %u s\n", who, ms / 1000);
		IOSleep(10);
	}
	thread_deallocate(*thread);             // kernel_thread_start() gave us a reference
	*thread = nullptr;
}
