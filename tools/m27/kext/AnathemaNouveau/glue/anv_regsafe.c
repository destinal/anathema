/* SPDX-License-Identifier: MIT */
/*
 * BAR0 read filter (installed by glue/gm20x_device.c on device->pri through lk_io_set_rd_filter): the registers
 * whose value nvkm uses as a unit count, and from which it computes further register addresses or loop bounds.
 *
 * Why: a PRI error (the read of a register that does not answer, which real cards and the GM204 mock return as
 * 0xbadfxxxx, e.g. 0xbadf1100) read from one of these is taken by nvkm as a count. On the mock, 0x022458 (FBPAs
 * per FBP) gave 0xbadf1100 and gm200_ram_probe_fbp_amount (subdev/fb/ramgm200.c, inlined into gk104_ram_new_)
 * walked 0x11020c + fbpa * 0x1000 off the end of BAR0 into unmapped kernel space: a page fault and a boot loop.
 * The accessors now refuse such accesses (compat/lib/lk_io.c); this filter keeps the counts sane at the source,
 * so nvkm sees "no units" (and fails or degrades with its own messages) instead of looping over billions.
 *
 * The upstream sources stay byte-identical; the change is here, at the one place every register read passes.
 *
 * Rules: a PRI-error value (bits 31:16 == 0xbadf) read from a listed register becomes 0 and is logged once per
 * register. A valid value is masked to its documented field width where NVIDIA documents one: the PTOP_SCAL_NUM_*
 * registers' VALUE field is 4:0 (NVIDIA's open-gpu-doc, manuals/volta/gv100/dev_top.ref.txt and
 * manuals/turing/tu104/dev_top.ref.txt, MIT; nvkm reads the same addresses on GM20x for the same counts). Registers
 * without a documented width here are left unmasked (only the PRI-error rule applies); nvkm masks some itself.
 */
#include <core/os.h>
#include <linux/io.h>
#include "anv_priv.h"
#include <subdev/fb.h>

#define PRI_ERROR(v) (((v) >> 16) == 0xbadf)

static const struct regsafe {
	u32 addr;
	u32 mask;		/* 0: no documented width, only the PRI-error rule */
	const char *what;	/* who reads it */
} regs[] = {
	{ 0x022430, 0x1f, "GPC count (gr ctxgf100.c)" },
	{ 0x022434, 0x1f, "TPCs per GPC (gr ctxgf100.c)" },
	{ 0x022438, 0x1f, "FBP count (fb ramgf100/ramgk104.c, ltc gf100/gm107.c)" },
	{ 0x02243c, 0x1f, "FBPA count (fb ramgf108.c)" },
	{ 0x022450, 0x1f, "LTCs per FBP (fb ramgm200.c)" },
	{ 0x022454, 0x1f, "LTC count" },
	{ 0x022458, 0x1f, "FBPAs per FBP (fb ramgm200.c)" },
	{ 0x02245c, 0x1f, "slices per LTC" },
	{ 0x022448, 0, "head count (disp gf119.c)" },
	{ 0x612004, 0, "heads/DACs/SORs present (disp gf119.c)" },
	{ 0x002004, 0, "PBDMA count (fifo gm200.c)" },
	{ 0x002008, 0, "channel count (fifo gm200.c)" },
	{ 0x12006c, 0, "LTC count (ltc gm200.c, gr gm200.c)" },
	{ 0x409604, 0, "GPC/TPC counts (gr gf100.c)" },
	{ 0x17e280, 0, "slices per LTC (ltc gm200.c)" },
};
static unsigned long reported;	/* one bit per regs[] entry: its PRI error was logged */

/* the memory size per FBPA (MiB, fb ramgf100.c gf100_ram_probe_fbpa_amount: 0x11020c + fbpa * 0x1000): a PRI error
 * there is "no memory behind this FBPA", not 3 TiB */
#define FBPA_SIZE_BASE 0x11020c
#define FBPA_SIZE_STRIDE 0x1000
#define FBPA_SIZE_N 1024	/* fbp * fbpas + fbpa with both counts masked to 4:0 stays below this */

static u32 anv_regsafe_rd(u32 off, u32 v)
{
	unsigned i;
	/* a linear scan: a BAR0 read takes about a microsecond over PCIe, the scan a few nanoseconds */
	for (i = 0; i < ARRAY_SIZE(regs); i++) {
		if (regs[i].addr != off)
			continue;
		if (PRI_ERROR(v)) {
			if (!test_and_set_bit(i, &reported))
				printk(KERN_ERR "anv: BAR0 %06x (%s) read %08x, a PRI error: taken as 0\n", off,
				       regs[i].what, v);
			return 0;
		}
		return regs[i].mask ? v & regs[i].mask : v;
	}
	if (off >= FBPA_SIZE_BASE && off < FBPA_SIZE_BASE + FBPA_SIZE_N * FBPA_SIZE_STRIDE &&
	    !((off - FBPA_SIZE_BASE) % FBPA_SIZE_STRIDE) && PRI_ERROR(v)) {
		printk(KERN_ERR "anv: BAR0 %06x (FBPA %u memory size) read %08x, a PRI error: taken as 0\n", off,
		       (off - FBPA_SIZE_BASE) / FBPA_SIZE_STRIDE, v);
		return 0;
	}
	return v;
}

int anv_regsafe_install(void __iomem *pri)
{
	return lk_io_set_rd_filter(pri, anv_regsafe_rd);
}

/* Before nvkm's init: the memory topology fb and ltc build on must be readable. Their code divides by these counts
 * (fb ramgf100.c: size / ltcs) and sizes VRAM from them (no FBP with memory gives 0 MiB and an underflowed VRAM
 * range), so a PRI error (read as 0 above) or a zero count stops the device here with a message instead. Per FBP,
 * the LTC-disable mask (0x021d70 + fbp * 4) and the FBP-disable mask (0x021d38) must not be PRI errors either: a
 * mask with every LTC disabled leaves ramgm200.c's divisor at 0. */
int anv_regsafe_check(struct nvkm_device *device)
{
	static const struct { u32 addr; const char *what; } need[] = {
		{ 0x022438, "FBP count" }, { 0x022458, "FBPAs per FBP" }, { 0x022450, "LTCs per FBP" },
		{ 0x12006c, "LTC count" },
	};
	u32 fbps, ltcs, mask, v;
	unsigned i;

	for (i = 0; i < ARRAY_SIZE(need); i++) {
		if (!nvkm_rd32(device, need[i].addr)) {
			nvdev_error(device, "BAR0 %06x (%s) reads 0 or a PRI error: memory topology unreadable, not "
				    "initialising\n", need[i].addr, need[i].what);
			return -ENODEV;
		}
	}
	fbps = nvkm_rd32(device, 0x022438);
	ltcs = nvkm_rd32(device, 0x022450);
	mask = nvkm_rd32(device, 0x021d38);
	if (PRI_ERROR(mask)) {
		nvdev_error(device, "BAR0 021d38 (FBPs without memory) reads %08x, a PRI error: not initialising\n", mask);
		return -ENODEV;
	}
	for (i = 0; i < fbps; i++) {
		if (mask & BIT(i))
			continue;
		v = nvkm_rd32(device, 0x021d70 + i * 4);
		if (PRI_ERROR(v) || !(~v & (BIT(ltcs) - 1))) {
			nvdev_error(device, "BAR0 %06x (LTCs disabled in FBP %u) reads %08x: %s, not initialising\n",
				    0x021d70 + i * 4, i, v, PRI_ERROR(v) ? "a PRI error" : "no LTC left");
			return -ENODEV;
		}
	}
	return 0;
}
