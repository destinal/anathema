/* SPDX-License-Identifier: MIT */
/* runtime power management is not used (the GPU stays powered while the kext runs) */
#ifndef ANV_LINUX_PM_RUNTIME_H
#define ANV_LINUX_PM_RUNTIME_H
#include <linux/device.h>
static inline int pm_runtime_get_sync(struct device *d) { (void)d; return 0; }
static inline int pm_runtime_put_autosuspend(struct device *d) { (void)d; return 0; }
static inline void pm_runtime_mark_last_busy(struct device *d) { (void)d; }
static inline int pm_runtime_get_noresume(struct device *d) { (void)d; return 0; }
static inline int pm_runtime_put(struct device *d) { (void)d; return 0; }
static inline bool pm_runtime_suspended(struct device *d) { (void)d; return false; }
#endif
