/* SPDX-License-Identifier: MIT */
/*
 * Clean-room replacement for include/nvif/if000a.h, which carries no licence notice upstream.
 * Written from its uses in the MIT files of upstream/ only, without reading the original.
 *
 * Derived from: nvkm/subdev/mmu/mem.c (nvkm_mem_new_host unpacks union { vn; v0; } with nvif_unpack/nvif_unvers
 * from nvif/unpack.h: v0.version is checked, v0.dma is stored into a dma_addr_t * and v0.sgl into a
 * struct scatterlist *; vn must match an empty argument block, so it has no members).
 *
 * Milestone-1 subset: only the host-RAM allocation arguments; the memory object's methods are not declared.
 */
#ifndef ANV_CLEANROOM_NVIF_IF000A_H
#define ANV_CLEANROOM_NVIF_IF000A_H

struct scatterlist;

/* kernel-internal: describe host pages someone else already has, by DMA address array or by scatterlist */
struct nvif_mem_ram_vn {
};

struct nvif_mem_ram_v0 {
	__u8  version;
	__u8  pad01[7];
	dma_addr_t *dma;
	struct scatterlist *sgl;
};
#endif
