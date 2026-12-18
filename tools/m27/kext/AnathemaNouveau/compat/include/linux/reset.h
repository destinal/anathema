/* SPDX-License-Identifier: MIT */
/* SoC reset lines (Tegra only): never reached */
#ifndef ANV_LINUX_RESET_H
#define ANV_LINUX_RESET_H
#include <linux/err.h>
struct reset_control;
static inline int reset_control_assert(struct reset_control *r) { (void)r; return -ENODEV; }
static inline int reset_control_deassert(struct reset_control *r) { (void)r; return -ENODEV; }
#endif
