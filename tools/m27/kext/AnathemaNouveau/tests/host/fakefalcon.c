/* SPDX-License-Identifier: MIT */
/*
 * The falcons of the fake GM204 (fakegpu.c) and the graphics registers nvkm polls while bringing gr up with secure
 * boot. Modelled from how the MIT nvkm sources drive them (falcon/base.c, gm200.c, v1.c, fw.c; subdev/acr/base.c,
 * gm200.c; subdev/pmu/gm200.c; engine/gr/gf100.c, gm200.c, ctxgf100.c), against the stand-in firmware of
 * fw_standin.c. Nothing here comes from NVIDIA firmware or from a trace of a real card. What is modelled, and how
 * faithfully:
 *
 *   Every falcon (PMU at 0x10a000, FECS at 0x409000, GPCCS at 0x41a000):
 *     - HWCFG (0x108) and HWCFG1 (0x12c) give sizes and versions of our choosing: 64 KiB IMEM, 32 KiB DMEM (PMU),
 *       32/16 KiB (FECS), 16/8 KiB (GPCCS); falcon version 5, one code and one data port. Memory scrubbing (0x10c)
 *       is always finished. MAILBOX0/1 (0x040/0x044) and BOOTVEC (0x104) hold what is written.
 *     - IMEM and DMEM by programmed I/O through port 0 (IMEMC/IMEMD/IMEMT 0x180/0x184/0x188, DMEMC/DMEMD
 *       0x1c0/0x1c4): the address and auto-increment bits nvkm sets, the tag of every 256-byte block, reads with
 *       auto-increment. Real: the same registers; not modelled: ports other than 0, secure-block semantics beyond
 *       recording the secure bit, access checks.
 *     - CPUCTL (0x100) bit 1 / CPUCTL_ALIAS (0x130) bit 1 start the falcon; bit 4 reads 1 while it is halted, bit 6
 *       (alias enable) as the "ACR" leaves it. A started falcon runs one of the behaviours below at once (no time
 *       passes), then halts or keeps "running".
 *   PMU: the context bind of gm200_flcn_fw_load (0x480 bind, 0x20c bind status 5 until 0x058 bit 1 acknowledges it,
 *     then 0) and, when started, a model of the ACR high-secure images instead of their code:
 *     - It checks what nvkm set up: boot vector 0xfd00 (the stand-in boot loader's tag), the boot loader's 256 bytes
 *       at the top of IMEM with that tag, MAILBOX0 = 0xcafebeef, and the flcn_bl_dmem_desc_v1 in DMEM (virtual DMA
 *       context, the image's non-secure and secure code sizes from its load header; the data size tells load from
 *       unload).
 *     - "load" then finds the image nvkm put in system memory (by the stand-in's marker, host_dma_find_last: the fake
 *       does not walk the falcon's page tables), checks that nvkm patched the production signature (the debug one
 *       when fake_falcon_set_debug_fuse(1)) and the flcn_acr_desc nvkm wrote into it (WPR region 1 of 2, read mask
 *       0xf, write mask 0xc, client mask 0x2, start below end), "programs the WPR" from region 0 (0x100cd4 then
 *       reads back as gm200_acr_wpr_check expects for it), marks FECS and GPCCS loaded (alias enabled, halted) and
 *       halts with MAILBOX0 = 0. The real ACR verifies the LS images' signatures and copies them from the WPR into
 *       the falcons: not modelled (the WPR is in VRAM, which the fake does not have).
 *     - "unload" clears the WPR registers and the LS falcons' loaded state, MAILBOX0 = 0.
 *     - A failed check halts with MAILBOX0 = 0xfa110000 | reason (our numbers), as a failing ACR would with its own.
 *   PMU, the VBIOS's DEVINIT (devinit/gm200.c, after a POST is found needed): started at the synthetic VBIOS's DEVINIT
 *     boot vector with that stand-in's marker in IMEM there (fw_standin.h), it checks that the devinit tables and
 *     scripts reached DMEM where the argument block says, then "POSTs" the card: 0x02240c bit 1 (devinit has run) and
 *     the done bit 0x10a040 bit 13 that gm200_devinit_post waits for, and halts. Started at boot vector 0 with nothing
 *     there (the empty PRE_OS application), it halts. Real: the DEVINIT program runs the init scripts; not modelled.
 *   fake_falcon_power_loss: every falcon halted and empty, the WPR gone (the card lost power).
 *   FECS: started while loaded, it sets the ready bit (0x409800 bit 0) and answers the method interface (0x409500
 *     data, 0x409504 method) for what gf100.c and ctxgf100.c send: 0x10/0x16/0x25 context, ZCULL and PM image sizes
 *     (0x18000, 0x2000, 0x400: our numbers, not a GM204's), 0x21 watchdog, 0x38/0x39 stop/start context switching
 *     and 0x04 halt pipeline (0x409804 = 1), 0x03 bind pointer (0x409800 bit 4, 0x409b00), 0x09 save golden context
 *     (0x409800 bit 0). Anything else: 0x409804 = 2 (error). Started without the ACR, it does nothing: nvkm's wait
 *     for the ready bit times out, as on a card whose secure boot failed.
 *   GPCCS: started while loaded, it runs (nothing to answer).
 *   GR topology for gf100_gr_oneinit: 4 GPCs (0x409604) with 4, 3, 3, 3 TPCs (GPC_UNIT(n, 0x2608)) and two PPCs each
 *     (GPC_UNIT(n, 0x0c30/0x0c34) TPC masks); the PTOP_SCAL counts 0x022430 = 4 GPCs, 0x022434 = 4 TPCs per GPC. A
 *     GTX 970-like shape (13 TPCs), not a real board's floorsweeping.
 *   FE power mode (0x404170): a requested mode change completes at once (bit 4 reads 0).
 */
