/* SPDX-License-Identifier: MIT */
/* device tree (Tegra, and the OF VBIOS source): not present on PCs */
#ifndef ANV_LINUX_OF_DEVICE_H
#define ANV_LINUX_OF_DEVICE_H
#include <linux/device.h>
struct device_node;
struct of_device_id { char compatible[128]; const void *data; };
static inline const void *of_device_get_match_data(const struct device *d) { (void)d; return NULL; }
static inline const void *of_get_property(const struct device_node *n, const char *name, int *len)
{ (void)n; (void)name; if (len) *len = 0; return NULL; }
#endif
