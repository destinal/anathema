/* SPDX-License-Identifier: MIT */
/* Stand-in firmware (fw_standin.c): our own bytes in the containers nvkm parses; what the fake (fakefalcon.c) and
 * the tests (test_gr.c) know about them. */
#ifndef ANV_TEST_FW_STANDIN_H
#define ANV_TEST_FW_STANDIN_H
#include <stdint.h>

#define ANV_SI_BL_SIZE 0x200		/* bl files: headers, then 0x100 bytes of code at 0x100 */
#define ANV_SI_BL_CODE 0x100
#define ANV_SI_ACR_BL_TAG 0xfd		/* the ACR boot loader's IMEM tag (boot vector 0xfd00) */
#define ANV_SI_HS_SIZE 0x1000		/* ucode_load/ucode_unload */
#define ANV_SI_HS_DATA 0x400		/* where the image starts in the file */
#define ANV_SI_HS_DMEM 0x300		/* where the image's data starts (its code is before) */
#define ANV_SI_LOAD_DSIZE 0x300		/* room for the ACR descriptor nvkm fills (flcn_acr_desc) */
#define ANV_SI_UNLOAD_DSIZE 0x100
#define ANV_SI_LOAD_MARKER "ANV acr/ucode_load stand-in (not NVIDIA code)"
#define ANV_SI_UNLOAD_MARKER "ANV acr/ucode_unload stand-in (not NVIDIA code)"
#define ANV_SI_SIG_PRD "ANV-STANDIN-PRD!"	/* 16 bytes each */
#define ANV_SI_SIG_DBG "ANV-STANDIN-DBG!"
#define ANV_SI_FECS_INST 0x400
#define ANV_SI_FECS_DATA 0x80
#define ANV_SI_GPCCS_INST 0x300
#define ANV_SI_GPCCS_DATA 0x40
#define ANV_SI_SW_NONCTX_REG 0x40a0f0	/* where the sw_nonctx stand-in list writes */
#define ANV_SI_SW_CTX_REG 0x40a100

/* the synthetic VBIOS's DEVINIT application (vbios_synth.c): our own bytes, not NVIDIA's; the fake PMU (fakefalcon.c)
 * "runs" it when started at its boot vector with this marker there: it POSTs the fake card */
#define ANV_SI_DEVINIT_MARKER "ANV devinit stand-in (not NVIDIA code)"
#define ANV_SI_DEVINIT_VEC 0x100

/* serve the stand-ins as nvidia/<chip>/{acr,gr}/... (host_firmware_add); take them away again */
void fw_standin_register(const char *chip);
void fw_standin_unregister(const char *chip);
/* the bytes of an LS falcon's part (0 boot loader code, 1 inst, 2 data) and the ACR boot loader's code */
const uint8_t *fw_standin_ls(int gpccs, int part, uint32_t *size);
const uint8_t *fw_standin_acr_bl(void);
#endif
