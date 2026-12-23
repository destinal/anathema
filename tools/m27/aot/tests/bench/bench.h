// Shared by the speed tests: every case runs a fixed number of operations in short slices; the fastest slice counts, since anything else on the
// computer can only add time. Prints "case ns-per-operation checksum".
#include <mach/mach_time.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
typedef uint64_t u64;
#define NI __attribute__((noinline))
#define KEEP(x) __asm__ volatile("" : : "r"(x) : "memory")
static double now_ns(void) {
    static mach_timebase_info_data_t t;
    if (!t.denom) mach_timebase_info(&t);
    return (double)mach_absolute_time() * t.numer / t.denom;
}
typedef struct { const char *name; u64 (*f)(u64 n); u64 n; } bcase;   // n = operations in a slice, about 1 to 5 ms
static int bench_main(const bcase *c, int count, int argc, char **argv, int slices) {
    if (getenv("BENCH_SLICES")) slices = atoi(getenv("BENCH_SLICES"));
    for (int i = 0; i < count; i++) {
        int want = argc < 2;   // the arguments: parts of the names of the cases to run, =NAME for one
        for (int k = 1; k < argc; k++) want |= argv[k][0] == '=' ? !strcmp(c[i].name, argv[k] + 1) : strstr(c[i].name, argv[k]) != 0;
        if (!want) continue;
        if (getenv("BENCH_OPS")) { printf("%s %llu\n", c[i].name, (unsigned long long)c[i].n); continue; }   // for count.sh
        double best = 1e18;
        u64 sum = 0;
        for (int s = 0; s < slices; s++) {
            double t = now_ns();
            sum = c[i].f(c[i].n);
            t = now_ns() - t;
            if (t < best) best = t;
        }
        printf("%s %.3f %016llx\n", c[i].name, best / c[i].n, (unsigned long long)sum);
        fflush(stdout);
    }
    return 0;
}
