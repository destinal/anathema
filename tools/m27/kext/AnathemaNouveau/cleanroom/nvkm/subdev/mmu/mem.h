/* SPDX-License-Identifier: MIT */
/*
 * Clean-room replacement for nvkm/subdev/mmu/mem.h, which carries no licence notice upstream.
 * Written from its uses in the MIT files of upstream/ only, without reading the original.
 *
 * Derived from: subdev/mmu/mem.c and memgf100.c (the functions they define, with the signatures there),
 * subdev/mmu/gf100.c and gm200.c (gf100_mem_new/gf100_mem_map placed in nvkm_mmu_func.mem.vram/.umap of
 * priv.h), subdev/mmu/memnv04.c, memnv50.c and nv04.c/nv50.c (same slots for the older chips),
 * subdev/mmu/umem.c (calls nvkm_mem_new_type and nvkm_mem_map_host).
 */
#ifndef ANV_CLEANROOM_NVKM_MMU_MEM_H
#define ANV_CLEANROOM_NVKM_MMU_MEM_H
#include <subdev/mmu/priv.h>

/* mem.c: allocate memory of one of mmu->type[] (VRAM through mmu->func->mem.vram, else host pages) */
int nvkm_mem_new_type(struct nvkm_mmu *, int type, u8 page, u64 size, void *argv, u32 argc,
		      struct nvkm_memory **);
/* mem.c: CPU mapping of host-page memory */
int nvkm_mem_map_host(struct nvkm_memory *, void **pmap);

/* nvkm_mmu_func.mem.vram / .umap implementations */
int nv04_mem_new(struct nvkm_mmu *, int type, u8 page, u64 size, void *argv, u32 argc,
		 struct nvkm_memory **);
int nv04_mem_map(struct nvkm_mmu *, struct nvkm_memory *, void *argv, u32 argc, u64 *paddr, u64 *psize,
		 struct nvkm_vma **);

int nv50_mem_new(struct nvkm_mmu *, int type, u8 page, u64 size, void *argv, u32 argc,
		 struct nvkm_memory **);
int nv50_mem_map(struct nvkm_mmu *, struct nvkm_memory *, void *argv, u32 argc, u64 *paddr, u64 *psize,
		 struct nvkm_vma **);

int gf100_mem_new(struct nvkm_mmu *, int type, u8 page, u64 size, void *argv, u32 argc,
		  struct nvkm_memory **);
int gf100_mem_map(struct nvkm_mmu *, struct nvkm_memory *, void *argv, u32 argc, u64 *paddr, u64 *psize,
		  struct nvkm_vma **);
#endif
