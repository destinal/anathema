/* SPDX-License-Identifier: MIT */
/*
 * Clean-room replacement for nvkm/subdev/mmu/ummu.h, which carries no licence notice upstream.
 * Written from its uses in the MIT files of upstream/ only, without reading the original.
 *
 * Derived from: subdev/mmu/base.c (includes this header first, then reaches the mmu internals; stores
 * nvkm_ummu_new in mmu->user.ctor, a struct nvkm_device_oclass ctor of include/nvkm/core/device.h).
 *
 * Milestone-1 subset: the user-interface objects (ummu.c, umem.c, uvmm.c) are not built, so only the
 * constructor base.c names is declared.
 */
#ifndef ANV_CLEANROOM_NVKM_MMU_UMMU_H
#define ANV_CLEANROOM_NVKM_MMU_UMMU_H
#include <subdev/mmu/priv.h>
#include <core/oclass.h>

int nvkm_ummu_new(struct nvkm_device *, const struct nvkm_oclass *, void *argv, u32 argc,
		  struct nvkm_object **);
#endif
