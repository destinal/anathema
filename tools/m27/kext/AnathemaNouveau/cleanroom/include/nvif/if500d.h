/* SPDX-License-Identifier: MIT */
/*
 * Clean-room replacement for include/nvif/if500d.h, which carries no licence notice upstream.
 * Written from its uses in the MIT files of upstream/ only, without reading the original.
 *
 * Derived from: nvkm/subdev/mmu/vmmnv50.c (nv50_vmm_valid unpacks union { nv50_vmm_map_vn vn;
 * nv50_vmm_map_v0 v0; } and reads v0.ro, v0.priv, v0.kind (masked to 7 bits) and v0.comp (masked to 2 bits)),
 * nvkm/subdev/mmu/memnv50.c (zero-initialises a struct nv50_vmm_map_v0 and sets ro/kind/comp to pass as map
 * arguments). nvkm/subdev/mmu/base.c includes this header but uses nothing from it.
 */
#ifndef ANV_CLEANROOM_NVIF_IF500D_H
#define ANV_CLEANROOM_NVIF_IF500D_H

/* NV50 VMM map arguments; an empty block (vn) means defaults */
struct nv50_vmm_map_vn {
};

struct nv50_vmm_map_v0 {
	__u8  version;
	__u8  ro;
	__u8  priv;
	__u8  kind;
	__u8  comp;
	__u8  pad05[3];
};
#endif
