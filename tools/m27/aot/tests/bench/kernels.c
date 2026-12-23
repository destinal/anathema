// Eight CPU kernels: the program's own code only, no calls into libraries except qsort. One operation = one element, step or byte.
#include "bench.h"
#include <math.h>
#include <stdlib.h>
#define N 4096
static uint32_t rng(uint32_t *s) { *s ^= *s << 13; *s ^= *s >> 17; *s ^= *s << 5; return *s; }

static u64 hash(u64 n) {   // FNV and a mixing step over bytes
    static uint8_t b[N];
    u64 h = 14695981039346656037ull;
    for (int i = 0; i < N; i++) b[i] = i * 7;
    for (u64 i = 0; i < n; i++) { h = (h ^ b[i % N]) * 1099511628211ull; h ^= h >> 29; }
    return h;
}
static u64 sort(u64 n) {   // heap sort written out
    static uint32_t a[N];
    u64 sum = 0;
    for (u64 r = 0; r < n / N; r++) {
        uint32_t s = 1 + r;
        for (int i = 0; i < N; i++) a[i] = rng(&s);
        for (int start = N / 2, end = N; end > 1;) {
            if (start) start--; else { end--; uint32_t t = a[end]; a[end] = a[0]; a[0] = t; }
            for (int root = start, c; (c = 2 * root + 1) < end; root = c) {
                if (c + 1 < end && a[c] < a[c + 1]) c++;
                if (a[root] >= a[c]) break;
                uint32_t t = a[root]; a[root] = a[c]; a[c] = t;
            }
        }
        sum = sum * 31 + a[r % N];
    }
    return sum;
}
static int cmp(const void *a, const void *b) { uint32_t x = *(const uint32_t *)a, y = *(const uint32_t *)b; return x < y ? -1 : x > y; }
static u64 qsortk(u64 n) {   // the system's qsort calls back for every comparison
    static uint32_t a[N];
    u64 sum = 0;
    for (u64 r = 0; r < n / N; r++) {
        uint32_t s = 1 + r;
        for (int i = 0; i < N; i++) a[i] = rng(&s);
        qsort(a, N, 4, cmp);
        sum = sum * 31 + a[r % N];
    }
    return sum;
}
static u64 vm(u64 n) {   // an interpreter loop: switch, unpredictable branches
    static const uint8_t code[] = {0, 3, 1, 5, 2, 4, 1, 6, 0, 2, 5, 3, 6, 4, 1, 7};
    u64 a = 1, b = 2, c = 3;
    int pc = 0;
    for (u64 i = 0; i < n; i++) {
        switch (code[pc]) {
        case 0: a += b; break;
        case 1: b ^= a << 3; break;
        case 2: c = c * 5 + a; break;
        case 3: a = (a >> 7) | (a << 57); break;
        case 4: if (c & 1) b++; break;
        case 5: c -= b; break;
        case 6: b = a > c ? a : c; break;
        case 7: a ^= c; pc = (int)(a & 7) - 1; break;
        }
        pc = (pc + 1) & 15;
    }
    return a ^ b ^ c;
}
static u64 list(u64 n) {   // following pointers through a shuffled ring
    static struct node { struct node *next; u64 v; } a[N];
    static int order[N];
    uint32_t s = 7;
    for (int i = 0; i < N; i++) order[i] = i;
    for (int i = N - 1; i > 0; i--) { int j = rng(&s) % (i + 1), t = order[i]; order[i] = order[j]; order[j] = t; }
    for (int i = 0; i < N; i++) { a[order[i]].next = &a[order[(i + 1) % N]]; a[i].v = i; }
    u64 sum = 0;
    struct node *p = a;
    for (u64 i = 0; i < n; i++) { sum += p->v; p = p->next; }
    return sum;
}
static uint32_t ror(uint32_t x, int n) { return x >> n | x << (32 - n); }
static u64 sha(u64 n) {   // rounds of sha-256 on made-up constants
    static uint32_t w[64], k[64];
    uint32_t h[8] = {1, 2, 3, 4, 5, 6, 7, 8}, s = 99;
    for (int i = 0; i < 64; i++) k[i] = rng(&s);
    for (u64 blk = 0; blk < n / 64; blk++) {
        for (int i = 0; i < 16; i++) w[i] = (uint32_t)blk * 0x9e3779b9u + i;
        for (int i = 16; i < 64; i++)
            w[i] = w[i - 16] + (ror(w[i - 15], 7) ^ ror(w[i - 15], 18) ^ w[i - 15] >> 3) + w[i - 7] + (ror(w[i - 2], 17) ^ ror(w[i - 2], 19) ^ w[i - 2] >> 10);
        uint32_t a = h[0], b = h[1], c = h[2], d = h[3], e = h[4], f = h[5], g = h[6], j = h[7];
        for (int i = 0; i < 64; i++) {
            uint32_t t1 = j + (ror(e, 6) ^ ror(e, 11) ^ ror(e, 25)) + ((e & f) ^ (~e & g)) + k[i] + w[i];
            uint32_t t2 = (ror(a, 2) ^ ror(a, 13) ^ ror(a, 22)) + ((a & b) ^ (a & c) ^ (b & c));
            j = g; g = f; f = e; e = d + t1; d = c; c = b; b = a; a = t1 + t2;
        }
        h[0] += a; h[1] += b; h[2] += c; h[3] += d; h[4] += e; h[5] += f; h[6] += g; h[7] += j;
    }
    return (u64)h[0] << 32 | h[5];
}
static u64 nbody(u64 n) {   // scalar doubles with sqrt; the checksum is rounded, since arm fuses multiply and add
    double p[5][3] = {{0, 0, 0}, {4.8, -1.1, -0.1}, {8.3, 4.1, -0.4}, {12.8, -15.1, -0.2}, {15.3, -25.9, 0.1}};
    double v[5][3] = {{0, 0, 0}, {0.6, 2.8, 0}, {-1, 1.8, 0}, {1, 0.8, 0}, {0.9, 0.5, 0}}, m[5] = {39, 0.03, 0.01, 0.001, 0.002};
    for (u64 it = 0; it < n / 10; it++) {
        for (int i = 0; i < 5; i++)
            for (int j = i + 1; j < 5; j++) {
                double d[3], q = 0;
                for (int k = 0; k < 3; k++) { d[k] = p[i][k] - p[j][k]; q += d[k] * d[k]; }
                double g = 1e-3 / (q * sqrt(q));
                for (int k = 0; k < 3; k++) { v[i][k] -= d[k] * m[j] * g; v[j][k] += d[k] * m[i] * g; }
            }
        for (int i = 0; i < 5; i++) for (int k = 0; k < 3; k++) p[i][k] += 1e-3 * v[i][k];
    }
    return (u64)(int64_t)(p[1][0] * 1e4);
}
static u64 vec(u64 n) {   // what the compiler makes of a loop over floats
    static float a[N], b[N];
    for (int i = 0; i < N; i++) { a[i] = i; b[i] = N - i; }
    for (u64 r = 0; r < n / N; r++) { for (int i = 0; i < N; i++) a[i] = a[i] * 0.5f + b[i]; KEEP(a); }
    float s = 0;
    for (int i = 0; i < N; i++) s += a[i];
    return (u64)s >> 4;
}
int main(int argc, char **argv) {
    static const bcase c[] = {{"kern.hash", hash, 1 << 21}, {"kern.sort", sort, N * 8}, {"kern.qsort", qsortk, N * 4}, {"kern.vm", vm, 1 << 20},
                              {"kern.list", list, 1 << 20}, {"kern.sha", sha, 1 << 17}, {"kern.nbody", nbody, 400000}, {"kern.vec", vec, N * 512}};
    return bench_main(c, 8, argc, argv, 8);
}
