/* SPDX-License-Identifier: MIT */
/* ACPI is not offered to nvkm (CONFIG_ACPI is not set): the VBIOS from ACPI _ROM, the _DSM calls and the AC-adapter
 * notifier are left out; nvkm's own #ifdef CONFIG_ACPI paths then compile to nothing. These declarations cover the
 * names nvkm still uses outside those paths; they never succeed. */
#ifndef ANV_LINUX_ACPI_H
#define ANV_LINUX_ACPI_H
#include <linux/types.h>
#include <linux/errno.h>
#include <linux/notifier.h>
#include <linux/device.h>
typedef void *acpi_handle;
typedef u32 acpi_status;
#define AE_OK 0
#define ACPI_FAILURE(s) ((s) != AE_OK)
#define ACPI_SUCCESS(s) ((s) == AE_OK)
#define ACPI_HANDLE(dev) ((acpi_handle)NULL)
struct acpi_bus_event { const char *device_class; const char *bus_id; u32 type; u32 data; };
static inline int register_acpi_notifier(struct notifier_block *nb) { (void)nb; return 0; }
static inline int unregister_acpi_notifier(struct notifier_block *nb) { (void)nb; return 0; }
static inline bool acpi_video_backlight_use_native(void) { return true; }
#endif
