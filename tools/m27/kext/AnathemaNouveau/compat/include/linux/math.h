/* SPDX-License-Identifier: MIT */
/* Anathema Linux API shim: arithmetic helpers (min/max/rounding/division). */
#ifndef ANV_LINUX_MATH_H
#define ANV_LINUX_MATH_H
#include <linux/types.h>

#define min(a, b) ({ __auto_type __a = (a); __auto_type __b = (b); __a < __b ? __a : __b; })
#define max(a, b) ({ __auto_type __a = (a); __auto_type __b = (b); __a > __b ? __a : __b; })
#define min3(a, b, c) min(min(a, b), c)
#define max3(a, b, c) max(max(a, b), c)
#define min_t(t, a, b) ({ t __a = (a); t __b = (b); __a < __b ? __a : __b; })
#define max_t(t, a, b) ({ t __a = (a); t __b = (b); __a > __b ? __a : __b; })
#define umin(a, b) min_t(u64, (a), (b))
#define umax(a, b) max_t(u64, (a), (b))
#define min_not_zero(a, b) ({ __auto_type __a = (a); __auto_type __b = (b); \
	__a == 0 ? __b : (__b == 0 ? __a : min(__a, __b)); })
#define clamp(v, lo, hi) min(max(v, lo), hi)
#define clamp_t(t, v, lo, hi) min_t(t, max_t(t, v, lo), hi)
#define clamp_val(v, lo, hi) clamp_t(__typeof__(v), v, lo, hi)
#define swap(a, b) do { __auto_type __t = (a); (a) = (b); (b) = __t; } while (0)
#define abs(x) ({ __auto_type __x = (x); __x < 0 ? -__x : __x; })
#define abs_diff(a, b) ({ __auto_type __a = (a); __auto_type __b = (b); __a > __b ? __a - __b : __b - __a; })

#define DIV_ROUND_UP(n, d) (((n) + (d) - 1) / (d))
#define DIV_ROUND_UP_ULL(n, d) ((u64)DIV_ROUND_UP((u64)(n), (u64)(d)))
#define DIV_ROUND_DOWN_ULL(n, d) ((u64)(n) / (d))
#define DIV_ROUND_CLOSEST(x, d) ({ __auto_type __x = (x); __auto_type __d = (d);          \
	(((__typeof__(__x))-1) > 0 || ((__typeof__(__d))-1) > 0 || ((__x) > 0) == ((__d) > 0)) ? \
	(((__x) + ((__d) / 2)) / (__d)) : (((__x) - ((__d) / 2)) / (__d)); })
#define DIV_ROUND_CLOSEST_ULL(x, d) ({ u64 __x = (x); u64 __d = (d); (__x + __d / 2) / __d; })
#define roundup(x, y) ({ __auto_type __y = (y); (((x) + (__y - 1)) / __y) * __y; })
#define rounddown(x, y) ({ __auto_type __x = (x); __x - (__x % (y)); })
/* y must be a power of two */
#define __round_mask(x, y) ((__typeof__(x))((y) - 1))
#define round_up(x, y) ((((x) - 1) | __round_mask(x, y)) + 1)
#define round_down(x, y) ((x) & ~__round_mask(x, y))
#define ALIGN(x, a) (((x) + ((__typeof__(x))(a) - 1)) & ~((__typeof__(x))(a) - 1))
#define ALIGN_DOWN(x, a) ((x) & ~((__typeof__(x))(a) - 1))
#define IS_ALIGNED(x, a) (((x) & ((__typeof__(x))(a) - 1)) == 0)
#define PTR_ALIGN(p, a) ((__typeof__(p))ALIGN((unsigned long)(p), (a)))
#define mult_frac(x, n, d) ({ __auto_type __x = (x); __auto_type __n = (n); __auto_type __d = (d); \
	__auto_type __q = __x / __d; __auto_type __r = __x % __d; __q * __n + __r * __n / __d; })

#define upper_32_bits(n) ((u32)(((u64)(n) >> 16) >> 16))
#define lower_32_bits(n) ((u32)((n) & 0xffffffff))
#define upper_16_bits(n) ((u16)((n) >> 16))
#define lower_16_bits(n) ((u16)((n) & 0xffff))

/* 64-bit division (x86_64 divides natively) */
#define do_div(n, base) ({ u32 __base = (base); u32 __rem = (u32)((u64)(n) % __base); (n) = (u64)(n) / __base; __rem; })
static inline u64 div_u64_rem(u64 n, u32 d, u32 *rem) { *rem = (u32)(n % d); return n / d; }
static inline u64 div_u64(u64 n, u32 d) { return n / d; }
static inline s64 div_s64(s64 n, s32 d) { return n / d; }
static inline u64 div64_u64(u64 n, u64 d) { return n / d; }
static inline s64 div64_s64(s64 n, s64 d) { return n / d; }
static inline u64 div64_u64_rem(u64 n, u64 d, u64 *rem) { *rem = n % d; return n / d; }
static inline u64 mul_u32_u32(u32 a, u32 b) { return (u64)a * b; }
#define div64_ul(n, d) div64_u64((n), (d))
#define DIV64_U64_ROUND_UP(n, d) ({ u64 __d = (d); div64_u64((n) + __d - 1, __d); })
#endif
