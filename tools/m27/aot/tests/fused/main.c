/* clif.rs both_bodies_fuse: a loop with every kind of fused operation, lifted twice in one unit (FMA3 instructions, or
 * calls to fma). Runs both bodies over special and random values: the same bits, NaNs
 * included, and the multiply-adds what fma() says. */
#define _GNU_SOURCE
#include "aot.h"
#include <math.h>
#include <stdio.h>
#include <string.h>
void UNIT(cpu_t *c, u32 e);
u32 aot_fma3;
double aot_fma_call(double a, double b, double c) { return fma(a, b, c); }
float aot_fmaf_call(float a, float b, float c) { return fmaf(a, b, c); }
float aot_recpsf_call(float a, float b) { return FRECPSf(a, b); }
double aot_recps_call(double a, double b) { return FRECPS(a, b); }
float aot_rsqrtsf_call(float a, float b) { return FRSQRTSf(a, b); }
double aot_rsqrts_call(double a, double b) { return FRSQRTS(a, b); }
#include "aot_fma.h"
#define ROWS 20000
#define OUT 48 /* words a row */
static u32 in[ROWS][12], out[2][ROWS][OUT];
static u64 seed = 88172645463325252ull;
static u64 rnd(void) { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; return seed; }
static const u32 sp[] = {0, 0x80000000, 1, 0x80000001, 0x007fffff, 0x00800000, 0x3f800000, 0xbf800000, 0x3f800001, 0x7f7fffff, 0xff7fffff,
                         0x7f800000, 0xff800000, 0x7fc00000, 0x33800000, 0x40000000, 0x3f000000, 0x7ff00000, 0x3ff00000, 0xfff80000, 0x00100000};
static int same(const u32 *a, const u32 *b, int d) { return *a == *b && (!d || a[1] == b[1]); }
int main(void) {
    __builtin_cpu_init();
    if (!__builtin_cpu_supports("fma")) { puts("no FMA here: skipped"); return 0; }
    for (int r = 0; r < ROWS; r++)
        for (int k = 0; k < 12; k++) {
            u64 v = rnd();
            in[r][k] = v % 5 < 2 ? sp[(v >> 8) % (sizeof sp / 4)] : v % 5 == 2 ? 0x3f800000 ^ (u32)(v >> 40) : (u32)(v >> 32);
        }
    static cpu_t c;
    for (int m = 0; m < 2; m++) {
        aot_fma3 = m;
        memset(&c, 0, sizeof c);
        c.x[0] = (u64)in; c.x[1] = (u64)out[m]; c.x[2] = ROWS;
        UNIT(&c, 0);
        if (c.x[1] != (u64)out[m + 1]) { printf("body %d stopped early\n", m); return 1; }
    }
    /* the 12 results of 16 bytes: is it doubles? */
    static const char dbl[12] = {0, 0, 0, 1, 1, 0, 1, 0, 1, 0, 1, 0};
    int bad = 0;
    for (int r = 0; r < ROWS && bad < 10; r++) {
        for (int k = 0; k < OUT; k += 1 + dbl[k / 4])
            if (!same(&out[0][r][k], &out[1][r][k], dbl[k / 4]))
                printf("row %d result %d word %d: fma() %08x, FMA3 %08x\n", r, k / 4, k % 4, out[0][r][k], out[1][r][k]), bad++;
#ifndef ANY /* a made-up program: only the two bodies are compared */
        float a[4], b[4], d[4], f[4];
        double da[2], db[2], dd[2], df[2];
        memcpy(a, in[r], 16); memcpy(b, in[r] + 4, 16); memcpy(d, in[r] + 8, 16);
        memcpy(da, a, 16); memcpy(db, b, 16); memcpy(dd, d, 16);
        for (int i = 0; i < 4; i++) f[i] = fmaf(a[i], b[i], d[i]);
        for (int i = 0; i < 2; i++) df[i] = fma(da[i], db[i], dd[i]);
        for (int i = 0; i < 4; i++) bad += !same((u32 *)&f[i], &out[1][r][i], 0);
        for (int i = 0; i < 2; i++) bad += !same((u32 *)&df[i], &out[1][r][12 + 2 * i], 1);
#endif
    }
    printf("%d wrong\n", bad);
    return bad != 0;
}
