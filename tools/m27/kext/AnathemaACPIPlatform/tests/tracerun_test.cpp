// c++ -std=c++17 -Wall -o /tmp/t tests/tracerun_test.cpp && /tmp/t
#include "../tracerun.h"
#include <cassert>
#include <cstdio>
#include <vector>

int main() {
    const AnAccess status = { 0xfe001000, 0, 32, 'm', false }, other = { 0xfe001004, 0, 32, 'm', false };
    AnAccessRun run = {}, ended;

    // a firmware that polls: the 1st, 2nd, 4th... are printed, and the next access tells how many there were
    std::vector<uint32_t> shown;
    for (int i = 0; i < 1000; i++) {
        if (anNextAccess(&run, status, &ended)) shown.push_back(run.count);
        assert(!ended.count);
        run.last = i;
    }
    assert((shown == std::vector<uint32_t>{ 1, 2, 4, 8, 16, 32, 64, 128, 256, 512 }));
    assert(anNextAccess(&run, other, &ended));
    assert(ended.count == 1000 && ended.last == 999 && anSameAccess(ended.a, status));

    // two registers in turn: each access is printed, so the last line is the last register, whatever came before
    for (int i = 0; i < 10; i++) {
        assert(anNextAccess(&run, i & 1 ? other : status, &ended) && run.count == 1);
        assert(!ended.count);
    }

    // all of a run printed: nothing more to say about it
    assert(anNextAccess(&run, status, &ended) && anNextAccess(&run, status, &ended));
    assert(anNextAccess(&run, other, &ended) && !ended.count);

    // a write of another value, another width and another space are not repeats
    AnAccess w = { 0x1800, 1, 16, 'i', true }, w2 = w, narrow = w, pci = w;
    w2.value = 2; narrow.width = 8; pci.space = 'p';
    for (const AnAccess &a : { w, w2, w, narrow, w, pci }) assert(anNextAccess(&run, a, &ended) && run.count == 1);
    AnAccess r1 = status, r2 = status;
    r2.value = 7;                       // a read has no value of its own
    assert(anSameAccess(r1, r2));

    run.count = 0xffffffff; run.a = status; run.shown = 0x80000000;
    assert(!anNextAccess(&run, status, &ended) && run.count == 0xffffffff);     // no wrap back to "the first"
    puts("ok");
}
