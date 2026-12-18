/* SPDX-License-Identifier: MIT */
/*
 * Clean-room replacement for include/nvkm/subdev/fault.h, which carries no licence notice upstream.
 * Written from its uses in the MIT files of upstream/ only, without reading the original.
 *
 * Milestone-1 subset. Derived from: include/nvkm/core/layout.h (struct nvkm_fault is a subdev type held by
 * pointer in struct nvkm_device), nvkm/engine/device/priv.h (includes this header), nvkm/engine/device/user.c
 * (device->fault->user is a struct nvkm_device_oclass offered to clients) and the subdev/fault/ sources (fault->func,
 * fault->subdev). GM20x has no fault subdev, so none is ever created here. The replayable-fault
 * buffer subdev (GP100+) is not declared here.
 *
 * struct nvkm_fault_data (added with fifo): the fields engine/fifo/gm107.c, gf100.c and gp100.c and
 * subdev/fault/gv100.c and tu102.c fill (inst, addr, time from 64-bit register pairs; engine, valid, gpc, hub,
 * access, client, reason from bit fields of at most 8 bits) and gf100_fifo_mmu_fault_recover/nvkm_fifo_fault read.
 * The widths of the small fields are a choice (u8; the largest value any user stores is 0xff).
 */
#ifndef __NVKM_FAULT_H__
#define __NVKM_FAULT_H__
#include <core/subdev.h>
#include <core/device.h>

struct nvkm_fault_data {
	u64  addr;
	u64  inst;
	u64  time;
	u8   engine;
	u8   valid;
	u8   gpc;
	u8   hub;
	u8   access;
	u8   client;
	u8   reason;
};

struct nvkm_fault {
	const struct nvkm_fault_func *func;
	struct nvkm_subdev subdev;
	struct nvkm_device_oclass user;
};
#endif
