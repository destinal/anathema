/* SPDX-License-Identifier: MIT */
/*
 * Stand-in firmware for the host tests: files with the names, containers and headers nvkm's acr (gm200) and gr
 * (gm200) parse, filled with our own bytes. No NVIDIA firmware is used or needed; the stand-ins are recognisable
 * (every code area starts with an "ANV ... stand-in" marker) and much smaller than the real files.
 *
 * Formats, from the MIT headers and loaders in upstream/: include/nvfw/fw.h (nvfw_bin_hdr, nvfw_bl_desc), hs.h
 * (nvfw_hs_header, nvfw_hs_load_header), falcon/fw.c nvkm_falcon_fw_ctor_hs (the 0x10de magic's indirection of
 * patch_loc/patch_sig, the load header's apps[]), acr/lsfw.c nvkm_acr_lsfw_load_bl_inst_data_sig (bl container,
 * raw inst and data, the signature as one blob), gr/gk20a.c (sw_* as {addr, data} and {addr, index, data} lists, the
 * class in sw_method_init's low 16 bits), and the 76-byte LS signature of cleanroom/include/nvfw/acr.h.
 */
#include <stdio.h>
#include <stdint.h>
#include <string.h>
#include "host.h"
#include "fw_standin.h"

struct bin_hdr { uint32_t magic, ver, size, header_offset, data_offset, data_size; };
struct bl_desc { uint32_t start_tag, dmem_load_off, code_off, code_size, data_off, data_size; };
struct hs_hdr { uint32_t sig_dbg_offset, sig_dbg_size, sig_prod_offset, sig_prod_size, patch_loc, patch_sig,
		hdr_offset, hdr_size; };
struct hs_load_hdr { uint32_t non_sec_code_off, non_sec_code_size, data_dma_base, data_size, num_apps, apps[2]; };

static uint8_t acr_bl[ANV_SI_BL_SIZE], acr_load[ANV_SI_HS_SIZE], acr_unload[ANV_SI_HS_SIZE];
static uint8_t fecs_bl[ANV_SI_BL_SIZE], gpccs_bl[ANV_SI_BL_SIZE];
static uint8_t fecs_inst[ANV_SI_FECS_INST], fecs_data[ANV_SI_FECS_DATA], gpccs_inst[ANV_SI_GPCCS_INST],
	gpccs_data[ANV_SI_GPCCS_DATA], fecs_sig[76], gpccs_sig[76];
static uint32_t sw_nonctx[2 * 3], sw_ctx[3 * 2], sw_bundle[2 * 2], sw_method[2 * 2];

static void fill(uint8_t *p, size_t n, const char *marker, uint8_t seed)
{
	for (size_t i = 0; i < n; i++)
		p[i] = (uint8_t)(seed + i * 7);
	if (marker)
		memcpy(p, marker, strlen(marker) + 1 < n ? strlen(marker) + 1 : n);
}

static void put32(uint8_t *p, uint32_t v) { memcpy(p, &v, 4); }

/* a boot loader in nvfw_bin_hdr + nvfw_bl_desc form: 0x100 bytes of code at data_offset, tagged start_tag */
static void make_bl(uint8_t *b, uint32_t start_tag, const char *marker, uint8_t seed)
{
	struct bin_hdr h = { 0x10de, 1, ANV_SI_BL_SIZE, 0x18, 0x100, 0x100 };
	struct bl_desc d = { start_tag, 0, 0, ANV_SI_BL_CODE, 0x100, 0 };
	memset(b, 0, ANV_SI_BL_SIZE);
	memcpy(b, &h, sizeof(h));
	memcpy(b + 0x18, &d, sizeof(d));
	fill(b + 0x100, ANV_SI_BL_CODE, marker, seed);
}

/* a high-secure image: nvfw_bin_hdr, nvfw_hs_header with 0x10de's indirect patch location and signature index, one
 * debug and one production signature of 16 bytes, the load header (non-secure code, one secure app, data) and the
 * data area: [0, 0x100) non-secure code, [0x100, 0x300) the app, [0x300, 0x300 + dsize) data */
static void make_hs(uint8_t *b, const char *marker, uint32_t dsize, uint8_t seed)
{
	struct bin_hdr h = { 0x10de, 1, ANV_SI_HS_SIZE, 0x100, ANV_SI_HS_DATA, ANV_SI_HS_DMEM + dsize };
	struct hs_hdr hs = { 0x200, 16, 0x220, 16, 0x180, 0x184, 0x140, sizeof(struct hs_load_hdr) };
	struct hs_load_hdr l = { 0, 0x100, ANV_SI_HS_DMEM, dsize, 1, { 0x100, 0x200 } };
	memset(b, 0, ANV_SI_HS_SIZE);
	memcpy(b, &h, sizeof(h));
	memcpy(b + 0x100, &hs, sizeof(hs));
	memcpy(b + 0x140, &l, sizeof(l));
	put32(b + 0x180, ANV_SI_HS_DMEM);	/* where in the image the signature goes: the start of its data */
	put32(b + 0x184, 0);			/* which signature: the first of each kind */
	memcpy(b + 0x200, ANV_SI_SIG_DBG, 16);
	memcpy(b + 0x220, ANV_SI_SIG_PRD, 16);
	fill(b + ANV_SI_HS_DATA, ANV_SI_HS_DMEM, marker, seed);
	memset(b + ANV_SI_HS_DATA + ANV_SI_HS_DMEM, 0, dsize);
}

/* an LS signature (lsf_ucode_desc): production and debug keys, both present, the falcon id */
static void make_sig(uint8_t *s, uint32_t falcon_id, uint8_t seed)
{
	uint32_t one = 1;
	fill(s, 64, NULL, seed);
	memcpy(s + 64, &one, 4);
	memcpy(s + 68, &one, 4);
	memcpy(s + 72, &falcon_id, 4);
}

