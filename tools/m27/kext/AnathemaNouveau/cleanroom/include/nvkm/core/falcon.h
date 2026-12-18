/* SPDX-License-Identifier: MIT */
/*
 * Clean-room replacement for include/nvkm/core/falcon.h, which carries no licence notice upstream.
 * Written from its uses in the MIT files of upstream/ only, without reading the original.
 *
 * Milestone-1 subset. Derived from: include/nvkm/subdev/pmu.h, fsp.h, sec2.h, nvdec.h, nvenc.h (they include this
 * header and embed struct nvkm_falcon by value: the MIT include/nvkm/engine/falcon.h defines it, so this header
 * includes that one); include/nvkm/subdev/fb.h (embeds struct nvkm_falcon_fw vpr_scrubber; subdev/fb/base.c reads
 * vpr_scrubber.fw.img and calls nvkm_falcon_fw_dtor); subdev/devinit/gm200.c (nvkm_falcon_reset(&pmu->falcon)
 * returning an int error); nvkm/falcon/fw.c (the members of struct nvkm_falcon_fw it reads and writes, and their
 * types from the values stored in them).
 *
 * The falcon library itself (the nvkm/falcon/ sources: qmgr, cmdq, msgq, the nvkm_falcon_fw_func table, the PIO/DMA
 * loaders) is not built for milestone 1 and its declarations are not here yet; add them, again from their MIT
 * uses, together with subdev/pmu or subdev/acr.
 */
#ifndef __NVKM_FALCON_H__
#define __NVKM_FALCON_H__
#include <engine/falcon.h>
#include <core/firmware.h>
struct nvkm_vmm;
struct nvkm_vma;
struct nvkm_falcon_fw_func;

int nvkm_falcon_reset(struct nvkm_falcon *);

/* a falcon microcode image: the firmware blob plus where its parts go and its signatures */
struct nvkm_falcon_fw {
	const struct nvkm_falcon_fw_func *func;
	struct nvkm_firmware fw;

	u8 *sigs;
	u32 sig_size;
	int sig_nr;
	u32 sig_base_prd;
	u32 sig_base_dbg;
	u32 sig_base_img;

	u32 fuse_ver;
	u32 engine_id;
	u32 ucode_id;

	u32 nmem_base_img;
	u32 nmem_base;
	u32 nmem_size;

	u32 imem_base_img;
	u32 imem_base;
	u32 imem_size;

	u32 dmem_base_img;
	u32 dmem_base;
	u32 dmem_size;
	u32 dmem_sign;

	u8 *boot;
	u32 boot_size;
	u32 boot_addr;

	struct nvkm_falcon *falcon;
	struct nvkm_memory *inst;
	struct nvkm_vmm *vmm;
	struct nvkm_vma *vma;
};

void nvkm_falcon_fw_dtor(struct nvkm_falcon_fw *);
#endif
