/* SPDX-License-Identifier: MIT */
/*
 * Clean-room replacement for include/nvif/if000d.h, which carries no licence notice upstream.
 * Written from its uses in the MIT files of upstream/ only, without reading the original.
 *
 * Derived from: nvkm/subdev/mmu/vmmnv04.c (nv04_vmm_valid and nv04_vmm_new_ each accept only an empty argument
 * block, checked with nvif_unvers against union { nv04_vmm_map_vn vn; } and union { nv04_vmm_vn vn; }; nvif_unvers
 * compares the block size with sizeof(vn), and nvkm_vmm_new() callers pass argc 0, so both have no members).
 */
#ifndef ANV_CLEANROOM_NVIF_IF000D_H
#define ANV_CLEANROOM_NVIF_IF000D_H

/* NV04 VMM creation arguments: none */
struct nv04_vmm_vn {
};

/* NV04 VMM map arguments: none */
struct nv04_vmm_map_vn {
};
#endif
