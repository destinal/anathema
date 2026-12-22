// difftest: flags="-O0 -fno-strict-aliasing -fwrapv" known="found by gen.py (seed 27), cause open"
#include <math.h>
#include <setjmp.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifdef __cplusplus
#define EXT extern "C" __attribute__((visibility("default")))
#else
#define EXT extern __attribute__((visibility("default")))
#endif
#define NOINL __attribute__((noinline))
typedef int32_t vi4 __attribute__((vector_size(16)));
typedef float vf4 __attribute__((vector_size(16)));
typedef double vd2 __attribute__((vector_size(16)));
typedef uint8_t vu16 __attribute__((vector_size(16)));
typedef int16_t vs8 __attribute__((vector_size(16)));
typedef float vf2 __attribute__((vector_size(8)));
EXT uint64_t H; EXT int depth; EXT volatile int vol; EXT int64_t gi[16]; EXT double gd[16]; EXT uint8_t gb[64];
EXT int va_int(int n, ...); EXT double va_mix(const char *f, ...);
/* a conversion the compiler can't work out itself: out of range, it would take any register for the result */
static inline double f2i(double d) { __asm__("" : "+w"(d)); return d; }
static inline void hi(uint64_t v) { H = (H ^ v) * 1099511628211u; H ^= H >> 31; }
static inline void hd(double d) { union { double d; uint64_t u; } x = {d}; volatile uint64_t u = x.u; hi((u & 0x7fffffffffffffffull) > 0x7ff0000000000000ull ? 7 : u); }

