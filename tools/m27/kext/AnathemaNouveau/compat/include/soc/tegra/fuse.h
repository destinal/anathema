/* SPDX-License-Identifier: MIT */
/* Tegra fuses: not on PCs */
#ifndef ANV_SOC_TEGRA_FUSE_H
#define ANV_SOC_TEGRA_FUSE_H
#include <linux/types.h>
#include <linux/errno.h>
static inline int tegra_fuse_readl(unsigned long off, u32 *v) { (void)off; (void)v; return -ENODEV; }
static inline u32 tegra_sku_info_gpu_speedo_id(void) { return 0; }
#endif
