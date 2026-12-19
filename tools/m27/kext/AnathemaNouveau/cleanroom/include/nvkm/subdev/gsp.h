/* SPDX-License-Identifier: MIT */
/*
 * Clean-room replacement for include/nvkm/subdev/gsp.h, which carries no licence notice upstream.
 * Written from its uses in the MIT files of upstream/ only, without reading the original.
 *
 * Milestone-1 subset (GM20x has no GSP; device->gsp is always NULL). Derived from:
 * include/nvkm/core/layout.h (struct nvkm_gsp is a subdev type held by pointer); include/nvkm/engine/disp.h,
 * include/nvkm/subdev/mmu.h, include/nvkm/engine/fifo.h (embed struct nvkm_gsp_client, nvkm_gsp_device,
 * nvkm_gsp_object and nvkm_gsp_event by value); subdev/mmu/vmm.c, engine/disp/outp.c and engine/disp/uconn.c
 * (test rm.client.gsp as "this object belongs to GSP-RM"); subdev/bus/gf100.c, devinit/gm107.c, fuse/gm107.c,
 * gpio/gk104.c, i2c/gm200.c, instmem/nv50.c, privring/gm200.c, top/gk104.c (nvkm_gsp_rm(device->gsp) as a
 * boolean: the GPU is run by GSP-RM firmware, so the host-side code stays out of the way); subdev/acr/base.c
 * (&device->gsp->falcon: a struct nvkm_falcon member, the falcon ACR's GSP images boot on; GA10x only).
 *
 * The GSP-RM interface itself (RPCs, the r535 objects) is not part of this port and nothing of it is declared
 * here beyond the members above.
 */
#ifndef __NVKM_GSP_H__
#define __NVKM_GSP_H__
#include <core/subdev.h>
#include <core/falcon.h>
struct nvkm_gsp;

struct nvkm_gsp {
	struct nvkm_subdev subdev;
	struct nvkm_falcon falcon;
	bool rm;		/* GSP-RM firmware runs the GPU */
};

/* true when GSP-RM runs the GPU; never on GM20x */
static inline bool
nvkm_gsp_rm(struct nvkm_gsp *gsp)
{
	return gsp && gsp->rm;
}

/* handles of objects owned by GSP-RM; gsp is NULL when the object does not exist */
struct nvkm_gsp_client {
	struct nvkm_gsp *gsp;
	u32 object;
};

struct nvkm_gsp_object {
	struct nvkm_gsp_client *client;
	struct nvkm_gsp_object *parent;
	u32 handle;
};

struct nvkm_gsp_device {
	struct nvkm_gsp_object object;
	struct nvkm_gsp_object subdevice;
};

struct nvkm_gsp_event {
	struct nvkm_gsp_device *device;
	u32 id;
	struct list_head head;
};
#endif
