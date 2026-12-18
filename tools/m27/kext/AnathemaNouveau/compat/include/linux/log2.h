/* SPDX-License-Identifier: MIT */
#ifndef ANV_LINUX_LOG2_H
#define ANV_LINUX_LOG2_H
#include <linux/bitops.h>
/* floor(log2(n)); n must be non-zero */
#define ilog2(n) ((int)(63 - __builtin_clzll((u64)(n))))
static inline bool is_power_of_2(unsigned long n) { return n != 0 && (n & (n - 1)) == 0; }
static inline unsigned long roundup_pow_of_two(unsigned long n) { return n <= 1 ? 1 : 1UL << fls64(n - 1); }
static inline unsigned long rounddown_pow_of_two(unsigned long n) { return 1UL << (fls64(n) - 1); }
/* ceil(log2(n)), 0 for n <= 1 */
#define order_base_2(n) ((n) <= 1 ? 0 : ilog2((u64)(n) - 1) + 1)
#endif
