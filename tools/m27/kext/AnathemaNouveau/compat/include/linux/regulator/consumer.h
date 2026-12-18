/* SPDX-License-Identifier: MIT */
/* SoC regulators (Tegra only): never reached on PCI GPUs */
#ifndef ANV_LINUX_REGULATOR_CONSUMER_H
#define ANV_LINUX_REGULATOR_CONSUMER_H
#include <linux/err.h>
struct regulator;
static inline int regulator_enable(struct regulator *r) { (void)r; return -ENODEV; }
static inline int regulator_disable(struct regulator *r) { (void)r; return 0; }
static inline int regulator_get_voltage(struct regulator *r) { (void)r; return -ENODEV; }
static inline int regulator_set_voltage(struct regulator *r, int a, int b) { (void)r; (void)a; (void)b; return -ENODEV; }
#endif
