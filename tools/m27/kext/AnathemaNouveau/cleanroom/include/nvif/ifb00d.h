/* SPDX-License-Identifier: MIT */
/*
 * Clean-room replacement for include/nvif/ifb00d.h, which carries no licence notice upstream.
 * Written from its uses in the MIT files of upstream/ only, without reading the original.
 *
 * Derived from: nvkm/subdev/mmu/vmmgm200.c (gm200_vmm_new_ unpacks union { gm200_vmm_vn vn; gm200_vmm_v0 v0; }
 * and switches on v0.bigpage, the big-page shift 16 or 17; an empty block, as nvkm_vmm_new(..., NULL, 0, ...)
 * passes, selects 128KiB big pages).
 */
#ifndef ANV_CLEANROOM_NVIF_IFB00D_H
#define ANV_CLEANROOM_NVIF_IFB00D_H

/* GM200 VMM creation arguments */
struct gm200_vmm_vn {
};

struct gm200_vmm_v0 {
	__u8  version;
	__u8  bigpage;
	__u8  pad02[6];
};
#endif
