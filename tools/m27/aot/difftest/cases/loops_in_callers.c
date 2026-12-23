// difftest: flags="-O2 -w"
// Loops without calls in functions that call something: m27aot keeps their registers out of memory. Loops started in the
// middle, left by several ways, with a loop inside, with flags that are used after them, left into and entered from a jump
// table, on the stack pointer, and next to each other; registers a callee changes and those it reads before and after.
#include <stdint.h>
#include <stdio.h>
#include <string.h>
__attribute__((noinline)) static uint64_t mix(uint64_t a, uint64_t b) { return (a ^ b) * 0x9e3779b97f4a7c15ull ^ a >> 29; }
__attribute__((noinline)) static double fmix(double a, double b) { return a * 0.75 + b; }
static uint32_t buf[256];
__attribute__((noinline)) static uint64_t find(const uint32_t *p, int n, uint32_t x, uint64_t s) {
    s = mix(s, n);
    int i = 0;
    for (; i < n; i++) { if (p[i] == x) break; if (p[i] > 0xf0000000u) { s = mix(s, i); goto big; } s += p[i] * 3; }
    return mix(s, i);
big:
    for (int k = i; k > 0; k--) s ^= (uint64_t)p[k] << (k & 31);
    return mix(s, 77);
}
__attribute__((noinline)) static uint64_t nested(uint32_t *p, int h, int w) {
    uint64_t s = mix(h, w);
    for (int y = 0; y < h; y++) for (int x = 0; x < w; x++) { p[(y * w + x) & 255] += x ^ y; s += p[(x * h + y) & 255]; }
    memmove(p, p + 1, 40);
    for (int x = 0; x < w; x++) s = s * 31 + p[x & 255];
    return mix(s, p[3]);
}
__attribute__((noinline)) static double fsum(const uint32_t *p, int n, double a) {
    double s = fmix(a, 1), t = 0; float f = 1;
    for (int i = 0; i < n; i++) { s += p[i] * 1e-3; t = t * 0.5 + s; f *= 1.0001f; if (f > 1.02f) f -= 0.5f; }
    return fmix(s, t) + f;
}
__attribute__((noinline)) static uint64_t steps(const uint8_t *c, int n, uint64_t s) { /* a small interpreter with loops in its cases */
    s = mix(s, 1);
    for (int i = 0; i < n; i++)
        switch (c[i] & 7) {
        case 0: s += 5; break;
        case 1: for (int k = 0; k < c[i]; k++) s = s * 3 + k; break;
        case 2: s = mix(s, i); break;
        case 3: s ^= s >> 7; break;
        case 4: while (s & 0xff00) s >>= 1; break;
        case 5: s -= 9; break;
        case 6: do s = s * 5 + 3; while (s & 3); break;
        default: s = ~s;
        }
    return s;
}
/* by hand: a loop entered at its middle with values the head doesn't set, flags of its last compare used outside, x and v registers that only the
 * loop writes, sp as a loop register, and a call between two such loops */
__attribute__((noinline, naked)) static uint64_t hand(uint64_t n, uint64_t s, const uint32_t *p) {
    __asm__("stp x29, x30, [sp, #-48]!\n stp x19, x20, [sp, #16]\n str d8, [sp, #32]\n mov x19, x0\n mov x20, x2\n movi v8.2d, #0\n mov x9, #7\n b 2f\n"
            "1: add x1, x1, x9\n eor x9, x9, x1, lsr #3\n"
            "2: ldr w10, [x20], #4\n add x1, x1, x10, lsl #1\n fmov d1, x1\n add v8.4s, v8.4s, v1.4s\n subs x19, x19, #1\n b.ne 1b\n"
            "cset x11, eq\n adc x1, x1, x11\n mov x0, x1\n mov x1, x9\n bl _loops_mix\n fmov x1, d8\n mov x19, #5\n"
            "3: sub sp, sp, #16\n str x0, [sp]\n add x0, x0, x1\n ldr x2, [sp]\n eor x0, x0, x2, ror #9\n subs x19, x19, #1\n b.hi 3b\n"
            "4: add sp, sp, #16\n add x19, x19, #1\n cmp x19, #5\n b.ne 4b\n"
            "ldr d8, [sp, #32]\n ldp x19, x20, [sp, #16]\n ldp x29, x30, [sp], #48\n ret");
}
__attribute__((used, noinline)) uint64_t loops_mix(uint64_t a, uint64_t b) { return mix(a, b); }
int main(void) {
    uint32_t x = 12345;
    for (int i = 0; i < 256; i++) buf[i] = (x = x * 1103515245u + 12345) >> (i % 5);
    uint8_t c[200];
    for (int i = 0; i < 200; i++) c[i] = (x = x * 1103515245u + 12345) >> 16;
    for (int n = 0; n < 9; n++) {
        printf("find %016llx %016llx\n", find(buf + n * 7, 250 - n * 9, buf[n * 20], n), find(buf + 200, n, 1, n));
        printf("nested %016llx\n", nested(buf, n, 9 - n));
        printf("fsum %.17g\n", fsum(buf + n, n * 13, n));
        printf("steps %016llx\n", steps(c, n * 25, n));
        printf("hand %016llx\n", hand(n + 1, n * 1000, buf + n));
    }
    return 0;
}
