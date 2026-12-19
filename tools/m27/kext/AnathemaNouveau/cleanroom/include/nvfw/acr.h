/* SPDX-License-Identifier: MIT */
/*
 * Clean-room replacement for include/nvfw/acr.h, which carries no licence notice upstream.
 * Written from its uses in the MIT files of upstream/ only, without reading the original; the binary layouts the
 * GM20x path hands to NVIDIA's signed ACR firmware are checked against NVIDIA's own MIT-licensed nvgpu header
 * (include/nvgpu/acr/acr_lsfm.h of the Tegra nvgpu driver, L4T 4.9 kernel tree; MIT notice in the file).
 *
 * Derived from: nvkm/nvfw/acr.c (every dump function's signature and the members it prints, in the order it prints
 * them: wpr_header, wpr_header_v1, wpr_generic_header, wpr_header_v2 {hdr, wpr}, lsb_header and lsb_header_v1 (each a
 * tail), lsb_header_tail, lsb_header_v2, flcn_acr_desc and flcn_acr_desc_v1 with their regions and vpr_desc);
 * subdev/acr/gm200.c (wpr_header's designated initialiser, WPR_HEADER_V0_FALCON_ID_INVALID as the terminating
 * falcon id written with nvkm_wo32, WPR_HEADER_V0_STATUS_COPY; lsb_header.signature as a byte container that must
 * be exactly the size of the 76-byte *_sig.bin files; flcn_acr_desc filled at fw.img[dmem_base_img]);
 * subdev/acr/gp102.c, tu102.c, ga102.c (the v1/v2 names and constants, WPR_GENERIC_HEADER_ID_*).
 *
 * Layouts on the GM20x path, as NVIDIA's acr_lsfm.h has them (all little-endian 32-bit fields, natural alignment):
 *   wpr_header (lsf_wpr_header): falcon_id, lsb_offset, bootstrap_owner, lazy_bootstrap, status (20 bytes);
 *   lsb_header (lsf_lsb_header): the signature (lsf_ucode_desc: prd_keys[2][16], dbg_keys[2][16], b_prd_present,
 *     b_dbg_present, falcon_id = 76 bytes), then the tail: ucode_off, ucode_size, data_size, bl_code_size,
 *     bl_imem_off, bl_data_off, bl_data_size, app_code_off, app_code_size, app_data_off, app_data_size, flags;
 *   flcn_acr_desc: 0x200 bytes reserved for the bootstrap owner's DMEM (whose first 16 bytes are the signatures),
 *     wpr_region_id at 0x200, wpr_offset, mmu_mem_range, regions {no_regions, 2 x {start_addr, end_addr, region_id,
 *     read_mask, write_mask, client_mask}}, the non-WPR ucode blob size (u32) and base (u64, 8-aligned), then the
 *     VPR descriptor nouveau dumps (vpr_enabled, vpr_start, vpr_end, hdcp_policies). Status 1 = COPY, falcon id
 *     0xffffffff = INVALID (LSF_IMAGE_STATUS_COPY, LSF_FALCON_ID_INVALID there).
 * The v1/v2 structures (GP10x and later; not on this build's path) follow nvgpu's lsf_wpr_header_v1,
 * lsf_lsb_header_v1 and flcn_acr_desc_v1 where it has them; lsb_header_v2's layout is not established (only
 * acr.c's dump uses it here) and is the dump's order after the generic header and a signature of our own size.
 */
#ifndef __NVFW_ACR_H__
#define __NVFW_ACR_H__
#include <core/os.h>
struct nvkm_subdev;

struct wpr_header {
#define WPR_HEADER_V0_FALCON_ID_INVALID 0xffffffff
	u32 falcon_id;
	u32 lsb_offset;
	u32 bootstrap_owner;
	u32 lazy_bootstrap;
#define WPR_HEADER_V0_STATUS_NONE 0
#define WPR_HEADER_V0_STATUS_COPY 1
	u32 status;
};
void wpr_header_dump(struct nvkm_subdev *, const struct wpr_header *);

struct wpr_header_v1 {
#define WPR_HEADER_V1_FALCON_ID_INVALID 0xffffffff
	u32 falcon_id;
	u32 lsb_offset;
	u32 bootstrap_owner;
	u32 lazy_bootstrap;
	u32 bin_version;
#define WPR_HEADER_V1_STATUS_NONE 0
#define WPR_HEADER_V1_STATUS_COPY 1
	u32 status;
};
void wpr_header_v1_dump(struct nvkm_subdev *, const struct wpr_header_v1 *);

