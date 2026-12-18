/* SPDX-License-Identifier: MIT */
/*
 * Clean-room replacement for include/nvif/if900b.h, which carries no licence notice upstream.
 * Written from its uses in the MIT files of upstream/ only, without reading the original.
 *
 * Derived from: nvkm/subdev/mmu/memgf100.c (gf100_mem_new unpacks union { gf100_mem_vn vn; gf100_mem_v0 v0; }
 * and reads v0.contig as a boolean; gf100_mem_map unpacks union { gf100_mem_map_vn vn; gf100_mem_map_v0 v0; }
 * and copies v0.ro and v0.kind into a struct gf100_vmm_map_v0). The vn forms match an empty argument block.
 */
#ifndef ANV_CLEANROOM_NVIF_IF900B_H
#define ANV_CLEANROOM_NVIF_IF900B_H

/* GF100 VRAM allocation arguments */
struct gf100_mem_vn {
};

struct gf100_mem_v0 {
	__u8  version;
	__u8  contig;
	__u8  pad02[6];
};

/* GF100 BAR1 mapping arguments */
struct gf100_mem_map_vn {
};

struct gf100_mem_map_v0 {
	__u8  version;
	__u8  ro;
	__u8  kind;
	__u8  pad03[5];
};
#endif
