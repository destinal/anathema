// Work for all of Haswell's execution units at once: clears every register, all shared local memory and the URB, so that the next
// client finds nothing of the one before. SPDX-License-Identifier: MIT
#pragma once
#include <stdint.h>
enum { EU_PAGES = 4, EU_THREADS = 140, EU_MARKS = 0x3000 };
// Writes the job into b, EU_PAGES of zeroed memory that the client has at va (4 KB aligned). Returns its length in bytes.
// mark: never used before in this memory. looks: how often a thread looks whether the last one has started, before it gives up;
// rest: turns between two looks
uint32_t hgtClearJob(uint32_t *b, uint32_t va, uint32_t mark, uint32_t looks, uint32_t rest);
// After the job: how many hardware threads had it; both halves: 1 << 16 is added for each half slice whose local memory was cleared
uint32_t hgtClearSeen(const volatile uint32_t *b, uint32_t mark);
enum : uint32_t { EU_ALL = 2u << 16 | EU_THREADS };