struct wpr_generic_header {
#define WPR_GENERIC_HEADER_ID_LSF_UCODE_DESC     1
#define WPR_GENERIC_HEADER_ID_LSF_WPR_HEADER     2
#define WPR_GENERIC_HEADER_ID_LSF_SHARED_SUB_WPR 3
#define WPR_GENERIC_HEADER_ID_LSF_LSB_HEADER     4
	u16 identifier;
	u16 version;
	u32 size;
};

struct wpr_header_v2 {
	struct wpr_generic_header hdr;
	struct wpr_header_v1 wpr;
};
void wpr_header_v2_dump(struct nvkm_subdev *, const struct wpr_header_v2 *);

struct lsb_header_tail {
	u32 ucode_off;
	u32 ucode_size;
	u32 data_size;
	u32 bl_code_size;
	u32 bl_imem_off;
	u32 bl_data_off;
	u32 bl_data_size;
	u32 app_code_off;
	u32 app_code_size;
	u32 app_data_off;
	u32 app_data_size;
	u32 flags;
};

struct lsb_header {
	u8 signature[76];
	struct lsb_header_tail tail;
};
void lsb_header_dump(struct nvkm_subdev *, struct lsb_header *);

struct lsb_header_v1 {
	u8 signature[192];
	struct lsb_header_tail tail;
};
void lsb_header_v1_dump(struct nvkm_subdev *, struct lsb_header_v1 *);

struct lsb_header_v2 {
	struct wpr_generic_header hdr;
	u8 signature[0x6b0];
	u32 ucode_off;
	u32 ucode_size;
	u32 data_size;
	u32 bl_code_size;
	u32 bl_imem_off;
	u32 bl_data_off;
	u32 bl_data_size;
	u32 rsvd0;
	u32 app_code_off;
	u32 app_code_size;
	u32 app_data_off;
	u32 app_data_size;
	u32 app_imem_offset;
	u32 app_dmem_offset;
	u32 flags;
	u32 monitor_code_offset;
	u32 monitor_data_offset;
	u32 manifest_offset;
};
void lsb_header_v2_dump(struct nvkm_subdev *, struct lsb_header_v2 *);

struct flcn_acr_desc {
	union {
		u8 reserved_dmem[0x200];
		u32 signatures[4];
	} ucode_reserved_space;
	u32 wpr_region_id;
	u32 wpr_offset;
	u32 mmu_mem_range;
	struct {
		u32 no_regions;
		struct {
			u32 start_addr;
			u32 end_addr;
			u32 region_id;
			u32 read_mask;
			u32 write_mask;
			u32 client_mask;
		} region_props[2];
	} regions;
	u32 ucode_blob_size;
	u64 ucode_blob_base __aligned(8);
	struct {
		u32 vpr_enabled;
		u32 vpr_start;
		u32 vpr_end;
		u32 hdcp_policies;
	} vpr_desc;
};
void flcn_acr_desc_dump(struct nvkm_subdev *, struct flcn_acr_desc *);

/* the GM20x layouts above, as NVIDIA's acr_lsfm.h gives them */
_Static_assert(sizeof(struct wpr_header) == 20, "wpr_header");
_Static_assert(sizeof(struct lsb_header) == 76 + 12 * 4, "lsb_header");
_Static_assert(__builtin_offsetof(struct flcn_acr_desc, wpr_region_id) == 0x200, "flcn_acr_desc.wpr_region_id");
_Static_assert(__builtin_offsetof(struct flcn_acr_desc, regions) == 0x20c, "flcn_acr_desc.regions");
_Static_assert(__builtin_offsetof(struct flcn_acr_desc, ucode_blob_size) == 0x240, "flcn_acr_desc.ucode_blob_size");

struct flcn_acr_desc_v1 {
	u8 reserved_dmem[0x200];
	u32 signatures[4];
	u32 wpr_region_id;
	u32 wpr_offset;
	u32 mmu_memory_range;
	struct {
		u32 no_regions;
		struct {
			u32 start_addr;
			u32 end_addr;
			u32 region_id;
			u32 read_mask;
			u32 write_mask;
			u32 client_mask;
			u32 shadow_mem_start_addr;
		} region_props[2];
	} regions;
	u32 ucode_blob_size;
	u64 ucode_blob_base __aligned(8);
	struct {
		u32 vpr_enabled;
		u32 vpr_start;
		u32 vpr_end;
		u32 hdcp_policies;
	} vpr_desc;
};
void flcn_acr_desc_v1_dump(struct nvkm_subdev *, struct flcn_acr_desc_v1 *);
#endif