#include <stdio.h>
#include <string.h>
#include "host.h"
#include "fw_standin.h"

#define PMU 0x10a000
#define FECS 0x409000
#define GPCCS 0x41a000

struct flcn {
	uint32_t base;
	uint32_t imem_size, dmem_size;
	uint8_t imem[64 << 10], dmem[32 << 10];
	uint16_t tag[256];		/* per 256-byte IMEM block */
	uint8_t secure[256];
	uint32_t imem_ptr, dmem_ptr;
	int imem_inc, dmem_inc_w, dmem_inc_r;
	int halted, alias, running, loaded;
	int bind;			/* PMU context bind status */
};

static struct {
	struct fake_gpu *g;
	struct flcn f[3];		/* PMU, FECS, GPCCS */
	struct fake_falcon_stats st;
	uint32_t wpr_index;		/* 0x100cd4 */
	int debug_fuse;
	uint32_t fail;			/* fake_falcon_fail_acr */
} ff;

void fake_falcon_fail_acr(uint32_t why) { ff.fail = why; }
static int fail_devinit;
void fake_falcon_fail_devinit(int fail) { fail_devinit = fail; }

const struct fake_falcon_stats *fake_falcon_stats(void) { return &ff.st; }
/* the PMU's DEBUG register (falcon func .debug = 0xc08, bit 20 as gm200_flcn_fw_signature reads it) */
void fake_falcon_set_debug_fuse(int debug)
{
	ff.debug_fuse = debug;
	if (ff.g)
		fake_reg_set(ff.g, PMU + 0xc08, debug ? 0x00100000 : 0);
}

static struct flcn *flcn_of(uint32_t addr)
{
	for (int i = 0; i < 3; i++)
		if (addr - ff.f[i].base < 0x1000)
			return &ff.f[i];
	return NULL;
}

static uint32_t rd32le(const uint8_t *p) { uint32_t v; memcpy(&v, p, 4); return v; }

/* ---- the ACR high-secure images, as behaviour ---- */
static int acr_fail(struct flcn *pmu, uint32_t why)
{
	ff.st.acr_failures++;
	ff.st.acr_error = why;
	fake_reg_set(ff.g, PMU + 0x040, 0xfa110000 | why);
	pmu->halted = 1;
	return -1;
}