typedef struct { float m0; float m1; float m2; float m3; } S0;
typedef struct { double m0; double m1; double m2[3]; } S1;
typedef struct { float m0; S1 m1; } S2;
static NOINL void hvi4(vi4 v) { for (int k = 0; k < 4; k++) hi(v[k]); }
static NOINL void hvf4(vf4 v) { for (int k = 0; k < 4; k++) hd(v[k]); }
static NOINL void hvd2(vd2 v) { for (int k = 0; k < 2; k++) hd(v[k]); }
static NOINL void hvu16(vu16 v) { for (int k = 0; k < 16; k++) hi(v[k]); }
static NOINL void hvs8(vs8 v) { for (int k = 0; k < 8; k++) hi(v[k]); }
static NOINL void hvf2(vf2 v) { for (int k = 0; k < 2; k++) hd(v[k]); }
static NOINL void h0(S0 s) { hd(s.m0); hd(s.m1); hd(s.m2); hd(s.m3); }
static NOINL S0 mk0(int64_t x) { S0 s; memset(&s, 0, sizeof s); s.m0 = (float)(x * 1 + 0); s.m1 = (float)(x * 1 + 1); s.m2 = (float)(x * 1 + 2); s.m3 = (float)(x * 1 + 3); return s; }
static NOINL void h1(S1 s) { hd(s.m0); hd(s.m1); hd(s.m2[0]); hd(s.m2[1]); hd(s.m2[2]); }
static NOINL S1 mk1(int64_t x) { S1 s; memset(&s, 0, sizeof s); s.m0 = (double)(x * 1 + 0); s.m1 = (double)(x * 1 + 1); s.m2[0] = (double)(x * 1 + 2); s.m2[1] = (double)(x * 8 + 2); s.m2[2] = (double)(x * 15 + 2); return s; }
static NOINL void h2(S2 s) { hd(s.m0); h1(s.m1); }
static NOINL S2 mk2(int64_t x) { S2 s; memset(&s, 0, sizeof s); s.m0 = (float)(x * 1 + 0); s.m1 = mk1(x + 1); return s; }
static uint64_t scr[4][64]; static NOINL void *scratch(int k) { return scr[k]; }
static int64_t cb0(int32_t a, double b) { hi(a); return a + 1; } static int64_t cb1(int32_t a, double b) { hd(b); return gi[a & 15]; } static int64_t cb2(int32_t a, double b) { gd[a & 15] = b; return (int64_t)a << 20; }
static int cmpi(const void *a, const void *b) { int32_t x = *(int32_t *)a, y = *(int32_t *)b; return x < y ? -1 : x > y; } static int cmpu(const void *a, const void *b) { uint32_t x = *(uint32_t *)a, y = *(uint32_t *)b; hi(1); return x < y ? 1 : x > y ? -1 : 0; }
EXT vs8 f0(bool a0, int64_t a1, S2 a2, S0 a3, S2 a4, uint64_t a5, S1 a6, float a7, int8_t a8, float a9, int64_t a10, uint64_t a11, vu16 a12, uint32_t a13, int32_t a14); static vs8 (*volatile pf0)(bool a0, int64_t a1, S2 a2, S0 a3, S2 a4, uint64_t a5, S1 a6, float a7, int8_t a8, float a9, int64_t a10, uint64_t a11, vu16 a12, uint32_t a13, int32_t a14) = f0;
EXT S0 f2(int16_t a0, uint64_t a1); static S0 (*volatile pf2)(int16_t a0, uint64_t a1) = f2;
EXT float f4(int64_t a0, int32_t a1); static float (*volatile pf4)(int64_t a0, int32_t a1) = f4;
EXT float f5(uint64_t a0, double a1, uint16_t a2, int16_t a3, S2 a4, float a5, int8_t a6, S0 a7, float a8, S2 * a9, double a10, S1 a11, bool a12, S0 a13, int64_t a14); static float (*volatile pf5)(uint64_t a0, double a1, uint16_t a2, int16_t a3, S2 a4, float a5, int8_t a6, S0 a7, float a8, S2 * a9, double a10, S1 a11, bool a12, S0 a13, int64_t a14) = f5;
EXT S2 f7(uint32_t * a0, S1 a1); static S2 (*volatile pf7)(uint32_t * a0, S1 a1) = f7;
EXT double f8(int64_t a0, int64_t a1, vf2 a2, S0 a3); static double (*volatile pf8)(int64_t a0, int64_t a1, vf2 a2, S0 a3) = f8;
NOINL vs8 f0(bool a0, int64_t a1, S2 a2, S0 a3, S2 a4, uint64_t a5, S1 a6, float a7, int8_t a8, float a9, int64_t a10, uint64_t a11, vu16 a12, uint32_t a13, int32_t a14) {
  int64_t ov0 = 0, ov1 = 0; if (depth > 6) return (vs8){0}; depth++;
  hi(ov0 ^ ov1); { vs8 r = ((1) + ((1) + (vs8){(int8_t)210ull, (int8_t)35328ull})); depth--; return r; }
}
NOINL S0 f2(int16_t a0, uint64_t a1) {
  int64_t ov0 = 0, ov1 = 0; if (depth > 6) return mk0(1); depth++;
  hi(ov0 ^ ov1); { S0 r = mk0((int64_t)4294967295ull); depth--; return r; }
}
NOINL float f4(int64_t a0, int32_t a1) {
  int64_t ov0 = 0, ov1 = 0; if (depth > 6) return 0; depth++;
  uint64_t v240 = (uint64_t)a1;
  hi(ov0 ^ ov1); { float r = (1); depth--; return r; }
}
NOINL float f5(uint64_t a0, double a1, uint16_t a2, int16_t a3, S2 a4, float a5, int8_t a6, S0 a7, float a8, S2 * a9, double a10, S1 a11, bool a12, S0 a13, int64_t a14) {
  int64_t ov0 = 0, ov1 = 0; if (depth > 6) return 0; depth++;
  (*a9).m0 *= ((1) + ((float)(*a9).m1.m0 - (float)1e300));
  hi(ov0 ^ ov1); { float r = (float)(*a9).m1.m2[(unsigned)a0 % 3]; depth--; return r; }
}
NOINL S2 f7(uint32_t * a0, S1 a1) {
  int64_t ov0 = 0, ov1 = 0; if (depth > 6) return mk2(1); depth++;
  if (((double)nearbyint((1)) < (1))) {
  } else {
    for (int i266 = 0; i266 < 40; i266 += 3) { if (1) hi(i266);
      hi((uint64_t)(*a0));
    if (1) continue; }
  }
  hi(ov0 ^ ov1); { S2 r = mk2((int64_t)7ull); depth--; return r; }
}
NOINL double f8(int64_t a0, int64_t a1, vf2 a2, S0 a3) {
  int64_t ov0 = 0, ov1 = 0; if (depth > 6) return 0; depth++;
  a3.m1 = (float)fminf((((float)f5((uint64_t)f2i(a2[1]), (double)gi[11], (uint16_t)a1, (int16_t)gb[(unsigned)a0 % 64], mk2((int64_t)255ull), (float)a1, (int8_t)f2i(a3.m0), a3, (float)a1, (S2 *)scratch(1), (double)gb[2], mk1((int64_t)31ull), (bool)a0, a3, (int64_t)f2i(a3.m0)) + (float)rint((float)gb[14])) / (1)), (1));
  hi(ov0 ^ ov1); { double r = (double)fma((double)fma((1), (double)(uint8_t)((int16_t)a0 << (1)), (1)), (double)gi[7], (1)); depth--; return r; }
}
uint64_t H = 14695981039346656037u; int depth; volatile int vol; int64_t gi[16]; double gd[16]; uint8_t gb[64];
int va_int(int n, ...) { va_list a; va_start(a, n); unsigned r = n; while (n-- > 0) r = r * 31 + va_arg(a, int); va_end(a); return r; }
double va_mix(const char *f, ...) { va_list a, b; va_start(a, f); va_copy(b, a); double r = 0; for (; *f; f++) switch (*f) {
  case 'i': r += va_arg(a, int); break; case 'l': r = r * 0.5 + (double)va_arg(a, int64_t); break; case 'd': { double d = va_arg(a, double); hd(d); r += d == d && fabs(d) < 1e30 ? d : 1; break; } }
  hi(va_arg(b, int)); va_end(a); va_end(b); return r; }
