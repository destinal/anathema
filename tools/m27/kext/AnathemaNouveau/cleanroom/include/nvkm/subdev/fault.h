/* SPDX-License-Identifier: MIT */
/*
 * Clean-room replacement for include/nvkm/subdev/fault.h, which carries no licence notice upstream.
 * Written from its uses in the MIT files of upstream/ only, without reading the original.
 *
 * Milestone-1 subset. Derived from: include/nvkm/core/layout.h (struct nvkm_fault is a subdev type held by
 * pointer in struct nvkm_device), nvkm/engine/device/priv.h (includes this header), nvkm/engine/device/user.c
 * (device->fault->user is a struct nvkm_device_oclass offered to clients) and the subdev/fault/ sources (fault->func,
 * fault->subdev). GM20x has no fault subdev, so none is ever created here. The replayable-fault
 * buffer subdev (GP100+) and the struct nvkm_fault_data that engine/fifo fills are not needed by GM20x display
 * and are not declared here; derive them from the engine/fifo/ sources and the subdev/fault/ sources when fifo is added.
 */
#ifndef __NVKM_FAULT_H__
#define __NVKM_FAULT_H__
#include <core/subdev.h>
#include <core/device.h>

struct nvkm_fault {
	const struct nvkm_fault_func *func;
	struct nvkm_subdev subdev;
	struct nvkm_device_oclass user;
};
#endif
