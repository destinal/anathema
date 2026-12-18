/* SPDX-License-Identifier: MIT */
/* jiffies are milliseconds of mk_now_ns (HZ = 1000) */
#ifndef ANV_LINUX_JIFFIES_H
#define ANV_LINUX_JIFFIES_H
#include <linux/types.h>
#include <mk.h>
#define HZ 1000
#define MAX_JIFFY_OFFSET ((long)(~0UL >> 2))
#define MAX_SCHEDULE_TIMEOUT ((long)(~0UL >> 1))
static inline u64 lk_jiffies(void) { return mk_now_ns() / 1000000ULL; }
#define jiffies ((unsigned long)lk_jiffies())
#define jiffies_64 lk_jiffies()
static inline unsigned long msecs_to_jiffies(unsigned int ms) { return ms; }
static inline unsigned long usecs_to_jiffies(unsigned int us) { return (us + 999) / 1000; }
static inline unsigned long nsecs_to_jiffies(u64 ns) { return (unsigned long)((ns + 999999) / 1000000); }
static inline unsigned int jiffies_to_msecs(unsigned long j) { return (unsigned int)j; }
static inline unsigned int jiffies_to_usecs(unsigned long j) { return (unsigned int)(j * 1000); }
static inline u64 jiffies_to_nsecs(unsigned long j) { return (u64)j * 1000000ULL; }
#define time_after(a, b) ((long)((b) - (a)) < 0)
#define time_before(a, b) time_after(b, a)
#define time_after_eq(a, b) ((long)((a) - (b)) >= 0)
#define time_before_eq(a, b) time_after_eq(b, a)
#define time_is_before_jiffies(a) time_after(jiffies, a)
#define time_is_after_jiffies(a) time_before(jiffies, a)
#endif