int main(void) { int64_t ov0, ov1; setvbuf(stdout, 0, _IOLBF, 0); for (int i = 0; i < 16; i++) gi[i] = i * 0x123456789abcll - 5, gd[i] = i * 1.25 - 3; for (int i = 0; i < 64; i++) gb[i] = i * 37;
  hd(({ double t = (*pf8)((((float)gd[9] != (float)gd[6]) ? (int64_t)f2i(f4((int64_t)gb[59], (int32_t)f2i(gd[11]))) : (int64_t)gi[0]), (int64_t)f2i(va_mix("iddlldliii", (int32_t)gi[4], (double)gb[57], (double)gi[6], (int64_t)f2i(gd[1]), (int64_t)f2i(gd[5]), (double)gd[0], (int64_t)gb[59], (int32_t)gb[18], (int32_t)gi[11], (int32_t)f2i(gd[12]))), (vf2){(float)-3.25, (float)-1.0}, f2((int16_t)gi[12], (uint64_t)f2i(gd[4]))); t; })); printf("10 %016llx\n", (unsigned long long)H);
  hvs8(({ vs8 t = (*pf0)((bool)gi[1], (int64_t)f2i(va_mix("iilddillddli", (int32_t)gb[60], (int32_t)gb[38], (int64_t)gi[10], (double)gb[2], (double)gi[7], (int32_t)gi[11], (int64_t)f2i(gd[1]), (int64_t)f2i(gd[11]), (double)gb[24], (double)gb[61], (int64_t)gi[10], (int32_t)gi[1])), mk2((int64_t)4294967295ull), mk0((int64_t)4294967295ull), (*pf7)((uint32_t *)scratch(1), mk1((int64_t)3ull)), (uint64_t)f2i(va_mix("i", (int32_t)gi[8])), mk1((int64_t)7ull), (((float)gd[2] - (float)gd[12]) - (float)gb[29]), (int8_t)((int16_t)128ull | (int16_t)gi[0]), (((float)gb[40] + (float)gb[24]) - (float)va_int(1, (uint32_t)f2i(gd[9]))), (int64_t)((uint32_t)gb[24] >= (uint32_t)f2i(gd[6])), (uint64_t)((int64_t)3ull & (int64_t)f2i((float)gi[11])), ((vu16){(int8_t)9223372036854775807ull, (int8_t)8ull} - (vu16){(int8_t)3ull, (int8_t)65535ull}), (uint32_t)f2i(f8((int64_t)gb[47], (int64_t)gi[11], (vf2){(float)0.0, (float)1e300}, mk0((int64_t)12779113195236058612ull))), (int32_t)256ull); t; })); printf("12 %016llx\n", (unsigned long long)H);
  return (int)(H & 127);
}
