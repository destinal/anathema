/* SPDX-License-Identifier: MIT */
/* platform (Tegra SoC) devices are never created here: only the type exists. */
#ifndef ANV_LINUX_PLATFORM_DEVICE_H
#define ANV_LINUX_PLATFORM_DEVICE_H
#include <linux/device.h>
struct platform_device { const char *name; int id; struct device dev; };
#define to_platform_device(d) container_of((d), struct platform_device, dev)
#endif
