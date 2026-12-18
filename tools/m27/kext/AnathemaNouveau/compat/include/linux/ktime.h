/* SPDX-License-Identifier: MIT */
#ifndef ANV_LINUX_KTIME_H
#define ANV_LINUX_KTIME_H
#include <linux/types.h>
#include <linux/jiffies.h>
#include <mk.h>
#define NSEC_PER_USEC 1000L
#define NSEC_PER_MSEC 1000000L
#define NSEC_PER_SEC 1000000000L
#define USEC_PER_MSEC 1000L
#define USEC_PER_SEC 1000000L
#define MSEC_PER_SEC 1000L
static inline ktime_t ktime_get(void) { return (ktime_t)mk_now_ns(); }
static inline ktime_t ktime_get_raw(void) { return ktime_get(); }
static inline ktime_t ktime_get_real(void) { return ktime_get(); }
static inline ktime_t ktime_get_boottime(void) { return ktime_get(); }
static inline u64 ktime_get_ns(void) { return mk_now_ns(); }
static inline u64 ktime_get_raw_ns(void) { return mk_now_ns(); }
static inline u64 ktime_get_mono_fast_ns(void) { return mk_now_ns(); }
static inline u64 local_clock(void) { return mk_now_ns(); }
static inline s64 ktime_to_ns(ktime_t t) { return t; }
static inline s64 ktime_to_us(ktime_t t) { return t / 1000; }
static inline s64 ktime_to_ms(ktime_t t) { return t / 1000000; }
static inline ktime_t ns_to_ktime(u64 ns) { return (ktime_t)ns; }
static inline ktime_t ms_to_ktime(u64 ms) { return (ktime_t)(ms * 1000000ULL); }
static inline ktime_t us_to_ktime(u64 us) { return (ktime_t)(us * 1000ULL); }
static inline ktime_t ktime_add(ktime_t a, ktime_t b) { return a + b; }
static inline ktime_t ktime_sub(ktime_t a, ktime_t b) { return a - b; }
static inline ktime_t ktime_add_ns(ktime_t a, u64 ns) { return a + (ktime_t)ns; }
static inline ktime_t ktime_add_us(ktime_t a, u64 us) { return a + (ktime_t)us * 1000; }
static inline ktime_t ktime_add_ms(ktime_t a, u64 ms) { return a + (ktime_t)ms * 1000000; }
static inline s64 ktime_us_delta(ktime_t a, ktime_t b) { return ktime_to_us(a - b); }
static inline s64 ktime_ms_delta(ktime_t a, ktime_t b) { return ktime_to_ms(a - b); }
static inline int ktime_compare(ktime_t a, ktime_t b) { return a < b ? -1 : a > b; }
static inline bool ktime_after(ktime_t a, ktime_t b) { return a > b; }
static inline bool ktime_before(ktime_t a, ktime_t b) { return a < b; }
static inline ktime_t ktime_set(s64 sec, unsigned long ns) { return sec * NSEC_PER_SEC + (s64)ns; }
struct timespec64 { s64 tv_sec; long tv_nsec; };
static inline struct timespec64 ns_to_timespec64(s64 ns)
{
	struct timespec64 t = { ns / NSEC_PER_SEC, (long)(ns % NSEC_PER_SEC) };
	return t;
}
static inline void ktime_get_real_ts64(struct timespec64 *ts) { *ts = ns_to_timespec64(ktime_get()); }
#endif