static void acr_run(struct flcn *pmu)
{
	const uint8_t *desc = pmu->dmem;	/* flcn_bl_dmem_desc_v1, packed */
	uint32_t ctx_dma = rd32le(desc + 0x20), nsc_size = rd32le(desc + 0x30), sec_off = rd32le(desc + 0x34);
	uint32_t sec_size = rd32le(desc + 0x38), data_size = rd32le(desc + 0x48);
	uint32_t blk = (pmu->imem_size - ANV_SI_BL_CODE) / 256;

	if (fake_reg_get(ff.g, PMU + 0x104) != ANV_SI_ACR_BL_TAG << 8)
		return (void)acr_fail(pmu, 1);			/* boot vector is not the boot loader's */
	if (memcmp(pmu->imem + blk * 256, fw_standin_acr_bl(), ANV_SI_BL_CODE) || pmu->tag[blk] != ANV_SI_ACR_BL_TAG)
		return (void)acr_fail(pmu, 2);			/* boot loader not at the top of IMEM */
	if (fake_reg_get(ff.g, PMU + 0x040) != 0xcafebeef)
		return (void)acr_fail(pmu, 3);
	if (ctx_dma != 1 || nsc_size != 0x100 || sec_off != 0x100 || sec_size != 0x200)
		return (void)acr_fail(pmu, 4);			/* the boot loader's descriptor */

	if (data_size == ANV_SI_LOAD_DSIZE && ff.fail)
		return (void)acr_fail(pmu, ff.fail);		/* as the test asked */
	if (data_size == ANV_SI_LOAD_DSIZE) {
		const uint8_t *img = host_dma_find_last(ANV_SI_LOAD_MARKER, sizeof(ANV_SI_LOAD_MARKER));
		const uint8_t *acr;
		uint32_t start, end;
		if (!img)
			return (void)acr_fail(pmu, 5);		/* the image is not in system memory */
		acr = img + ANV_SI_HS_DMEM;			/* flcn_acr_desc */
		if (memcmp(acr, ff.debug_fuse ? ANV_SI_SIG_DBG : ANV_SI_SIG_PRD, 16))
			return (void)acr_fail(pmu, 6);		/* not signed for this fuse setting */
		start = rd32le(acr + 0x210);
		end = rd32le(acr + 0x214);
		if (rd32le(acr + 0x200) != 1 || rd32le(acr + 0x20c) != 2 || rd32le(acr + 0x218) != 1 ||
		    rd32le(acr + 0x21c) != 0xf || rd32le(acr + 0x220) != 0xc || rd32le(acr + 0x224) != 0x2 ||
		    !start || start >= end)
			return (void)acr_fail(pmu, 7);		/* the WPR description */
		ff.st.wpr_start = (uint64_t)start << 8;
		ff.st.wpr_end = (uint64_t)end << 8;
		ff.f[1].loaded = ff.f[2].loaded = 1;
		ff.f[1].alias = ff.f[2].alias = 1;
		ff.f[1].halted = ff.f[2].halted = 1;
		ff.st.fecs_loaded = ff.st.gpccs_loaded = 1;
		ff.st.acr_loads++;
	} else if (data_size == ANV_SI_UNLOAD_DSIZE) {
		ff.st.wpr_start = ff.st.wpr_end = 0;
		for (int i = 1; i < 3; i++) {
			ff.f[i].loaded = ff.f[i].running = 0;
			ff.f[i].halted = 1;
		}
		ff.st.fecs_loaded = ff.st.gpccs_loaded = ff.st.fecs_running = ff.st.gpccs_running = 0;
		ff.st.acr_unloads++;
	} else {
		return (void)acr_fail(pmu, 8);			/* neither stand-in */
	}
	ff.st.acr_error = 0;
	fake_reg_set(ff.g, PMU + 0x040, 0);
	pmu->halted = 1;
}

/* the synthetic VBIOS's DEVINIT stand-in; 1 if it was that */
static int devinit_run(struct flcn *pmu)
{
	uint32_t vec = fake_reg_get(ff.g, PMU + 0x104), tabs, scrs;
	if (vec == 0 && !pmu->imem[0]) {
		ff.st.preos_runs++;		/* the empty PRE_OS application */
		pmu->halted = 1;
		return 1;
	}
	if (vec != ANV_SI_DEVINIT_VEC || memcmp(pmu->imem + vec, ANV_SI_DEVINIT_MARKER, sizeof(ANV_SI_DEVINIT_MARKER)))
		return 0;
	if (fail_devinit) {
		ff.st.devinit_failures++;	/* as the test asked: it never reports done */
		pmu->halted = 1;
		return 1;
	}
	/* the argument block DMEM[0x08] points to says where the tables (+0x08) and scripts (+0x10) were to go */
	tabs = rd32le(pmu->dmem + (rd32le(pmu->dmem + 0x08) + 0x08) % 0x7000) % 0x7000;
	scrs = rd32le(pmu->dmem + (rd32le(pmu->dmem + 0x08) + 0x10) % 0x7000) % 0x7000;
	if (memcmp(pmu->dmem + tabs, "ANV-DEVINIT-TABS", 16) || memcmp(pmu->dmem + scrs, "ANV-DEVINIT-SCRS", 16)) {
		ff.st.devinit_failures++;
		pmu->halted = 1;
		return 1;
	}
	ff.st.devinit_runs++;
	fake_reg_set(ff.g, 0x02240c, fake_reg_get(ff.g, 0x02240c) | 0x00000002);
	fake_reg_set(ff.g, PMU + 0x040, fake_reg_get(ff.g, PMU + 0x040) | 0x00002000);
	pmu->halted = 1;
	return 1;
}

