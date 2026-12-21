// Which register accesses the ACPI trace prints. Plain C++, tested on the host (tests/tracerun_test.cpp).
// Copyright Anathema.
#pragma once
#include <stdint.h>

// One register access. For a write the value belongs to it: writing something else is another access.
struct AnAccess {
    uint64_t address, value;
    uint32_t width;
    char space;                 // 'm' memory, 'i' port, 'p' PCI configuration by a method, 'c' by a driver
    bool write;
};

// The same access over and over: firmware waits for a bit this way, thousands of times. Only an access just like the one
// before it counts as a repeat, so the last line on the screen always names the register that was touched last.
struct AnAccessRun {
    AnAccess a;
    uint32_t count, shown;      // accesses, and how many of them were printed
    uint64_t last;              // what the latest read gave
};

static inline bool anSameAccess(const AnAccess &x, const AnAccess &y) {
    return x.address == y.address && x.width == y.width && x.space == y.space && x.write == y.write && (!x.write || x.value == y.value);
}

// The first two, then the 4th, 8th, 16th...
static inline bool anShowRepeat(uint32_t count) { return count && !(count & (count - 1)); }

// Takes in `a`. True: print it, as the run->count-th time. If it ends a run whose last accesses were not printed, that run
// is in *ended (otherwise ended->count is 0).
static inline bool anNextAccess(AnAccessRun *run, const AnAccess &a, AnAccessRun *ended) {
    ended->count = 0;
    if (!run->count || !anSameAccess(run->a, a)) {
        if (run->count > run->shown) *ended = *run;
        run->a = a;
        run->count = run->shown = 0;
        run->last = 0;
    }
    if (run->count != 0xffffffff) run->count++;
    if (!anShowRepeat(run->count)) return false;
    run->shown = run->count;
    return true;
}
