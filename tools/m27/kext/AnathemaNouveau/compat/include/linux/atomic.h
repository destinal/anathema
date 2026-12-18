/* SPDX-License-Identifier: MIT */
/* Anathema Linux API shim: atomics on the compiler's __atomic builtins (sequentially consistent, which is at least
 * as strong as every ordering the Linux API promises). */
#ifndef ANV_LINUX_ATOMIC_H
#define ANV_LINUX_ATOMIC_H
#include <linux/types.h>
#define ATOMIC_INIT(i) { (i) }
#define ATOMIC64_INIT(i) { (i) }
#define __ANV_ATOMIC_OPS(pfx, at, t)                                                                    \
static inline t pfx##_read(const at *v) { return __atomic_load_n(&v->counter, __ATOMIC_SEQ_CST); }      \
static inline void pfx##_set(at *v, t i) { __atomic_store_n(&v->counter, i, __ATOMIC_SEQ_CST); }        \
static inline void pfx##_add(t i, at *v) { __atomic_add_fetch(&v->counter, i, __ATOMIC_SEQ_CST); }      \
static inline void pfx##_sub(t i, at *v) { __atomic_sub_fetch(&v->counter, i, __ATOMIC_SEQ_CST); }      \
static inline void pfx##_inc(at *v) { pfx##_add(1, v); }                                                \
static inline void pfx##_dec(at *v) { pfx##_sub(1, v); }                                                \
static inline t pfx##_add_return(t i, at *v) { return __atomic_add_fetch(&v->counter, i, __ATOMIC_SEQ_CST); } \
static inline t pfx##_sub_return(t i, at *v) { return __atomic_sub_fetch(&v->counter, i, __ATOMIC_SEQ_CST); } \
static inline t pfx##_fetch_add(t i, at *v) { return __atomic_fetch_add(&v->counter, i, __ATOMIC_SEQ_CST); } \
static inline t pfx##_fetch_sub(t i, at *v) { return __atomic_fetch_sub(&v->counter, i, __ATOMIC_SEQ_CST); } \
static inline t pfx##_inc_return(at *v) { return pfx##_add_return(1, v); }                              \
static inline t pfx##_dec_return(at *v) { return pfx##_sub_return(1, v); }                              \
static inline bool pfx##_inc_and_test(at *v) { return pfx##_add_return(1, v) == 0; }                    \
static inline bool pfx##_dec_and_test(at *v) { return pfx##_sub_return(1, v) == 0; }                    \
static inline bool pfx##_sub_and_test(t i, at *v) { return pfx##_sub_return(i, v) == 0; }               \
static inline t pfx##_xchg(at *v, t n) { return __atomic_exchange_n(&v->counter, n, __ATOMIC_SEQ_CST); } \
static inline t pfx##_cmpxchg(at *v, t o, t n)                                                          \
{ __atomic_compare_exchange_n(&v->counter, &o, n, false, __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST); return o; } \
static inline bool pfx##_try_cmpxchg(at *v, t *o, t n)                                                  \
{ return __atomic_compare_exchange_n(&v->counter, o, n, false, __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST); }   \
static inline void pfx##_or(t i, at *v) { __atomic_or_fetch(&v->counter, i, __ATOMIC_SEQ_CST); }        \
static inline void pfx##_and(t i, at *v) { __atomic_and_fetch(&v->counter, i, __ATOMIC_SEQ_CST); }      \
static inline void pfx##_andnot(t i, at *v) { __atomic_and_fetch(&v->counter, ~i, __ATOMIC_SEQ_CST); }  \
static inline t pfx##_fetch_or(t i, at *v) { return __atomic_fetch_or(&v->counter, i, __ATOMIC_SEQ_CST); } \
static inline t pfx##_fetch_and(t i, at *v) { return __atomic_fetch_and(&v->counter, i, __ATOMIC_SEQ_CST); } \
/* add a unless the value is u; true if it added */                                                     \
static inline bool pfx##_add_unless(at *v, t a, t u)                                                    \
{                                                                                                       \
	t c = pfx##_read(v);                                                                            \
	do { if (c == u) return false; } while (!pfx##_try_cmpxchg(v, &c, c + a));                      \
	return true;                                                                                    \
}                                                                                                       \
static inline bool pfx##_inc_not_zero(at *v) { return pfx##_add_unless(v, 1, 0); }
__ANV_ATOMIC_OPS(atomic, atomic_t, int)
__ANV_ATOMIC_OPS(atomic64, atomic64_t, s64)
#undef __ANV_ATOMIC_OPS

#define xchg(p, n) __atomic_exchange_n((p), (n), __ATOMIC_SEQ_CST)
#define cmpxchg(p, o, n) ({ __typeof__(*(p)) __o = (o); \
	__atomic_compare_exchange_n((p), &__o, (n), false, __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST); __o; })
#define try_cmpxchg(p, po, n) __atomic_compare_exchange_n((p), (po), (n), false, __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST)
#define smp_mb() __atomic_thread_fence(__ATOMIC_SEQ_CST)
#define smp_rmb() __atomic_thread_fence(__ATOMIC_ACQUIRE)
#define smp_wmb() __atomic_thread_fence(__ATOMIC_RELEASE)
#define mb() __asm__ __volatile__("mfence" ::: "memory")
#define rmb() __asm__ __volatile__("lfence" ::: "memory")
#define wmb() __asm__ __volatile__("sfence" ::: "memory")
#define dma_rmb() barrier()
#define dma_wmb() barrier()
#define smp_mb__before_atomic() barrier()
#define smp_mb__after_atomic() barrier()
#define smp_load_acquire(p) __atomic_load_n((p), __ATOMIC_ACQUIRE)
#define smp_store_release(p, v) __atomic_store_n((p), (v), __ATOMIC_RELEASE)
#define smp_store_mb(var, v) do { WRITE_ONCE(var, v); smp_mb(); } while (0)
#endif