void fake_falcon_power_loss(void)
{
	for (int i = 0; i < 3; i++) {
		struct flcn *f = &ff.f[i];
		memset(f->imem, 0, sizeof(f->imem));
		memset(f->dmem, 0, sizeof(f->dmem));
		memset(f->tag, 0, sizeof(f->tag));
		f->halted = 1;
		f->running = f->loaded = f->alias = 0;
	}
	ff.st.wpr_start = ff.st.wpr_end = 0;
	ff.st.fecs_loaded = ff.st.gpccs_loaded = ff.st.fecs_running = ff.st.gpccs_running = 0;
	if (ff.g)
		fake_reg_set(ff.g, FECS + 0x800, 0);
}

static void flcn_start(struct flcn *f)
{
	f->halted = 0;
	if (f->base == PMU) {
		if (!devinit_run(f))
			acr_run(f);
		return;
	}
	if (!f->loaded) {
		f->halted = 1;		/* nothing in it: an unsigned start does nothing */
		return;
	}
	f->running = 1;
	if (f->base == FECS) {
		ff.st.fecs_running = 1;
		fake_reg_set(ff.g, FECS + 0x800, fake_reg_get(ff.g, FECS + 0x800) | 1);
	} else {
		ff.st.gpccs_running = 1;
	}
}

/* ---- the FECS method interface ---- */
static void fecs_method(struct fake_gpu *g, uint32_t addr, uint32_t mthd)
{
	uint32_t data = fake_reg_get(g, FECS + 0x500);
	(void)addr;
	if (!ff.f[1].running)
		return;
	ff.st.fecs_methods++;
	switch (mthd) {
	case 0x10: fake_reg_set(g, FECS + 0x800, 0x00018000); break;	/* context image size */
	case 0x16: fake_reg_set(g, FECS + 0x800, 0x00002000); break;	/* ZCULL image size */
	case 0x25: fake_reg_set(g, FECS + 0x800, 0x00000400); break;	/* PM image size */
	case 0x21: break;							/* watchdog timeout */
	case 0x04: case 0x38: case 0x39: fake_reg_set(g, FECS + 0x804, 1); break;
	case 0x03:
		fake_reg_set(g, FECS + 0xb00, data);
		fake_reg_set(g, FECS + 0x800, fake_reg_get(g, FECS + 0x800) | 0x10);
		break;
	case 0x09: fake_reg_set(g, FECS + 0x800, fake_reg_get(g, FECS + 0x800) | 1); break;
	default:
		ff.st.last_unknown_method = mthd;
		fake_reg_set(g, FECS + 0x804, 2);
		break;
	}
}

/* ---- register behaviour ---- */
static uint32_t flcn_rd(struct fake_gpu *g, uint32_t addr, uint32_t stored)
{
	struct flcn *f = flcn_of(addr);
	uint32_t r = addr - f->base, v;
	(void)g;
	switch (r) {
	case 0x100: return (stored & ~0x52u) | (f->halted ? 0x10 : 0) | (f->alias ? 0x40 : 0);
	case 0x10c: return stored & ~0x6u;		/* scrubbing done */
	case 0x184: return 0;
	case 0x1c4:
		v = rd32le(f->dmem + (f->dmem_ptr % sizeof(f->dmem)));
		if (f->dmem_inc_r)
			f->dmem_ptr += 4;
		return v;
	case 0x20c: return f->base == PMU ? (stored & ~0x7000u) | (uint32_t)f->bind << 12 : stored;
	default: return stored;
	}
}

