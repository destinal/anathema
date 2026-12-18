/* SPDX-License-Identifier: MIT */
/* SoC clocks (Tegra only): type only, never reached on PCI GPUs */
#ifndef ANV_LINUX_CLK_H
#define ANV_LINUX_CLK_H
#include <linux/err.h>
struct clk;
static inline int clk_prepare_enable(struct clk *c) { (void)c; return -ENODEV; }
static inline void clk_disable_unprepare(struct clk *c) { (void)c; }
static inline unsigned long clk_get_rate(struct clk *c) { (void)c; return 0; }
static inline int clk_set_rate(struct clk *c, unsigned long r) { (void)c; (void)r; return -ENODEV; }
#endif
