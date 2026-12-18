/* SPDX-License-Identifier: MIT */
/*
 * anv_priv.h: what glue/anv.c and glue/anv_disp.c share inside anv-nvkm.o. Not part of the kext interface (anv.h,
 * anv_disp.h); built with nvkm's include paths.
 */
#ifndef ANV_PRIV_H
#define ANV_PRIV_H
#include <core/device.h>
#include <core/pci.h>
#include <linux/pci.h>
#include "anv.h"
#include "anv_disp.h"

struct anv_disp;

struct anv_device {
	struct nvkm_device_pci npci;	/* .device is the nvkm device */
	struct pci_dev pdev;
	struct anv_pci_desc desc;
	char cfg[128];
	char dbg[128];
	u64 handle;			/* nvkm's device handle (nvkm_device_find), for the display client */
	u32 boot0;
	int inited;
	int init_error;
	struct anv_disp *disp;		/* the display client, created on first use (anv_disp.c) */
};

/* Destroy the display client (its objects and channels: every head goes dark) if there is one; final (device
 * destroy) also frees the surfaces still allocated. The next anv_disp_* call after anv_device_init rebuilds it. */
void anv_disp_teardown(struct anv_device *adev, int final);
#endif
