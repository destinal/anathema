/* SPDX-License-Identifier: MIT */
/*
 * Clean-room replacement for include/nvif/if900d.h, which carries no licence notice upstream.
 * Written from its uses in the MIT files of upstream/ only, without reading the original.
 *
 * Derived from: nvkm/subdev/mmu/vmmgf100.c (gf100_vmm_valid unpacks union { gf100_vmm_map_vn vn;
 * gf100_vmm_map_v0 v0; }, reads v0.vol/ro/priv as booleans and v0.kind as a u8 storage kind; an empty block
 * takes the defaults), nvkm/subdev/mmu/memgf100.c (zero-initialises a struct gf100_vmm_map_v0 and sets ro and
 * kind), nvkm/engine/fifo/gk104.c and engine/gr/gf100.c (initialise one with .priv = 1).
 * nvkm/subdev/mmu/base.c includes this header but uses nothing from it.
 */
#ifndef ANV_CLEANROOM_NVIF_IF900D_H
#define ANV_CLEANROOM_NVIF_IF900D_H

/* GF100-family VMM map arguments */
struct gf100_vmm_map_vn {
};

struct gf100_vmm_map_v0 {
	__u8  version;
	__u8  vol;
	__u8  ro;
	__u8  priv;
	__u8  kind;
	__u8  pad05[3];
};
#endif
