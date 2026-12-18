/* SPDX-License-Identifier: MIT */
/* DMI matching: no DMI table is consulted, so no quirk by machine model applies (nvkm's only one is a MacBook Pro
 * 10,1 GPIO reset, not a desktop GTX 970). */
#ifndef ANV_LINUX_DMI_H
#define ANV_LINUX_DMI_H
#include <linux/types.h>
enum dmi_field { DMI_NONE, DMI_BIOS_VENDOR, DMI_SYS_VENDOR, DMI_PRODUCT_NAME, DMI_PRODUCT_VERSION, DMI_BOARD_VENDOR, DMI_BOARD_NAME };
struct dmi_strmatch { unsigned char slot; char substr[79]; };
struct dmi_system_id {
	int (*callback)(const struct dmi_system_id *);
	const char *ident;
	struct dmi_strmatch matches[4];
	void *driver_data;
};
#define DMI_MATCH(a, b) { .slot = a, .substr = b }
#define DMI_EXACT_MATCH(a, b) { .slot = a, .substr = b }
static inline int dmi_check_system(const struct dmi_system_id *list) { (void)list; return 0; }
static inline const char *dmi_get_system_info(int field) { (void)field; return NULL; }
#endif