static void flcn_wr(struct fake_gpu *g, uint32_t addr, uint32_t val)
{
	struct flcn *f = flcn_of(addr);
	uint32_t r = addr - f->base;
	(void)g;
	switch (r) {
	case 0x100:
	case 0x130:
		if (val & 2)
			flcn_start(f);
		break;
	case 0x180:
		f->imem_ptr = val & 0xffff;
		f->imem_inc = !!(val & (1u << 24));
		if (f->imem_ptr / 256 < 256)
			f->secure[f->imem_ptr / 256] = !!(val & (1u << 28));
		break;
	case 0x184:
		if (f->imem_ptr + 4 <= f->imem_size)
			memcpy(f->imem + f->imem_ptr, &val, 4);
		if (f->imem_inc)
			f->imem_ptr += 4;
		break;
	case 0x188:
		if (f->imem_ptr / 256 < 256)
			f->tag[f->imem_ptr / 256] = (uint16_t)val;
		break;
	case 0x1c0:
		f->dmem_ptr = val & 0xffff;
		f->dmem_inc_w = !!(val & (1u << 24));
		f->dmem_inc_r = !!(val & (1u << 25));
		break;
	case 0x1c4:
		if (f->dmem_ptr + 4 <= f->dmem_size)
			memcpy(f->dmem + f->dmem_ptr, &val, 4);
		if (f->dmem_inc_w)
			f->dmem_ptr += 4;
		break;
	case 0x480:
		if (f->base == PMU && (val & (1u << 30)))
			f->bind = 5;
		break;
	case 0x058:
		if (f->base == PMU && (val & 2))
			f->bind = 0;
		break;
	}
}

/* WPR registers: gm200_acr_wpr_check writes an index to 0x100cd4 and reads the region's bounds back */
static uint32_t wpr_rd(struct fake_gpu *g, uint32_t addr, uint32_t stored)
{
	(void)g; (void)addr; (void)stored;
	switch (ff.wpr_index) {
	case 2: return (uint32_t)(ff.st.wpr_start >> 8) & 0xffffff00;
	case 3: return ff.st.wpr_end ? (uint32_t)((ff.st.wpr_end - 0x20000) >> 8) & 0xffffff00 : 0;
	default: return 0;
	}
}
static void wpr_wr(struct fake_gpu *g, uint32_t addr, uint32_t val) { (void)g; (void)addr; ff.wpr_index = val; }

static uint32_t fe_pwr_rd(struct fake_gpu *g, uint32_t addr, uint32_t stored) { (void)g; (void)addr; return stored & ~0x10u; }

void fake_falcon_attach(struct fake_gpu *g)
{
	uint32_t fail = ff.fail;
	static const uint32_t base[3] = { PMU, FECS, GPCCS };
	static const uint32_t isz[3] = { 64 << 10, 32 << 10, 16 << 10 }, dsz[3] = { 32 << 10, 16 << 10, 8 << 10 };
	static const int tpcs[4] = { 4, 3, 3, 3 };
	memset(&ff, 0, sizeof(ff));
	ff.g = g;
	ff.fail = fail;		/* set before the fake GPU is made */
	for (int i = 0; i < 3; i++) {
		struct flcn *f = &ff.f[i];
		f->base = base[i];
		f->imem_size = isz[i];
		f->dmem_size = dsz[i];
		f->halted = 1;
		/* HWCFG: IMEM size in 256-byte blocks (8:0), DMEM size in 256-byte blocks (17:9) as falcon/base.c reads
		 * them; HWCFG1: version 5 (3:0), secure (5:4) 2, one code port (11:8), one data port (15:12) */
		fake_reg_set(g, f->base + 0x108, (isz[i] >> 8) | (dsz[i] >> 8) << 9);
		fake_reg_set(g, f->base + 0x12c, 0x1125);
		fake_range_hook(g, f->base, 0x1000, flcn_rd, flcn_wr);
	}
	fake_reg_hook(g, FECS + 0x504, NULL, fecs_method);
	fake_reg_hook(g, 0x100cd4, wpr_rd, wpr_wr);
	fake_reg_hook(g, 0x404170, fe_pwr_rd, NULL);
	fake_reg_set(g, PMU + 0xc08, 0);

	/* the GR topology (see above) */
	fake_reg_set(g, 0x409604, 0x00080004);	/* 4 GPCs (4:0); 8 ROPs (20:16, gf100_gr_rops; gm200 reads 0x12006c) */
	fake_reg_set(g, 0x022430, 4);
	fake_reg_set(g, 0x022434, 4);
	for (int gpc = 0; gpc < 4; gpc++) {
		uint32_t gb = 0x500000 + gpc * 0x8000;
		fake_reg_set(g, gb + 0x2608, tpcs[gpc]);
		fake_reg_set(g, gb + 0x0c30, 0x3);
		fake_reg_set(g, gb + 0x0c34, tpcs[gpc] == 4 ? 0xc : 0x4);
	}
}

void fake_falcon_detach(void)
{
	uint32_t fail = ff.fail;
	memset(&ff, 0, sizeof(ff));
	ff.fail = fail;
}
