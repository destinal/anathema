/* SPDX-License-Identifier: MIT */
/* request_firmware on mk_firmware_get: the kext serves the pinned files (embedded or from its runtime path), by
 * nouveau's path. */
#include <linux/kernel.h>
#include <linux/firmware.h>
#include <linux/device.h>
#include <linux/slab.h>

int lk_request_firmware(const struct firmware **pfw, const char *name, struct device *dev, bool warn)
{
	struct firmware *fw;
	uint64_t size = 0;
	const void *data;
	*pfw = NULL;
	data = mk_firmware_get(name, &size);
	if (!data) {
		if (warn)
			lk_dev_printk(KERN_ERR, dev, "firmware %s is not available\n", name);
		return -ENOENT;
	}
	if (!(fw = kzalloc(sizeof(*fw), GFP_KERNEL))) {
		mk_firmware_put(data);
		return -ENOMEM;
	}
	fw->data = data;
	fw->size = size;
	fw->mk = data;
	*pfw = fw;
	return 0;
}

void lk_release_firmware(const struct firmware *fw)
{
	if (!fw)
		return;
	mk_firmware_put(fw->mk);
	kfree(fw);
}
