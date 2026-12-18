/* SPDX-License-Identifier: MIT */
/* Delays on mk_delay_us/mk_sleep_ms (which sleep when the caller may block and spin otherwise). */
#ifndef ANV_LINUX_DELAY_H
#define ANV_LINUX_DELAY_H
#include <linux/types.h>
#include <mk.h>
static inline void udelay(unsigned long us) { mk_delay_us(us); }
static inline void ndelay(unsigned long ns) { mk_delay_us((ns + 999) / 1000); }
static inline void mdelay(unsigned long ms) { mk_delay_us((u64)ms * 1000); }
static inline void msleep(unsigned int ms) { mk_sleep_ms(ms); }
static inline unsigned long msleep_interruptible(unsigned int ms) { mk_sleep_ms(ms); return 0; }
static inline void usleep_range(unsigned long min, unsigned long max) { (void)max; mk_delay_us(min); }
static inline void fsleep(unsigned long us) { mk_delay_us(us); }
static inline void ssleep(unsigned int s) { mk_sleep_ms(s * 1000); }
#endif
