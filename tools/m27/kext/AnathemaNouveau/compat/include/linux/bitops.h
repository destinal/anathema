/* SPDX-License-Identifier: MIT */
/* Anathema Linux API shim: bit operations on unsigned long arrays. The set/clear/test_and_* operations are atomic
 * as in Linux; the __ variants are not. */
#ifndef ANV_LINUX_BITOPS_H
#define ANV_LINUX_BITOPS_H
#include <linux/bits.h>
#include <linux/compiler.h>

static inline void set_bit(long nr, volatile unsigned long *a) { __atomic_or_fetch(&a[BIT_WORD(nr)], BIT_MASK(nr), __ATOMIC_SEQ_CST); }
static inline void clear_bit(long nr, volatile unsigned long *a) { __atomic_and_fetch(&a[BIT_WORD(nr)], ~BIT_MASK(nr), __ATOMIC_SEQ_CST); }
static inline void change_bit(long nr, volatile unsigned long *a) { __atomic_xor_fetch(&a[BIT_WORD(nr)], BIT_MASK(nr), __ATOMIC_SEQ_CST); }
static inline bool test_and_set_bit(long nr, volatile unsigned long *a)
{ return __atomic_fetch_or(&a[BIT_WORD(nr)], BIT_MASK(nr), __ATOMIC_SEQ_CST) & BIT_MASK(nr); }
static inline bool test_and_clear_bit(long nr, volatile unsigned long *a)
{ return __atomic_fetch_and(&a[BIT_WORD(nr)], ~BIT_MASK(nr), __ATOMIC_SEQ_CST) & BIT_MASK(nr); }
static inline bool test_and_change_bit(long nr, volatile unsigned long *a)
{ return __atomic_fetch_xor(&a[BIT_WORD(nr)], BIT_MASK(nr), __ATOMIC_SEQ_CST) & BIT_MASK(nr); }
static inline void __set_bit(long nr, volatile unsigned long *a) { a[BIT_WORD(nr)] |= BIT_MASK(nr); }
static inline void __clear_bit(long nr, volatile unsigned long *a) { a[BIT_WORD(nr)] &= ~BIT_MASK(nr); }
static inline void __change_bit(long nr, volatile unsigned long *a) { a[BIT_WORD(nr)] ^= BIT_MASK(nr); }
static inline bool __test_and_set_bit(long nr, volatile unsigned long *a)
{ bool o = a[BIT_WORD(nr)] & BIT_MASK(nr); a[BIT_WORD(nr)] |= BIT_MASK(nr); return o; }
static inline bool __test_and_clear_bit(long nr, volatile unsigned long *a)
{ bool o = a[BIT_WORD(nr)] & BIT_MASK(nr); a[BIT_WORD(nr)] &= ~BIT_MASK(nr); return o; }
static inline bool test_bit(long nr, const volatile unsigned long *a) { return (a[BIT_WORD(nr)] >> (nr % BITS_PER_LONG)) & 1; }
#define clear_bit_unlock clear_bit
#define test_and_set_bit_lock test_and_set_bit

/* find first set (1-based, 0 for none), last set (1-based), and 0-based variants on non-zero words */
static inline int ffs(int x) { return __builtin_ffs(x); }
static inline int fls(unsigned int x) { return x ? 32 - __builtin_clz(x) : 0; }
static inline int fls64(u64 x) { return x ? 64 - __builtin_clzll(x) : 0; }
/* Linux leaves these undefined for 0 (ffz: for ~0); here they give 0, since nvkm evaluates __ffs64(0) in a loop
 * condition before testing the mask (engine/device/user.c nvkm_udevice_child_get) and the builtins are UB on 0 */
static inline unsigned long __ffs(unsigned long x) { return x ? __builtin_ctzl(x) : 0; }
static inline unsigned long __fls(unsigned long x) { return x ? 63 - __builtin_clzl(x) : 0; }
static inline unsigned long __ffs64(u64 x) { return x ? __builtin_ctzll(x) : 0; }
static inline unsigned long ffz(unsigned long x) { return ~x ? __builtin_ctzl(~x) : 0; }
static inline unsigned int hweight8(unsigned int w) { return __builtin_popcount(w & 0xff); }
static inline unsigned int hweight16(unsigned int w) { return __builtin_popcount(w & 0xffff); }
static inline unsigned int hweight32(unsigned int w) { return __builtin_popcount(w); }
static inline unsigned long hweight64(u64 w) { return __builtin_popcountll(w); }
static inline unsigned long hweight_long(unsigned long w) { return __builtin_popcountl(w); }
static inline u32 rol32(u32 w, unsigned int s) { return (w << (s & 31)) | (w >> ((-s) & 31)); }
static inline u32 ror32(u32 w, unsigned int s) { return (w >> (s & 31)) | (w << ((-s) & 31)); }
static inline int get_count_order(unsigned int count) { return count ? fls(count - 1) : -1; }
#define sign_extend32(v, idx) ((s32)((u32)(v) << (31 - (idx))) >> (31 - (idx)))
#define sign_extend64(v, idx) ((s64)((u64)(v) << (63 - (idx))) >> (63 - (idx)))

unsigned long lk_find_next_bit(const unsigned long *a, unsigned long size, unsigned long off);
unsigned long lk_find_next_zero_bit(const unsigned long *a, unsigned long size, unsigned long off);
unsigned long lk_find_last_bit(const unsigned long *a, unsigned long size);
#define find_next_bit lk_find_next_bit
#define find_next_zero_bit lk_find_next_zero_bit
#define find_first_bit(a, size) lk_find_next_bit((a), (size), 0)
#define find_first_zero_bit(a, size) lk_find_next_zero_bit((a), (size), 0)
#define find_last_bit lk_find_last_bit
#define for_each_set_bit(bit, addr, size) \
	for ((bit) = find_first_bit((addr), (size)); (bit) < (size); (bit) = find_next_bit((addr), (size), (bit) + 1))
#define for_each_clear_bit(bit, addr, size) \
	for ((bit) = find_first_zero_bit((addr), (size)); (bit) < (size); (bit) = find_next_zero_bit((addr), (size), (bit) + 1))
#define for_each_set_bit_from(bit, addr, size) \
	for ((bit) = find_next_bit((addr), (size), (bit)); (bit) < (size); (bit) = find_next_bit((addr), (size), (bit) + 1))
#endif