void fw_standin_register(const char *chip)
{
	static char names[16][64];
	static const char *const leaf[16] = {
		"acr/bl.bin", "acr/ucode_load.bin", "acr/ucode_unload.bin",
		"gr/fecs_bl.bin", "gr/fecs_inst.bin", "gr/fecs_data.bin", "gr/fecs_sig.bin",
		"gr/gpccs_bl.bin", "gr/gpccs_inst.bin", "gr/gpccs_data.bin", "gr/gpccs_sig.bin",
		"gr/sw_nonctx.bin", "gr/sw_ctx.bin", "gr/sw_bundle_init.bin", "gr/sw_method_init.bin", NULL };
	const void *data[15] = { acr_bl, acr_load, acr_unload, fecs_bl, fecs_inst, fecs_data, fecs_sig, gpccs_bl,
				 gpccs_inst, gpccs_data, gpccs_sig, sw_nonctx, sw_ctx, sw_bundle, sw_method };
	const uint64_t size[15] = { sizeof(acr_bl), sizeof(acr_load), sizeof(acr_unload), sizeof(fecs_bl),
				    sizeof(fecs_inst), sizeof(fecs_data), sizeof(fecs_sig), sizeof(gpccs_bl),
				    sizeof(gpccs_inst), sizeof(gpccs_data), sizeof(gpccs_sig), sizeof(sw_nonctx),
				    sizeof(sw_ctx), sizeof(sw_bundle), sizeof(sw_method) };

	make_bl(acr_bl, ANV_SI_ACR_BL_TAG, "ANV acr/bl stand-in (not NVIDIA code)", 0x11);
	make_hs(acr_load, ANV_SI_LOAD_MARKER, ANV_SI_LOAD_DSIZE, 0x22);
	make_hs(acr_unload, ANV_SI_UNLOAD_MARKER, ANV_SI_UNLOAD_DSIZE, 0x33);
	make_bl(fecs_bl, 0x00, "ANV gr/fecs_bl stand-in", 0x44);
	make_bl(gpccs_bl, 0x00, "ANV gr/gpccs_bl stand-in", 0x55);
	fill(fecs_inst, sizeof(fecs_inst), "ANV gr/fecs_inst stand-in", 0x66);
	fill(fecs_data, sizeof(fecs_data), "ANV gr/fecs_data stand-in", 0x77);
	fill(gpccs_inst, sizeof(gpccs_inst), "ANV gr/gpccs_inst stand-in", 0x88);
	fill(gpccs_data, sizeof(gpccs_data), "ANV gr/gpccs_data stand-in", 0x99);
	make_sig(fecs_sig, 2, 0xa0);	/* NVKM_ACR_LSF_FECS */
	make_sig(gpccs_sig, 3, 0xb0);	/* NVKM_ACR_LSF_GPCCS */
	/* register lists: addresses in GR's range that nvkm's own init leaves alone, values marked 0xa1eNxxxx */
	{
		static const uint32_t nonctx[] = { ANV_SI_SW_NONCTX_REG, 0xa1e00001, ANV_SI_SW_NONCTX_REG + 4, 0xa1e00002,
						   ANV_SI_SW_NONCTX_REG + 8, 0xa1e00003 };
		static const uint32_t ctx[] = { ANV_SI_SW_CTX_REG, 0, 0xa1e10001, ANV_SI_SW_CTX_REG + 4, 0, 0xa1e10002 };
		static const uint32_t bundle[] = { 0x00001000, 0xa1e20001, 0x00001004, 0xa1e20002 };
		static const uint32_t method[] = { (0x0310u << 14) | 0xb197, 0xa1e30001, (0x0314u << 14) | 0xb1c0,
						   0xa1e30002 };
		memcpy(sw_nonctx, nonctx, sizeof(nonctx));
		memcpy(sw_ctx, ctx, sizeof(ctx));
		memcpy(sw_bundle, bundle, sizeof(bundle));
		memcpy(sw_method, method, sizeof(method));
	}
	for (int i = 0; leaf[i]; i++) {
		snprintf(names[i], sizeof(names[i]), "nvidia/%s/%s", chip, leaf[i]);
		host_firmware_add(names[i], data[i], size[i]);
	}
}

void fw_standin_unregister(const char *chip)
{
	static const char *const leaf[] = { "acr/bl.bin", "acr/ucode_load.bin", "acr/ucode_unload.bin",
		"gr/fecs_bl.bin", "gr/fecs_inst.bin", "gr/fecs_data.bin", "gr/fecs_sig.bin", "gr/gpccs_bl.bin",
		"gr/gpccs_inst.bin", "gr/gpccs_data.bin", "gr/gpccs_sig.bin", "gr/sw_nonctx.bin", "gr/sw_ctx.bin",
		"gr/sw_bundle_init.bin", "gr/sw_method_init.bin", NULL };
	char name[64];
	for (int i = 0; leaf[i]; i++) {
		snprintf(name, sizeof(name), "nvidia/%s/%s", chip, leaf[i]);
		host_firmware_remove(name);
	}
}

const uint8_t *fw_standin_ls(int gpccs, int part, uint32_t *size)
{
	switch (part) {
	case 0: *size = ANV_SI_BL_CODE; return (gpccs ? gpccs_bl : fecs_bl) + 0x100;
	case 1: *size = gpccs ? sizeof(gpccs_inst) : sizeof(fecs_inst); return gpccs ? gpccs_inst : fecs_inst;
	default: *size = gpccs ? sizeof(gpccs_data) : sizeof(fecs_data); return gpccs ? gpccs_data : fecs_data;
	}
}

const uint8_t *fw_standin_acr_bl(void) { return acr_bl + 0x100; }
