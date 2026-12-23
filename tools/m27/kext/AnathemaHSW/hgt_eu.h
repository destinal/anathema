// Work for all of Haswell's execution units at once: fills or looks at every register and all shared local memory.
// The driver clears both with it before another client runs; the tests also leave a pattern and look for it.
// SPDX-License-Identifier: MIT
#pragma once
#include <stdint.h>
enum { EU_PAGES = 68, EU_THREADS = 140, EU_MARKS = 0x3000, EU_SURFACE = 0x4000, EU_SURFACE_WIDTH = 1024, EU_SURFACE_HEIGHT = 256 };
struct HgtEU {
	const uint32_t *grf, *slm;          // the two programs
	uint32_t grfBytes, slmBytes;        // at most 1 KB each
	uint32_t grfWord, slmWord;          // what they fill with, or look for
	uint32_t mark;                      // the second one leaves it in the page at EU_MARKS, once for each half slice
};
// Writes the job into b, EU_PAGES of zeroed memory that the client has at va (4 KB aligned). Returns its length in bytes
uint32_t hgtEUJob(uint32_t *b, uint32_t va, const HgtEU *p);
