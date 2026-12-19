/* SPDX-License-Identifier: MIT */
/* request_firmware on mk_firmware_get (the kext's pinned firmware, by nouveau's path). */
#ifndef ANV_LINUX_FIRMWARE_H
#define ANV_LINUX_FIRMWARE_H
#include <linux/types.h>
struct device;
struct firmware {
	size_t size;
	const u8 *data;
	const void *mk;		/* the handle mk_firmware_put takes */
};
int lk_request_firmware(const struct firmware **fw, const char *name, struct device *dev, bool warn);
void lk_release_firmware(const struct firmware *fw);
#define request_firmware(fw, n, d) lk_request_firmware((fw), (n), (d), true)
#define request_firmware_direct(fw, n, d) lk_request_firmware((fw), (n), (d), false)
#define firmware_request_nowarn(fw, n, d) lk_request_firmware((fw), (n), (d), false)
#define release_firmware(fw) lk_release_firmware(fw)
#endif
